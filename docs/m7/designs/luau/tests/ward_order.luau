--!strict
type Beat = {read tick: number}
type Signal = {read kind: "beat"}
type Filter = (Beat) -> boolean
type Handler = (Beat) -> ()
type Atomic = {read run: (Atomic, Handler) -> ()}
type Filtered = {read atomic: (Filtered) -> Atomic}
type Builder = {read where: (Builder, Filter) -> Filtered}
type RuleApi = {read when: (Signal) -> Builder}
type EventsApi = {read beat: Signal}
type Actor = {read kind: "Actor"}
type ActorApi = {read by_role: ("ward_guard") -> Actor?, read is_alive: (Actor) -> boolean}
type Fault = "cmd_ring_full" | "stale_handle" | "move_denied"
type CombatApi = {read force_move: (Actor, "overhead") -> Fault?}
type Flag = "ward_lit" | "ward_answered"
type WorldApi = {read flag: (Flag) -> number, read set_flag: ("ward_answered", number) -> Fault?}
local function install(Rule: RuleApi, Events: EventsApi, Actor: ActorApi, Combat: CombatApi, World: WorldApi)
    -- <author>
end

local signal: Signal = table.freeze({kind = "beat" :: "beat"})
local filter: Filter? = nil
local handler: Handler? = nil
local loading = true
local function when(event: Signal, ...: unknown): Builder
    assert(loading and rawequal(event, signal) and select("#", ...) == 0, "invalid ward signal")
    return {where = function(_self: Builder, test: Filter): Filtered
        assert(loading and filter == nil, "duplicate ward predicate")
        filter = test
        return {atomic = function(_filtered: Filtered): Atomic
            return {run = function(_atomic: Atomic, run: Handler)
                assert(loading and handler == nil, "duplicate ward order")
                handler = run
            end}
        end}
    end}
end

-- The designated guard spawned last among seven warriors of the same kind.
-- A handle is valid only for this invocation and never exposes slot or birth.
local births = {[2] = 4, [3] = 9, [4] = 5, [5] = 2, [6] = 1, [7] = 1, [8] = 21}
local guardSlot, guardBirth = 8, 21
local REQUIRED = 0x08008045 -- World, Actor, Combat, Events and Flow
local grants, interval = REQUIRED, 1
local instance, binding = 1, 1
local visible, alive, denied = true, true, false
local lit, answered = 0, 0
local reading, running = false, false
local issued: Actor? = nil
local pendingActor: number? = nil
local pendingAnswer: number? = nil
local queuedFor: number? = nil
local entered, attempted, commits = 0, 0, 0

local function bound(): boolean
    return bit32.band(grants, REQUIRED) == REQUIRED and visible and instance == 1
        and binding == 1 and births[guardSlot] == guardBirth
end
local function byRole(key: "ward_guard", ...: unknown): Actor?
    assert(running and key == "ward_guard" and select("#", ...) == 0, "invalid ward role")
    if not bound() then return nil end
    if not issued then issued = table.freeze({kind = "Actor" :: "Actor"}) end
    return issued
end
local function isAlive(actor: Actor, ...: unknown): boolean
    assert(running and issued and rawequal(actor, issued) and select("#", ...) == 0, "invalid ward actor")
    return alive
end
local function flag(key: Flag, ...: unknown): number
    assert((reading or running) and select("#", ...) == 0, "invalid ward read")
    if key == "ward_lit" then return lit end
    assert(key == "ward_answered", "unknown ward flag")
    return answered
end

-- Emulate the implicit check inserted by :atomic(). Only this private
-- sentinel represents an ordinary refusal. Propagate all other failures.
local refusal = table.freeze({})
local function forceMove(actor: Actor, move: "overhead", ...: unknown): Fault?
    assert(running and issued and rawequal(actor, issued), "invalid ward actor")
    assert(alive, "order for defeated guard")
    assert(move == "overhead" and select("#", ...) == 0 and not pendingActor, "invalid ward move")
    attempted += 1
    if denied then error(refusal) end
    pendingActor = guardSlot
    return nil
end
local function setFlag(key: "ward_answered", value: number, ...: unknown): Fault?
    assert(running and key == "ward_answered" and select("#", ...) == 0, "invalid ward write")
    assert(pendingActor == guardSlot, "answer without ward order")
    assert(type(value) == "number" and value >= -2147483648 and value <= 2147483647
        and math.floor(value) == value, "invalid signed ward answer")
    assert(value == 1 and pendingAnswer == nil, "unexpected ward answer")
    pendingAnswer = value
    return nil
end
install(table.freeze({when = when}), table.freeze({beat = signal}),
    table.freeze({by_role = byRole, is_alive = isAlive}), table.freeze({force_move = forceMove}),
    table.freeze({flag = flag, set_flag = setFlag}))

loading = false
local matches = assert(filter, "missing ward predicate")
local order = assert(handler, "missing ward order")
local function beat(tick: number, space: number, beforeCommit: (() -> ())?)
    local event = table.freeze({tick = tick})
    reading = true
    local accepted = matches(event)
    reading = false
    assert(accepted == (lit >= 1 and answered == 0), "unexpected ward predicate")
    if not accepted or space < 2 then return end

    local stamp, opening = interval, answered
    entered += 1
    running = true
    local ok, failure = pcall(order, event)
    assert(flag("ward_answered") == opening, "ward answer escaped into snapshot")
    running, issued = false, nil
    local actor, value = pendingActor, pendingAnswer
    pendingActor, pendingAnswer = nil, nil
    if not ok then
        if not rawequal(failure, refusal) then error(failure, 0) end
        assert(denied and not actor and not value)
        return
    end
    if not actor then return end
    assert(value ~= nil, "missing ward answer")
    if beforeCommit then beforeCommit() end
    -- A successful pair means the order was accepted. The move may start later.
    if bound() and alive and interval == stamp then
        queuedFor, answered = actor, value
        commits += 1
    end
end

-- <ward-release>
-- Predicates run against the opening snapshot, before reserving both records.
beat(30, 2, nil)
lit = -2147483648
beat(60, 2, nil)
lit, answered = 1, -2
beat(90, 2, nil)
answered = 0
beat(120, 1, nil)
assert(entered == 0 and not queuedFor)
visible = false
beat(150, 2, nil)
visible, alive = true, false
beat(180, 2, nil)
alive = true
births[guardSlot] += 1
beat(210, 2, nil)
assert(attempted == 0 and commits == 0)
births[guardSlot] = guardBirth
denied = true
beat(240, 2, nil)
denied = false

-- Independent changes between staging and publication must drop both records.
beat(270, 2, function() births[guardSlot] += 1 end)
births[guardSlot] = guardBirth
beat(300, 2, function()
    grants = 0
    assert(not bound())
    grants, interval = REQUIRED, interval + 1
end)
beat(330, 2, function() alive = false end)
alive = true
beat(360, 2, function() instance += 1 end)
instance = 1
beat(390, 2, function() binding += 1 end)
binding = 1
assert(commits == 0 and answered == 0 and not queuedFor)
lit = 2147483647
beat(420, 2, nil)
assert(commits == 1 and answered == 1 and queuedFor == guardSlot, "missing ward order")
beat(450, 2, nil)
assert(entered == 10 and attempted == 7 and commits == 1, "repeated ward order")
print("pilot ward_order", entered, attempted, commits)
