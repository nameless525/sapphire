--!strict
--@stage
--@grants render, material, light, mesh, decal, events, profiler, sim_read

-- SapphireHostApi v5.2 zero-alloc batched render push: MatParamCmd16, InstanceXform48,
-- DecalCmd48 & RenderGraph GPU profiler (1 host call per batch -> 0 B per-frame GC).
local MAX_MAT_CMDS = 256
local mat_buf = buffer.create(MAX_MAT_CMDS * 16)       -- MatParamCmd16 (4,096 B = 1 page)
local inst_buf = buffer.create(256 * 48)               -- InstanceXform48 (12,288 B)
local decal_buf = buffer.create(32 * 48)               -- DecalCmd48 (1,536 B, 1:1 with HI7 UBO)

local function write_mat_cmd(idx: number, handle: Entity | Actor, slot: number, param_id: number, val: number)
    local off = idx * 16
    Stage.render.pack_handle(mat_buf, off, handle)
    buffer.writeu16(mat_buf, off + 8, slot)
    buffer.writeu8(mat_buf, off + 10, param_id)
    buffer.writeu8(mat_buf, off + 11, 2)               -- bit1 = pbr_clamp (roughness >= 0.045)
    buffer.writef32(mat_buf, off + 12, val)
end

Stage.events.tick_receipts(function(ev: StageTickReceipts)
    write_mat_cmd(0, ev.target, 0, MaterialParam.EMISSIVE_R, 1.8)
    write_mat_cmd(1, ev.target, 0, MaterialParam.ROUGHNESS, 0.25)
    Stage.material.set_batch(mat_buf, 2)
    Stage.decal.spawn_batch(decal_buf, 0)
end)

Stage.events.frame_render(function(ev: StageFrameRenderView)
    if Stage.IS_DEV then
        Stage.profiler.scope_begin(42)
    end

    -- Animate 128 instanced arcane crystal pillars in 1 GPU instance push (0 tables).
    local t = ev.frame_index * ev.dt_sec
    for i = 0, 127 do
        local off = i * 48
        local x = (i % 16) * 4.0
        local z = math.floor(i / 16) * 4.0
        local y = math.sin(t * 2.0 + i * 0.25) * 0.35
        buffer.writef32(inst_buf, off + 0,  1.0); buffer.writef32(inst_buf, off + 12, x)
        buffer.writef32(inst_buf, off + 20, 1.0); buffer.writef32(inst_buf, off + 28, y)
        buffer.writef32(inst_buf, off + 40, 1.0); buffer.writef32(inst_buf, off + 44, z)
    end
    Stage.mesh.submit_instances_buf("mesh:sanctum/crystal_pillar", inst_buf, 128)

    if Stage.IS_DEV then
        local gpu_us, _passes, _trans_b, _saved_b, _dram_mb = Stage.profiler.render_graph_stats_fast()
        Stage.profiler.counter_id(42, gpu_us)
        Stage.profiler.assert_zero_allocs()
        Stage.profiler.scope_end(42)
    end
end)
