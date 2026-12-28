--!strict
--@sim
--@grants world, physics, combat, query, events, flow

-- SapphireHostApi v5.4 L4 Parallel Compute Jobs & Zero-GC Value Structs showcase:
-- 48 B SeekerState value struct (mirrors cook Define.value_struct), Hot-Near delta_stripe (<=64 rows)
-- + Far confirmed_only split, Jobs.define / Jobs.enqueue_s2, KernelMath.*,
-- deterministic 6-level reductions, SimCmd32 DamageCmd32 emission, and hook-scoped StructRef64 dot-syntax.

-- @struct(layout="soa64", align=16, rollback="delta_stripe")
export type SeekerState = {
    pos: vector,
    vel: vector,
    hp: number,
    armor: number,
    penetration: number,
    speed_limit: number,
    threat_acc: number,
    entity_id: number,
}

export type SeekerUniforms = {
    dt: number,
    target_pos: vector,
    hazard_pos: vector,
    hazard_radius: number,
    base_dmg: number,
}

local nearSeekers = Struct.table("seekers_near") :: SoaTableView<SeekerState> -- Hot-Near delta_stripe (<= 64 rows = 3,072 B <= 4,096 B)
local farSeekers = Struct.table("seekers_far") :: SoaTableView<SeekerState>   -- Far swarm confirmed_only (0 B DeltaRingV4 pressure)
local simCmdBuf = buffer.create(64 * Jobs.SIM_CMD_STRIDE)
local seekerUniforms: SeekerUniforms = {
    dt = 1.0 / 64.0,
    target_pos = vector.create(24.0, 4.0, -18.0),
    hazard_pos = vector.zero,
    hazard_radius = 80.0,
    base_dmg = 48.0,
}
local nearBindings = { seekers = nearSeekers }
local farBindings = { seekers = farSeekers }

-- @job(phase="post_physics", chunk=64, max_cmds_per_chunk_mc=64, max_cmds_per_chunk_da=128, order="target", overflow="clamp_canonical", aot=true)
local SEEKER_KERNEL = Jobs.define("combat/step_seekers", {
    phase = "post_physics",
    chunk = 64,
    max_cmds_per_chunk_mc = 64,
    max_cmds_per_chunk_da = 128,
    order = "target",
    overflow = "clamp_canonical",
    aot = true,
}, function(s: SeekerState, u: SeekerUniforms, cmds)
    local toTarget = u.target_pos - s.pos
    local dist = math.sqrt(vector.dot(toTarget, toTarget) + 0.0001220703125)
    local seek = (toTarget / dist) * 18.0

    local fromHaz = s.pos - u.hazard_pos
    local hDist = math.sqrt(vector.dot(fromHaz, fromHaz) + 0.0001220703125)
    local sep = vector.zero
    if hDist < 64.0 then
        sep = (fromHaz / hDist) * (2.5 * (64.0 - hDist))
    end

    local nextVel = (s.vel + (seek + sep) * u.dt) * 0.984375
    local invSpd = KernelMath.rcp_sqrt(vector.dot(nextVel, nextVel) + 0.0001220703125)
    local scale = math.min(1.0, s.speed_limit * invSpd)
    s.vel = nextVel * scale
    s.pos = s.pos + s.vel * u.dt

    local dmg = 0.0
    if hDist < u.hazard_radius then
        local falloff = math.max(0.0, 1.0 - hDist / u.hazard_radius)
        local effArmor = math.max(0.0, s.armor - s.penetration)
        local jitter = 0.95 + 0.10 * KernelMath.philox_unit_f32(1, s.entity_id, 0)
        dmg = falloff * u.base_dmg * (100.0 / (100.0 + effArmor)) * jitter
        s.hp = math.max(0.0, s.hp - dmg)
        s.armor = math.max(0.0, s.armor - dmg * 0.125)
    end

    s.threat_acc = math.min(10000.0, s.threat_acc * 0.96875 + dmg * 2.5)
    if dmg > 1.0 then
        cmds:emit(s.entity_id, Jobs.CMD_DAMAGE, dmg, s.hp, s.pos, 0)
    end
end)

Rule.on(Events.Physics.post_step, {}, function(_ev)
    Jobs.enqueue_s2(SEEKER_KERNEL, seekerUniforms, nearBindings, simCmdBuf)
    Jobs.enqueue_s2(SEEKER_KERNEL, seekerUniforms, farBindings, simCmdBuf)

    local totalHp = Jobs.reduce_sum_f32(SEEKER_KERNEL, 0)
    local exactThreat = Jobs.reduce_sum_exact_f32(SEEKER_KERNEL, 1)

    -- Zero-GC hook-scoped StructRef64 (LUTAG 9, dom=0, 0-based) dot-syntax inspection:
    local leader = nearSeekers:at(0)
    if leader and leader.hp > 0.0 then
        World.set_counter("leader_threat_q", KernelMath.trunc_sat_i32(leader.threat_acc * 256.0))
    end
    World.set_counter("swarm_total_threat_q", KernelMath.trunc_sat_i32(exactThreat * 256.0))
    World.set_flag("swarm_alive", totalHp > 0.0)
end)
