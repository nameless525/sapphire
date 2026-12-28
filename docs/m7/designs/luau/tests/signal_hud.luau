--!strict
type Binding = {read quest: "signal_watch", read objective: "answer"}
type StageApi = {read ui: {read bind_objective: ("watch_progress", Binding) -> ()}}
local function install(Stage: StageApi)
    -- <author>
end

local loading, binds = true, 0
local binding: Binding? = nil
local function bind(target: "watch_progress", spec: Binding, ...: unknown)
    assert(loading, "late objective binding")
    assert(binding == nil, "duplicate objective binding")
    assert(select("#", ...) == 0, "unexpected objective binding argument")
    assert(type(spec) == "table" and getmetatable(spec) == nil, "invalid objective binding")
    for field in next, spec :: {[unknown]: unknown} do
        assert(field == "quest" or field == "objective", "unexpected objective binding field " .. tostring(field))
    end
    assert(target == "watch_progress" and spec.quest == "signal_watch" and spec.objective == "answer",
        "unknown objective binding")
    binding = table.freeze(table.clone(spec))
    binds += 1
end
install(table.freeze({ui = table.freeze({bind_objective = bind})}))
loading = false
local projection = assert(binding, "missing objective binding")
local ok, err = pcall(bind, "watch_progress", projection)
assert(not ok and string.find(tostring(err), "late objective binding", 1, true))

-- Native redraw uses the current committed run. A stale or hidden row clears both values.
type Row = {
    read quest: string, read objective: string, read run: number, read visible: boolean,
    read progress: number, read goal: number,
}
local function draw(run: number?, row: Row?): (number?, number?)
    if not row or not row.visible or row.run ~= run
        or row.quest ~= projection.quest or row.objective ~= projection.objective then
        return nil, nil
    end
    return row.progress, row.goal
end
local function snapshot(quest: string, objective: string, visible: boolean): Row
    return table.freeze({quest = quest, objective = objective, run = 1, visible = visible, progress = 1, goal = 2})
end
local first = snapshot("signal_watch", "answer", true)
local function clear(run: number?, row: Row?)
    local current, goal = draw(1, first)
    assert(current == 1 and goal == 2)
    local value, limit = draw(run, row)
    assert(value == nil and limit == nil, "stale objective view")
end
clear(1, nil)
clear(nil, first)
clear(2, first)
clear(1, snapshot("signal_watch", "answer", false))
clear(1, snapshot("other", "answer", true))
clear(1, snapshot("signal_watch", "other", true))
local current, goal = draw(2, table.freeze({quest = "signal_watch", objective = "answer", run = 2,
    visible = true, progress = 0, goal = 2}))
assert(current == 0 and goal == 2 and first.progress == 1)
assert(binds == 1 and table.isfrozen(projection))
print("pilot signal_hud", binds)
