--!strict
type InputMap = {read key: "whistle", read context: "play", read route: "project_action"}
type StageApi = {read define: {read input_map: (InputMap) -> ()}}
local function install(Stage: StageApi)
    -- <author>
end

-- The project supplies the owner and listener independently of the cook script.
type Entry = {owner: string, listener: string}
local function cook(manifest: {[string]: Entry})
    local declaration: InputMap? = nil
    local open = true
    local function define(spec: InputMap, ...: unknown)
        assert(open, "expired input map session")
        assert(declaration == nil, "duplicate input map")
        assert(select("#", ...) == 0 and type(spec) == "table" and getmetatable(spec) == nil, "invalid input map")
        for key in next, spec :: {[unknown]: unknown} do
            assert(key == "key" or key == "context" or key == "route", "unexpected input map field " .. tostring(key))
        end
        assert(spec.key == "whistle" and spec.context == "play" and spec.route == "project_action", "unlisted input map")
        declaration = table.freeze(table.clone(spec))
    end
    install(table.freeze({define = table.freeze({input_map = define})}))
    open = false
    local spec = assert(declaration, "missing input map")
    local late, err = pcall(define, spec)
    assert(not late and string.find(tostring(err), "expired input map session", 1, true))
    local entry = assert(manifest[spec.key], "unsigned action")
    assert(entry.owner == "whistle_input" and entry.listener == "whistle", "wrong action modules")
    return table.freeze({key = spec.key, context = spec.context, route = spec.route,
        owner = entry.owner, listener = entry.listener})
end

local output = cook({whistle = {owner = "whistle_input", listener = "whistle"}})
assert(output.key == "whistle" and output.context == "play" and output.route == "project_action")
local function reject(manifest: {[string]: Entry}, message: string)
    local ok, err = pcall(cook, manifest)
    assert(not ok and string.sub(tostring(err), -#message) == message)
end
reject({}, "unsigned action")
reject({whistle = {owner = "foreign", listener = "whistle"}}, "wrong action modules")
reject({whistle = {owner = "whistle_input", listener = "foreign"}}, "wrong action modules")
assert(output.owner == "whistle_input" and output.listener == "whistle")
print("pilot whistle_map", 1)
