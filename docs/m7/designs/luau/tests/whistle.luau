--!strict
type PlayerSlotId = {read kind: "PlayerSlotId"}
type Actor = {read kind: "Actor"}
type ProjectActionKey = "whistle" | "wave"
type ActionPressed = {read slot: PlayerSlotId, read key: ProjectActionKey}
type Signal = {read kind: "action_pressed"}
type Filter = (ActionPressed) -> boolean
type Handler = (ActionPressed) -> ()
type Filtered = {read run: (Filtered, Handler) -> ()}
type Builder = {read where: (Builder, Filter) -> Filtered}
type RuleApi = {read when: (Signal) -> Builder}
type EventsApi = {read action_pressed: Signal}
type WorldApi = {read set_flag: ("signal_heard", boolean) -> "cmd_ring_full"?}
type CoopApi = {read player_actor: (PlayerSlotId) -> Actor?}
type ActorApi = {read is_alive: (Actor) -> boolean}
local function install(Rule: RuleApi, Events: EventsApi, World: WorldApi, Coop: CoopApi, Actor: ActorApi)
    -- <author>
end

local signal: Signal = table.freeze({kind = "action_pressed" :: "action_pressed"})
type Listener = {matches: Filter, run: Handler}
local listener: Listener? = nil
local loading = true
local function when(event: Signal, ...: unknown): Builder
    assert(loading and rawequal(event, signal) and select("#", ...) == 0, "invalid action subscription")
    return {where = function(_builder: Builder, matches: Filter): Filtered
        return {run = function(_filtered: Filtered, run: Handler)
            assert(loading and listener == nil, "duplicate action listener")
            listener = {matches = matches, run = run}
        end}
    end}
end

-- Opaque identities stand in for two roster slots. No slot argument is accepted by the command.
local first: PlayerSlotId = table.freeze({kind = "PlayerSlotId" :: "PlayerSlotId"})
local second: PlayerSlotId = table.freeze({kind = "PlayerSlotId" :: "PlayerSlotId"})
local firstActor: Actor = table.freeze({kind = "Actor" :: "Actor"})
local secondActor: Actor = table.freeze({kind = "Actor" :: "Actor"})
local roster: {[PlayerSlotId]: Actor?} = {[first] = firstActor}
local alive: {[Actor]: boolean?} = {[firstActor] = true, [secondActor] = false}
local function playerActor(slot: PlayerSlotId, ...: unknown): Actor?
    assert(select("#", ...) == 0 and (rawequal(slot, first) or rawequal(slot, second)), "invalid player slot")
    return roster[slot]
end
local function isAlive(actor: Actor, ...: unknown): boolean
    local state = alive[actor]
    assert(select("#", ...) == 0 and state ~= nil, "invalid actor handle")
    return state
end

-- An unbound slot must never resolve to the host. A bound actor can be dead.
assert(playerActor(first) == firstActor and playerActor(second) == nil)
roster[second] = secondActor
assert(playerActor(second) == secondActor and not isAlive(secondActor))
alive[secondActor] = true

local active: PlayerSlotId? = nil
local accepted: {PlayerSlotId} = {}
local attempts, handlers = 0, 0
local full = false
local function setFlag(key: "signal_heard", value: boolean, ...: unknown): "cmd_ring_full"?
    local slot = assert(active, "flag outside action handler")
    assert(select("#", ...) == 0 and key == "signal_heard" and value == true, "invalid action command")
    attempts += 1
    if full then return "cmd_ring_full" end
    table.insert(accepted, slot)
    return nil
end
install(table.freeze({when = when}), table.freeze({action_pressed = signal}), table.freeze({set_flag = setFlag}),
    table.freeze({player_actor = playerActor}), table.freeze({is_alive = isAlive}))
loading = false

-- The host supplies already admitted events. A second legal action exercises the author's predicate.
local function deliver(slot: PlayerSlotId, key: ProjectActionKey)
    local rule = assert(listener, "missing action listener")
    local ev: ActionPressed = table.freeze({slot = slot, key = key})
    if not rule.matches(ev) then return end
    active = slot
    handlers += 1
    rule.run(ev)
    active = nil
end
deliver(first, "wave")
assert(handlers == 0 and attempts == 0, "unrelated action reached handler")
full = true
deliver(second, "whistle")
assert(handlers == 1 and attempts == 1 and #accepted == 0, "expected one rejected whistle")
full = false
deliver(second, "wave")
assert(handlers == 1 and attempts == 1 and #accepted == 0, "replayed rejected whistle")
deliver(first, "whistle")
deliver(second, "whistle")
assert(handlers == 3 and attempts == 3 and #accepted == 2 and accepted[1] == first and accepted[2] == second)
print("pilot whistle", #accepted)
