--!strict
type Objective = {read key: "answer", read count: number, read on_action: "whistle"}
type QuestSpec = {read key: "signal_watch", read repeatable: true, read objectives: {Objective}}
type Layout = {
    read anchor: "top_left", read size: {number}, read radius: number, read theme_token: "accent_crimson",
}
type DefineApi = {read quest: (QuestSpec) -> ()}
type StageApi = {read define: {read ui: ("watch_progress", Layout) -> ()}}
local function install(Define: DefineApi, Stage: StageApi)
    -- <author>
end

-- Structural types allow extra fields and sparse arrays. Check every nested record.
local function shape(record: unknown, keys: {string | number})
    assert(type(record) == "table" and getmetatable(record) == nil, "expected plain signal declaration")
    local fields = record :: {[unknown]: unknown}
    for key in next, fields do
        assert((type(key) == "string" or type(key) == "number") and table.find(keys, key) ~= nil,
            "unexpected signal field " .. tostring(key))
    end
    for _, key in keys do
        assert(fields[key] ~= nil, "missing signal field " .. tostring(key))
    end
end

local function cook(actions: {[string]: string})
    local open = true
    local quest: QuestSpec? = nil
    local layout: Layout? = nil
    local function defineQuest(spec: QuestSpec, ...: unknown)
        assert(open, "expired signal cook session")
        assert(quest == nil, "duplicate signal quest")
        assert(select("#", ...) == 0, "unexpected signal quest argument")
        shape(spec, {"key", "repeatable", "objectives"})
        assert(spec.key == "signal_watch" and spec.repeatable == true, "invalid signal quest")
        shape(spec.objectives, {1})
        local objective = spec.objectives[1]
        shape(objective, {"key", "count", "on_action"})
        assert(objective.key == "answer", "invalid signal objective")
        assert(objective.count == 2, "invalid signal count")
        assert(objective.on_action == "whistle", "unknown signal action")
        quest = table.freeze({
            key = spec.key, repeatable = spec.repeatable,
            objectives = table.freeze({table.freeze(table.clone(objective))}),
        })
    end
    local function defineUi(target: "watch_progress", spec: Layout, ...: unknown)
        assert(open, "expired signal cook session")
        assert(layout == nil, "duplicate signal UI")
        assert(select("#", ...) == 0, "unexpected signal UI argument")
        shape(spec, {"anchor", "size", "radius", "theme_token"})
        shape(spec.size, {1, 2})
        assert(target == "watch_progress" and spec.anchor == "top_left" and spec.theme_token == "accent_crimson"
            and spec.size[1] == 240 and spec.size[2] == 18 and spec.radius == 6, "invalid signal layout")
        layout = table.freeze({anchor = spec.anchor, theme_token = spec.theme_token, radius = spec.radius,
            size = table.freeze(table.clone(spec.size))})
    end
    local ok, err = pcall(install, table.freeze({quest = defineQuest}),
        table.freeze({define = table.freeze({ui = defineUi})}))
    open = false
    if not ok then error(err, 0) end
    local spec = assert(quest, "missing signal quest")
    local ui = assert(layout, "missing signal UI")
    local late, reason = pcall(defineQuest, spec)
    assert(not late and string.find(tostring(reason), "expired signal cook session", 1, true))
    assert(actions[spec.objectives[1].on_action] == "project_action", "unknown signal action")
    return spec, ui
end

local quest, ui = cook({whistle = "project_action"})
assert(table.isfrozen(quest) and table.isfrozen(quest.objectives) and table.isfrozen(quest.objectives[1]))
assert(table.isfrozen(ui) and table.isfrozen(ui.size))
for _, actions in {{wave = "project_action"}, {whistle = "request_skip_vote"}} do
    local ok, err = pcall(cook, actions)
    assert(not ok and string.find(tostring(err), "unknown signal action", 1, true))
end
assert(quest.objectives[1].count == 2 and ui.size[1] == 240)
print("pilot signal_quest", quest.objectives[1].count)
