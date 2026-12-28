--!strict
-- The D2 example consumes two overloads of one registration API.
type StageSequence = {read kind: "StageSequence"}
type SceneBinding = "arrival"
type Fault = "out_of_space" | "stale_handle"
type StageSequenceReady = {read sequence: StageSequence, read binding: SceneBinding}
type StageSceneAck = {
    read command: "start_scene" | "set_scene_tempo" | "set_scene_intensity" | "stop_scene",
    read ordinal: number,
    read sequence: StageSequence?,
    read error: Fault?,
    read effective_tick: number?,
}
type Ready = (StageSequenceReady) -> ()
type Ack = (StageSceneAck) -> ()
type Subscribe = (("sequence_ready", Ready) -> ()) & (("scene_ack", Ack) -> ())
type StageApi = {
    read events: {read when: Subscribe, read sequence_ready: "sequence_ready", read scene_ack: "scene_ack"},
    read anim: {
        read start_scene: (StageSequence, SceneBinding) -> Fault?,
        read set_scene_tempo: (StageSequence, number) -> Fault?,
    },
}
local function install(Stage: StageApi)
    -- <author>
end

local ready: Ready? = nil
local ack: Ack? = nil
local function when(name: "sequence_ready" | "scene_ack", handler: Ready | Ack)
    if name == "sequence_ready" then
        assert(ready == nil)
        ready = handler :: Ready
    else
        assert(ack == nil)
        ack = handler :: Ack
    end
end
-- Small exact fixture counters stand in for private native u64s. The epoch
-- lives outside playback checkpoints and never enters either callback DTO.
type Target = {
    read sequenceBirth: number, read sceneBirth: number,
    read binding: SceneBinding, read bindingEpoch: number,
}
type Scope = {
    read owner: number, read declaration: number, read interval: number,
    read target: Target,
}
type Request = Scope & {
    read frame: number, read ordinal: number, read receipt: number,
    read command: "start_scene" | "set_scene_tempo",
}
type Outcome = {read request: Request, read tick: number?, read error: Fault?}
local bindingEpoch = 1
local function slot(birth: number): Target
    return table.freeze({sequenceBirth = 9, sceneBirth = birth,
        binding = "arrival" :: SceneBinding, bindingEpoch = bindingEpoch})
end
local owner, declaration, interval = 7, 2, 1
local frame, receipt, ordinal = 0, 0, 0
local live = slot(40)
local issued: (Scope & {read token: StageSequence})? = nil
local pending: Request? = nil
local starts, tempos, replies = 0, 0, 0
local function issue(target: Target): StageSequence
    local token: StageSequence = table.freeze({kind = "StageSequence" :: "StageSequence"})
    issued = table.freeze({token = token, target = target, owner = owner,
        declaration = declaration, interval = interval})
    return token
end
local function visible(r: Scope): boolean
    return r.owner == owner and r.declaration == declaration and r.interval == interval
end
local function sameBirths(target: Target, active: Target): boolean
    return target.sequenceBirth == active.sequenceBirth and target.binding == active.binding
        and target.sceneBirth == active.sceneBirth
end
local function matches(target: Target, active: Target): boolean
    return sameBirths(target, active) and target.bindingEpoch == active.bindingEpoch
end
local function reserve(command: "start_scene" | "set_scene_tempo", sequence: StageSequence): Fault?
    local lease = issued
    if not lease or lease.token ~= sequence or not visible(lease) or not matches(lease.target, live) then
        return "stale_handle"
    end
    if pending then return "out_of_space" end
    ordinal += 1
    pending = table.freeze({owner = owner, declaration = declaration, interval = interval,
        frame = frame, ordinal = ordinal, receipt = receipt, target = lease.target, command = command})
    return nil
end
install({events = {when = when, sequence_ready = "sequence_ready", scene_ack = "scene_ack"}, anim = {
    start_scene = function(sequence: StageSequence, binding: SceneBinding): Fault?
        assert(binding == live.binding)
        starts += 1
        if starts == 1 then return "out_of_space" end
        return reserve("start_scene", sequence)
    end,
    set_scene_tempo = function(sequence: StageSequence, scale: number): Fault?
        assert(scale == 1)
        local err = reserve("set_scene_tempo", sequence)
        if not err then tempos += 1 end
        return err
    end,
}})

local function nextFrame()
    frame += 1
    receipt += 1
    ordinal = 0
end
local function deliverReady(event: Scope)
    if not visible(event) or not matches(event.target, live) then return end
    local fn = assert(ready)
    fn(table.freeze({sequence = issue(event.target), binding = event.target.binding}))
    issued = nil
end
local function readyEvent(): Scope
    return table.freeze({owner = owner, declaration = declaration, interval = interval, target = live})
end
local function begin(birth: number)
    nextFrame()
    live = slot(birth)
    deliverReady(readyEvent())
end
local function resolve(r: Request, active: Target, tick: number, failure: Fault?): Outcome
    if not visible(r) or not matches(r.target, active) then failure = "stale_handle" end
    return table.freeze({request = r, error = failure, tick = if failure then nil else tick})
end
local function queuedRequest(): Request
    return assert(pending)
end
local function drain(tick: number, failure: Fault?): Outcome
    local r = queuedRequest()
    pending = nil
    return resolve(r, live, tick, failure)
end
local function deliver(outcome: Outcome): StageSceneAck?
    local r = outcome.request
    if not visible(r) then return nil end
    local record: StageSceneAck = table.freeze({command = r.command, ordinal = r.ordinal,
        sequence = if matches(r.target, live) then issue(r.target) else nil,
        error = outcome.error, effective_tick = outcome.tick})
    local fn = assert(ack)
    replies += 1
    fn(record)
    issued = nil
    return record
end

begin(40) -- No reservation and no reply.
assert(starts == 1 and tempos == 0 and pending == nil)
begin(40)
-- Access is still valid, but the command did not land. A token alone is not acceptance.
local denied = assert(deliver(drain(2, "out_of_space")))
assert(denied.sequence and denied.error == "out_of_space" and denied.effective_tick == nil and tempos == 0)
begin(41)
local old = drain(3, nil)
-- Native stop, then restart on the same sequence before either start reply arrives.
begin(42)
local current = drain(5, nil)
assert(old.request.frame ~= current.request.frame and old.request.receipt ~= current.request.receipt)
nextFrame()
local late = assert(deliver(old))
assert(tempos == 0 and pending == nil, "late start reply changed replacement scene")
assert(late.ordinal == 1 and late.effective_tick == 3 and not late.error and not late.sequence)
local accepted = assert(deliver(current))
assert(accepted.ordinal == 1 and accepted.effective_tick == 5 and not accepted.error and accepted.sequence)
local followUp = queuedRequest()
assert(starts == 4 and tempos == 1 and followUp.target.sceneBirth == 42)
nextFrame()
-- Compare the same queued control with and without a second replacement.
local stale = resolve(followUp, slot(43), 6, nil)
assert(stale.error == "stale_handle" and stale.tick == nil)
local tempo = drain(6, nil)
local applied = assert(deliver(tempo))
assert(applied.command == "set_scene_tempo" and applied.effective_tick == 6 and tempos == 1)
interval += 1
assert(deliver(stale) == nil and replies == 4 and pending == nil)
local restartReplies = replies

-- Repeat at each asynchronous boundary. Even the restored A has identical
-- births, cooked name, owner, disclosure interval and final dependency values.
local dependencies: {[string]: number} = {actor = 1, prop = 1, generation = 1, owner = 1, asset = 1}
local function publish(change: string, value: number)
    if change ~= "seek" and change ~= "rollback" then
        assert(dependencies[change] ~= value)
        dependencies[change] = value
    end
    bindingEpoch += 1
    live = slot(live.sceneBirth)
end
local function replace(change: string)
    local before = live
    publish(change, 2)
    publish(change, 1)
    assert(live.bindingEpoch == before.bindingEpoch + 2)
    assert(live.sequenceBirth == before.sequenceBirth and live.sceneBirth == before.sceneBirth)
end
for i, change in {"actor", "prop", "generation", "owner", "asset", "seek", "rollback"} do
    local prior = tempos
    nextFrame()
    local deferred = readyEvent()
    local token = issue(live)
    replace(change)
    assert(reserve("set_scene_tempo", token) == "stale_handle", "stale lease admitted")
    assert(pending == nil and ordinal == 0)
    issued = nil
    local attempts = starts
    deliverReady(deferred)
    assert(starts == attempts and pending == nil, "stale ready event issued a handle")

    begin(50 + i * 3)
    local success = drain(10 * i, nil)
    replace(change)
    nextFrame()
    local delayed = assert(deliver(success))
    assert(delayed.effective_tick == 10 * i and not delayed.error and not delayed.sequence,
        "late acknowledgment lent a handle")
    assert(tempos == prior and pending == nil)

    begin(51 + i * 3)
    replace(change)
    local rejected = assert(deliver(drain(10 * i + 1, nil)))
    assert(rejected.error == "stale_handle" and rejected.effective_tick == nil and not rejected.sequence,
        "stale start activated")

    begin(52 + i * 3)
    local fresh = drain(10 * i + 2, nil)
    nextFrame()
    assert(assert(deliver(fresh)).sequence and tempos == prior + 1)
    local queued = queuedRequest()
    assert(queued.target.bindingEpoch == live.bindingEpoch)
    for _ = 1, 19 do nextFrame() end -- no crossing, original receipt identity stays in the request
    assert(queued.receipt == receipt - 19)
    replace(change)
    local cancelled = assert(deliver(drain(10 * i + 3, nil)))
    assert(cancelled.command == "set_scene_tempo" and cancelled.error == "stale_handle",
        "stale tempo activated")
    assert(not cancelled.effective_tick and not cancelled.sequence and pending == nil)
end
assert(replies == restartReplies + 7 * 4 and tempos == 8)
print("pilot replies", restartReplies)
