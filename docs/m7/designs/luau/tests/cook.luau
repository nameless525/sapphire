--!strict
-- D35 B7. One offline dependency and a keyed loot patch. No blob production or runtime bindings.
type Manifest = {
    read id: "aurelia:isekai", read version: "1.4.0", read mobile_compatible: boolean,
    read dependencies: {read ["sapphire:core_world"]: "^0.2.0"},
}
type Dials = {
    read social_norm_enforcement: "strict_witness_law", read tutorial_hint_mode: "adaptive_contextual",
    read intimacy_presentation: "fade_to_black",
}
type Patch = {read op: "ModifyWeightMul", read key: "silver_powder", read mul: number}
    | {read op: "ModifyWeightAdd", read key: "silver_powder", read add: number}
type Ui = {
    read anchor: "top_left", read size: {number}, read radius: number, read theme_token: "accent_crimson",
}
type DefineApi = {
    read pack_manifest: (Manifest) -> (),
    read experience_dials: (Dials) -> (),
    read patch_table: ("core:loot/vault_chests", {Patch}) -> (),
}
type StageApi = {read define: {read ui: ("hud_target", Ui) -> ()}}
local function install(Define: DefineApi, Stage: StageApi)
    -- <author>
end

-- Width subtyping and array types alone permit extra fields and sparse arrays.
local function shape(record: unknown, keys: {string | number})
    assert(type(record) == "table" and getmetatable(record) == nil, "expected plain declaration")
    local fields = record :: {[unknown]: unknown}
    for key in next, fields do
        assert((type(key) == "string" or type(key) == "number") and table.find(keys, key) ~= nil,
            "unexpected cook field " .. tostring(key))
    end
    for _, key in keys do
        assert(fields[key] ~= nil, "missing cook field " .. tostring(key))
    end
end

-- D43 / D36 .sloot pilot. RON and Luau target the same nearest-even binary64
-- input. Check before scaling, then quantize once to 16 fraction bits.
local SCALE, MAX_WEIGHT = 65536, 4294967295
local function nearestEven(x: number): number
    if x == 0 then return 0 end -- canonical integer zero, including binary64 -0
    local lo = math.floor(x)
    local rem = x - lo
    return if rem > 0.5 or (rem == 0.5 and lo % 2 == 1) then lo + 1 else lo
end

type Operation = {key: string, multiply: boolean, raw: number}
local function lower(p: Patch): Operation
    assert(type(p) == "table" and getmetatable(p) == nil, "expected plain patch")
    assert(p.key == "silver_powder", "unknown loot key")
    if p.op == "ModifyWeightMul" then
        shape(p, {"op", "key", "mul"})
        assert(p.mul >= 0 and p.mul <= MAX_WEIGHT / SCALE, "invalid multiplier")
        return {key = p.key, multiply = true, raw = nearestEven(p.mul * SCALE)}
    end
    assert(p.op == "ModifyWeightAdd", "unknown loot operation")
    shape(p, {"op", "key", "add"})
    assert(p.add >= -32768 and p.add <= 2147483647 / SCALE, "invalid addend")
    return {key = p.key, multiply = false, raw = nearestEven(p.add * SCALE)}
end

local function checkedWeight(w: number): number
    assert(w >= 0 and w <= MAX_WEIGHT and w == math.floor(w), "invalid patched weight")
    return w
end

local function applyWeight(weight: number, op: Operation): number
    local w = checkedWeight(weight)
    local raw: number
    if op.multiply then
        -- Split u32 × u32 into two exact products below 2^48. Reject an
        -- overflowing whole part before shifting, keeping the sum below 2^49.
        local whole = checkedWeight(w * math.floor(op.raw / SCALE))
        raw = whole * SCALE + w * (op.raw % SCALE)
    else
        raw = w * SCALE + op.raw
    end
    assert(raw >= 0 and raw <= MAX_WEIGHT * SCALE, "invalid patched weight")
    return nearestEven(raw / SCALE)
end

local function checkTotal(weights: {[string]: number})
    local total = 0
    for _, w in weights do
        total += checkedWeight(w)
        assert(total <= 4294967296, "loot total overflow")
    end
end

-- Fixture subset of ^0.2.0. Compare canonical stable suffixes as decimal
-- integers without a lossy conversion. A restore never tries a replacement.
local function resolve(versions: {string}, locked: string?): string
    local best: string? = nil
    for _, version in versions do
        local suffix = string.match(version, "^0%.2%.(%d+)$")
        if suffix and (suffix == "0" or string.sub(suffix, 1, 1) ~= "0") then
            if version == locked then return version end
            if not best or #suffix > #best or (#suffix == #best and suffix > best) then best = suffix end
        end
    end
    assert(locked == nil, "unavailable locked dependency")
    return "0.2." .. assert(best, "incompatible dependency")
end

type Catalog = {
    packages: {[string]: {string}}, loot: {[string]: {[string]: number}},
    themes: {[string]: number}, templates: {[string]: {[string]: string}},
}
local function registry(): Catalog
    return {
        packages = {["sapphire:core_world"] = {"0.2.7", "0.3.0", "0.2.10", "0.2.1"}},
        loot = {["core:loot/vault_chests"] = {silver_powder = 8, salt = 5}},
        themes = {accent_crimson = 12}, templates = {hud_target = {hp = "hp_ratio", name = "name_loc_id"}},
    }
end
local function cook(catalog: Catalog, locked: string?)
    local manifest: Manifest? = nil
    local dials: Dials? = nil
    local patch: {target: string, changes: {Operation}}? = nil
    local hud: {target: string, spec: Ui}? = nil
    local patchCount, uiCount = 0, 0
    local open = true
    local function begin(declaration: unknown)
        assert(open, "expired cook session")
        assert(declaration == nil, "duplicate declaration")
    end
    local define: DefineApi = table.freeze({
        pack_manifest = function(m: Manifest)
            begin(manifest)
            shape(m, {"id", "version", "mobile_compatible", "dependencies"})
            shape(m.dependencies, {"sapphire:core_world"})
            assert(m.id == "aurelia:isekai" and m.version == "1.4.0" and m.mobile_compatible == true, "invalid pack")
            assert(m.dependencies["sapphire:core_world"] == "^0.2.0", "unexpected version constraint")
            manifest = table.freeze({id = m.id, version = m.version, mobile_compatible = m.mobile_compatible,
                dependencies = table.freeze(table.clone(m.dependencies))})
        end,
        experience_dials = function(d: Dials)
            begin(dials)
            shape(d, {"social_norm_enforcement", "tutorial_hint_mode", "intimacy_presentation"})
            assert(d.intimacy_presentation == "fade_to_black", "locked presentation")
            assert(d.social_norm_enforcement == "strict_witness_law" and d.tutorial_hint_mode == "adaptive_contextual")
            dials = table.freeze(table.clone(d))
        end,
        patch_table = function(target: "core:loot/vault_chests", changes: {Patch})
            begin(patch)
            assert(type(changes) == "table" and getmetatable(changes) == nil and #changes > 0, "expected dense patches")
            local n = 0
            for i in next, changes do
                assert(type(i) == "number" and i >= 1 and i <= #changes and i == math.floor(i),
                    "expected dense patches")
                n += 1
            end
            assert(n == #changes, "expected dense patches")
            local ops: {Operation} = {}
            for i = 1, #changes do ops[i] = lower(changes[i]) end
            patch = {target = target, changes = ops}
            patchCount += #ops
        end,
    })
    local stage: StageApi = table.freeze({define = table.freeze({ui = function(target: "hud_target", u: Ui)
        begin(hud)
        shape(u, {"anchor", "size", "radius", "theme_token"})
        shape(u.size, {1, 2})
        assert(u.anchor == "top_left" and u.size[1] == 240 and u.size[2] == 18 and u.radius == 6, "invalid HUD layout")
        hud = {target = target, spec = table.freeze({anchor = u.anchor, radius = u.radius,
            size = table.freeze(table.clone(u.size)), theme_token = u.theme_token})}
        uiCount += 1
    end})})
    local ok, err = pcall(install, define, stage)
    open = false
    if not ok then error(err, 0) end

    -- Resolve exactly ^0.2.0 against the fixture's canonical stable releases.
    local pack = assert(manifest, "missing manifest")
    local late, reason = pcall(define.pack_manifest, pack)
    assert(not late and string.find(tostring(reason), "expired cook session", 1, true))
    local versions = assert(catalog.packages["sapphire:core_world"], "unknown dependency")
    local version = resolve(versions, locked)
    local p = assert(patch, "missing patch")
    local weights = table.clone(assert(catalog.loot[p.target], "unknown loot table"))
    checkTotal(weights)
    for _, op in p.changes do
        weights[op.key] = applyWeight(assert(weights[op.key], "unknown loot key"), op)
    end
    -- Rebuild the sampler only on the complete overlay. A zero total means no drop.
    checkTotal(weights)
    local ui = assert(hud, "missing UI")
    local slots = assert(catalog.templates[ui.target], "unknown HUD template")
    assert(slots.hp == "hp_ratio" and slots.name == "name_loc_id", "incompatible HUD slots")
    local theme = assert(catalog.themes[ui.spec.theme_token], "unknown theme")
    return table.freeze({pack = pack, dials = assert(dials, "missing dials"), version = version,
        weights = table.freeze(weights), layout = ui.spec, slots = table.freeze(table.clone(slots)), theme = theme}),
        patchCount, uiCount
end

local source = registry()
local output, patches, templates = cook(source)
assert(output.version == "0.2.10" and output.weights.silver_powder == 12 and output.weights.salt == 5, "wrong loot patch")
assert(output.theme == 12 and output.layout.size[1] == 240 and output.slots.name == "name_loc_id")
assert(output.dials.intimacy_presentation == "fade_to_black" and source.loot["core:loot/vault_chests"].silver_powder == 8)
local earlier = registry()
earlier.packages["sapphire:core_world"] = {"0.2.7", "0.2.1"}
local saved = cook(earlier)
assert(saved.version == "0.2.7" and cook(source, saved.version).version == "0.2.7")
local function reject(message: string, change: (Catalog) -> (), locked: string?)
    local bad = registry()
    change(bad)
    local loot = bad.loot["core:loot/vault_chests"]
    local oldWeight = if loot then loot.silver_powder else nil
    local ok, result = pcall(cook, bad, locked)
    assert(not ok and string.sub(tostring(result), -#message) == message, "expected " .. message)
    -- Late resolution failures cannot mutate the source or an earlier result.
    assert(output.weights.silver_powder == 12 and output.slots.hp == "hp_ratio")
    if loot then assert(loot.silver_powder == oldWeight) end
end
reject("unknown dependency", function(c) c.packages = {} end)
reject("incompatible dependency", function(c) c.packages["sapphire:core_world"] = {"0.1.9", "0.3.0", "0.2.8-rc"} end)
reject("unavailable locked dependency", function(c)
    c.packages["sapphire:core_world"] = {"0.2.10", "0.2.07", "0.2.7-rc", "0.2.1"}
end, saved.version)
reject("unavailable locked dependency", function(_c) end, "0.3.0")
reject("unknown loot table", function(c) c.loot = {} end)
reject("unknown loot key", function(c) c.loot["core:loot/vault_chests"] = {salt = 5} end)
reject("invalid patched weight", function(c) c.loot["core:loot/vault_chests"].silver_powder = 1.5e308 end)
reject("loot total overflow", function(c) c.loot["core:loot/vault_chests"].salt = 4294967285 end)
reject("unknown HUD template", function(c) c.templates = {} end)
reject("incompatible HUD slots", function(c) c.templates.hud_target.hp = "health" end)
reject("unknown theme", function(c) c.themes = {} end)
local half = lower({op = "ModifyWeightMul", key = "silver_powder", mul = 0.5})
local minus = lower({op = "ModifyWeightAdd", key = "silver_powder", add = -1})
assert(applyWeight(5, half) == 2 and applyWeight(7, half) == 4)
assert(applyWeight(applyWeight(5, minus), half) == 2 and applyWeight(applyWeight(5, half), minus) == 1)
assert(not pcall(applyWeight, 0, minus))
assert(not pcall(applyWeight, 3000000000, lower({op = "ModifyWeightMul", key = "silver_powder", mul = 1.5})))
print("pilot cook", patches, templates)
