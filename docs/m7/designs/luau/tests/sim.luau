--!strict
-- Reference host for one encounter. The fixture supplies opaque identity by object equality.
-- In the engine actor handles are validated by the host on every use.
type Actor = { read kind: "Actor" }
type Phase = { read actor: Actor, read phase: number, read health: number }
type Fault = "stale_handle" | "cmd_ring_full" | "nested_tx" | "move_denied"
type Context = { read check: (Context, Fault?) -> () }
type Handler = (Phase) -> ()
type Filter = (Phase) -> boolean
type Atomic = { read run: (Atomic, Handler) -> () }
-- Each result exposes only the remaining modifiers and the terminal run.
type Confirmed = { read atomic: (Confirmed) -> Atomic, read run: (Atomic, Handler) -> () }
type Prioritized = {
    read confirmed_only: (Prioritized) -> Confirmed,
    read atomic: (Confirmed) -> Atomic,
    read run: (Atomic, Handler) -> (),
}
type Cooled = {
    read priority: (Cooled, number) -> Prioritized,
    read confirmed_only: (Prioritized) -> Confirmed,
    read atomic: (Confirmed) -> Atomic,
    read run: (Atomic, Handler) -> (),
}
type Filtered = {
    read cooldown: (Filtered, number) -> Cooled,
    read priority: (Cooled, number) -> Prioritized,
    read confirmed_only: (Prioritized) -> Confirmed,
    read atomic: (Confirmed) -> Atomic,
    read run: (Atomic, Handler) -> (),
}
type Builder = Filtered & { read where: (Builder, Filter) -> Filtered }
type RuleApi = { read when: ("phase") -> Builder }
type EventsApi = { read phase: "phase" }
type TxApi = { read run: ((Context) -> ()) -> Fault? }
-- Project-specific symbol unions come from the bound enemy document in the full SDK.
type AiApi = { read set_brain: (Actor, "tolling") -> Fault? }
type CombatApi = { read force_move: (Actor, "phase_shift") -> Fault? }

local function install(Rule: RuleApi, Events: EventsApi, Tx: TxApi, Ai: AiApi, Combat: CombatApi)
    -- <author>
end

local boss: Actor = table.freeze({kind = "Actor" :: "Actor"})
local foreign: Actor = table.freeze({kind = "Actor" :: "Actor"})
local pending: {string} = {}
local capacity = 32
local moveAllowed = true
local calls = 0
local groupStart = 0
local live = true
type Listener = {
    matches: Filter?, cooldown: number, priority: number, confirmedOnly: boolean,
    atomic: boolean, callback: Handler, remaining: number, staged: number?,
}
local listener: Listener? = nil
local rejected: {Fault} = {}
local current: Context? = nil
local implicit: Context? = nil
-- The outer handler still owns the prefix after a successful Tx.run.
-- nil outside plain callbacks, then one of the three admissible states.
local plain: ("empty" | "command" | "tx")? = nil

local function discardAfter(start: number)
    while #pending > start do table.remove(pending) end
end

local function reserve(start: number): boolean
    -- Knell reserves both records before entering its body.
    if start + 2 > capacity then
        rejected[#rejected + 1] = "cmd_ring_full"
        return false
    end
    groupStart = start
    return true
end

-- Emulate the checks inserted for :atomic(). Tx.run exposes the same faults
-- to its caller so that only an explicit tx:check aborts that block.
local function checked(fault: Fault?): Fault?
    local tx = implicit
    if tx then tx:check(fault) end
    return fault
end

local function enqueue(actor: Actor, command: string): Fault?
    if not current then
        assert(plain and plain ~= "tx", "command outside the handler's staging group")
        plain = "command"
    end
    if actor ~= boss or not live then return "stale_handle" end
    if current then
        assert(#pending < groupStart + 2, "group exceeded its reservation")
    elseif #pending >= capacity then
        -- A plain command needs one record and can fail independently.
        return "cmd_ring_full"
    end
    table.insert(pending, command)
    return nil
end

local function run(body: (Context) -> ()): Fault?
    if current then return checked("nested_tx") end
    local start = #pending
    if plain then
        assert(plain == "empty", "only one transaction and no other effects")
        plain = "tx"
    end
    if not reserve(start) then return "cmd_ring_full" end
    local reason: Fault? = nil
    local context: Context = {
        check = function(self: Context, fault: Fault?)
            assert(current == self, "expired context")
            if fault then
                reason = fault
                -- Fixture control flow only. Native lowering uses a bounded abort.
                error("abort")
            end
        end,
    }
    current = table.freeze(context)
    local ok, failure = pcall(body, context)
    current, implicit = nil, nil
    if not ok or reason then
        discardAfter(start)
        if not reason then error(failure) end
        rejected[#rejected + 1] = reason
    end
    return reason
end

-- The next call must not reactivate a saved context from an older group.
local old: Context? = nil
assert(run(function(tx)
    old = tx
    assert(run(function() error("nested body ran") end) == "nested_tx")
end) == nil)
local expired = assert(old)
local reused, message = pcall(function()
    run(function()
        assert(enqueue(boss, "discard") == nil)
        expired:check(nil)
    end)
end)
assert(not reused and string.find(tostring(message), "expired context", 1, true))
assert(#pending == 0 and current == nil and implicit == nil)

local function builder(matches: Filter?, ticks: number?, priority: number?, confirmed: boolean, atomic: boolean): Builder
    return {
        where = function(_self: Builder, test: Filter): Filtered
            assert(not (matches or ticks or priority or confirmed or atomic))
            return builder(test, nil, nil, false, false)
        end,
        cooldown = function(_self: Filtered, t: number): Cooled
            assert(not (ticks or priority or confirmed or atomic))
            assert(t >= 0 and t <= 0xffffffff and t % 1 == 0, "invalid cooldown")
            return builder(matches, t, nil, false, false)
        end,
        priority = function(_self: Cooled, p: number): Prioritized
            assert(not (priority or confirmed or atomic))
            assert(p >= 0 and p <= 2 and p % 1 == 0, "invalid priority")
            return builder(matches, ticks, p, false, false)
        end,
        confirmed_only = function(_self: Prioritized): Confirmed
            assert(not (confirmed or atomic))
            return builder(matches, ticks, priority, true, false)
        end,
        atomic = function(_self: Confirmed): Atomic
            assert(not atomic)
            return builder(matches, ticks, priority, confirmed, true)
        end,
        run = function(_self: Atomic, callback: Handler)
            assert(listener == nil, "expected one listener")
            listener = {
                matches = matches, cooldown = ticks or 0, priority = priority or 1, confirmedOnly = confirmed,
                atomic = atomic, callback = callback, remaining = 0, staged = nil,
            }
        end,
    }
end

local function when(event: "phase"): Builder
    assert(event == "phase")
    return builder(nil, nil, nil, false, false)
end

local function startTick()
    local rule = assert(listener)
    if rule.remaining > 0 then rule.remaining -= 1 end
end

local function deliver(actor: Actor, phase: number, health: number, confirmed: boolean): "unconfirmed_tick"?
    local rule = assert(listener)
    if actor ~= boss then return nil end
    -- Knell only releases confirmed events. An explicit barrier asks for retry
    -- before even the predicate can observe the predicted payload.
    if not confirmed then return if rule.confirmedOnly then "unconfirmed_tick" else nil end
    if rule.remaining > 0 then return nil end
    local ev = table.freeze({actor = actor, phase = phase, health = health})
    if rule.matches and not rule.matches(ev) then return nil end
    if rule.atomic then
        local err = run(function(tx)
            implicit = tx
            rule.callback(ev)
        end)
        if err then return nil end
    else
        local start, before = #pending, #rejected
        plain = "empty"
        local ok, failure = pcall(rule.callback, ev)
        plain = nil
        if not ok or #rejected ~= before then
            discardAfter(start)
            if not ok then error(failure) end
            return nil
        end
    end
    rule.staged = rule.cooldown
    return nil
end

-- Revalidate only the newly staged group. Older groups are already committed.
local function commit(start: number): string
    local rule = assert(listener)
    if live and moveAllowed then
        rule.remaining = rule.staged or rule.remaining
    else
        discardAfter(start)
    end
    rule.staged = nil
    return table.concat(pending, ",")
end

-- Priority is registration metadata in this single-listener fixture.
local probes = 0
when("phase"):where(function(ev)
    probes += 1
    return ev.phase == 1
end):cooldown(2):priority(0):confirmed_only():atomic():run(function(ev)
    assert(checked(enqueue(ev.actor, "probe")) == nil)
end)
assert(assert(listener).priority == 0)
assert(deliver(boss, 1, 1, false) == "unconfirmed_tick" and probes == 0)
deliver(boss, 2, 1, true)
assert(probes == 1 and #pending == 0)
deliver(boss, 1, 1, true)
assert(#pending == 1)
moveAllowed = false
assert(commit(0) == "")
moveAllowed = true
deliver(boss, 1, 1, true)
assert(commit(0) == "probe" and probes == 3)
table.clear(pending)
deliver(boss, 1, 1, true)
startTick()
deliver(boss, 1, 1, true)
assert(probes == 3 and commit(0) == "")
startTick()
deliver(boss, 1, 1, true)
assert(commit(0) == "probe" and probes == 4)
table.clear(pending)
listener = nil

-- One tick suppresses another delivery this tick and permits the next tick.
local hits = 0
when("phase"):cooldown(1):priority(2):run(function() hits += 1 end)
assert(assert(listener).priority == 2)
deliver(boss, 1, 1, true)
commit(0)
deliver(boss, 1, 1, true)
assert(hits == 1)
startTick()
deliver(boss, 1, 1, true)
assert(hits == 2)
listener = nil

-- A plain rule that only reads the payload needs no command space.
for i = 1, capacity do pending[i] = "older" end
local received = false
when("phase"):run(function(ev)
    received = ev.actor == boss and ev.phase == 2 and ev.health == 0
end)
assert(assert(listener).priority == 1)
deliver(boss, 2, 0, true)
assert(received and #rejected == 0)
listener = nil

-- Only the explicit caller can observe a failed reservation. Neither body runs.
table.remove(pending)
when("phase"):cooldown(2):atomic():run(function() error("atomic handler ran") end)
deliver(boss, 1, 1, true)
assert(#rejected == 1 and rejected[1] == "cmd_ring_full" and assert(listener).staged == nil)
listener = nil
local observed: Fault? = nil
when("phase"):cooldown(2):run(function()
    observed = run(function() error("explicit body ran") end)
end)
deliver(boss, 1, 1, true)
assert(observed == "cmd_ring_full" and #rejected == 2 and rejected[2] == observed)
local explicitRule = assert(listener)
assert(explicitRule.staged == nil and current == nil and plain == nil)
assert(commit(31) == string.rep("older,", 30) .. "older" and explicitRule.remaining == 0)
listener = nil

-- A handled plain refusal leaves the preceding command eligible for commit.
when("phase"):run(function(ev)
    assert(enqueue(ev.actor, "last") == nil)
    assert(enqueue(ev.actor, "overflow") == "cmd_ring_full")
end)
deliver(boss, 1, 1, true)
assert(commit(31) == string.rep("older,", 31) .. "last" and #rejected == 2)
table.clear(pending)
table.clear(rejected)
listener = nil

-- A plain handler can recover from one rejected command and stage another.
-- A callback fault also revokes the prefix of a successful explicit Tx.run.
when("phase"):cooldown(2):run(function(ev)
    if ev.phase == 1 then
        assert(enqueue(foreign, "foreign") == "stale_handle")
        assert(enqueue(ev.actor, "recovered") == nil)
    elseif ev.phase == 2 then
        assert(run(function(tx) tx:check(enqueue(ev.actor, "explicit")) end) == nil)
        error("fault after Tx.run")
    else
        assert(enqueue(ev.actor, "plain") == nil)
        error("fault after command")
    end
end)
pending[1] = "older"
for _, phase in {2, 3} do
    local ok, failure = pcall(deliver, boss, phase, 1, true)
    assert(not ok and string.find(tostring(failure), "fault after", 1, true))
    assert(table.concat(pending) == "older" and current == nil and plain == nil)
    assert(assert(listener).staged == nil and commit(1) == "older")
end
deliver(boss, 1, 1, true)
assert(commit(1) == "older,recovered" and assert(listener).remaining == 2)
table.clear(pending)
listener = nil

-- An unfiltered atomic handler fault rolls back its prefix and propagates.
-- A subsequent explicit block must receive the error as a value again.
when("phase"):atomic():run(function(ev)
    assert(checked(enqueue(ev.actor, "discard")) == nil)
    error("handler fault")
end)
local ok, fault = pcall(deliver, boss, 2, 0, true)
assert(not ok and string.find(tostring(fault), "handler fault", 1, true))
assert(#pending == 0 and current == nil and implicit == nil)
assert(run(function()
    assert(checked(enqueue(foreign, "discard")) == "stale_handle")
end) == nil)
listener = nil

install({when = when}, {phase = "phase"}, {run = run}, {
    set_brain = function(actor: Actor, key: "tolling")
        assert(key == "tolling")
        calls += 1
        return checked(enqueue(actor, "brain/" .. key))
    end,
}, {
    force_move = function(actor: Actor, key: "phase_shift")
        assert(key == "phase_shift")
        calls += 1
        if not moveAllowed then return checked("move_denied") end
        return checked(enqueue(actor, "move/" .. key))
    end,
})

local pair = "brain/tolling,move/phase_shift"
deliver(foreign, 1, 1, true)
deliver(boss, 1, 0, true)
deliver(boss, 2, 1, true)
deliver(boss, 1, 1, false)
assert(#pending == 0 and #rejected == 0 and calls == 0)

-- Filter before reserving. One free record cannot admit the pair, two can.
for i = 1, 31 do pending[i] = "older" end
deliver(boss, 1, 0, true)
assert(#rejected == 0 and calls == 0, "filtered event attempted a reservation")
deliver(boss, 1, 1, true)
assert(#rejected == 1 and rejected[1] == "cmd_ring_full" and calls == 0)
assert(table.concat(pending) == string.rep("older", 31))
table.remove(pending)
deliver(boss, 1, 1, true)
assert(#pending == capacity and calls == 2)
assert(commit(30) == string.rep("older,", 30) .. pair)
table.clear(pending)

-- A stale actor fails on command one. A move denial fails on command two.
pending[1] = "older"
live = false
deliver(boss, 1, 1, true)
assert(#rejected == 2 and rejected[2] == "stale_handle" and calls == 3, "first failure must stop the group")
assert(#pending == 1 and pending[1] == "older")
live = true
moveAllowed = false
deliver(boss, 1, 1, true)
assert(#rejected == 3 and rejected[3] == "move_denied" and calls == 5, "move denial must abort the group")
assert(#pending == 1 and pending[1] == "older", "move denial must roll back the brain change")

-- Liveness or move permission can change between staging and commit.
moveAllowed = true
deliver(boss, 1, 1, true)
assert(table.concat(pending, ",") == "older," .. pair and calls == 7)
live = false
assert(commit(1) == "older")
live = true
deliver(boss, 1, 1, true)
assert(table.concat(pending, ",") == "older," .. pair and calls == 9)
moveAllowed = false
assert(commit(1) == "older")
moveAllowed = true

local cases = 0
for phase = 1, 3 do
    for health = 0, 64 do
        table.clear(pending)
        deliver(boss, phase, health, true)
        local expected = if phase == 1 and health > 0 then pair else ""
        assert(commit(0) == expected)
        cases += 1
    end
end
assert(#rejected == 3 and current == nil and implicit == nil)
print(if assert(listener).atomic then "pilot atomic" else "pilot phases", cases)
