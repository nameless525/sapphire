--!strict
--@sim
--@grants sapphire.world, sapphire.entity, sapphire.actor, sapphire.physics, sapphire.combat, sapphire.query, sapphire.events, sapphire.coop, sapphire.flow

-- SapphireHostApi v5.3 AAA showcase: Character controller, zero-copy BatchView ECS buffer,
-- frozen 32 B RayReq32/RayHit32 Physics.raycast_batch, deterministic Timer.define & AnimCore v2 hitbox windows.
local CLEAVE_RAY_MASK = CollisionLayer.mask(CollisionLayer.WORLD_STATIC, CollisionLayer.DYNAMIC_PROP, CollisionLayer.CHARACTER)
local rayReqBuf = buffer.create(64) -- 2 x 32 B RayReq32
local rayOutBuf = buffer.create(64) -- 2 x 32 B RayHit32

Timer.define("dash_recover", function(actor, _payload)
    Character.set_mode(actor :: Actor, "walk")
    World.set_flag("dash_cooldown", false)
end)

Rule.on(Events.Coop.action_pressed, {
    where = function(ev)
        return ev.key == "parkour_dash"
    end,
    cooldown = 12,
}, function(ev)
    local actor = Coop.player_actor(ev.slot)
    if not actor or not Actor.is_alive(actor) then return end

    local ground = Character.ground_state(actor)
    if not ground.grounded and ground.coyote_ticks == 0 then
        local ledge = Character.mantle_probe(actor, 2.2)
        if ledge and ledge.hit then
            Character.set_mode(actor, "climb")
            World.add_counter("mantles_started", 1)
        end
        return
    end

    local fwd = Entity.forward(actor)
    Character.dash(actor, fwd, 6.0)
    World.set_flag("dash_cooldown", true)
    Timer.arm("dash_recover", actor, Ticks.sec(1), 0)
end)

Rule.on(Events.Actor.anim_window, {
    where = function(ev)
        return ev.window == "cleave_active" and ev.active == true
    end,
}, function(ev)
    local origin = Entity.pos(ev.actor)
    if not origin then return end

    -- Zero-copy BatchView ECS buffer read + fused AOE command (0 B fixed-step allocs).
    local view = Query.batch_view(origin, 5.0, { max_hits = 16, hostile_only = true })
    local n = view:count()
    if n == 0 then return end

    local lowHpCount = 0
    for i = 0, n - 1 do
        if buffer.readi32(view.hp_buf, i * 4) <= 50 then
            lowHpCount += 1
        end
    end

    -- Populate frozen 32 B RayReq32 buffer & read back canonical RayHit32 hits.
    local fwd = Entity.forward(ev.actor)
    Physics.pack_ray(rayReqBuf, 0, origin, fwd, 5.0, CLEAVE_RAY_MASK)
    Physics.pack_ray(rayReqBuf, 1, origin, vector.create(-fwd.z, fwd.y, fwd.x), 5.0, CLEAVE_RAY_MASK)

    local rayRows = Physics.raycast_batch(rayReqBuf, rayOutBuf, 2)
    local confirmedHits = 0
    for r = 0, rayRows - 1 do
        local ok, _hitEnt, distM = Physics.unpack_ray_hit(rayOutBuf, r)
        if ok and distM <= 5.0 then
            confirmedHits += 1
        end
    end

    Combat.aoe_apply_batch(view, view:to_mask64(), {
        amount = 35,
        kind = "physical",
        gauge = "poise",
        gauge_amount = 20,
    })
    Combat.apply_hitstop(ev.actor, 4)
    World.set_counter("batch_low_hp", lowHpCount)
    World.set_counter("batch_rays_hit", confirmedHits)
end)
