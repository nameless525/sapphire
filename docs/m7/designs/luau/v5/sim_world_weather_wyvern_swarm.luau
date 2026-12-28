--!strict
--@sim
--@grants world, mounts, fields, living, save, events, flow

-- SapphireHostApi v5.8 Pillar-02 L4 World Weather/Ocean/Wind, Wyvern Flight, Swarms & Impulses Showcase:
-- WaterSurfaceState contract (dry/liquid/frozen/unready), WaterWindSample32 batching, confirmed_only
-- World.set_weather & trigger_lightning, 390m flight stream hints, AeroFlightKernel controls,
-- SwarmHandle lifecycle + SwarmCmd32/SwarmState32 batching, SpellImpulseCmd64 & confirmed crater carve.

local STORM_ORIGIN = vector.create(128.0, 24.0, 256.0)
local UP_AXIS = vector.create(0.0, 1.0, 0.0)
local FLIGHT_FWD = vector.normalize(vector.create(0.8, 0.25, 0.55))

local state = Save.state_v2("p2_world_wyvern_swarm", 1, {
    active_swarm = nil :: SwarmHandle?,
    active_mount = nil :: Actor?,
})

local wwBuf = buffer.create(8 * World.WATER_WIND_SAMPLE_STRIDE)
local swarmHandleBuf = buffer.create(4 * 8)
local swarmStateBuf = buffer.create(4 * Mounts.SWARM_STATE_STRIDE)
local swarmCmdBuf = buffer.create(4 * Mounts.SWARM_CMD_STRIDE)
local impulseBuf = buffer.create(4 * Fields.SPELL_IMPULSE_CMD_STRIDE)
local carveBuf = buffer.create(8 * 16) -- SdfCarveCmd16: center xyz, radius_m

Rule.on(Events.World.beat, {
    confirmed_only = true,
}, function(_ev)
    -- 1. Safe water/wind/shelter queries distinguishing dry/frozen/unready from 0.0 m sea level.
    local waterState, waterY, _waterNrm, _waterFlow = World.sample_water_fast(STORM_ORIGIN.x, STORM_ORIGIN.z)
    local _windVel, gustMps, _turb = World.sample_wind_fast(STORM_ORIGIN)
    local _biomeId, shelter, _wetness, _tempC = World.sample_biome_shelter_fast(STORM_ORIGIN)
    local _inside, _icellId, _inShelter = World.interior_at_fast(STORM_ORIGIN)

    for i = 0, 3 do
        local off = i * World.WATER_WIND_SAMPLE_STRIDE
        buffer.writef32(wwBuf, off + 0, STORM_ORIGIN.x + i * 8.0)
        buffer.writef32(wwBuf, off + 4, STORM_ORIGIN.y)
        buffer.writef32(wwBuf, off + 8, STORM_ORIGIN.z)
    end
    local waterBatched = World.sample_water_batch(wwBuf, 4)
    local windBatched = World.sample_wind_batch(wwBuf, 4)
    World.set_counter("p2_water_wind_samples", waterBatched + windBatched)
    World.set_flag("p2_ocean_ready_liquid", waterState == "liquid" and waterY >= 0.0)

    -- Adjust D14 WL1 crowd pacing based on canopy/interior shelter & storm gusts.
    Living.set_crowd_density_bias(1, if shelter == "open_sky" and gustMps > 12.0 then 0.45 else 1.0)

    -- 2. Confirmed weather transition, lightning call, SpellImpulseCmd64 batch (<=16 ML) & crater carve (<=346 ML).
    World.set_weather("mana_storm", 0.85, 4.0)
    World.trigger_lightning(STORM_ORIGIN, 0.92, "wyvern_squall")

    Fields.pack_spell_impulse(impulseBuf, 0, STORM_ORIGIN, 14.0, UP_AXIS, 180.0, 95.0, 2, 12, 0)
    Fields.submit_spell_impulses_batch(impulseBuf, 1)

    buffer.writef32(carveBuf, 0, STORM_ORIGIN.x)
    buffer.writef32(carveBuf, 4, 0.0)
    buffer.writef32(carveBuf, 8, STORM_ORIGIN.z)
    buffer.writef32(carveBuf, 12, 3.2)
    Fields.carve_sdf_batch(carveBuf, 1)
end)

Rule.on(Events.World.lightning_strike, {
    confirmed_only = true,
}, function(ev)
    if state.active_swarm == nil then
        -- 256 fits the 300-boid MobileCompact cap, so every co-op peer spawns the same count.
        local swarm, swarmErr = Mounts.spawn_swarm("swarm:tempest_drakes", ev.pos, 256, nil)
        if swarm ~= nil and swarmErr == nil then
            state.active_swarm = swarm
        end
    end

    local swarm = state.active_swarm
    if swarm ~= nil then
        -- Clean SwarmCmd32 steering (bit 15 0x8000 SO6 override is forbidden by host & SAP071).
        Mounts.pack_swarm_cmd(swarmCmdBuf, 0, swarm, "orbit", ev.pos, nil, 18.0)
        Mounts.submit_swarm_cmds_batch(swarmCmdBuf, 1)
        buffer.copy(swarmHandleBuf, 0, swarmCmdBuf, 0, 8) -- SwarmCmd32 bytes 0..8 are the swarm handle
        local nSwarms = Mounts.read_swarms_batch(swarmHandleBuf, swarmStateBuf, 1)
        World.set_counter("p2_swarms_polled", nSwarms)
    end
end)

Rule.on(Events.Mounts.tame_complete, {}, function(ev)
    state.active_mount = ev.mount
    Mounts.bond_action_v2(ev.rider, ev.mount, "calm")
    Mounts.set_pet_stance(ev.rider, ev.mount, "heel", nil)

    local mountActor, _seat, stamina = Mounts.mount_state_fast(ev.rider)
    if mountActor ~= nil and stamina > 0.15 then
        World.set_flight_stream_hint(mountActor, 85.0, FLIGHT_FWD)
        if World.is_flight_corridor_ready(STORM_ORIGIN, FLIGHT_FWD, 2.0) then
            Mounts.set_flight_inputs(mountActor, 0.12, -0.08, 0.0, 0.78, false)
        end
        local _mode, airspeed, _aoa, _agl, stalled, _stamina = Mounts.flight_state_fast(mountActor)
        if not stalled and airspeed > 5.0 then
            local hp, _maxHp, broken = Mounts.anatomy_zone_fast(mountActor, 1)
            if not broken and hp > 10.0 then
                Mounts.damage_anatomy_zone(mountActor, 1, 5.0, ev.rider)
            end
        end
    end
end)

Rule.on(Events.Mounts.anatomy_broken, {}, function(ev)
    World.set_counter("p2_broken_anatomy_zone", ev.zone_id)
end)

Rule.on(Events.Mounts.swarm_event, {}, function(ev)
    if ev.alive_count == 0 or ev.kind == "retreat" then
        local swarm = state.active_swarm
        if swarm ~= nil then
            Mounts.despawn_swarm(swarm)
            state.active_swarm = nil
        end
    end
end)
