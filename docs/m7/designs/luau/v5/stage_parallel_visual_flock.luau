--!strict
--@stage
--@grants render, mesh, vfx, light, post, platform, events

-- SapphireHostApi v5.4 L5 Visual-Only Parallel Flock/VFX showcase (SC11):
-- Presentation-only StageSoaTable (dom=1, 0 B Pool 5 / 0 L4 mutation), Stage.jobs.define / Stage.jobs.enqueue
-- emitting closed 8-op StageCmd32 (mesh/vfx/light) with mandatory ST8 strobe clamp & G8 thermal scaling.

-- @struct(layout="soa64", align=16, domain="stage")
export type FlockBoid = {
    pos: vector,
    vel: vector,
    phase: number,
    color_id: number,
}

export type FlockUniforms = {
    dt_sec: number,
    allow_light_flash: boolean,
    max_chunks: number?,
}

local flockTable = Stage.jobs.table("visual_flock") :: StageSoaTableView<FlockBoid> -- L5 StageSoaArena (0 B Pool 5 / DeltaRingV4)
local stageCmdBuf = buffer.create(64 * Stage.jobs.STAGE_CMD_STRIDE)

-- @stage @job(phase="pre_extract", chunk=64, max_cmds_per_chunk_mc=32, max_cmds_per_chunk_da=64, aot=true)
local FLOCK_KERNEL = Stage.jobs.define("visual/step_flock", {
    phase = "pre_extract",
    chunk = 64,
    max_cmds_per_chunk_mc = 32,
    max_cmds_per_chunk_da = 64,
    aot = true,
}, function(b: FlockBoid, u: FlockUniforms, cmds)
    local nextPhase = b.phase + u.dt_sec * 1.5
    if nextPhase >= 1.0 then
        nextPhase -= 1.0
    end
    local swirl = vector.create(math.cos(nextPhase * 6.2831853), 0.25, math.sin(nextPhase * 6.2831853))
    b.vel = b.vel * 0.96 + swirl * (u.dt_sec * 6.0)
    b.pos = b.pos + b.vel * u.dt_sec
    b.phase = nextPhase

    -- Closed 8-op StageCmd32 emissions (+0 WebGPU PSOs, 0 L4 mutation):
    cmds:emit(Stage.jobs.STG_MESH_INSTANCE, b.color_id, b.pos, 0, 0, 0)
    if nextPhase > 0.85 then
        cmds:emit(Stage.jobs.STG_VFX_SPAWN_PARTICLE, b.color_id, b.pos, 1, 0, 0)
    end
    if u.allow_light_flash and nextPhase > 0.95 then
        cmds:emit(Stage.jobs.STG_LIGHT_UPDATE, b.color_id, b.pos, 1, 0, 1)
    end
end)

Stage.events.frame_render(function(ev: StageFrameRenderView)
    local tier = Stage.platform.thermal_tier()
    local maxChunks = if tier <= 1 then 128 else 32
    local allowLightFlash = Stage.post.strobe_budget().reduced_flashes_active == false

    Stage.jobs.enqueue(FLOCK_KERNEL, {
        dt_sec = ev.dt_sec,
        allow_light_flash = allowLightFlash,
        max_chunks = maxChunks,
    }, { boids = flockTable }, stageCmdBuf)

    -- Zero-GC hook-scoped L5 StructRef64 (LUTAG 9, dom=1, 0-based) readback:
    local lead = flockTable:at(0)
    if lead then
        Stage.render.set_meshlet_lod_bias(if tier <= 1 then 1.0 else 2.0, if lead.phase > 0.5 then 0.0 else 0.5)
    end
end)
