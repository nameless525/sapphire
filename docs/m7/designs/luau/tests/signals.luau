--!strict
-- Type analysis only. m7_api.py fills the signal catalogue and call sites.
type Actor = {read kind: "Actor"}
type CitizenId = {read kind: "CitizenId"}
type FactId = {read kind: "FactId"}
type QuestId = {read kind: "QuestId"}
type Stream = {read kind: "Stream"}
type Phase = {read actor: Actor, read phase: number, read health: number}
type Learned = {read citizen: CitizenId, read fact: FactId}
type QuestEvent = {read quest: QuestId}
type Field = {read origin: vector, read reaction: "arcane_overload", read caster: Actor}
-- <benchmark-builder>
type Atomic<T> = {read run: (Atomic<T>, (T) -> ()) -> ()}
type Filtered<T> = {
    read atomic: (Filtered<T>) -> Atomic<T>,
    read run: (Filtered<T>, (T) -> ()) -> (),
}
type Builder<T> = {
    read where: (Builder<T>, (T) -> boolean) -> Filtered<T>,
    read atomic: (Builder<T>) -> Atomic<T>,
    read run: (Builder<T>, (T) -> ()) -> (),
}
-- </benchmark-builder>
-- Type-level only. The protected metatable carries payload, key and the
-- exact filter arguments without exposing a field on Events.*.
type Signal<T, K, F...> = setmetatable<{}, {
    read __metatable: "Event",
    read signature: () -> (T, K, F...),
}>
type Signals = {
    -- <signals>
}
type RuleApi = {
    read when: <T, K, F...>(Signal<T, K, F...>, F...) -> Builder<T>,
}

type Fault = "stale_handle" | "cmd_ring_full" | "move_denied"
type Context = {read check: (Context, Fault?) -> ()}
type Hit = {read actor: Actor}
type Actors = {
    read filter_hostile: (Actors, Actor) -> Actors,
    read filter_alive: (Actors) -> Actors,
    read each: (Actors, (Hit) -> ()) -> (),
}
type Patrol = {read kind: "Patrol"}
type Machine = {
    max_instances: number,
    initial: "watching",
    states: {watching: {next: "done"}, done: {terminal: true}},
}

return function(
    Events: Signals,
    Rule: RuleApi,
    Tx: {read run: ((Context) -> ()) -> Fault?},
    Ai: {read set_brain: (Actor, "tolling") -> Fault?},
    Combat: {
        read force_move: (Actor, "phase_shift") -> Fault?,
        read damage: (Actor, number, "arcane") -> Fault?,
    },
    Social: {read knows_fact: (CitizenId, FactId) -> boolean?},
    World: {read set_flag: ("shared_witness", boolean) -> Fault?},
    Query: {read actors_near: (vector, number, {max_hits: number}) -> Actors},
    Rng: {
        read fork: ("rift_surge_arc") -> Stream,
        read int: (Stream, number, number) -> number,
    },
    Fields: {read apply_gauge: (Actor, "arcane", number) -> Fault?},
    Save: {read state: <T>("witness" | "rift_surge", T) -> T},
    StateMachine: {
        read define: ("harbor_patrol", Machine) -> Patrol,
        read start: (Patrol, QuestId) -> Fault?,
        read is: (Patrol, QuestId, "watching") -> boolean,
        read transition: (Patrol, QuestId, "done") -> Fault?,
    }
)
    local _phase: typeof(Events.phase) = Events.phase
    local _start: typeof(Events.quest_started) = Events.quest_started
    -- <calls>
end
