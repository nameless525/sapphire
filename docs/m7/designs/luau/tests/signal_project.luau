-- Link the trusted authors in separate scopes. They install data only.
local function map(Stage)
-- <whistle_map>
end
local function bind(Stage)
-- <whistle_input>
end
local function define(Define, Stage)
-- <signal_quest>
end
local function display(Stage)
-- <signal_hud>
end

local function closed(record, keys)
    for key in record do assert(table.find(keys, key), "unexpected field " .. tostring(key)) end
    for _, key in keys do assert(record[key] ~= nil, "missing field " .. tostring(key)) end
end
local action, bound, quest, widget, binding
map({define = {input_map = function(spec)
    closed(spec, {"key", "context", "route"})
    assert(not action and spec.context == "play" and spec.route == "project_action")
    action = table.freeze(spec)
end}})
bind({input = {bind_action = function(key, route)
    closed(route, {"op"})
    assert(not bound and key == action.key and route.op == action.route)
    bound = key
end}})
define({quest = function(spec)
    closed(spec, {"key", "repeatable", "objectives"})
    closed(spec.objectives, {1})
    assert(not quest and spec.repeatable == true)
    local goal = spec.objectives[1]
    closed(goal, {"key", "count", "on_action"})
    assert(goal.on_action == bound and goal.count % 1 == 0 and goal.count > 0 and goal.count < 2^32)
    table.freeze(goal)
    table.freeze(spec.objectives)
    quest = table.freeze(spec)
end}, {define = {ui = function(key, spec)
    assert(not widget and spec.anchor == "top_left")
    widget = key
end}})
local goal = quest.objectives[1]
display({ui = {bind_objective = function(key, spec)
    closed(spec, {"quest", "objective"})
    assert(not binding and key == widget and spec.quest == quest.key and spec.objective == goal.key)
    binding = table.freeze(spec)
end}})
assert(bound and widget and binding)

-- One signed neutral practice route. D35's solo action ordinal is independent
-- of the D37 manifest event ordinal. The active slot is 9, objective and sub 0.
local manifest = table.freeze({[0x10007] = table.freeze({
    kind = "action_pressed", key = "whistle", recipient = quest.key,
})})
local route = string.pack("<I4I2", 0x10007, 9)
local function matches(bytes, key)
    if #bytes ~= 6 then return false end
    local ordinal, packed = string.unpack("<I4I2", bytes)
    local event = manifest[ordinal]
    return event ~= nil and event.kind == "action_pressed" and event.key == key
        and event.key == goal.on_action and event.recipient == quest.key and packed == 9
end
assert(matches(route, bound) and not matches(route, "other"))
assert(not matches(string.pack("<I4I2", 7, 9), bound)) -- same low 16 bits
for _, bit in {1, 64, 2048} do
    assert(not matches(string.pack("<I4I2", 0x10007, 9 + bit), bound))
end

-- The fixture has a fixed run and epoch. These immutable pins stand for
-- original owner generation, primary actor / birth and signed permission.
local owner = table.freeze({slot = 0, generation = 70, actor = 81, birth = 12})
local current, alive, focused = owner, true, true
local permissions = {authenticated = true, inputGrant = true, practice = true}
local disclosed, authority = true, 0
local function eligible()
    return current == owner and permissions.authenticated and alive
        and permissions.inputGrant and permissions.practice and disclosed
end
-- Tiny monotonic counters suffice for this trace. All nested save data is immutable.
local state = {cursor = 0, control = 0, terminals = 0}
local dispatch
local grants, generation = 0x21, 0
local serial, latest, visible, shown = 0, 0, nil, nil
local function invalidateProjection()
    generation += 1
    visible, shown = nil, nil
end
-- Settle on the binding cut, even while paused. A regrant starts a new interval.
local function cutAuthority()
    authority += 1
    dispatch, state.pending = nil, nil
end
local function setInput(field, allowed)
    assert(permissions[field] ~= nil and type(allowed) == "boolean")
    if permissions[field] == allowed then return end
    permissions[field] = allowed
    cutAuthority()
end
local function restore(saved)
    -- Reload gameplay in this same run and epoch. The live input cutoff
    -- cannot rewind, and queued releases from the discarded state expire.
    local cutoff = state.control
    dispatch, state = nil, table.clone(saved)
    state.control = math.max(cutoff, state.control)
    if state.pending and state.pending.authority ~= authority then state.pending = nil end
    invalidateProjection()
end
local function start()
    assert(eligible() and not state.active and (state.cursor == 0 or quest.repeatable))
    state.cursor += 1
    state.active = table.freeze({revision = state.cursor, progress = 0, subscription = route})
end
local function seal(control, key)
    -- One input attempt per control in this solo fixture. A later focus or
    -- grant cannot turn an earlier refusal into a new press.
    if control <= state.control then return false end
    state.control = control
    if state.pending or not focused or not permissions.authenticated or current ~= owner
        or not permissions.inputGrant or key ~= bound then return false end
    state.pending = table.freeze({control = control, owner = current, key = key, authority = authority})
    return true
end
local function press()
    assert(seal(state.control + 1, bound))
end

-- No carry means no dispatch. On the first gameplay step the exact match
-- is pinned before any Sim handlers. No callback has quest command authority.
local function openDispatch()
    if dispatch then return dispatch end
    local order, active = state.pending, state.active
    if not order then return nil end
    if not eligible() or order.owner ~= current or order.authority ~= authority
        or not active or not matches(active.subscription, order.key) then
        state.pending = nil
        return nil
    end
    dispatch = table.freeze({order = order, revision = active.revision, subscription = active.subscription})
    return dispatch
end
local function commit(ticket, denied)
    if not ticket or ticket ~= dispatch or ticket.order ~= state.pending then return false end
    dispatch, state.pending = nil, nil -- settle even on late denial
    local active = state.active
    if denied or not eligible() or ticket.order.authority ~= authority
        or not active or active.revision ~= ticket.revision
        or active.subscription ~= ticket.subscription then return false end
    local nextCount = active.progress + 1
    assert(nextCount <= goal.count)
    if nextCount == goal.count then
        state.active = nil
        state.terminals += 1
        state.archive = table.freeze({revision = ticket.revision, outcome = "quest_completed"})
    else
        state.active = table.freeze({revision = active.revision, progress = nextCount, subscription = route})
    end
    return true
end

-- Native Stage projection. Only progress and goal leave the host's
-- private release bookkeeping. A rights gap invalidates even queued batches.
local function access(mask, allowed, viewer)
    local nextViewer = viewer or owner
    local changed = current ~= nextViewer or disclosed ~= allowed
    if changed then cutAuthority() end
    if changed or bit32.band(grants, 0x21) ~= bit32.band(mask, 0x21) then
        invalidateProjection()
    end
    grants, disclosed, current = mask, allowed, nextViewer
end
local function capture()
    serial += 1
    return table.freeze({serial = serial, generation = generation, active = state.active})
end
local function release(batch)
    if batch.generation ~= generation or batch.serial <= latest then return end
    latest = batch.serial
    local active = batch.active
    if bit32.band(grants, 0x21) ~= 0x21 or not disclosed or current ~= owner or not active
        or (shown and shown ~= active.revision) then
        visible, shown = nil, nil
        return
    end
    shown = active.revision
    visible = table.freeze({progress = active.progress, goal = goal.count})
end
local function draw()
    if not visible then return "clear" end
    return string.format("%d/%d", visible.progress, visible.goal)
end

start()
local initial = capture()
assert(draw() == "clear")
release(initial)
local zero = draw()
assert(visible.progress == 0 and visible.goal == goal.count)
-- Idempotent publication or an unrelated grant refresh cannot blink
-- this panel or discard a queued release. The next serial still wins.
for _, mask in {0x21, 0x121, 0x21} do
    local prior, queued = visible, capture()
    access(mask, true)
    assert(visible == prior and draw() == zero)
    release(queued)
    assert(latest == queued.serial and draw() == zero and generation == initial.generation)
end
focused = false
assert(not seal(1, bound))
focused = true
assert(not seal(1, bound))
setInput("authenticated", false)
assert(not seal(2, bound))
setInput("authenticated", true)
assert(not seal(2, bound))
assert(not seal(3, "other") and not seal(3, bound))
assert(not state.pending and state.control == 3)

-- A gap cancels both paused orders and open tickets before another press.
local revoked
for _, field in {"authenticated", "practice", "inputGrant"} do
    press()
    local paused = table.freeze(table.clone(state))
    setInput(field, false)
    assert(not state.pending and not dispatch)
    local refused = state.control + 1
    if field ~= "practice" then assert(not seal(refused, bound)) end
    setInput(field, true)
    restore(paused)
    if field ~= "practice" then assert(not seal(refused, bound)) end
    assert(not state.pending and not openDispatch() and state.active.progress == 0)

    press()
    revoked = assert(openDispatch())
    setInput(field, false)
    assert(not state.pending and not dispatch)
    setInput(field, true)
    assert(not commit(revoked) and state.active.progress == 0)
end

release(capture())
press()
local saved = table.freeze(table.clone(state))
assert(saved.pending and not seal(saved.control, bound) and not seal(saved.control + 1, bound))
assert(saved.active.progress == 0 and draw() == zero)

-- Reload the no-carry cut. Restore the original order, not an active quest
-- decision or HUD cache. A redraw cannot advance or reissue it.
restore(saved)
assert(state.control == saved.control + 1 and not seal(saved.control + 1, bound))
access(0x01, true)
assert(draw() == "clear" and not seal(saved.control, bound))

-- Focus and HUD changes leave sealed input intact. An old ticket cannot
-- settle the new press, which earns the first unit in the trace below.
assert(not commit(revoked) and state.pending == saved.pending)
focused = false
local replacement = assert(openDispatch())
access(0x21, true)
setInput("inputGrant", true)
assert(not commit(revoked) and openDispatch() == replacement)
focused = true
local restored = capture()
release(restored)
assert(draw() == zero and state.pending == saved.pending)
access(0x121, true)
assert(openDispatch() == replacement and draw() == zero)
access(0x21, true)
local history = {zero}
for i = 1, goal.count do
    if i > 1 then press() end
    local ticket = openDispatch()
    assert(commit(ticket) and not commit(ticket) and not state.pending)
    local batch = capture()
    assert(draw() == history[i])
    release(batch)
    release(restored)
    table.insert(history, draw())
    if i < goal.count then
        assert(visible.progress == i and visible.goal == goal.count and state.terminals == 0)
    else
        assert(not visible and not state.active and state.terminals == 1)
        assert(state.archive.revision == 1 and state.archive.outcome == "quest_completed")
    end
end
print(quest.key .. "." .. goal.key .. " | " .. bound .. " -> " .. widget .. " | " .. table.concat(history, " -> "))

press()
assert(not openDispatch() and not state.pending and state.terminals == 1)
start()
release(capture())
assert(draw() == zero)
for _, rights in {{0x01, true}, {0x20, true}, {0x21, false}} do
    local queued = capture()
    access(rights[1], rights[2])
    assert(not visible)
    -- No intervening release. The queued serial is still newer than latest.
    access(0x21, true)
    release(queued)
    assert(not visible)
    access(rights[1], rights[2])
    local denied = capture()
    release(denied)
    assert(not visible)
    access(0x21, true)
    release(denied)
    assert(not visible)
    release(capture())
    assert(draw() == zero)
end
-- Reject at opening and after snapshot, with no retry or partial progress.
setInput("practice", false)
press()
assert(not openDispatch() and not state.pending)
setInput("practice", true)
press()
assert(not commit(openDispatch(), true) and not state.pending)
press()
local stale = assert(openDispatch())
alive = false
assert(not commit(stale))
alive = true
press()
stale = assert(openDispatch())
access(0x21, true, table.freeze({slot = 0, generation = 70, actor = 81, birth = 13}))
assert(not visible and not state.pending and not dispatch and not commit(stale))
release(capture())
assert(not visible)
access(0x21, true)
release(capture())
press()
stale = assert(openDispatch())
access(0x21, false)
assert(not state.pending and not dispatch)
access(0x21, true)
assert(not commit(stale) and not state.pending and state.active.progress == 0)
release(capture())

-- A competing terminal transition and restart reuse the exact local route.
-- The old match cannot advance the replacement. The old projection expires.
press()
stale = assert(openDispatch())
local prior = capture()
state.active = nil
start()
assert(openDispatch() == stale)
assert(not commit(stale) and not state.pending and state.active.progress == 0)
release(capture())
release(prior)
assert(not visible)
release(capture())
assert(draw() == zero and state.terminals == 1)
-- Neither a cached display nor a later queued release can leak progress
-- from the discarded branch, even when the activation is unchanged.
local checkpoint = table.freeze(table.clone(state))
press()
assert(commit(openDispatch()))
release(capture())
assert(visible.progress == 1)
local discarded = capture()
restore(checkpoint)
assert(not visible and state.active.progress == 0)
release(discarded)
assert(not visible)
release(capture())
assert(draw() == zero and state.terminals == 1)
print(quest.key .. " | restored pending press, " .. state.terminals .. " completion, restart " .. draw())
