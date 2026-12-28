--!strict
--@sim
--@grants world, entity, actor, physics, vehicles, coop, events, flow, save

-- SapphireHostApi v5.3 vehicles, large-world f64 platforms, contraption joints & acrobatic traversal:
-- WheelContact32 telemetry readback, Vehicles.platform_pose_dvec3 (±50 km f64), Tier-1 traffic pin,
-- breakable spring-damper hinge drives, Voronoi destructibles, and D8 M6/M7 wall-run & web-swing.
local wheelBuf = buffer.create(4 * Physics.WHEEL_CONTACT_STRIDE) -- 4 x 32 B WheelContact32

local state = Save.state_v2("physics_vehicles_contraption", 2, {
    vehicle = nil :: Entity?,
    platform = nil :: Entity?,
    destructible = nil :: Entity?,
})

Rule.on(Events.Vehicles.vehicle_enter, {}, function(ev)
    state.vehicle = ev.vehicle
    Vehicles.set_traffic_tier_pin(ev.vehicle, true)
end)

Rule.on(Events.Vehicles.platform_board, {}, function(ev)
    state.platform = ev.platform
end)

Rule.on(Events.Physics.destructible_damaged, {}, function(ev)
    state.destructible = ev.entity
end)

Rule.on(Events.Coop.action_pressed, {
    where = function(ev)
        return ev.key == "vehicle_boost"
    end,
}, function(ev: { read key: string, read slot: PlayerSlotId, read charge: number? })
    local vehicle = state.vehicle
    if not vehicle then return end

    local boostAmt = Math.clamp(ev.charge or 0.85, 0.0, 1.0)
    Vehicles.set_wheeled_controls(vehicle, {
        throttle = 1.0,
        brake = 0.0,
        handbrake = 0.0,
        steer = 0.0,
        boost = boostAmt,
    })

    local valid, speedMps, rpm, gear, _turbo, grounded = Vehicles.drivetrain_state(vehicle)
    local wheelCount = Vehicles.wheel_contacts(vehicle, wheelBuf, 4)
    local skidding = 0
    for w = 0, wheelCount - 1 do
        local off = w * Physics.WHEEL_CONTACT_STRIDE
        local flags = buffer.readu16(wheelBuf, off + 30)
        if bit32.btest(flags, 2) then
            skidding += 1
        end
    end

    if valid and grounded and speedMps > 5.0 and rpm > 1000 and gear >= 1 then
        World.set_counter("vehicle_skid_wheels", skidding)
    end
end)

Rule.on(Events.Physics.post_step, {}, function(_ev)
    local platform = state.platform
    if not platform then return end
    local px, py, pz = Vehicles.platform_pose_dvec3(platform)
    if px and py and pz and Math.abs(px) > 10000.0 then
        World.set_flag("far_origin_platform_ok", true)
    end
end)

Rule.on(Events.Physics.joint_result, {
    key = "contraption_hinge",
}, function(ev: { read key: string, read outcome: string, read joint: JointHandle?, read tick: Ticks })
    if ev.outcome ~= "accepted" or not ev.joint then return end
    Physics.set_joint_drive(ev.joint, {
        freq_hz = 8.0,
        damping_ratio = 0.85,
        target_ang_vel = 6.0,
        max_torque_nm = 450.0,
    })
    Physics.set_joint_break_threshold(ev.joint, 12000.0, 2400.0)
    World.set_flag("contraption_motor_armed", true)
end)

Rule.on(Events.Vehicles.wheel_skid, {
    where = function(ev)
        return ev.slip_ratio >= 0.35
    end,
}, function(ev)
    World.add_counter("skid_events", 1)
    local target = state.destructible
    if target then
        Physics.damage_destructible(target, ev.pos, 850.0, 2.5)
    end
end)

Rule.on(Events.Coop.action_pressed, {
    where = function(ev)
        return ev.key == "web_swing"
    end,
}, function(ev)
    local actor = Coop.player_actor(ev.slot)
    if not actor or not Actor.is_alive(actor) then return end

    local onWall, wallNormal = Character.wall_state(actor)
    if onWall then
        Character.set_mode(actor, "wall_run")
        Character.swing_release(actor, wallNormal * 6.5)
        World.add_counter("wall_kick_releases", 1)
    else
        local pos = Entity.pos(actor)
        if not pos then return end
        Character.set_mode(actor, "swing")
        Character.swing_attach(actor, vector.create(pos.x, pos.y + 12.0, pos.z + 6.0), 10.0, 0.9)
        World.add_counter("swings_attached", 1)
    end
end)
