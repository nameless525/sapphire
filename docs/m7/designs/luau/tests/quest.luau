--!strict
-- D35 patrol. The host below models one scope, machine and quest definition.
type QuestId = {read kind: "QuestId"}
type QuestEvent = {read quest: QuestId}
type Objective = "recover_lens" | "light_beacon"
type Outcome = "failed" | "progress" | "completed"
type Change = {read quest: QuestId, read objective: Objective, read outcome: Outcome}
type Lifecycle = "quest_started" | "quest_failed" | "quest_completed"
type Signal = Lifecycle | "objective_changed"
type Atomic<T> = {read run: (Atomic<T>, (T) -> ()) -> ()}
type Filtered<T> = {read atomic: (Filtered<T>) -> Atomic<T>, read run: (Filtered<T>, (T) -> ()) -> ()}
type Builder<T> = {
    read where: (Builder<T>, (T) -> boolean) -> Filtered<T>,
    read atomic: (Builder<T>) -> Atomic<T>,
    read run: (Builder<T>, (T) -> ()) -> (),
}
type Filter = {key: "harbor_watch"}
type Subscribe = (("objective_changed", Filter) -> Builder<Change>)
    & ((Lifecycle, Filter) -> Builder<QuestEvent>)
type Patrol = {read kind: "Patrol"}
type Machine = {
    max_instances: number,
    initial: "watching",
    states: {watching: {next: "done"}, done: {terminal: true}},
}
type Fault = "stale_handle" | "cmd_ring_full" | "move_denied"
local function install(
    Events: {
        read quest_started: "quest_started", read objective_changed: "objective_changed",
        read quest_failed: "quest_failed", read quest_completed: "quest_completed",
    },
    Rule: {read when: Subscribe},
    StateMachine: {
        read define: ("harbor_patrol", Machine) -> Patrol,
        read is: (Patrol, QuestId, "watching") -> boolean,
        read start: (Patrol, QuestId) -> Fault?,
        read transition: (Patrol, QuestId, "done") -> Fault?,
    }
)
    -- <author>
end

-- Private u64 values. Never form hi * 2^32 + lo in Luau.
type Revision = {read hi: number, read lo: number}
local MAX = 0xffffffff
local function revision(hi: number, lo: number): Revision
    assert(hi % 1 == 0 and hi >= 0 and hi <= MAX and lo % 1 == 0 and lo >= 0 and lo <= MAX)
    return table.freeze({hi = hi, lo = lo})
end
local ZERO = revision(0, 0)
local function nextRevision(r: Revision): Revision?
    if r.lo < MAX then return revision(r.hi, r.lo + 1) end
    if r.hi < MAX then return revision(r.hi + 1, 0) end
    return nil
end
local function newer(a: Revision, b: Revision?): boolean
    return not b or a.hi > b.hi or (a.hi == b.hi and a.lo > b.lo)
end
local function same(a: Revision?, b: Revision?): boolean
    if not a or not b then return a == b end
    return a.hi == b.hi and a.lo == b.lo
end

-- The containing checkpoint supplies the run. The high-water mark doubles
-- as the activation revision while open, even if the start handler skipped.
-- "done" lasts only through fan-out.
type Notice = {run: string, quest: QuestId, seq: number, name: Signal, rev: Revision}
type State = "watching" | "done"
type Image = {
    run: string, repeatable: boolean, issued: Revision, live: Revision?,
    pending: {Notice}, delivered: number, high: Revision?, activation_open: boolean, state: State?,
    quarantine: number, starts: number, releases: number,
}
local quest: QuestId = table.freeze({kind = "QuestId" :: "QuestId"})
local function fresh(repeatable: boolean, issued: Revision): Image
    return {run = "original", repeatable = repeatable, issued = issued,
        pending = {}, delivered = 0, activation_open = false, quarantine = 0, starts = 0, releases = 0}
end
local host: Image = fresh(true, ZERO)
local CREDITS = 14
local function commit(image: Image, name: Signal): Notice?
    if #image.pending >= CREDITS then return nil end
    local r = image.live
    if name == "quest_started" then
        if r or (not image.repeatable and (image.high or image.pending[1])) then return nil end
        r = if image.repeatable then nextRevision(image.issued) else ZERO
        if not r then return nil end
        if image.repeatable then image.issued = r end
        image.live = r
    elseif not r then
        return nil
    elseif name ~= "objective_changed" then
        image.live = nil
    end
    local row: Notice = {run = image.run, quest = quest, seq = image.delivered + #image.pending + 1,
        name = name, rev = assert(r)}
    table.insert(image.pending, row)
    return row
end

-- Rebuild a candidate from the checkpoint. Validate the retained prefix
-- before rekeying any pending work to a reload fork.
local function restore(saved: Image, run: string): Image
    local image = table.clone(saved)
    image.run, image.pending = run, {}
    assert(saved.state == nil or (saved.state == "watching" and saved.activation_open))
    assert(not saved.activation_open or saved.high)
    assert(saved.quarantine % 1 == 0 and saved.quarantine >= 0 and saved.quarantine <= 60)
    assert(saved.delivered % 1 == 0 and saved.delivered >= 0 and #saved.pending <= CREDITS)
    assert(saved.starts % 1 == 0 and saved.starts >= 0 and saved.releases % 1 == 0 and saved.releases >= 0)
    assert(saved.starts + saved.releases <= saved.delivered)
    assert(saved.starts - saved.releases == (if saved.state then 1 else 0))
    image.issued = revision(saved.issued.hi, saved.issued.lo)
    local function check(r: Revision)
        assert(not newer(r, saved.issued) and saved.repeatable ~= same(r, ZERO))
    end
    local high = saved.high
    if high then
        check(high)
        image.high = revision(high.hi, high.lo)
    end
    -- With one definition, the first consumed occurrence must be a start.
    -- A skipped start can leave an active quest without a patrol.
    assert((saved.delivered > 0) == (high ~= nil))
    local active = if saved.activation_open then high else nil
    for i, row in saved.pending do
        assert(i == #image.pending + 1)
        assert(row.run == saved.run and row.quest == quest and row.seq == saved.delivered + i)
        check(row.rev)
        if row.name == "quest_started" then
            assert(not active and newer(row.rev, high))
            active, high = row.rev, row.rev
        else
            assert(row.name == "objective_changed" or row.name == "quest_completed" or row.name == "quest_failed")
            assert(same(row.rev, active))
            active = if row.name == "objective_changed" then row.rev else nil
        end
        local copy = table.clone(row)
        copy.run, copy.rev = run, revision(row.rev.hi, row.rev.lo)
        table.insert(image.pending, copy)
    end
    assert(same(saved.live, active))
    image.live = if active then revision(active.hi, active.lo) else nil
    return image
end

local handlers: {[string]: () -> ()} = {}
local function builder<T>(name: Signal, payload: () -> T): Builder<T>
    local function atomic(matches: ((T) -> boolean)?): Atomic<T>
        return {
            run = function(_self: Atomic<T>, fn: (T) -> ())
                assert(not handlers[name])
                handlers[name] = function()
                    local ev = payload()
                    if not matches or matches(ev) then fn(ev) end
                end
            end,
        }
    end
    local function requiresAtomic(_self: Builder<T> | Filtered<T>, _fn: (T) -> ()): ()
        error("quest requires atomic scope")
    end
    return {
        atomic = function(_self: Builder<T>) return atomic(nil) end,
        run = requiresAtomic,
        where = function(_self: Builder<T>, matches: (T) -> boolean): Filtered<T>
            return {
                atomic = function(_filtered: Filtered<T>) return atomic(matches) end,
                run = requiresAtomic,
            }
        end,
    }
end
local function when(name: Signal, filter: Filter): Builder<Change> | Builder<QuestEvent>
    assert(filter.key == "harbor_watch")
    if name == "objective_changed" then
        -- The only change in this patrol scenario opens the alternate route.
        return builder(name, function(): Change
            local ev: Change = {quest = quest, objective = "recover_lens", outcome = "failed"}
            return table.freeze(ev)
        end)
    end
    return builder(name, function(): QuestEvent
        return table.freeze({quest = quest})
    end)
end
local patrol: Patrol = table.freeze({kind = "Patrol" :: "Patrol"})
local function define(name: "harbor_patrol", spec: Machine): Patrol
    assert(name == "harbor_patrol" and spec.max_instances == 1)
    assert(spec.initial == "watching" and spec.states.watching.next == "done" and spec.states.done.terminal)
    return patrol
end

-- Atomic command checks abort the private group on a failed precondition.
local delivering: Notice? = nil
local staged: State? = nil
local function matches(image: Image, row: Notice): boolean
    return row.run == image.run and row.quest == quest and same(row.rev, image.high)
end
local function watching(machine: Patrol, id: QuestId, state: "watching"): boolean
    local row = assert(delivering)
    return machine == patrol and id == quest and staged == state
        and (row.name == "quest_started" or matches(host, row))
end
local function start(machine: Patrol, id: QuestId): Fault?
    local row = assert(delivering)
    assert(machine == patrol and id == row.quest and row.name == "quest_started")
    assert(not staged and newer(row.rev, host.high), "duplicate patrol start")
    staged = "watching"
    return nil
end
local function transition(machine: Patrol, id: QuestId, target: "done"): Fault?
    assert(watching(machine, id, "watching") and target == "done", "unguarded patrol transition")
    staged = target
    return nil
end
local function bind()
    table.clear(handlers)
    install({quest_started = "quest_started", objective_changed = "objective_changed",
        quest_failed = "quest_failed", quest_completed = "quest_completed"},
        {when = when :: Subscribe}, {define = define, is = watching, start = start, transition = transition})
end
bind()

type Policy = "normal" | "redacted" | "cancel" | "fault"
local function deliver(row: Notice, policy: Policy): boolean
    -- Keep one typed reference throughout delivery, including the protected call.
    local image: Image = host
    local head = image.pending[1]
    if not head or row.seq ~= head.seq or row.seq ~= image.delivered + 1 or row.run ~= image.run or row.quest ~= quest
        or row.name ~= head.name or not same(row.rev, head.rev) then return false end
    local starting = row.name == "quest_started"
    if starting and (image.activation_open or image.state or not newer(row.rev, image.high)) then return false end
    if not starting and (not image.activation_open or not matches(image, row)) then return false end
    local terminal = not starting and row.name ~= "objective_changed"
    local fn = handlers[row.name]
    if fn and image.quarantine == 0 and (policy == "normal" or policy == "fault") then
        local prior = image.state
        delivering, staged = row, prior
        local ok, err = pcall(function()
            fn()
            if policy == "fault" then error("injected group fault", 0) end
        end)
        if policy == "fault" then
            assert(not ok and err == "injected group fault" and staged == (if starting then "watching" else "done"))
        else
            assert(ok, tostring(err))
            image.state = staged
        end
        delivering, staged = nil, nil
        -- A later reader still sees this activation, including the result
        -- of the earlier group or its rollback.
        if terminal and prior then
            assert(matches(image, row) and image.state == (if policy == "fault" then prior else "done"))
        end
    end
    -- Native retirement runs even when the listener list is empty.
    if starting then
        image.high, image.activation_open = row.rev, true
        if image.state then image.starts += 1 end
    elseif terminal then
        image.activation_open = false
        if image.state then
            image.state = nil
            image.releases += 1
        end
    end
    image.delivered = row.seq
    table.remove(image.pending, 1)
    return true
end

local function push(name: Signal): Notice
    return assert(commit(host, name))
end
local function dispatch(name: Signal)
    assert(deliver(push(name), "normal"))
end
local function current(): State?
    return host.state
end

local first = push("quest_started")
assert(not commit(host, "quest_started") and deliver(first, "normal") and not deliver(first, "normal"))
assert(current() == "watching" and same(host.high, revision(0, 1)) and host.starts == 1)
dispatch("objective_changed")
assert(current() == "watching" and host.releases == 0, "alternate route released patrol")
-- These listeners are optional for the SDK but are part of this authored case.
assert(handlers.quest_started and handlers.quest_failed and handlers.quest_completed, "missing patrol registration")
local failure = push("quest_failed")
local restart = push("quest_started")
assert(not deliver(restart, "normal"))
local saved = restore(host, host.run)
-- Reject a hole even when each surviving sequence number matches its
-- physical index. An unknown non-start signal cannot serve as a terminal.
local hole = table.clone(saved)
local shifted = table.clone(restart)
shifted.seq += 1
hole.pending = {[1] = failure, [3] = shifted}
assert(not pcall(restore, hole, "fork"))
local invalid = table.clone(saved)
local forged = table.clone(failure)
forged.name = ("unknown" :: unknown) :: Signal
invalid.pending = {forged, restart}
assert(not pcall(restore, invalid, "fork"))
invalid = table.clone(saved)
invalid.issued = {hi = MAX + 1, lo = 0}
assert(not pcall(restore, invalid, "fork"))
invalid = table.clone(saved)
invalid.quarantine = -1
assert(not pcall(restore, invalid, "fork"))
-- Preserve the apparent balance of one active patrol in every bad cut.
for _, count in {-1, 0.5, 1} do
    invalid = table.clone(saved)
    invalid.starts, invalid.releases = count + 1, count
    assert(not pcall(restore, invalid, "fork"))
end
assert(deliver(failure, "normal") and host.releases == 1 and not current())
assert(not deliver(failure, "normal") and not deliver(first, "normal"))
assert(deliver(restart, "normal") and not deliver(failure, "normal"))
assert(current() == "watching" and same(host.high, revision(0, 2)))
local completion = push("quest_completed")
local stale = table.clone(completion)
stale.rev = first.rev
assert(not deliver(stale, "normal"))
local foreign = table.clone(completion)
foreign.quest = table.freeze({kind = "QuestId" :: "QuestId"})
assert(not deliver(foreign, "normal") and current() == "watching")
assert(deliver(completion, "normal"))
assert(not deliver(restart, "normal") and not deliver(first, "normal"))
assert(not current() and host.starts == 2 and host.releases == 2)
local releases = host.releases

-- A fresh sequence number cannot reopen a retired activation on restore.
local closed = host
local duplicateEnd = table.clone(completion)
duplicateEnd.seq = closed.delivered + 1
host = table.clone(closed)
host.pending = {duplicateEnd}
assert(not pcall(restore, host, "fork") and not deliver(duplicateEnd, "normal"))
host = closed

-- Restore the cut with a terminal row owed for a now superseded activation.
local orphan = table.clone(saved)
orphan.pending = {}
assert(not pcall(restore, orphan, "fork"))
local swapped = table.clone(saved)
swapped.pending = {restart, failure}
assert(not pcall(restore, swapped, "fork"))
local duplicate = table.clone(saved)
local repeated = table.clone(failure)
repeated.seq = restart.seq
duplicate.live, duplicate.pending = nil, {failure, repeated}
assert(not pcall(restore, duplicate, "fork"))
host = restore(saved, "fork")
bind()
assert(not deliver(failure, "normal") and not deliver(restart, "normal"))
assert(deliver(host.pending[1], "normal"))
assert(deliver(host.pending[1], "normal"))
assert(host.starts == 2 and host.releases == 1 and current() == "watching")
host = restore(host, "mid-active")
bind()
assert(host.starts == 2 and current() == "watching" and #host.pending == 0)
dispatch("quest_completed")
assert(host.releases == 2 and not current())
host = restore(host, host.run)
assert(same(host.high, revision(0, 2)))
dispatch("quest_started")
assert(host.starts == 3 and same(host.high, revision(0, 3)))

-- Failure and completion retire with or without their final transition.
local policies: {Policy} = {"redacted", "cancel", "fault", "normal"}
local endings: {Signal} = {"quest_failed", "quest_completed"}
for _, name in endings do
    for _, policy in policies do
        host = fresh(true, ZERO)
        bind()
        dispatch("quest_started")
        local close = push(name)
        local again = push("quest_started")
        if policy == "normal" then handlers[name] = nil end
        assert(deliver(close, policy) and not current() and host.releases == 1)
        host = restore(host, host.run)
        bind()
        assert(deliver(again, "normal") and host.starts == 2)
        assert(not deliver(close, "normal") and current() == "watching")
        dispatch("quest_completed")
        assert(host.releases == 2 and not current())
    end
end

-- The 60 skipped steps span a reload. An immediate restart also skips
-- its handler. Only a fresh start after quarantine may claim the slot.
host = fresh(true, ZERO)
dispatch("quest_started")
host.quarantine = 60
for step = 1, 60 do
    if step == 1 then
        dispatch("quest_failed")
        assert(not current() and host.releases == 1)
        host = restore(host, host.run)
        bind()
        dispatch("quest_started")
        assert(host.activation_open and not current() and host.starts == 1)
    elseif step == 60 then
        push("quest_completed")
        host = restore(host, host.run)
        assert(deliver(host.pending[1], "normal") and not host.activation_open)
        dispatch("quest_started")
        assert(not current() and host.starts == 1)
    end
    host.quarantine -= 1
end
dispatch("quest_completed")
dispatch("quest_started")
assert(current() == "watching" and host.starts == 2 and host.releases == 1)

-- A failed or suppressed start is consumed, never recovered on bind.
for _, policy in policies do
    host = fresh(true, ZERO)
    local skipped = push("quest_started")
    if policy == "normal" then handlers.quest_started = nil end
    assert(deliver(skipped, policy))
    host = restore(host, host.run)
    bind()
    assert(same(host.high, skipped.rev) and not deliver(skipped, "normal") and not current())
    assert(host.activation_open)
    push("quest_failed")
    push("quest_started")
    local missingEnd = table.clone(host)
    local nextStart = table.clone(host.pending[2])
    nextStart.seq = host.delivered + 1
    missingEnd.pending = {nextStart}
    assert(not pcall(restore, missingEnd, "fork"))
    host = restore(host, "fork")
    assert(deliver(host.pending[1], "normal") and not host.activation_open)
    assert(host.starts == 0 and host.releases == 0)
    assert(deliver(host.pending[1], "normal") and host.activation_open and current() == "watching")
end

-- Refuse a terminal before mutating the live activation when all durable
-- credits are in use. A committed delivery frees one credit for the retry.
host = fresh(true, ZERO)
for _ = 1, CREDITS / 2 do
    push("quest_started")
    push("quest_failed")
end
assert(not commit(host, "quest_started") and same(host.issued, revision(0, 7)) and not host.live)
host = restore(host, "full")
assert(deliver(host.pending[1], "normal"))
local finalStart = push("quest_started")
assert(not commit(host, "quest_completed") and same(host.live, finalStart.rev))
host = restore(host, "terminal")
for _ = 1, CREDITS do assert(deliver(host.pending[1], "normal")) end
dispatch("quest_completed")
assert(host.releases == 8 and not current() and #host.pending == 0)

-- Zero is a valid one-shot revision, even at run-wide cursor exhaustion.
host = fresh(false, revision(MAX, MAX))
dispatch("quest_started")
host = restore(host, host.run)
assert(current() == "watching" and same(host.high, ZERO))
dispatch("quest_completed")
host = restore(host, host.run)
assert(not commit(host, "quest_started") and same(host.high, ZERO) and host.releases == 1)

-- Check the low-word carry and distinguish 2^53 - 1, 2^53 and 2^53 + 1.
host = fresh(true, revision(0x1fffff, MAX - 1))
for _, expected in {revision(0x1fffff, MAX), revision(0x200000, 0), revision(0x200000, 1)} do
    dispatch("quest_started")
    host = restore(host, host.run)
    assert(same(host.high, expected) and current() == "watching")
    dispatch("quest_completed")
end
assert(host.starts == 3 and host.releases == 3)
host = fresh(true, revision(MAX, MAX - 1))
dispatch("quest_started")
dispatch("quest_completed")
assert(not commit(host, "quest_started") and same(host.issued, revision(MAX, MAX)) and #host.pending == 0)
print("pilot patrols", releases)
