--!strict
--@sim
--@grants world, flow, social, economy, events

-- SapphireHostApi v5.5 SimKernelVM v1.1 Living-World District Kernel Showcase:
-- Preview proposed meals for hungry citizens who can afford bread. The interpreted
-- harness runs the callback. The native pilot recognizes this key and runs the
-- same predicate on its fixed scene. Only Social.submit_batch would apply the proposals.

export type CitizenHotLane = {
    read hunger_q8: number,
    read energy_q8: number,
    read mood_q15: number,
    read wealth_q16: number,
    read district_id: number,
    read entity_id: number,
}

export type DistrictUniforms = {
    tick_dt: number,
    bread_price_q16: number,
    tax_bps: number,
}

local citizensTable = Struct.bind_world_table("ws/citizens_hot") :: SoaTableView<CitizenHotLane>
local uniformsBuf = buffer.create(32)
local outCmdsBuf = buffer.create(64 * Social.LIVING_CMD_STRIDE)

-- @job(phase="pre_commit", chunk=64, max_cmds_per_chunk_mc=64, max_cmds_per_chunk_da=128, order="target", overflow="clamp_canonical", aot=true)
local DISTRICT_MORALE_KERNEL = Jobs.define("living/district_morale_step", {
    phase = "pre_commit",
    chunk = 64,
    max_cmds_per_chunk_mc = 64,
    max_cmds_per_chunk_da = 128,
    order = "target",
    overflow = "clamp_canonical",
    aot = true,
}, function(c: CitizenHotLane, u: DistrictUniforms, cmds)
    if c.hunger_q8 > 200 and c.wealth_q16 >= u.bread_price_q16 then
        cmds:emit(c.entity_id, Social.LW_OP_NEED_DELTA, -48, u.bread_price_q16, vector.zero, 0)
    end
end)

Rule.on(Events.World.beat, {
    confirmed_only = true,
}, function(_ev)
    local year, day, _hour, _min, _season, _tick = World.calendar_fast()
    buffer.writef32(uniformsBuf, 0, 1.0 / 60.0)
    buffer.writei32(uniformsBuf, 4, 655360)
    buffer.writeu32(uniformsBuf, 8, 800)
    buffer.writeu32(uniformsBuf, 12, day)

    local emitted, dispatchErr = Jobs.dispatch_living_batch(DISTRICT_MORALE_KERNEL, uniformsBuf, outCmdsBuf, 64)
    local headCount = citizensTable:len()
    World.set_counter("district_kernel_cmds", if dispatchErr then -1 else emitted)
    World.set_counter("district_hot_citizens", headCount)
    World.set_counter("district_kernel_year", year)
end)
