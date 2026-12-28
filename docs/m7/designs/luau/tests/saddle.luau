--!strict
-- One signed lesson, one seat and one outstanding key. The arbitration
-- oracle in test_m7_claim_results.py covers competing issuers and wire rows.
type Actor = {read kind: "Actor"}
type RequestKey = "take_saddle"
type Operation = "mount" | "dismount"
type Outcome = "accepted" | "rejected"
type TameComplete = {read rider: Actor, read mount: Actor}
type MountResult = {
    read key: RequestKey, read operation: Operation, read seat: number,
    read outcome: Outcome, read current: boolean, read rider: Actor?, read mount: Actor?,
}
type MountState = {read mount: Actor, read seat: number}
type Builder<T> = {read run: (Builder<T>, (T) -> ()) -> ()}
type Filter = {read key: RequestKey}
type LessonSignal = {read kind: "tame_complete"}
type ResultSignal = {read kind: "mount_result"}
type Subscribe = ((LessonSignal) -> Builder<TameComplete>)
    & ((ResultSignal, Filter) -> Builder<MountResult>)
type Fault = "cmd_ring_full" | "cooldown" | "stale_handle"
type MountsApi = {
    read mount: (Actor, Actor, number, RequestKey) -> Fault?,
    read mount_state: (Actor) -> MountState?,
}
local function install(
    Rule: {read when: Subscribe},
    Events: {read tame_complete: LessonSignal, read mount_result: ResultSignal},
    Mounts: MountsApi,
    World: {read set_flag: ("first_ride", boolean) -> "cmd_ring_full"?}
)
    -- <author>
end

local onTame: ((TameComplete) -> ())? = nil
local onResult: ((MountResult) -> ())? = nil
local loading = true
local lessonSignal: LessonSignal = table.freeze({kind = "tame_complete" :: "tame_complete"})
local resultSignal: ResultSignal = table.freeze({kind = "mount_result" :: "mount_result"})
local function when(event: LessonSignal | ResultSignal, ...: Filter): Builder<TameComplete> | Builder<MountResult>
    if rawequal(event, lessonSignal) then
        assert(loading and select("#", ...) == 0, "invalid lesson subscription")
        return {run = function(_self: Builder<TameComplete>, fn: (TameComplete) -> ())
            assert(loading and not onTame, "duplicate lesson listener")
            onTame = fn
        end}
    end
    local filter = ...
    assert(loading and rawequal(event, resultSignal) and select("#", ...) == 1
        and type(filter) == "table" and getmetatable(filter) == nil
        and filter.key == "take_saddle", "invalid saddle subscription")
    for key in next, filter :: {[unknown]: unknown} do assert(key == "key", "invalid saddle subscription") end
    return {run = function(_self: Builder<MountResult>, fn: (MountResult) -> ())
        assert(loading and not onResult, "duplicate saddle listener")
        onResult = fn
    end}
end

-- Structural typing alone cannot prove signal identity or a closed record.
local function rejected(event: ResultSignal, filter: Filter)
    local ok, err = pcall(when, event, filter)
    assert(not ok and string.find(tostring(err), "invalid saddle subscription", 1, true))
end
rejected(table.clone(resultSignal), {key = "take_saddle"})
rejected(resultSignal, setmetatable({}, {__index = {key = "take_saddle" :: RequestKey}}))
local extra: {key: RequestKey, seat: number} = {key = "take_saddle", seat = 1}
rejected(resultSignal, extra)

-- Native identities survive a change of handle. A replacement in the same
-- slot has a different birth. Neither field is available to the author.
type Identity = {read slot: number, read birth: number}
type Subject = {id: Identity, token: Actor, visible: boolean}
local function token(): Actor
    return table.freeze({kind = "Actor" :: "Actor"})
end
local function project(subject: Subject, id: Identity): Actor?
    if subject.visible and subject.id.slot == id.slot and subject.id.birth == id.birth then
        return subject.token
    end
    return nil
end
local rider: Subject = {id = {slot = 3, birth = 1}, token = token(), visible = true}
local steed: Subject = {id = {slot = 4, birth = 1}, token = token(), visible = true}

-- A fresh binding on each activation or regrant prevents redirection.
local REQUIRED = 0x09008001 -- World, Events, Mounts and Flow
type Binding = {
    read rider: Identity, read mount: Identity, read signed: boolean,
    read optedIn: boolean, read public: boolean, read grants: number,
}
local function bind(signed: boolean, optedIn: boolean, public: boolean, grants: number): Binding
    return table.freeze({rider = rider.id, mount = steed.id,
        signed = signed, optedIn = optedIn, public = public, grants = grants})
end
local function startLesson(): Binding
    return bind(true, true, true, REQUIRED)
end
local lesson = startLesson()
local function eligible(binding: Binding): boolean
    return binding == lesson and binding.signed and binding.optedIn and binding.public
        and bit32.band(binding.grants, REQUIRED) == REQUIRED
end
type Verdict = {binding: Binding, outcome: Outcome, revision: number}
local pending: Verdict? = nil
local staged: Binding? = nil
local opening: TameComplete? = nil
local delivering: MountResult? = nil
local snapshot: MountState? = nil
local seated, revision = false, 0
local function transition(attach: boolean)
    assert(attach ~= seated)
    seated, revision = attach, revision + 1
end
local full, flagQueued = false, false
local attempts, calls, reads, writes, committed = 0, 0, 0, 0, 0
local fault: Fault? = nil
local function request(who: Actor, target: Actor, seat: number, key: RequestKey, ...: unknown): Fault?
    local event = assert(opening, "request outside lesson")
    assert(who == event.rider and target == event.mount and seat == 1
        and key == "take_saddle" and select("#", ...) == 0, "invalid saddle request")
    attempts += 1
    if pending or staged then fault = "cooldown"
    elseif full then fault = "cmd_ring_full"
    elseif not eligible(lesson) or seated or who ~= project(rider, lesson.rider) or target ~= project(steed, lesson.mount) then
        fault = "stale_handle"
    else
        staged = lesson
    end
    return fault
end
local function mountState(who: Actor, ...: unknown): MountState?
    local event = assert(delivering, "read outside saddle result")
    assert(who and who == event.rider and select("#", ...) == 0, "wrong saddle rider")
    reads += 1
    return snapshot
end
local function record(key: "first_ride", value: boolean, ...: unknown): "cmd_ring_full"?
    assert(delivering, "flag outside saddle result")
    assert(key == "first_ride" and value == true and select("#", ...) == 0, "invalid ride flag")
    writes += 1
    if full then return "cmd_ring_full" end
    flagQueued = true
    return nil
end
install(
    table.freeze({when = when :: Subscribe}),
    table.freeze({tame_complete = lessonSignal, mount_result = resultSignal}),
    table.freeze({mount = request, mount_state = mountState}),
    table.freeze({set_flag = record})
)
loading = false
local tame = assert(onTame, "missing lesson listener")
local result = assert(onResult, "missing saddle listener")

-- Only an authorized lesson completion may ask the author for a claim.
local function complete()
    assert(not staged)
    fault = nil
    if not eligible(lesson) then return end
    local who, target = project(rider, lesson.rider), project(steed, lesson.mount)
    if not who or not target then return end
    opening = table.freeze({rider = who, mount = target})
    tame(assert(opening))
    opening = nil
end
local function arbitrate(seatAvailable: boolean)
    local binding = assert(staged, "missing saddle request")
    assert(not pending)
    staged = nil
    local accepted = eligible(binding) and seatAvailable and not seated
        and project(rider, binding.rider) ~= nil and project(steed, binding.mount) ~= nil
    if accepted then transition(true) end
    pending = {binding = binding, outcome = if accepted then "accepted" else "rejected", revision = revision}
end
local function invoke(event: MountResult, state: MountState?)
    reads, writes, flagQueued = 0, 0, false
    delivering, snapshot = table.freeze(event), state
    result(event)
    delivering, snapshot = nil, nil
end
local function deliver(row: Verdict, beforeCommit: (() -> ())?): MountResult?
    if pending ~= row then return nil end
    local binding = row.binding
    if not eligible(binding) then
        pending = nil
        return nil
    end
    local who, target = project(rider, binding.rider), project(steed, binding.mount)
    local state: MountState? = if seated and who and target then table.freeze({mount = target, seat = 1}) else nil
    local event: MountResult = {
        key = "take_saddle", operation = "mount", seat = 1, rider = who, mount = target,
        outcome = row.outcome, current = row.outcome == "accepted" and row.revision == revision and state ~= nil,
    }
    calls += 1
    invoke(event, state)
    if beforeCommit then beforeCommit() end
    if flagQueued and eligible(binding) then committed += 1 end
    pending = nil
    return event
end
local function win(): Verdict
    if seated then transition(false) end
    complete()
    arbitrate(true)
    assert(seated and committed == 0)
    return assert(pending)
end

-- The host withholds unapproved lessons and private evidence. Local
-- errors create no obligation.
lesson = bind(false, true, true, REQUIRED)
complete()
lesson = bind(true, false, true, REQUIRED)
complete()
lesson = bind(true, true, false, REQUIRED)
complete()
for _, bit in {0, 15, 24, 27} do
    lesson = bind(true, true, true, bit32.bxor(REQUIRED, bit32.lshift(1, bit)))
    complete()
end
lesson = startLesson()
assert(attempts == 0)
full = true
complete()
assert(attempts == 1 and fault == "cmd_ring_full" and not staged and not pending)
full = false

-- A serial veto still yields one private rejection. The key is busy until
-- delivery commits.
complete()
arbitrate(false)
local denied = assert(pending)
complete()
assert(fault == "cooldown" and not staged and calls == 0 and not seated)
local rejection = assert(deliver(denied, nil))
assert(rejection.outcome == "rejected" and not rejection.current and reads == 0 and writes == 0)
assert(not deliver(denied, nil) and calls == 1)

local canceled = win()
lesson = bind(true, false, true, REQUIRED)
assert(not deliver(canceled, nil) and not pending)
lesson = startLesson()
local prior = win()
lesson = startLesson()
assert(not deliver(prior, nil) and calls == 1 and not pending)
complete()
assert(seated and fault == "stale_handle" and not staged and not pending)
local old = win()
transition(false)
transition(true)
local stale = assert(deliver(old, nil))
assert(not stale.current and reads == 0 and writes == 0, "stale saddle result")

for _, subject in {rider, steed} do
    local hidden = win()
    subject.visible = false
    local event = assert(deliver(hidden, nil))
    assert((event.rider == nil) == (subject == rider) and (event.mount == nil) == (subject == steed))
    assert(not event.current and reads == 0 and writes == 0)
    subject.visible = true
    local lost = win()
    transition(false)
    subject.id = {slot = subject.id.slot, birth = subject.id.birth + 1}
    subject.token = token()
    transition(true)
    local missing = assert(deliver(lost, nil))
    assert((missing.rider == nil) == (subject == rider) and (missing.mount == nil) == (subject == steed))
    assert(not missing.current and reads == 0 and writes == 0)
    local before = attempts
    complete()
    assert(attempts == before, "replacement inherited lesson")
    lesson = startLesson()
end

-- An unavailable flag command consumes the offer with no retry.
local blocked = win()
full = true
local accepted = assert(deliver(blocked, nil))
assert(accepted.current and reads == 1 and writes == 1 and committed == 0, "missing saddle observation")
full = false
assert(not deliver(blocked, nil))

-- Exercise each guard in isolation. These synthetic replies include
-- inconsistent answers and never enter arbitration or publication.
local function probe(operation: Operation, outcome: Outcome, seat: number)
    invoke({key = "take_saddle", operation = operation, outcome = outcome, seat = seat,
        rider = rider.token, mount = steed.token, current = true}, nil)
    assert(reads == 0 and writes == 0, "unexpected saddle lookup")
end
probe("dismount", "accepted", 1)
probe("mount", "rejected", 1)
probe("mount", "accepted", 2)
invoke(table.clone(accepted), nil)
assert(reads == 1 and writes == 0, "missing saddle state")
invoke(table.clone(accepted), table.freeze({mount = token(), seat = 1}))
assert(reads == 1 and writes == 0, "wrong saddle mount")
invoke(table.clone(accepted), table.freeze({mount = steed.token, seat = 2}))
assert(reads == 1 and writes == 0, "wrong saddle seat")

-- Losing authority at publication cancels even a staged flag. A later
-- dismount alone leaves the observation valid. Refresh both event handles.
local revoked = win()
deliver(revoked, function() lesson = bind(true, true, true, 0) end)
assert(flagQueued and committed == 0)
lesson = startLesson()
local final = win()
rider.token, steed.token = token(), token()
local observed = assert(deliver(final, function() transition(false) end))
assert(observed.rider == rider.token and observed.mount == steed.token and observed.current)
assert(reads == 1 and writes == 1 and not seated and committed == 1)
assert(not deliver(final, nil) and committed == 1)
print("pilot saddle", committed)
