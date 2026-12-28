--!strict
type Condition = {read flag: "ward_answered", read equals: number}
type Binding = {read visible_when: Condition}
type StageApi = {read ui: {read bind_panel: ("ward_reply", Binding) -> ()}}
local function install(Stage: StageApi)
    -- <author>
end

-- Compile the descriptor once. No guest table or function survives registration.
local loading = true
local threshold: number? = nil
local binds = 0
local function bind(panel: "ward_reply", fields: Binding, ...: unknown)
    assert(loading, "late ward panel")
    assert(threshold == nil, "duplicate ward panel")
    assert(select("#", ...) == 0, "unexpected ward panel argument")
    assert(panel == "ward_reply", "unknown ward panel")
    assert(type(fields) == "table" and getmetatable(fields) == nil, "invalid ward panel")
    for key in next, fields :: {[unknown]: unknown} do
        assert(key == "visible_when", "unexpected ward panel field " .. tostring(key))
    end
    local condition = fields.visible_when
    assert(type(condition) == "table" and getmetatable(condition) == nil, "invalid ward condition")
    for key in next, condition :: {[unknown]: unknown} do
        assert(key == "flag" or key == "equals", "unexpected ward condition field " .. tostring(key))
    end
    assert(condition.flag == "ward_answered", "unknown ward panel flag")
    local value = condition.equals
    assert(type(value) == "number" and value >= -2147483648 and value <= 2147483647
        and math.floor(value) == value, "invalid signed panel value")
    threshold = value
    binds += 1
end
local inherited = setmetatable({}, {__index = {flag = "ward_answered" :: "ward_answered", equals = 1}})
local valid, reason = pcall(bind, "ward_reply", {visible_when = inherited})
assert(not valid and string.find(tostring(reason), "invalid ward condition", 1, true))
install(table.freeze({ui = table.freeze({bind_panel = bind})}))
loading = false
local expected = assert(threshold, "missing ward panel")
local ok, late = pcall(bind, "ward_reply", {visible_when = {flag = "ward_answered", equals = expected}})
assert(not ok and string.find(tostring(late), "late ward panel", 1, true))

-- Only the first local viewer may see this flag. A change in viewer,
-- required grants or activation clears the panel before the next release.
local REQUIRED = 0x21 -- Stage.sim_read and Stage.ui
local viewer, grants, interval, cut = 1, REQUIRED, 1, 1
local shown, last = false, 0
local function access(slot: number, mask: number)
    if viewer ~= slot or bit32.band(mask, REQUIRED) ~= bit32.band(grants, REQUIRED) then
        interval += 1
        shown, last = false, 0
    end
    viewer, grants = slot, mask
end
type Snapshot = {
    read cut: number, read interval: number, read tick: number,
    read confirmed: boolean, read answer: number?,
}
local function snapshot(tick: number, confirmed: boolean, answer: number?): Snapshot
    return table.freeze({cut = cut, interval = interval, tick = tick, confirmed = confirmed, answer = answer})
end
local function release(row: Snapshot)
    if viewer ~= 1 or row.cut ~= cut or row.interval ~= interval or bit32.band(grants, REQUIRED) ~= REQUIRED
        or not row.confirmed or row.tick <= last then return end
    last = row.tick
    shown = row.answer == expected
end
local function check(row: Snapshot, visible: boolean)
    release(row)
    assert(shown == visible, "unexpected ward visibility")
end

check(snapshot(30, true, 0), false)
check(snapshot(60, true, -1), false)
check(snapshot(90, true, 2), false)
check(snapshot(120, false, 1), false)
check(snapshot(120, true, 1), true)
check(snapshot(150, true, nil), false)
check(snapshot(120, true, 1), false)
for _, remaining in {0x01, 0x20} do
    local previous = snapshot(180, true, 1)
    check(previous, true)
    access(1, remaining)
    assert(not shown)
    local hidden = snapshot(210, true, 1)
    check(hidden, false)
    access(1, REQUIRED)
    check(previous, false)
    check(hidden, false)
end
check(snapshot(240, true, 1), true)
local queued = snapshot(270, true, 1)
access(2, REQUIRED)
assert(not shown)
check(snapshot(270, true, 1), false)
access(1, REQUIRED)
check(queued, false)
check(snapshot(300, true, 1), true)
local old = snapshot(330, true, 1)
cut += 1
shown, last = false, 0
check(old, false)
check(snapshot(30, true, 0), false)
check(snapshot(60, true, 1), true)
assert(binds == 1)
print("pilot ward_panel", binds)
-- <ward-sink>
