--!strict
type Projection = {read hp: "hp_ratio", read name: "name_loc_id"}
type StageApi = {read ui: {read bind_target: ("hud_target", Projection) -> ()}}
local function install(Stage: StageApi)
    -- <author>
end

local projection: Projection? = nil
local binds = 0
install({ui = {bind_target = function(target: "hud_target", fields: Projection)
    assert(target == "hud_target" and projection == nil)
    -- Structural typing alone permits extra keys. Validate the actual descriptor at bind.
    for key in next, fields :: {[unknown]: unknown} do
        assert(key == "hp" or key == "name", "unexpected HUD key " .. tostring(key))
    end
    assert(fields.hp == "hp_ratio" and fields.name == "name_loc_id", "incomplete HUD descriptor")
    projection = table.freeze(table.clone(fields))
    binds += 1
end}})

-- The descriptor reads a committed snapshot. Neither field can modify it.
type Snapshot = {read hp_ratio: number, read name_loc_id: number}
local draws = 0
local function draw(record: Snapshot?): (number?, number?)
    draws += 1
    if not record then return nil, nil end
    local p = assert(projection)
    assert(p.hp == "hp_ratio" and p.name == "name_loc_id")
    return record.hp_ratio, record.name_loc_id
end

local values: Snapshot = table.freeze({hp_ratio = 0.375, name_loc_id = 172})
for _ = 1, 120 do
    local hp, name = draw(values)
    assert(hp == 0.375 and name == 172)
end
local missingHp, missingName = draw(nil)
assert(missingHp == nil and missingName == nil)
local hp, name = draw(table.freeze({hp_ratio = 0, name_loc_id = 301}))
assert(hp == 0 and name == 301 and binds == 1)
print("pilot draws", draws)
