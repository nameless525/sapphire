--!strict
-- Test surface for the bound Knell rules, identity bridge and signal inference.
declare extern type Actor with end
declare extern type CitizenId with end
declare extern type QuestId with end
declare Actor: { read citizen: (Actor) -> CitizenId? }
declare Social: { read actor: (CitizenId) -> Actor? }

type Phase = { read actor: Actor, read phase: number, read health: number }
export type QuestEvent = { read quest: QuestId }

-- Knell example. Use each optional step at most once in this order.
-- Without :atomic(), handle command errors explicitly.
-- Rule.when(Events.phase)
--     :where(function(ev) return ev.phase == 1 and ev.health > 0 end)
--     :cooldown(3):priority(1):confirmed_only():atomic()
--     :run(function(ev) Ai.set_brain(ev.actor, "tolling") end)

-- <signal-builder>
-- Infer T from run only when using a modifier. Each method also requires
-- its own key on the receiver. The never parameters let us inspect these
-- signatures without recursively instantiating the whole chain.
-- Keep direct colon calls. The semantic pass rejects detached methods.
-- Name the complete terminal signature so every stage can share it.
type Run<T> = (Atomic<T>, (T) -> ()) -> ()
type InspectRun<T> = (never, (T) -> ()) -> ()
type Atomic<T> = { read run: Run<T> }

type AtomicMethod = <T>({ read run: InspectRun<T>, read atomic: (never) -> {} }) -> Atomic<T>
type Confirmed<T> = {
    read atomic: AtomicMethod,
    read run: Run<T>,
}

type ConfirmedOnlyMethod = <T>({ read run: InspectRun<T>, read confirmed_only: (never) -> {} }) -> Confirmed<T>
type Prioritized<T> = {
    read confirmed_only: ConfirmedOnlyMethod,
    read atomic: AtomicMethod,
    read run: Run<T>,
}

type PriorityMethod = <T>({ read run: InspectRun<T>, read priority: (never, number) -> {} }, number) -> Prioritized<T>
type Cooled<T> = {
    read priority: PriorityMethod,
    read confirmed_only: ConfirmedOnlyMethod,
    read atomic: AtomicMethod,
    read run: Run<T>,
}

type CooldownMethod = <T>({ read run: InspectRun<T>, read cooldown: (never, number) -> {} }, number) -> Cooled<T>
type Filtered<T> = {
    read cooldown: CooldownMethod,
    read priority: PriorityMethod,
    read confirmed_only: ConfirmedOnlyMethod,
    read atomic: AtomicMethod,
    read run: Run<T>,
}

type Builder<T> = {
    read where: (Builder<T>, (T) -> boolean) -> Filtered<T>,
    read cooldown: CooldownMethod,
    read priority: PriorityMethod,
    read confirmed_only: ConfirmedOnlyMethod,
    read atomic: AtomicMethod,
    read run: Run<T>,
}
-- </signal-builder>

type Signal<T, K, F...> = setmetatable<{}, {
    read __metatable: "Event",
    read signature: () -> (T, K, F...),
}>
declare Events: {
    read phase: Signal<Phase, "phase">,
    read quest_started: Signal<QuestEvent, "quest_started", {key: "harbor_watch"}?>,
    read quest_failed: Signal<QuestEvent, "quest_failed", {key: "harbor_watch"}?>,
}
declare Rule: {
    read when: <T, K, F...>(Signal<T, K, F...>, F...) -> Builder<T>,
}

type Fault = "stale_handle" | "cmd_ring_full" | "move_denied" | "nested_tx"
type Context = { read check: (Context, Fault?) -> () }
declare Tx: { read run: ((Context) -> ()) -> Fault? }
declare Ai: { read set_brain: (Actor, "tolling") -> Fault? }
declare Combat: { read force_move: (Actor, "phase_shift") -> Fault? }
