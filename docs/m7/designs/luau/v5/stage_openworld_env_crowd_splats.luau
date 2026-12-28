--!strict
--@stage
--@grants sim_read, render, light, post, material, mesh, decal, vfx, events, platform

-- SapphireHostApi v5.8 Pillar-02 L5 Open-World Clipmap Splats, Crowds, Swarms & DRR/Waterline Showcase:
-- RenderCapFlag BitMask64 caps_fast(), Kuwahara v2, foliage/snow params, InteractSplat32 clipmap trails,
-- CrowdInstance32 impostor batch, SwarmInstanceData32 GPU ring, WindVolumeHandle lifecycle,
-- Stage.events.{waterline_changed, drr_tier_changed}, and zero-alloc *_fast() getters.

local CENTER_POS = vector.create(64.0, 4.0, 128.0)
local SWELL_DIR = vector.normalize(vector.create(0.85, 0.0, 0.52))
local WIND_AXIS = vector.create(4.0, 0.5, 2.5)
local WARM_RGB = vector.create(1.0, 0.86, 0.68)
local SPOT_DIR = vector.normalize(vector.create(0.0, -1.0, 0.25))
local DECAL_EXTENTS = vector.create(1.2, 0.4, 1.2)
local ID_QUAT: Quat = { x = 0, y = 0, z = 0, w = 1 }
local SPLAT_DIR_XZ = vector.normalize(vector.create(1.0, 0.0, 0.5))
local CROWD_TINT = Color.rgba(235, 240, 255, 255)

local splatBuf = buffer.create(16 * Stage.render.INTERACT_SPLAT_STRIDE)
local crowdBuf = buffer.create(32 * Stage.mesh.CROWD_INSTANCE_STRIDE)
local swarmInstBuf = buffer.create(32 * Stage.mesh.SWARM_INSTANCE_STRIDE)
local decalBuf = buffer.create(16 * 48)

local tier, _maxL, _maxD, _computeSlots, capMask = Stage.render.caps_fast()
if BitMask.contains(capMask, RenderCapFlag.KUWAHARA) then
    Stage.render.set_kuwahara_v2(tier == "DH" or tier == "DL", 4, 0.72, 6.0, 1)
end
Stage.render.set_foliage_params(if tier == "ML" then 1.5 else 0.0, 1.15, if tier == "ML" then 0.6 else 0.95)
Stage.render.set_snow_params(1.1, 0.12, 45.0)
Stage.light.set_ocean_state(3, SWELL_DIR, 1.35, 0.60, 0.42)

-- Module-init pool-safe Stage creations + WindVolumeHandle paired with thermal cleanup.
local windVol, _windErr = Stage.light.spawn_wind_volume(CENTER_POS, 28.0, WIND_AXIS, 1.5)
local ptLight, _ptErr = Stage.light.try_spawn_point(CENTER_POS, WARM_RGB, 1400.0, 18.0, false)
local spLight, _spErr = Stage.light.try_spawn_spot(CENTER_POS, SPOT_DIR, WARM_RGB, 2200.0, 24.0, 18.0, 42.0, tier ~= "ML")
local crowdBatch, _cbErr = Stage.mesh.try_create_instance_batch("mesh:citizen_lod2", 64, "mat:citizen_crowd")
local trailDecal, _decErr = Stage.decal.try_spawn("decal:mud_trail", CENTER_POS, ID_QUAT, DECAL_EXTENTS, nil)

Stage.events.when(Stage.events.waterline_changed, function(ev)
    if ev.state == "submerged" then
        Stage.light.set_ocean_state(4, SWELL_DIR, 1.85, 0.75, 0.58)
    elseif ev.state == "split_waterline" then
        Stage.light.set_ocean_state(2, SWELL_DIR, 0.90, 0.45, 0.30)
    else
        Stage.light.set_ocean_state(1, SWELL_DIR, 0.35, 0.20, 0.12)
    end
end)

Stage.events.when(Stage.events.drr_tier_changed, function(ev)
    local grassDensity = if ev.thermal_tier >= 2 or ev.render_scale < 0.7 then 0.50 else 0.95
    Stage.render.set_foliage_params(if ev.thermal_tier >= 2 then 1.25 else 0.0, 1.0, grassDensity)
end)

Stage.events.frame_render(function(ev: StageFrameRenderView)
    -- Zero-alloc sim mirror reads & fast telemetry getters (0 B per-frame GC).
    local _inInterior, _cellId, _shelter = Stage.sim_read.interior_state_fast()
    local _weather, weatherInt, _windV, _wShelter = Stage.sim_read.weather_env_fast()
    local player = Stage.sim_read.local_player()
    if player ~= nil then
        local _swMode, _swSub, submFrac, _swFlow = Stage.sim_read.swim_state_fast(player)
        local _t = submFrac
    end

    local _fl, _cap, _reduced, _dalton = Stage.post.strobe_budget_fast()
    local _rScale, _upMode, _thermTier, _gpuUs, _extPlugin = Stage.post.drr_stats_fast()
    local _actL, _capL, _shUsed, _shCap, _refused = Stage.light.cluster_stats_fast()
    local _decAct, _decCap, _decDrop = Stage.decal.stats_fast()

    -- Pack InteractSplat32 clipmap wakes, CrowdInstance32 impostors & SwarmInstanceData32 GPU ring.
    local pos = ev.camera_pos
    Stage.render.pack_interact_splat(splatBuf, 0, pos, 1.15, SPLAT_DIR_XZ, 0.85, 0.03125, 3)
    Stage.render.submit_interact_splats_batch(splatBuf, 1)

    Stage.mesh.pack_crowd_instance(crowdBuf, 0, CENTER_POS, 0.75, 1.0, 3, 0.25, CROWD_TINT, 1)
    Stage.mesh.set_impostor_crowd_buf("crowd:citizen", crowdBuf, 1)

    buffer.writef32(swarmInstBuf, 0, pos.x)
    buffer.writef32(swarmInstBuf, 4, pos.y + 4.0)
    buffer.writef32(swarmInstBuf, 8, pos.z)
    Stage.mesh.submit_swarm_buf("swarm:tempest_drakes", swarmInstBuf, 1)

    -- Respect 64-decal ML ceiling via batch count <= 16.
    if trailDecal ~= nil and ptLight ~= nil and spLight ~= nil and crowdBatch ~= nil and weatherInt >= 0.0 then
        Stage.decal.spawn_batch(decalBuf, 0)
    end
end)

Stage.events.when(Stage.events.display_changed, function(ev)
    if ev.thermal_tier >= 3 and windVol ~= nil then
        Stage.light.release_wind_volume(windVol)
        windVol = nil
    end
end)
