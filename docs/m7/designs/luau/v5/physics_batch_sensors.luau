--!strict
--@sim
--@grants world, entity, physics, query, events, flow

-- SapphireHostApi v5.3 zero-alloc batched physics & filtered sensors showcase:
-- 256-slot RayReq32/RayHit32/PhysCmd32 pre-allocated buffers (2 FFI crossings/tick),
-- CollisionLayer BitMask64, opt-in contact monitors, trigger sensors & D8 M12 water sampling.
local RAY_MASK = CollisionLayer.mask(
    CollisionLayer.WORLD_STATIC,
    CollisionLayer.DYNAMIC_PROP,
    CollisionLayer.CHARACTER,
    CollisionLayer.WATER
)
local CONTACT_MASK = CollisionLayer.mask(
    CollisionLayer.DYNAMIC_PROP,
    CollisionLayer.VEHICLE,
    CollisionLayer.DESTRUCTIBLE
)
local SENSOR_MASK = CollisionLayer.mask(
    CollisionLayer.CHARACTER,
    CollisionLayer.PLAYER,
    CollisionLayer.DYNAMIC_PROP
)

local MAX_BATCH = 256
local rayReqBuf = buffer.create(MAX_BATCH * Physics.RAY_REQ_STRIDE)
local rayHitBuf = buffer.create(MAX_BATCH * Physics.RAY_HIT_STRIDE)
local physCmdBuf = buffer.create(MAX_BATCH * Physics.PHYS_CMD_STRIDE)

Rule.on(Events.Physics.post_step, {}, function(_ev)
    local bv = Query.batch({ origin = vector.zero, radius_m = 60.0, max_hits = MAX_BATCH })
    local n = bv:count()
    if n == 0 then return end

    for i = 0, n - 1 do
        local px = buffer.readf32(bv.pos_x_buf, i * 4)
        local py = buffer.readf32(bv.pos_y_buf, i * 4)
        local pz = buffer.readf32(bv.pos_z_buf, i * 4)
        Physics.pack_ray(rayReqBuf, i, vector.create(px, py + 1.5, pz), vector.create(0, -1, 0), 12.0, RAY_MASK)
    end

    -- 1 FFI crossing for up to 256 3D raycasts (RayReq32 -> RayHit32).
    local rowCount = Physics.raycast_batch(rayReqBuf, rayHitBuf, n)
    local cmdCount = 0
    for i = 0, rowCount - 1 do
        local ok, target, distM, normal = Physics.unpack_ray_hit(rayHitBuf, i)
        if ok and target and distM < 4.0 then
            Physics.pack_cmd(physCmdBuf, cmdCount, Physics.CMD_IMPULSE, target, normal * 120.0, 0, 1)
            cmdCount += 1
        end
    end

    -- 1 FFI crossing for all rigidbody impulse commands (PhysCmd32).
    if cmdCount > 0 then
        Physics.submit_batch(physCmdBuf, cmdCount)
    end
    World.set_counter("batch_cmds_submitted", cmdCount)

    local probePos = bv:pos_at(1)
    local inWater, _surfY, _waterNrm, _flowVel, depthM = Physics.sample_water(probePos)
    if inWater and depthM > 0.25 then
        World.add_counter("water_submerged_probes", 1)
    end
end)

Rule.on(Events.Physics.body_result, {
    key = "hazard_crate",
}, function(ev: { read key: string, read outcome: string, read body: RigidBody?, read tick: Ticks })
    if ev.outcome ~= "accepted" or not ev.body then return end
    local bodyPos = Entity.pos(ev.body)
    if not bodyPos then return end
    Physics.set_contact_monitor(ev.body, true, 25.0, CONTACT_MASK)
    Physics.request_sensor({
        shape = { kind = "sphere", radius_m = 4.5 },
        pos = bodyPos,
        layer_mask = SENSOR_MASK,
        tag = "hazard_zone",
    }, "hazard_sensor")
    World.set_flag("hazard_monitor_armed", true)
end)

Rule.on(Events.Physics.sensor_result, {
    key = "hazard_sensor",
}, function(ev: { read key: string, read outcome: string, read sensor: SensorVolume?, read tick: Ticks })
    if ev.outcome ~= "accepted" or not ev.sensor then return end
    local occ = Physics.sensor_occupants(ev.sensor, SENSOR_MASK)
    World.set_counter("sensor_initial_occupants", occ:count())
end)

Rule.on(Events.Physics.contact_enter, {
    where = function(ev)
        return ev.impulse_ns >= 25.0
    end,
}, function(ev)
    World.add_counter("heavy_contacts", 1)
    local inWater, _surfY, _waterNrm, _flowVel, depthM = Physics.sample_water(ev.point)
    if inWater and depthM > 0.1 then
        World.add_counter("splash_contacts", 1)
    end
end)
