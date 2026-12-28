--!strict
-- A single public repeatable quest. The patrol fixture covers full u64
-- activation revisions and run changes. Here a small ordinal suffices.
type QuestId = {read kind: "QuestId"}
type QuestEvent = {read quest: QuestId}
type Objective = "recover_lens" | "light_beacon"
type Outcome = "failed" | "progress" | "completed"
type Change = {read quest: QuestId, read objective: Objective, read outcome: Outcome}
type Atomic<T> = {read run: (Atomic<T>, (T) -> ()) -> ()}
type Confirmed<T> = {read atomic: (Confirmed<T>) -> Atomic<T>}
type Ready<T> = {read confirmed_only: (Ready<T>) -> Confirmed<T>}
type Builder<T> = Ready<T> & {read where: (Builder<T>, (T) -> boolean) -> Ready<T>}
type Filter = {key: "harbor_watch"}
type Subscribe = (("objective_changed", Filter) -> Builder<Change>)
    & (("quest_completed", Filter) -> Builder<QuestEvent>)
type Fault = "stale_handle" | "cmd_ring_full"
type Flag = "used_diagram" | "harbor_veteran"
type Log = {watches: number}
local function install(
    Rule: {read when: Subscribe},
    Events: {read objective_changed: "objective_changed", read quest_completed: "quest_completed"},
    Save: {read state: ("beacon_log", Log) -> Log},
    Quest: {read is_active: (QuestId) -> boolean, read advance: (QuestId, Objective, number) -> Fault?},
    Codex: {read is_discovered: ("beacon_diagram") -> boolean, read discover: ("beacon_diagram") -> Fault?},
    World: {read set_flag: (Flag, boolean) -> Fault?}
)
    -- <author>
end

local function builder<T>(bind: ((T) -> ()) -> ()): Builder<T>
    local predicate: ((T) -> boolean)? = nil
    local function run(_a: Atomic<T>, fn: (T) -> ())
        bind(function(ev: T)
            local test = predicate
            if not test or test(ev) then fn(ev) end
        end)
    end
    local function confirmed(_r: Ready<T>): Confirmed<T>
        return {atomic = function(_c: Confirmed<T>): Atomic<T>
            return {run = run}
        end}
    end
    return {
        confirmed_only = confirmed,
        where = function(_b: Builder<T>, test: (T) -> boolean): Ready<T>
            predicate = test
            return {confirmed_only = confirmed}
        end,
    }
end
local changed: ((Change) -> ())? = nil
local completed: ((QuestEvent) -> ())? = nil
local function when(name: "objective_changed" | "quest_completed", filter: Filter): Builder<Change> | Builder<QuestEvent>
    assert(filter.key == "harbor_watch")
    for field in filter :: {[string]: string} do assert(field == "key") end
    if name == "objective_changed" then
        return builder(function(fn: (Change) -> ())
            assert(not changed)
            changed = fn
        end)
    end
    assert(name == "quest_completed")
    return builder(function(fn: (QuestEvent) -> ())
        assert(not completed)
        completed = fn
    end)
end

type Kind = "start" | "fail" | "change" | "complete"
type Route = "lens" | "dark" | "lit"
type Notice = {
    read seq: number, read birth: number, read interval: number, read kind: Kind,
    read objective: Objective?, read outcome: Outcome?,
}
type Image = {
    issued: number, active: number?, high: number,
    route: Route?, closedAt: (Route | "complete")?, retiredPrizes: number,
    pending: {Notice}, produced: number, delivered: number, interval: number, grants: number,
    alternate: boolean, progress: number, prizes: number,
    diagram: boolean, used: boolean, veteran: boolean, watches: number,
}
local id: QuestId = table.freeze({kind = "QuestId" :: "QuestId"})
local REQUIRED = 0x0c10a001 -- Flow, Codex, Quest, Events, Save and World.
local image: Image = {
    issued = 0, high = 0, retiredPrizes = 0, pending = {}, produced = 0, delivered = 0,
    interval = 1, grants = REQUIRED,
    alternate = false, progress = 0, prizes = 0,
    diagram = false, used = false, veteran = false, watches = 0,
}
local CREDITS = 5
-- Newly produced notices and unretired input notices share one budget.
-- While processing a row, the next step's queue owns only the new notices.
local function hasCredit(): boolean
    return image.produced - image.delivered < CREDITS
end
local function eligible(row: Notice): boolean
    return row.interval == image.interval and bit32.band(image.grants, REQUIRED) == REQUIRED
end
local function enqueue(kind: Kind, objective: Objective?, outcome: Outcome?)
    assert(hasCredit())
    image.produced += 1
    local row: Notice = table.freeze({seq = image.produced,
        birth = assert(image.active), interval = image.interval, kind = kind, objective = objective, outcome = outcome})
    table.insert(image.pending, row)
end
local function start()
    assert(not image.active and hasCredit())
    image.issued += 1
    image.active = image.issued
    image.alternate, image.progress = false, 0
    enqueue("start", nil, nil)
end
local function finish(success: boolean)
    enqueue(if success then "complete" else "fail", nil, nil)
    if success then image.prizes += 1 end
    image.active = nil
end
local function missLens()
    assert(image.active and not image.alternate)
    enqueue("change", "recover_lens", "failed")
    image.alternate = true
end
local function ignite()
    assert(image.active and image.alternate and image.progress < 2)
    if image.progress == 1 then finish(true) else enqueue("change", "light_beacon", "progress") end
    image.progress += 1
end

-- The same structural walk checks a saved prefix and retires dispatched rows.
local function retire(state: Image, row: Notice)
    assert(row.seq == state.delivered + 1 and row.interval <= state.interval)
    if row.kind ~= "change" then assert(not row.objective and not row.outcome) end
    if row.kind == "start" then
        assert(not state.route and row.birth == state.high + 1)
        state.high, state.route, state.closedAt = row.birth, "lens", nil
    else
        assert(state.route and state.high == row.birth)
        if row.kind == "change" then
            if row.objective == "recover_lens" then
                assert(state.route == "lens" and row.outcome == "failed")
                state.route = "dark"
            else
                assert(state.route == "dark" and row.objective == "light_beacon" and row.outcome == "progress")
                state.route = "lit"
            end
        else
            if row.kind == "complete" then
                assert(state.route == "lit")
                state.retiredPrizes += 1
                state.closedAt = "complete"
            else
                assert(row.kind == "fail")
                state.closedAt = state.route
            end
            state.route = nil
        end
    end
    state.delivered = row.seq
end
local function checkCount(value: number)
    assert(value == 0 or value == 1 or value == 2, "unexpected watch count")
end
local function ordinal(value: number): boolean
    return value % 1 == 0 and value >= 0 and value <= 0xffffffff
end
local function validate(cut: Image)
    checkCount(cut.watches)
    assert(ordinal(cut.interval) and ordinal(cut.grants) and ordinal(cut.retiredPrizes))
    assert(ordinal(cut.high) and ordinal(cut.delivered) and ordinal(cut.produced))
    assert((cut.high > 0) == (cut.route ~= nil or cut.closedAt ~= nil))
    assert(not cut.route or not cut.closedAt)
    if cut.closedAt == "complete" then
        assert(cut.retiredPrizes > 0)
    elseif cut.high > 0 then
        assert(cut.retiredPrizes < cut.high)
    end
    assert(cut.veteran == (cut.watches == 2) and cut.diagram == (cut.watches > 0))
    assert(not cut.used or cut.diagram)
    assert(cut.watches <= cut.retiredPrizes and cut.retiredPrizes <= cut.high)
    assert(cut.high <= cut.delivered and cut.interval > 0)
    assert(cut.produced - cut.delivered == #cut.pending and #cut.pending <= CREDITS)
    local cursor = table.clone(cut)
    local interval = 1
    for i, row in cut.pending do
        assert(i == cursor.delivered - cut.delivered + 1 and table.isfrozen(row))
        assert(row.interval >= interval and row.interval % 1 == 0)
        interval = row.interval
        retire(cursor, row)
    end
    assert(cursor.delivered == cut.produced and cursor.retiredPrizes == cut.prizes)
    assert(cursor.high == cut.issued and cut.active == (if cursor.route then cursor.high else nil))
    -- The last activation retains its progress until the next start,
    -- even after its terminal notice leaves the queue.
    local route = cursor.route or cursor.closedAt or "lens"
    assert(cut.alternate == (route ~= "lens"))
    assert(cut.progress == (if route == "complete" then 2 elseif route == "lit" then 1 else 0))
end
local function restored(cut: Image): Image
    validate(cut)
    local result = table.clone(cut)
    result.pending = table.clone(cut.pending)
    return result
end

type Group = {advance: boolean, discover: boolean, flag: Flag?, records: number, watches: number}
type Injection = "restart" | "revoke" | "deny first" | "deny flag"
local snapshotActive: number? = nil
local snapshotDiagram = false
local delivering: Notice? = nil
local staged: Group? = nil
local inject: Injection? = nil
local attempts, calls, spent = 0, 0, 0

-- One replacement cell. Every access goes through the private group, even
-- after a previous write. Native publication alone can change image.watches.
local log = setmetatable({}, {
    __index = function(_, key: string): number
        assert(key == "watches")
        return assert(staged).watches
    end,
    __newindex = function(_, key: string, value: number)
        assert(key == "watches")
        checkCount(value)
        assert(staged).watches = value
    end,
}) :: Log
local installing, declared = true, false
local function declare(key: "beacon_log", defaults: Log): Log
    assert(installing and not declared, "declare beacon_log once during installation")
    assert(key == "beacon_log" and defaults.watches == 0)
    for field in defaults do assert(field == "watches") end
    declared = true
    return log
end

-- This trusted host uses a protected call to model :atomic() checking the
-- result immediately. No later author statement runs after a failed command.
local function reserve(): Group
    local group = assert(staged)
    assert(group.records < 2)
    attempts += 1
    if inject == "deny first" and group.records == 0 then error("denied", 0) end
    group.records += 1
    return group
end
local function active(quest: QuestId): boolean
    return id == quest and snapshotActive == assert(delivering).birth
end
install({when = when :: Subscribe}, {objective_changed = "objective_changed", quest_completed = "quest_completed"},
    {state = declare}, {
    is_active = active,
    advance = function(quest: QuestId, objective: Objective, delta: number): Fault?
        if not active(quest) then error("stale quest advance", 0) end
        assert(objective == "light_beacon" and delta == 1)
        reserve().advance = true
        return nil
    end,
}, {
    is_discovered = function(key)
        assert(key == "beacon_diagram")
        return snapshotDiagram
    end,
    discover = function(key): Fault?
        assert(key == "beacon_diagram")
        reserve().discover = true
        return nil
    end,
}, {
    set_flag = function(key: Flag, value: boolean): Fault?
        assert(value)
        local group = reserve()
        if inject == "deny flag" then error("denied", 0) end
        group.flag = key
        return nil
    end,
})
installing = false
assert(declared, "missing beacon_log declaration at installation")

local function invoke(row: Notice)
    calls += 1
    if row.kind == "change" then
        local fn = assert(changed)
        fn(table.freeze({quest = id, objective = assert(row.objective), outcome = assert(row.outcome)}))
    else
        local fn = assert(completed)
        fn(table.freeze({quest = id}))
    end
end

local function dispatch(row: Notice)
    local group: Group = {advance = false, discover = false, records = 0, watches = image.watches}
    delivering, staged = row, group
    local ok, why = pcall(invoke, row)
    delivering, staged = nil, nil
    if not ok then
        assert((inject == "deny first" or inject == "deny flag") and why == "denied", tostring(why))
        return
    end
    -- Simulate an earlier serial effect between the read and publication.
    if inject == "restart" then
        finish(false)
        start()
    elseif inject == "revoke" then
        image.interval += 1
    end
    if not eligible(row) then return end
    if group.advance then
        if row.birth ~= image.active or not image.alternate or image.progress >= 2 then return end
        ignite()
    end
    if group.discover then image.diagram = true end
    if group.flag == "used_diagram" then image.used = true end
    if group.flag == "harbor_veteran" then image.veteran = true end
    image.watches = group.watches
    spent += group.records
end
local spare: {Notice} = {}
local function step(confirmed: boolean, fault: Injection?, limit: number?)
    attempts, calls, spent = 0, 0, 0
    if not confirmed then return end
    validate(image)
    snapshotActive, snapshotDiagram, inject = image.active, image.diagram, fault
    -- Swap the two queues once. Never shift the whole suffix for each
    -- retirement or deliver a successor recursively on this frontier.
    local incoming = image.pending
    image.pending = spare
    for _, row in incoming do
        if eligible(row) and (row.kind == "change" or row.kind == "complete")
            and spent + 2 <= (limit or 32) and (row.kind ~= "change" or hasCredit()) then
            dispatch(row)
        end
        retire(image, row)
    end
    table.clear(incoming)
    spare = incoming
end

-- A first visit takes both ignitions. The native reward precedes its notice.
start()
missLens()
step(true)
assert(image.alternate and image.progress == 0 and not image.used and spent == 0, "shortcut before discovery")
ignite()
step(true)
assert(image.progress == 1 and image.prizes == 0)
ignite()
assert(image.prizes == 1 and not image.diagram and image.watches == 0)
local first = image.pending[1]
step(false)
assert(calls == 0 and image.pending[1] == first and not image.diagram)
local initial = restored(image)
local badCompletion = restored(initial)
badCompletion.progress = 0
assert(not pcall(restored, badCompletion))
badCompletion = restored(initial)
badCompletion.alternate = false
assert(not pcall(restored, badCompletion))
step(true, "deny first")
assert(attempts == 1 and spent == 0 and image.watches == 0 and not image.diagram)
badCompletion = restored(image)
badCompletion.progress = 1
assert(not pcall(restored, badCompletion))
image = restored(initial)
step(true, "revoke")
assert(calls == 1 and spent == 0 and image.watches == 0 and not image.diagram)
for _, bit in {0, 13, 15, 20, 26, 27} do
    image = restored(initial)
    image.grants = bit32.bxor(REQUIRED, bit32.lshift(1, bit))
    step(true)
    assert(calls == 0 and not image.route and image.watches == 0 and not image.diagram)
end
image = restored(initial)
-- A restart and another miss share this frontier with the old completion.
-- A new discovery does not change the frozen read of the next handler.
start()
missLens()
step(true)
assert(image.watches == 1, "unexpected watch count")
assert(image.diagram and image.progress == 0 and not image.veteran)
assert(image.route and image.high == image.active and not image.used)
local replay = restored(image)
replay.produced += 1
replay.pending = {first}
assert(not pcall(restored, replay))
local stale: Notice = table.freeze({seq = image.delivered + 1, birth = first.birth, interval = image.interval, kind = "complete" :: "complete"})
replay.pending = {stale}
assert(not pcall(restored, replay))
finish(false)
step(true)
assert(image.watches == 1)

-- No new rights for old deliveries. Authorization lapses and is restored
-- between production and dispatch. Native retirement remains compulsory.
start()
missLens()
image.interval += 1
step(true)
assert(calls == 0 and image.progress == 0 and not image.used and image.route and image.high == image.active)
finish(false)
step(true)
-- A failed activation and its restart are already in the frozen snapshot.
-- No read or operation may retarget the old change to the replacement.
start()
missLens()
finish(false)
start()
step(true)
assert(image.progress == 0 and not image.used and image.route and image.high == image.active)
finish(false)
step(true)

-- A first denial stops the handler. Failure on the second command cancels
-- the first and any successor. One available record cannot admit the pair.
start()
missLens()
local fallback = restored(image)
step(true, "deny first")
assert(attempts == 1 and spent == 0 and not image.used, "missing fallback advance")
image = restored(fallback)
step(true, "deny flag")
assert(attempts == 2 and spent == 0 and image.progress == 0 and not image.used and #image.pending == 0)
image = restored(fallback)
step(true, nil, 1)
assert(calls == 0 and image.progress == 0 and not image.used and #image.pending == 0)

-- A replacement can happen after lookup but before validation.
finish(false)
start()
missLens()
step(true, "restart")
assert(attempts == 2 and spent == 0 and not image.used and image.progress == 0 and #image.pending == 2)
step(true)
assert(image.route and image.high == image.active)
missLens()
step(true)
assert(image.progress == 1 and image.used and #image.pending == 1 and spent == 2)
step(true)
assert(image.progress == 1 and #image.pending == 0 and image.prizes == 1)
ignite()
local second = restored(image)
step(true, "deny flag")
assert(attempts == 2 and spent == 0 and image.prizes == 2 and image.watches == 1 and not image.veteran)
-- One player ignition between fallback and dispatch. The shortcut completes
-- the quest. Its terminal listener cannot run recursively in the same step.
start()
missLens()
ignite()
step(true)
assert(image.prizes == 3 and #image.pending == 1 and not image.veteran)
local cut = restored(image)
image.interval += 1
step(true)
assert(not image.route and image.watches == 1 and not image.veteran)
-- Rewind the whole fixture to the same authority cut before revocation.
image = restored(cut)
step(true)
assert(image.veteran and image.watches == 2 and image.prizes == 3)
step(true)
assert(spent == 0 and #image.pending == 0 and image.prizes == 3)

-- On the branch where both earlier handlers succeeded, the third reward
-- still pays. The capped journal does no work on that completion.
image = restored(second)
step(true)
assert(image.watches == 2 and image.veteran)
start()
missLens()
ignite()
step(true)
step(true)
assert(calls == 1 and attempts == 0 and image.watches == 2 and image.prizes == 3)

-- All five credits are occupied at admission. By the time the failed
-- lens reaches the handler, three earlier notices have retired. Use one
-- released credit for the completion and deliver it on the next step.
local baseline = restored(image)
start()
finish(false)
start()
missLens()
ignite()
assert(not hasCredit() and #image.pending == CREDITS)
local full = restored(image)
assert(not pcall(ignite) and image.prizes == 3 and image.progress == 1)
-- Keep the sequence and activation intact while corrupting the route.
-- A duplicate lens failure must never grant a second free ignition.
local duplicate = restored(full)
local last = duplicate.pending[CREDITS]
local repeated: Notice = {seq = last.seq, birth = last.birth, interval = last.interval,
    kind = "change", objective = "recover_lens", outcome = "failed"}
duplicate.pending[CREDITS] = table.freeze(repeated)
assert(not pcall(restored, duplicate))
local mismatch = restored(full)
mismatch.progress = 0
assert(not pcall(restored, mismatch))
mismatch = restored(full)
mismatch.prizes += 1
assert(not pcall(restored, mismatch))
mismatch = restored(full)
mismatch.interval = 0
assert(not pcall(restored, mismatch))
for _ = 1, 2 do
    image = restored(full)
    step(true)
    assert(image.prizes == 4 and spent == 2 and #image.pending == 1)
    assert(image.pending[1].kind == "complete" and image.delivered == full.produced)
    step(true)
    assert(not image.route and image.prizes == 4 and #image.pending == 0)
end
image = baseline
local malformed = restored(image)
for _, value in {-1, 0.5, 3, math.huge, 0 / 0} do
    malformed.watches = value
    assert(not pcall(restored, malformed))
end
print("pilot beacons", image.prizes)
