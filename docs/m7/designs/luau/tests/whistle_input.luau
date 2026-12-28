--!strict
type Route = {read op: "project_action"}
type StageApi = {read input: {read bind_action: ("whistle", Route) -> ()}}
local function install(Stage: StageApi)
    -- <author>
end

-- Model a single module load. Only the host reads the resulting static route.
local loading = true
local binds = 0
local binding: Route? = nil
local function bind(key: "whistle", route: Route, ...: unknown)
    assert(loading, "late action binding")
    assert(binding == nil, "duplicate action binding")
    assert(select("#", ...) == 0 and type(route) == "table" and getmetatable(route) == nil, "invalid action route")
    for field in next, route :: {[unknown]: unknown} do
        assert(field == "op", "unexpected action route field " .. tostring(field))
    end
    assert(key == "whistle" and route.op == "project_action", "unlisted action route")
    binding = table.freeze(table.clone(route))
    binds += 1
end
install(table.freeze({input = table.freeze({bind_action = bind})}))
loading = false
local route = assert(binding, "missing action binding")
local ok, err = pcall(bind, "whistle", route)
assert(not ok and string.find(tostring(err), "late action binding", 1, true))
assert(table.isfrozen(route) and route.op == "project_action" and binds == 1)
print("pilot whistle_input", binds)
