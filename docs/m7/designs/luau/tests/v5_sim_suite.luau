--!strict
-- End-to-end Luau 0.740 runtime suite for 14 SapphireHostApi v5 Sim showcases (0 `any` escapes).
-- Assembled with v5_harness.luau + live designs/luau/v5/{combat_boss,physics_grapple,ai_squad,
-- inventory_trade,dialogue_quest,coop_raid,anim_character_batch,physics_batch_sensors,
-- physics_vehicles_contraption,sim_jobs_seekers_struct,living_society_economy_batch,
-- living_kernel_vm_district,coop_save_liveops_telemetry,sim_pcg_wfc_settlement}.luau by test_m7_luau_v5.py.
-- sim_nav_tactical_ai_batch and sim_world_weather_wyvern_swarm run only in test_m7_luau_v5_native.py.

type SimHostObj = typeof(V5.createSimHost())
type SimEnv = typeof((V5.createSimHost()).env)

local function install_combat_boss(env: SimEnv)
    local Save, Rule, Events, Ai, Combat, World, Query, Entity =
        env.Save, env.Rule, env.Events, env.Ai, env.Combat, env.World, env.Query, env.Entity
    -- <starter:combat_boss>
end

local function install_physics_grapple(env: SimEnv)
    local Save, Rule, Events, Coop, Actor, Entity, Math, Physics, CollisionLayer, World, Timer, Ticks =
        env.Save, env.Rule, env.Events, env.Coop, env.Actor, env.Entity, env.Math, env.Physics, env.CollisionLayer, env.World, env.Timer, env.Ticks
    -- <starter:physics_grapple>
end

local function install_ai_squad(env: SimEnv)
    local Rule, Events, Stealth, Entity, Ai, Combat, Arcane, World, Ticks =
        env.Rule, env.Events, env.Stealth, env.Entity, env.Ai, env.Combat, env.Arcane, env.World, env.Ticks
    -- <starter:ai_squad>
end

local function install_inventory_trade(env: SimEnv)
    local Rule, Events, Inventory, Actor, Entity, Economy, Tx, Craft, World =
        env.Rule, env.Events, env.Inventory, env.Actor, env.Entity, env.Economy, env.Tx, env.Craft, env.World
    -- <starter:inventory_trade>
end

local function install_dialogue_quest(env: SimEnv)
    local Save, Rule, Events, Mounts, World, Social, Quest, Codex =
        env.Save, env.Rule, env.Events, env.Mounts, env.World, env.Social, env.Quest, env.Codex
    -- <starter:dialogue_quest>
end

local function install_coop_raid(env: SimEnv)
    local Rule, Events, Coop, Actor, Progression, World, Save =
        env.Rule, env.Events, env.Coop, env.Actor, env.Progression, env.World, env.Save
    -- <starter:coop_raid>
end

local function install_anim_character_batch(env: SimEnv)
    local Rule, Events, Coop, Actor, Entity, Character, Combat, Query, Physics, CollisionLayer, World, Timer, Ticks =
        env.Rule, env.Events, env.Coop, env.Actor, env.Entity, env.Character, env.Combat, env.Query, env.Physics, env.CollisionLayer, env.World, env.Timer, env.Ticks
    -- <starter:anim_character_batch>
end

local function install_physics_batch_sensors(env: SimEnv)
    local Rule, Events, World, Entity, Physics, Query, CollisionLayer =
        env.Rule, env.Events, env.World, env.Entity, env.Physics, env.Query, env.CollisionLayer
    -- <starter:physics_batch_sensors>
end

local function install_physics_vehicles_contraption(env: SimEnv)
    local Save, Rule, Events, World, Entity, Actor, Physics, Character, Vehicles, Coop, Math =
        env.Save, env.Rule, env.Events, env.World, env.Entity, env.Actor, env.Physics, env.Character, env.Vehicles, env.Coop, env.Math
    -- <starter:physics_vehicles_contraption>
end

local function install_sim_jobs_seekers_struct(env: SimEnv)
    local Rule, Events, World, Jobs, Struct, KernelMath =
        env.Rule, env.Events, env.World, env.Jobs, env.Struct, env.KernelMath
    -- <starter:sim_jobs_seekers_struct>
end

local function install_living_society_economy_batch(env: SimEnv)
    local Rule, Events, World, Social, Economy, Politics, Living, Fields, Query, Quest, Physics =
        env.Rule, env.Events, env.World, env.Social, env.Economy, env.Politics, env.Living, env.Fields, env.Query, env.Quest, env.Physics
    -- <starter:living_society_economy_batch>
end

local function install_living_kernel_vm_district(env: SimEnv)
    local Rule, Events, World, Struct, Jobs, Social =
        env.Rule, env.Events, env.World, env.Struct, env.Jobs, env.Social
    -- <starter:living_kernel_vm_district>
end

local function install_coop_save_liveops_telemetry(env: SimEnv)
    local Rule, Events, World, Coop, Save, LiveOps =
        env.Rule, env.Events, env.World, env.Coop, env.Save, env.LiveOps
    -- <starter:coop_save_liveops_telemetry>
end

local function install_sim_pcg_wfc_settlement(env: SimEnv)
    local Save, Rule, Events, World, KernelMath, Craft, Politics =
        env.Save, env.Rule, env.Events, env.World, env.KernelMath, env.Craft, env.Politics
    -- <starter:sim_pcg_wfc_settlement>
end

-- 1. combat_boss: Save.state_v2 v1->v2 migration, atomic rollback on move_denied, 8-target SoA AoE batch.
do
    local h: SimHostObj = V5.createSimHost({ savedV1 = { knell_boss = { phase = 1, charges = 5 } } })
    install_combat_boss(h.env)
    local saved = h.saved("knell_boss")
    assert(saved.ver == 2 and saved.data.surges == 5 and saved.data.phase == 1, "Save.state_v2 migration failed")

    local boss = h.spawnActor(1, V5.vec3(0, 0, 0), 500, "boss")
    local caster = h.spawnActor(2, V5.vec3(0, 0, 0), 200, "player")
    for i = 1, 8 do
        h.spawnActor(10 + i, V5.vec3(i * 0.5, 0, 1.0), 100, "hostile")
    end
    h.spawnActor(99, V5.vec3(50, 0, 50), 100, "hostile") -- out of radius

    -- Atomic rollback check: move_denied must roll back Ai.set_brain + World.add_counter + state.phase!
    h.setFaultOnMove(true)
    h.deliver(h.env.Events.Combat.phase, { actor = boss, phase = 1, health = 500 }, true)
    assert(h.rollbacks() == 1, "expected atomic rollback on move_denied")
    assert(#h.journal() == 0, "atomic rollback must discard Ai.set_brain")
    assert(h.env.World.counter("boss_phases_entered") == 0 and saved.data.phase == 1)

    -- Healthy phase shift commits cleanly.
    h.setFaultOnMove(false)
    h.deliver(h.env.Events.Combat.phase, { actor = boss, phase = 1, health = 500 }, true)
    assert(#h.journal() == 3, "expected Ai.set_brain + Combat.force_move + World.add_counter")
    assert(h.env.World.counter("boss_phases_entered") == 1 and saved.data.phase == 2)
    h.stepTicks(1)

    -- 8-target rift_surge uses 1 single Combat.aoe_damage_and_gauge batch call with BitMask64 = 0xFF!
    h.deliver(h.env.Events.Fields.field_reaction, { caster = caster, reaction = "rift_surge", origin = V5.vec3(0, 0, 0) }, true)
    assert(h.env.World.counter("last_surge_hits") == 8, "expected 8 targets in QueryBuffer64")
    assert(saved.data.surges == 13, "expected 5 migrated + 8 new surges")
    local batchCmd = h.journal()[1]
    assert(batchCmd.cmd == "Combat.aoe_damage_and_gauge" and batchCmd.args[1] == 8 and batchCmd.args[2] == 0xFF)
    -- Cooldown (30 ticks) suppresses immediate re-fire.
    h.deliver(h.env.Events.Fields.field_reaction, { caster = caster, reaction = "rift_surge", origin = V5.vec3(0, 0, 0) }, true)
    assert(saved.data.surges == 13, "cooldown must suppress second surge in same tick")
    assert(h.fixedStepAllocs() == 0, "combat_boss must incur 0 fixed-step allocs")
end

-- 2. physics_grapple (v5.3): CollisionLayer.mask capsule sweep, co-op-safe Save.state_v2 slots,
-- keyed Physics.request_joint -> joint_result (out-of-order settle), zero mutable upvalues & zero-alloc Timer.define/arm.
do
    local h = V5.createSimHost()
    install_physics_grapple(h.env)
    local p0 = h.spawnActor(1, V5.vec3(0, 1, 0), 100, "player")
    local p1 = h.spawnActor(2, V5.vec3(4, 1, 0), 100, "player")
    h.bindPlayer(0, p0, nil)
    h.bindPlayer(1, p1, nil)

    -- Player 0 casts at tick 0; step past cooldown so Player 1 also has an in-flight request before either settles!
    h.deliver(h.env.Events.Coop.action_pressed, { key = "grapple", slot = 0, charge = 0.5 }, true)
    assert(h.env.World.counter("grapple_casts") == 1)
    assert(h.env.World.flag("grapple_active") == false, "grapple_active waits for joint_result")
    assert(h.activeJointCount() == 0)

    h.stepTicks(15)
    h.deliver(h.env.Events.Coop.action_pressed, { key = "grapple", slot = 1, charge = 0.8 }, true)
    assert(h.env.World.counter("grapple_casts") == 2)

    -- Settle out of order (slot 1 first, then slot 0): proves zero pendingSlot race!
    local j1 = h.settleJoint("grapple_s1", true)
    local j0 = h.settleJoint("grapple_s0", true)
    assert(j0 ~= nil and j1 ~= nil)
    assert(h.env.World.flag("grapple_active") == true)
    assert(h.activeJointCount() == 2)
    local saved = h.saved("physics_grapple")
    assert(saved.ver == 2 and saved.data.s0 == j0 and saved.data.s1 == j1, "Save.state_v2 must store per-slot joints")
    assert(h.fixedStepAllocs() == 0, "Timer.define + Timer.arm must incur 0 closure allocs")

    -- Both armed at tick 15 for 120 ticks -> expire cleanly at tick 135!
    h.stepTicks(119)
    assert(h.activeJointCount() == 2 and h.env.World.flag("grapple_active") == true)
    h.stepTicks(1)
    assert(h.activeJointCount() == 0 and h.env.World.flag("grapple_active") == false)
    assert(saved.data.s0 == nil and saved.data.s1 == nil and saved.data.active_count == 0)
end

-- 3. ai_squad: per-tick coalescing, light_gem filtering, EQS flank + 6-arg Arcane.time_volume.
do
    local h = V5.createSimHost()
    install_ai_squad(h.env)
    local obs = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "hostile")
    local thief = h.spawnActor(2, V5.vec3(5, 0, 5), 100, "player")

    -- Hidden thief (light_gem < 0.35) does not trigger flank.
    h.setLightGem(thief, 0.2)
    h.deliver(h.env.Events.Stealth.anomaly_spotted, { observer = obs, subject = thief, pos = V5.vec3(5, 0, 5) }, true)
    assert(h.env.World.counter("squad_flanks") == 0)
    h.stepTicks(1)

    -- Visible thief spotted 5 times in one tick coalesces to exactly 1 flank order!
    h.setLightGem(thief, 0.8)
    for _ = 1, 5 do
        h.deliver(h.env.Events.Stealth.anomaly_spotted, { observer = obs, subject = thief, pos = V5.vec3(5, 0, 5) }, true)
    end
    assert(h.env.World.counter("squad_flanks") == 1, "coalesce='per_tick' must fire once per tick")
    h.stepTicks(1)
    h.deliver(h.env.Events.Stealth.anomaly_spotted, { observer = obs, subject = thief, pos = V5.vec3(5, 0, 5) }, true)
    assert(h.env.World.counter("squad_flanks") == 2)
end

-- 4. inventory_trade: Sim bit 31 Inventory, ObjectCore wear/residue, Tx.run rollback & recovery.
do
    local h = V5.createSimHost()
    install_inventory_trade(h.env)
    local buyer = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "player")
    local seller = h.spawnActor(2, V5.vec3(2, 0, 0), 100, "npc")
    h.addInventory(buyer, "silver_ingot", 4)
    h.bindCitizen(seller, 78)

    -- Worn catalyst (wear_q8 > 200) is rejected cleanly.
    local worn = h.makeObject(220, 0)
    h.deliver(h.env.Events.Economy.trade_closed, { buyer = buyer, seller = seller, catalyst = worn, market = 1 }, true)
    assert(h.env.World.counter("trade_rejected_wear") == 1 and h.env.Inventory.count(buyer, "silver_ingot") == 4)

    -- Injected failure inside Tx.run rolls back Inventory.remove + pending Craft.synthesize.
    local pristine = h.makeObject(12, 0)
    h.setFaultOnCmd("Economy.execute_trade")
    h.deliver(h.env.Events.Economy.trade_closed, { buyer = buyer, seller = seller, catalyst = pristine, market = 1 }, true)
    h.stepTicks(1)
    assert(h.env.World.counter("blades_forged") == 0, "a failed Tx.run must publish nothing")
    assert(h.env.Inventory.count(buyer, "silver_ingot") == 4, "Inventory.remove must roll back on Tx abort")
    assert(h.env.Inventory.equipment(buyer, "main_hand") == nil)

    -- Healthy trade succeeds: consumes 2 ingots; S3 commit emits Events.Craft.item_synthesized which adds & equips ObjectId!
    h.setFaultOnCmd(nil)
    h.deliver(h.env.Events.Economy.trade_closed, { buyer = buyer, seller = seller, catalyst = pristine, market = 1 }, true)
    assert(h.env.World.counter("blades_forged") == 1)
    assert(h.env.Inventory.count(buyer, "silver_ingot") == 2)
    assert(h.env.Inventory.equipment(buyer, "main_hand") == nil, "equip waits for post-commit item_synthesized")
    h.stepTicks(1)
    local eqBlade = h.env.Inventory.equipment(buyer, "main_hand")
    assert(eqBlade ~= nil, "Events.Craft.item_synthesized must equip crafted ObjectId")
    assert(h.env.Inventory.count(buyer, eqBlade) == 1)
end

-- 5. dialogue_quest: inline on_result saddle claim (checking res.operation) + S3 fact_result witness-gated quest advance.
do
    local h = V5.createSimHost()
    install_dialogue_quest(h.env)
    local rider = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "player")
    local mount = h.spawnActor(2, V5.vec3(1, 0, 0), 200, "mount")
    local speaker = h.bindCitizen(rider, 77)
    local quest = V5.makeHandle("QuestId", 1, 1)
    h.setActiveQuest(quest, true)

    -- Tame completes -> stages Mounts.mount; wrong operation or rejected claim leaves first_ride false.
    h.deliver(h.env.Events.Mounts.tame_complete, { rider = rider, mount = mount }, true)
    h.settleClaim("take_saddle", { key = "take_saddle", operation = "dismount", outcome = "accepted", current = true, seat = 1, rider = rider, mount = mount })
    assert(h.env.World.flag("first_ride") == false)
    h.settleClaim("take_saddle", { key = "take_saddle", operation = "mount", outcome = "rejected", current = false, seat = 1, rider = rider, mount = mount })
    assert(h.env.World.flag("first_ride") == false)

    -- Accepted mount claim with matching Mounts.mount_state sets first_ride = true!
    h.setMountState(rider, mount, 1)
    h.settleClaim("take_saddle", { key = "take_saddle", operation = "mount", outcome = "accepted", current = true, seat = 1, rider = rider, mount = mount })
    assert(h.env.World.flag("first_ride") == true)

    -- Unconfirmed dialogue tick is ignored by confirmed_only = true.
    h.deliver(h.env.Events.Narrative.dialogue_choice, { node = "harbor_oath", speaker = speaker, choice = "swear", quest = quest }, false)
    h.stepTicks(1)
    assert(h.saved("harbor_oath").data.witness_fact == nil)

    -- First confirmed oath stages record_fact; S3 commit emits Events.Social.fact_result which persists witness_fact!
    h.deliver(h.env.Events.Narrative.dialogue_choice, { node = "harbor_oath", speaker = speaker, choice = "swear", quest = quest }, true)
    assert(h.saved("harbor_oath").data.witness_fact == nil, "witness_fact persists post-commit via fact_result")
    h.stepTicks(1)
    assert(h.saved("harbor_oath").data.witness_fact ~= nil and h.env.World.flag("oath_verified") == false)
    -- A quest event before the second oath changes nothing for another objective.
    h.deliver(h.env.Events.Quest.objective_changed, { quest = quest, objective = "other", outcome = "progress", key = "harbor_oath" }, true)
    assert(h.env.World.flag("oath_verified") == false)
    -- The second confirmed oath commits `speak_oath` progress natively. Its objective_changed event authorizes the advance.
    h.deliver(h.env.Events.Narrative.dialogue_choice, { node = "harbor_oath", speaker = speaker, choice = "swear", quest = quest }, true)
    assert(h.env.World.flag("oath_verified") == false, "a dialogue event cannot advance a quest")
    h.deliver(h.env.Events.Quest.objective_changed, { quest = quest, objective = "speak_oath", outcome = "progress", key = "harbor_oath" }, true)
    assert(h.env.World.flag("oath_verified") == true and h.codexHas("harbor_charter"))
    assert(h.saved("harbor_oath").data.oaths_kept == 1)
end

-- 6. coop_raid: confirmed_only action, exact u48 resource pool (>2^32!), world rollback anchor, realm_hop, S3-safe RPC votes.
do
    local h = V5.createSimHost()
    install_coop_raid(h.env)
    local p0 = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "player")
    local p1 = h.spawnActor(2, V5.vec3(2, 0, 0), 100, "player")
    h.bindPlayer(0, p0, nil)
    h.bindPlayer(1, p1, nil)
    -- Test exact u48 arithmetic above 2^32 (5,000,000,000)!
    h.setPool(p0, "aether_essence", 5000000000)

    -- Unconfirmed predicted tick must be skipped.
    h.deliver(h.env.Events.Coop.action_pressed, { key = "raid_rally", slot = 0 }, false)
    assert(h.env.World.counter("raid_hops") == 0)

    -- Confirmed rally deducts 250 from u48 pool, creates world-scoped rollback anchor, and realm hops.
    h.deliver(h.env.Events.Coop.action_pressed, { key = "raid_rally", slot = 0 }, true)
    assert(h.env.Progression.resource_pool(p0, "aether_essence").current == 4999999750)
    assert(h.rollbackAnchorTick("raid_phase_gate") == 0, "world-scoped rollback anchor must record tick")
    assert(h.env.World.counter("raid_hops") == 1)

    -- Confirmed RPC votes from two different slots open the raid gate. A second vote from one slot does not count.
    h.deliver(h.env.Events.Coop.coop_action_rpc, { key = "rally_confirm", slot = 0 }, true)
    assert(h.env.World.flag("raid_gate_open") == false)
    h.stepTicks(1)
    h.deliver(h.env.Events.Coop.coop_action_rpc, { key = "rally_confirm", slot = 0 }, true)
    assert(h.env.World.flag("raid_gate_open") == false, "a repeated vote from one slot must not open the gate")
    h.deliver(h.env.Events.Coop.coop_action_rpc, { key = "rally_confirm", slot = 1 }, true)
    assert(h.env.World.flag("raid_gate_open") == true)
end

-- 7. anim_character_batch (v5.1 AAA): Character controller, BatchView ECS buffer, raycast_batch, Timer.define & anim_window.
do
    local h = V5.createSimHost()
    install_anim_character_batch(h.env)
    local hero = h.spawnActor(1, V5.vec3(0, 0, 0), 200, "player")
    h.bindPlayer(0, hero, nil)
    h.spawnActor(10, V5.vec3(1, 0, 0), 30, "hostile")
    h.spawnActor(11, V5.vec3(2, 0, 0), 45, "hostile")
    h.spawnActor(12, V5.vec3(3, 0, 0), 120, "hostile")

    -- Grounded dash + deterministic Timer.define recovery (0 fixed-step allocs).
    h.deliver(h.env.Events.Coop.action_pressed, { key = "parkour_dash", slot = 0 }, true)
    assert(h.charMode(hero) == "dash" and h.env.World.flag("dash_cooldown") == true)
    h.stepTicks(60)
    assert(h.charMode(hero) == "walk" and h.env.World.flag("dash_cooldown") == false)

    -- Airborne mantle probe switches mode to climb.
    h.setGrounded(hero, false)
    h.deliver(h.env.Events.Coop.action_pressed, { key = "parkour_dash", slot = 0 }, true)
    assert(h.charMode(hero) == "climb" and h.env.World.counter("mantles_started") == 1)

    -- AnimCore v2 anim_window -> BatchView buffer read + raycast_batch + Combat.aoe_apply_batch + hitstop.
    h.deliver(h.env.Events.Actor.anim_window, { actor = hero, window = "cleave_active", active = true, tick = 60 }, true)
    assert(h.env.World.counter("batch_low_hp") == 2, "BatchView buffer.readi32 must detect 2 low-HP hostiles")
    assert(h.env.World.counter("batch_rays_hit") == 2, "Physics.raycast_batch must return one row for each of the 2 rays")
    assert(h.fixedStepAllocs() == 0, "anim_character_batch must incur 0 fixed-step allocs")
end

-- 8. physics_batch_sensors (v5.3): RayReq32/RayHit32/PhysCmd32 2-FFI batching, filtered contact_enter, sensors & water sampling.
do
    local h = V5.createSimHost()
    install_physics_batch_sensors(h.env)
    h.setWaterLevel(2.0)
    local a1 = h.spawnActor(1, V5.vec3(1, 0.5, 0), 100, "hostile")
    local a2 = h.spawnActor(2, V5.vec3(2, 0.5, 0), 100, "hostile")
    local a3 = h.spawnActor(3, V5.vec3(3, 0.5, 0), 100, "hostile")

    -- post_step runs Query.batch -> pack_ray -> raycast_batch -> unpack_ray_hit -> pack_cmd -> submit_batch + sample_water.
    h.deliver(h.env.Events.Physics.post_step, { tick = 1, active_bodies = 3, contact_count = 0 }, true)
    assert(h.env.World.counter("batch_cmds_submitted") == 3, "expected 3 PhysCmd32 impulse commands submitted")
    assert(h.env.World.counter("water_submerged_probes") == 1, "expected sample_water submerged probe")

    -- Keyed body_result arms opt-in contact monitor + sensor volume.
    local crate = h.settleBody("hazard_crate", true)
    assert(crate ~= nil and h.env.World.flag("hazard_monitor_armed") == true)
    local sensor = h.settleSensor("hazard_sensor", true, { a1, a2 })
    assert(sensor ~= nil and h.env.World.counter("sensor_initial_occupants") == 2)

    -- Low-impulse resting contact (< 25 N*s) must be filtered out; heavy submerged contact (>= 25 N*s) triggers both counters!
    h.deliver(h.env.Events.Physics.contact_enter, {
        body_a = crate, body_b = a3, point = V5.vec3(1, 0.5, 0), normal = V5.vec3(0, 1, 0), impulse_ns = 10.0, mat_a = 1, mat_b = 1,
    }, true)
    assert(h.env.World.counter("heavy_contacts") == 0, "min_impulse_ns=25 must filter 10 N*s contact")

    h.deliver(h.env.Events.Physics.contact_enter, {
        body_a = crate, body_b = a3, point = V5.vec3(1, 0.5, 0), normal = V5.vec3(0, 1, 0), impulse_ns = 48.0, mat_a = 1, mat_b = 1,
    }, true)
    assert(h.env.World.counter("heavy_contacts") == 1 and h.env.World.counter("splash_contacts") == 1)
    assert(h.fixedStepAllocs() == 0, "physics_batch_sensors must incur 0 fixed-step allocs")
end

-- 9. physics_vehicles_contraption (v5.3): WheelContact32 telemetry, f64 platform_pose_dvec3, breakable hinge drive, destructible & wall/swing.
do
    local h = V5.createSimHost()
    install_physics_vehicles_contraption(h.env)
    local hero = h.spawnActor(1, V5.vec3(0, 2, 0), 100, "player")
    h.bindPlayer(0, hero, nil)

    local car = V5.makeHandle("Vehicle", 50, 1)
    h.setVehicleWheelFlags(car, 0, 1) -- IN_CONTACT
    h.setVehicleWheelFlags(car, 1, 1) -- IN_CONTACT
    h.setVehicleWheelFlags(car, 2, 3) -- IN_CONTACT | SKIDDING
    h.setVehicleWheelFlags(car, 3, 3) -- IN_CONTACT | SKIDDING

    -- Real Events.Vehicles.vehicle_enter stores vehicle in Save.state_v2 & pins Tier-1.
    h.deliver(h.env.Events.Vehicles.vehicle_enter, { actor = hero, vehicle = car, seat = 0 }, true)
    assert(h.isVehiclePinned(car) == true, "Vehicles.set_traffic_tier_pin must pin Tier-1")

    -- Real Events.Coop.action_pressed reads stored vehicle from Save.state_v2 + ev.charge.
    h.deliver(h.env.Events.Coop.action_pressed, { key = "vehicle_boost", slot = 0, charge = 0.85 }, true)
    assert(h.env.World.counter("vehicle_skid_wheels") == 2, "WheelContact32 must report 2 skidding rear wheels")

    -- Real Events.Vehicles.platform_board + Events.Physics.post_step checks exact f64 coordinates at +48.5 km.
    local bus = V5.makeHandle("MovingPlatform", 60, 1)
    h.setPlatformPose(bus, 48500.0625, 14.0, -31200.125)
    h.deliver(h.env.Events.Vehicles.platform_board, { actor = hero, platform = bus }, true)
    h.deliver(h.env.Events.Physics.post_step, { tick = 2, active_bodies = 4, contact_count = 4 }, true)
    assert(h.env.World.flag("far_origin_platform_ok") == true)

    -- Contraption hinge joint settlement configures spring-damper drive (target_ang_vel) + break threshold.
    h.settleJoint("contraption_hinge", true)
    assert(h.env.World.flag("contraption_motor_armed") == true)

    -- Tracked destructible via real Events.Physics.destructible_damaged; wheel_skid >= 0.35 triggers Voronoi damage.
    local pillar = V5.makeHandle("Entity", 88, 1)
    h.deliver(h.env.Events.Physics.destructible_damaged, {
        entity = pillar, pos = V5.vec3(4, 0, 4), impulse_ns = 120.0, remaining_integrity = 0.8, detached_mask = V5.makeMask64(1, 0),
    }, true)
    h.deliver(h.env.Events.Vehicles.wheel_skid, {
        vehicle = car, wheel_idx = 2, slip_ratio = 0.20, pos = V5.vec3(4, 0, 4), surface_mat = 3,
    }, true)
    assert(h.env.World.counter("skid_events") == 0, "slip_ratio >= 0.35 must filter 0.20 slip")
    h.deliver(h.env.Events.Vehicles.wheel_skid, {
        vehicle = car, wheel_idx = 2, slip_ratio = 0.55, pos = V5.vec3(4, 0, 4), surface_mat = 3,
    }, true)
    assert(h.env.World.counter("skid_events") == 1)

    -- D8 M6/M7 web-swing attach in midair, then wall-kick release when adjacent to wall.
    h.setWallState(hero, false)
    h.deliver(h.env.Events.Coop.action_pressed, { key = "web_swing", slot = 0 }, true)
    assert(h.charMode(hero) == "swing" and h.env.World.counter("swings_attached") == 1)

    h.setWallState(hero, true, V5.vec3(-1, 0, 0), 1)
    h.deliver(h.env.Events.Coop.action_pressed, { key = "web_swing", slot = 0 }, true)
    assert(h.charMode(hero) == "wall_run" and h.env.World.counter("wall_kick_releases") == 1)
    assert(h.fixedStepAllocs() == 0, "physics_vehicles_contraption must incur 0 fixed-step allocs")
end

-- 10. sim_jobs_seekers_struct (v5.4): L4 SeekerState 48 B value struct, Hot-Near delta_stripe + Far confirmed_only,
-- Jobs.define / Jobs.enqueue_s2, KernelMath.*, deterministic reductions, DamageCmd32 emission & hook-scoped StructRef64.
do
    local h = V5.createSimHost()
    install_sim_jobs_seekers_struct(h.env)

    local nearRows: { SeekerRow } = {}
    for i = 1, 8 do
        table.insert(nearRows, {
            pos = V5.vec3(i * 4.0, 2.0, 3.0),
            vel = V5.vec3(1.0, 0.0, -1.0),
            hp = 100.0,
            armor = 25.0,
            penetration = 10.0,
            speed_limit = 14.0,
            threat_acc = 0.0,
            entity_id = 1000 + i,
        })
    end
    local farRows: { SeekerRow } = {}
    for i = 1, 16 do
        table.insert(farRows, {
            pos = V5.vec3(10.0 + i * 2.0, 1.0, -5.0),
            vel = V5.vec3(0.5, 0.0, 0.5),
            hp = 80.0,
            armor = 15.0,
            penetration = 5.0,
            speed_limit = 12.0,
            threat_acc = 0.0,
            entity_id = 2000 + i,
        })
    end
    h.seedSeekerTable("seekers_near", nearRows)
    h.seedSeekerTable("seekers_far", farRows)

    h.deliver(h.env.Events.Physics.post_step, { tick = 1, active_bodies = 24, contact_count = 0 }, true)
    assert(h.env.World.flag("swarm_alive") == true, "reduction_f32 must confirm swarm alive")
    assert(h.env.World.counter("leader_threat_q") > 0, "hook-scoped StructRef64 leader.threat_acc must advance")
    assert(h.env.World.counter("swarm_total_threat_q") > 0, "reduction_i64 must aggregate quantized threat")
    assert(#h.emittedJobCmds() == 24, "expected 24 SimCmd32 DamageCmd32 emissions (8 near + 16 far)")
    assert(h.fixedStepAllocs() == 0, "sim_jobs_seekers_struct must incur 0 fixed-step allocs")
end

-- 11. living_society_economy_batch (v5.5): zero-alloc living-world wire buffers, keyed fact/quest results, confirmed_only time_skip_checked.
do
    local h = V5.createSimHost()
    install_living_society_economy_batch(h.env)
    local district = V5.makeHandle("DistrictId", 1, 1)
    local speaker = V5.makeHandle("CitizenId", 10, 1)
    local listener = V5.makeHandle("CitizenId", 11, 1)
    local rumorFact = V5.makeHandle("FactId", 77, 1)

    -- Real Events.Economy.price_shock (exact 5-field payload) drives district citizen/schedule/habitat/field/market/polity batch reads.
    h.deliver(h.env.Events.Economy.price_shock, {
        district_id = district,
        commodity_id = 1,
        old_price_q16 = 655360,
        new_price_q16 = 786432,
        delta_bps = 2000,
    }, true)
    assert(h.env.World.counter("lw_batch_citizens") == 4, "CitizenState48 batch must read 4 citizens")
    assert(h.env.World.counter("lw_batch_markets") == 4, "MarketRow32 batch must read 4 markets")
    assert(h.env.World.counter("lw_calendar_year") == 1)
    assert(h.env.World.counter("lw_tariff_bps") == 500)

    -- Events.Living.biosphere_shift gives the ZoneHandle for the HabitatRow32 read.
    h.deliver(h.env.Events.Living.biosphere_shift, {
        zone = V5.makeHandle("ZoneHandle", 3, 1), species_id = 1, biomass_q8 = 128, carrying_cap_q8 = 256, cause = "drought",
    }, true)
    assert(h.env.World.counter("lw_habitat_rows") == 1, "HabitatRow32 batch must read the shifted zone")

    -- Real Events.Social.rumor_spread (exact 5-field payload) drives dyadic axes, deontic law, LivingCmd32/TradeOrder32 batches, and keyed claims.
    h.deliver(h.env.Events.Social.rumor_spread, {
        fact = rumorFact,
        speaker = speaker,
        listener = listener,
        district_id = district,
        confidence_q15 = 24576,
    }, true)
    local cmds, orders = h.lwBatchStats()
    assert(cmds == 1 and orders == 1, "expected 1 LivingCmd32 + 1 TradeOrder32 submitted")

    -- S3 commit delivers keyed Events.Social.fact_result & Events.Quest.emergent_result!
    h.stepTicks(1)
    assert(h.env.World.flag("shock_fact_committed") == true, "fact_result must confirm shock fact")
    assert(h.env.World.flag("relief_quest_spawned") == true, "emergent_result must confirm relief quest")

    -- Confirmed weekly time skip advances calendar & delivers Events.World.time_skip_complete.
    h.deliver(h.env.Events.Coop.action_pressed, { key = "advance_market_week", slot = 0 }, false)
    h.stepTicks(1)
    assert(h.env.World.counter("skipped_days_total") == 0, "unconfirmed tick must not time-skip")
    h.deliver(h.env.Events.Coop.action_pressed, { key = "advance_market_week", slot = 0 }, true)
    h.stepTicks(1)
    assert(h.env.World.counter("skipped_days_total") == 7, "confirmed time_skip_checked must advance 7 days")
    assert(h.fixedStepAllocs() == 0, "living_society_economy_batch must incur 0 fixed-step allocs")
end

-- 12. living_kernel_vm_district (v5.5): Struct.bind_world_table + Jobs.dispatch_living_batch over CitizenHotRow SoA.
do
    local h = V5.createSimHost()
    install_living_kernel_vm_district(h.env)
    local rows: { CitizenHotRow } = {}
    for i = 1, 16 do
        table.insert(rows, {
            hunger_q8 = if i <= 6 then 220 else 120,
            energy_q8 = 180,
            mood_q15 = 10000,
            wealth_q16 = 900000,
            district_id = 1,
            entity_id = i,
        })
    end
    h.seedCitizenHotTable("ws/citizens_hot", rows)
    h.deliver(h.env.Events.World.beat, { tick = 1 }, true)
    assert(h.env.World.counter("district_hot_citizens") == 16, "expected 16 bound hot citizens")
    assert(h.env.World.counter("district_kernel_cmds") == 6, "expected 6 hungry citizens to emit LW_OP_NEED_DELTA")
    for index, cmd in h.emittedJobCmds() do
        assert(cmd.kind == h.env.Social.LW_OP_NEED_DELTA and cmd.target_id == index and cmd.v0 == -48 and cmd.v1 == 655360)
    end
    for i = 17, 81 do
        table.insert(rows, { hunger_q8 = 201, energy_q8 = 180, mood_q15 = 10000, wealth_q16 = 655360, district_id = 1, entity_id = i })
    end
    h.seedCitizenHotTable("ws/citizens_hot", rows)
    h.deliver(h.env.Events.World.beat, { tick = 2 }, true)
    assert(h.env.World.counter("district_kernel_cmds") == -1 and #h.emittedJobCmds() == 6, "overflow published a partial batch")
    assert(h.env.World.counter("district_kernel_year") == 1)
    assert(h.fixedStepAllocs() == 0, "living_kernel_vm_district must incur 0 fixed-step allocs")
end

-- 13. coop_save_liveops_telemetry (v5.6): predicted-tick peer reads, CoopPeerRow32, confirmed calendar vote/checkpoint, LiveOps.
do
    local h = V5.createSimHost()
    local p0 = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "player")
    local p1 = h.spawnActor(2, V5.vec3(2, 0, 0), 100, "player")
    h.bindPlayer(0, p0)
    h.bindPlayer(1, p1)
    install_coop_save_liveops_telemetry(h.env)

    -- The telemetry rule has no input barrier, so it also runs on a predicted tick.
    h.deliver(h.env.Events.World.beat, { tick = 1 }, false)
    assert(h.env.World.counter("coop_peer_count") == 2, "CoopPeerRow32 batch must read 2 active peers")
    assert(h.env.World.flag("coop_host_present") == true)
    assert(h.env.World.counter("liveops_rev") == 56)
    assert(h.env.World.flag("liveops_solstice_active") == true)
    assert(h.env.World.flag("liveops_patch_applied") == true)

    -- Confirmed calendar vote & checkpoint succeed only on a confirmed tick.
    h.stepTicks(1)
    h.deliver(h.env.Events.World.beat, { tick = 2 }, true)

    h.deliver(h.env.Events.Coop.action_pressed, { key = "request_solstice_skip", slot = 0 }, false)
    local activeUnconf = h.env.Coop.time_vote_state_fast()
    assert(activeUnconf == false, "predicted tick must not trigger confirmed_only calendar vote")

    h.deliver(h.env.Events.Coop.action_pressed, { key = "request_solstice_skip", slot = 0 }, true)
    local activeConf = h.env.Coop.time_vote_state_fast()
    assert(activeConf == true, "confirmed tick must start calendar vote")

    h.deliver(h.env.Events.Coop.calendar_vote_resolved, { vote_id = 1, passed = true, days_applied = 3 }, true)
    assert(h.env.World.counter("coop_votes_passed") == 1)
    assert(h.env.Save.kv_has("temp_vote_banner") == false, "confirmed kv_delete must clear temp_vote_banner")

    h.deliver(h.env.Events.Save.checkpoint_completed, { save_gen = 2, tick = 2, dirty_bytes = 4096 }, true)
    assert(h.env.World.counter("last_checkpoint_gen") == 2)
    h.deliver(h.env.Events.LiveOps.schedule_transition, { event_key = "ev:solstice_market", active = false, sim_day = 30 }, true)
    assert(h.env.World.flag("liveops_solstice_active") == false and h.env.World.counter("liveops_transition_day") == 30)
    assert(h.fixedStepAllocs() == 0, "coop_save_liveops_telemetry must incur 0 fixed-step allocs")
end

-- 14. sim_pcg_wfc_settlement (v5.7): pure-integer Q16.16 KernelMath.noise_*, NoiseTileReq32 batching, async WFC K_lead commit & confirmed settlement stamp.
do
    local h = V5.createSimHost()
    install_sim_pcg_wfc_settlement(h.env)
    local polity = V5.makeHandle("PolityId", 1, 1)

    -- Unconfirmed tick must NOT start WFC or mutate state.
    h.deliver(h.env.Events.Politics.law_enacted, {
        polity_id = polity, rule_id = 7, modality = "permitted" :: LawModality, statute = "charter:valley_fort",
    }, false)
    assert(h.env.World.counter("wfc_sessions_started") == 0, "predicted tick must not start confirmed WFC")

    -- Confirmed charter enactment fills noise tile & starts async WFC (lead_ticks = 4).
    h.deliver(h.env.Events.Politics.law_enacted, {
        polity_id = polity, rule_id = 7, modality = "permitted" :: LawModality, statute = "charter:valley_fort",
    }, true)
    assert(h.env.World.counter("pcg_noise_texels_written") == 256, "NoiseTileReq32 batch must fill one 16x16 tile")
    assert(h.env.World.counter("wfc_sessions_started") == 1, "Craft.solve_wfc must start session")
    assert(h.env.World.counter("wfc_cells_committed") == 0, "WFC cells must wait until commit_tick")

    -- Advance 4 ticks -> wfc_solve_ready fires at commit_tick=4 -> stamps settlement -> fires settlement_stamped on tick 5.
    h.stepTicks(4)
    assert(h.env.World.counter("wfc_cells_committed") == 64, "WfcCellOut16 must read 64 committed cells")
    assert(h.env.World.counter("wfc_commit_tick") == 4)
    h.stepTicks(1)
    assert(h.env.World.counter("settlement_buildings_stamped") == 12)
    assert(h.env.World.flag("valley_fort_stamped") == true)
    assert(h.fixedStepAllocs() == 0, "sim_pcg_wfc_settlement must incur 0 fixed-step allocs")
end

-- Harness contracts: the host rules that the showcases above rely on.
do
    -- Philox4x32-10 known answers (Random123) and the VM counter layout [tick_lo, tick_hi, entity_id, stream_id | draw_idx << 16].
    local a0, a1, a2, a3 = V5.philox4x32_10(0, 0, 0, 0, 0, 0)
    assert(a0 == 0x6627E8D5 and a1 == 0xE169C58D and a2 == 0xBC57AC4C and a3 == 0x9B00DBD8, "Philox zero vector")
    local m = 0xFFFFFFFF
    local b0, b1, b2, b3 = V5.philox4x32_10(m, m, m, m, m, m)
    assert(b0 == 0x408F276D and b1 == 0x41C83B0E and b2 == 0xA20BC7C6 and b3 == 0x6D5451FD, "Philox all-ones vector")

    local h = V5.createSimHost()
    local KM = h.env.KernelMath
    -- Golden vectors of the native, kernel and script key domains for world seed 0x5A99410E00005401.
    for _, v in {
        { ctr = { 1, 0, 7, 1 }, key = { 0x454E0030, 0x09D00C51 }, out = { 0xBEA9216C, 0xC5F634A5, 0x5618C2E2, 0xD91E2645 } },
        { ctr = { 1, 1, 7, 0x20003 }, key = { 0x454E0030, 0x09D00C50 }, out = { 0x4858A9B9, 0x666BE5F6, 0x029435A9, 0x06915893 } },
        { ctr = { 1, 0, 7, 1 }, key = { 0x564D0B30, 0x11DC1341 }, out = { 0x8210F659, 0x9C65B21B, 0xE3AACBA1, 0x0631B8AF } },
        { ctr = { 1, 0, 7, 0 }, key = { 0x00005401, 0x5A99410E }, out = { 0xFA3CA782, 0x6FE224AF, 0xCF7F4CD0, 0xEE604E9F } },
    } do
        local got = { V5.philox4x32_10(v.ctr[1], v.ctr[2], v.ctr[3], v.ctr[4], v.key[1], v.key[2]) }
        for lane = 1, 4 do assert(got[lane] == v.out[lane], "Philox golden vector") end
    end
    assert(KM.philox_u32(3, 7, 2) == (V5.philox4x32_10(0, 0, 7, 0x20003, 0x564D0B30, 0x11DC1341)), "imm32 = stream_id | draw_idx << 16")
    assert(KM.philox_u32(1, 7, 0) ~= KM.philox_u32(2, 7, 0), "two streams must give different numbers")
    assert(KM.philox_u32(1, 7, 0) ~= KM.philox_u32(0, 7, 1), "stream and draw must not share bits")
    local unit = KM.philox_unit_f32(1, 7, 0)
    assert(unit >= 0 and unit < 1 and unit * 16777216 % 1 == 0, "philox_unit_f32 has a 24-bit result in 0..1")
    assert(not pcall(KM.philox_u32, 65536, 0, 0) and not pcall(KM.philox_u32, 0, 0, 65536), "stream and draw are 0..65535")
    local atTick0 = KM.philox_u32(1, 7, 0)
    h.stepTicks(1)
    assert(KM.philox_u32(1, 7, 0) == 0x8210F659 and atTick0 ~= 0x8210F659, "kernel golden vector at tick 1; the counter holds the tick")
end

do
    -- Priority names and numbers: critical/early = 0, gameplay/normal = 1, flavor/late = 2. The options can be nil or empty.
    local h = V5.createSimHost()
    local order: { string } = {}
    local function add(priority: string | number)
        h.env.Rule.on(h.env.Events.World.beat, { priority = priority }, function(_ev) table.insert(order, tostring(priority)) end)
    end
    for _, priority in { "flavor", "late", 2, "gameplay", "normal", 1, "critical", "early", 0 } :: { string | number } do
        add(priority)
    end
    h.env.Rule.on(h.env.Events.World.beat, nil, function(_ev) table.insert(order, "nil_opts") end)
    h.env.Rule.on(h.env.Events.World.beat, {}, function(_ev) table.insert(order, "empty_opts") end)
    h.deliver(h.env.Events.World.beat, { tick = 1 }, true)
    assert(table.concat(order, " ") == "critical early 0 gameplay normal 1 nil_opts empty_opts flavor late 2", table.concat(order, " "))
    assert(not pcall(add, "urgent") and not pcall(add, 3), "an unknown priority must be rejected")
end

do
    -- Coop.is_confirmed_tick() is an input barrier: a predicted attempt is undone and never sees `false`.
    local h = V5.createSimHost()
    local Rule, Events, World, Coop = h.env.Rule, h.env.Events, h.env.World, h.env.Coop
    local seen: { boolean } = {}
    Rule.on(Events.World.beat, { coalesce = "per_tick" }, function(_ev)
        World.add_counter("before_barrier", 1)
        table.insert(seen, Coop.is_confirmed_tick())
        World.add_counter("after_barrier", 1)
    end)
    Rule.on(Events.World.beat, { atomic = false }, function(_ev)
        World.add_counter("plain_before", 1)
        table.insert(seen, Coop.is_confirmed_tick())
    end)
    Rule.on(Events.World.beat, { where = function(_ev: { read tick: Ticks }) return Coop.is_confirmed_tick() end }, function(_ev)
        World.add_counter("where_ran", 1)
    end)
    h.deliver(Events.World.beat, { tick = 1 }, false)
    assert(#seen == 0 and #h.journal() == 0, "no answer and no command may leave a predicted attempt")
    assert(World.counter("before_barrier") == 0 and World.counter("plain_before") == 0 and World.counter("where_ran") == 0)
    -- The retry in the same tick is not lost to coalescing.
    h.deliver(Events.World.beat, { tick = 1 }, true)
    assert(#seen == 2 and seen[1] == true and seen[2] == true)
    assert(World.counter("before_barrier") == 1 and World.counter("after_barrier") == 1)
    assert(World.counter("plain_before") == 1 and World.counter("where_ran") == 1)
end

do
    -- An undone attempt has no effect: not in a queue of later deliveries, a timer, a handle ID or other host state.
    local h = V5.createSimHost()
    local E = h.env
    local who = V5.makeHandle("CitizenId", 5, 1)
    local actor = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "player")
    local joint = E.Physics.create_joint("fixed", actor, actor, {})
    local got: { [string]: number } = {}
    local contracts: { Handle64 } = {}
    local function count(name: string) got[name] = (got[name] or 0) + 1 end
    E.Rule.on(E.Events.Economy.contract_result, {}, function(ev)
        count("contract")
        table.insert(contracts, ev.contract :: Handle64)
    end)
    E.Rule.on(E.Events.Social.fact_result, {}, function(_ev) count("fact") end)
    E.Rule.on(E.Events.Quest.emergent_result, {}, function(_ev) count("quest") end)
    E.Rule.on(E.Events.World.time_skip_complete, {}, function(_ev) count("skip") end)
    E.Rule.on(E.Events.Craft.wfc_solve_ready, {}, function(_ev) count("wfc") end)
    E.Rule.on(E.Events.Politics.settlement_stamped, {}, function(_ev) count("stamp") end)
    E.Rule.on(E.Events.Craft.item_synthesized, {}, function(_ev) count("craft") end)
    E.Rule.on(E.Events.Social.fact_learned, {}, function(_ev) count("learned") end)
    E.Timer.define("undo/arm", function(_target, _payload) count("armed") end)
    E.Timer.define("undo/kept", function(_target, _payload) count("kept_armed") end)
    assert(E.Timer.arm("undo/kept", actor, 1) == nil)
    local keptId = E.Timer.after(1, function() count("kept_after") end)
    local dayBefore = select(2, E.World.calendar_fast())

    local function stageAll()
        assert(E.Economy.post_contract(1, { amount = 5 }, "undo") == nil)
        assert(E.Social.request_record_fact(who, 1, who, 1, "undo") == nil)
        E.Social.record_fact(who, "undo")
        E.Craft.synthesize(actor, "undo")
        assert(E.Quest.spawn_emergent("undo", buffer.create(0), 0, "undo") == nil)
        assert(E.World.time_skip_checked(1) == nil)
        assert(E.Craft.solve_wfc("undo", 1, V5.vec3(1, 1, 1), 1) ~= nil)
        assert(E.Politics.stamp_modular_settlement(V5.makeHandle("PolityId", 1, 1), "undo", V5.vec3(0, 0, 0), 1) == nil)
        assert(E.Timer.arm("undo/arm", actor, 1) == nil)
        E.Timer.after(1, function() count("after") end)
    end
    local all = { "contract", "fact", "quest", "skip", "wfc", "stamp", "craft", "learned", "armed", "after" }

    -- 1. An aborted Tx.run. It also cancels two timers and a joint that existed before; they must stay.
    local err = E.Tx.run(function(tx)
        stageAll()
        E.Timer.cancel_key("undo/kept", actor)
        E.Timer.cancel(keptId)
        E.Physics.destroy_joint(joint)
        tx:check("invalid_arg")
    end)
    assert(err == "invalid_arg" and h.activeJointCount() == 1 and select(2, E.World.calendar_fast()) == dayBefore)
    h.stepTicks(2)
    for _, name in all do assert(got[name] == nil, "the aborted transaction delivered " .. name) end
    assert(got.kept_armed == 1 and got.kept_after == 1, "an undone cancel must not stop a timer")

    -- 2. An input barrier and one retry, in an atomic and in a plain rule: each effect happens once for each rule.
    for _, atomic in { true, false } do
        E.Rule.on(E.Events.World.beat, { atomic = atomic }, function(_ev)
            stageAll()
            E.Coop.is_confirmed_tick()
        end)
    end
    h.deliver(E.Events.World.beat, { tick = 3 }, false)
    h.deliver(E.Events.World.beat, { tick = 3 }, true)
    h.stepTicks(1)
    for _, name in all do assert(got[name] == 2, name .. " must arrive once for each rule") end
    assert(contracts[1].idx == 1 and contracts[2].idx == 2, "the retry gets the same IDs")
end

do
    -- Save.state_v2 accepts schema version 1.
    local h = V5.createSimHost()
    assert(h.env.Save.state_v2("contract_v1", 1, { n = 3 }).n == 3)
    assert(not pcall(function() return h.env.Save.state_v2("contract_v0", 0, {}) end), "schema version 0 must be rejected")

    -- A time skip reports ticks: one Sim day is 86,400 s at 60 ticks each second.
    local deltaTicks = 0
    h.env.Rule.on(h.env.Events.World.time_skip_complete, {}, function(ev) deltaTicks = ev.delta_ticks :: number end)
    assert(h.env.World.time_skip_checked(7) == nil)
    assert(h.env.World.time_skip_checked(3, ("fast" :: string) :: "bounded_days") == "invalid_arg", "unknown TimeSkipMode")
    assert(h.env.Coop.request_calendar_vote(3, "fast") == "invalid_arg", "unknown TimeSkipMode")
    h.stepTicks(1)
    assert(deltaTicks == 7 * 86400 * 60, "delta_ticks must count 60 Hz ticks")

    -- QuestBindRow16: one row for each role, each ordinal once, reserved fields zero.
    local rows = buffer.create(32)
    local who = V5.makeHandle("CitizenId", 5, 1)
    h.env.Physics.pack_handle(rows, 0, who)
    h.env.Physics.pack_handle(rows, 16, who)
    buffer.writeu16(rows, 24, 1)
    local spawn = h.env.Quest.spawn_emergent
    assert(spawn("two_roles", rows, 2, "claim") == nil)
    assert(spawn("two_roles", rows, 3, "claim") == "invalid_arg", "a buffer under bind_count * 16")
    assert(spawn("two_roles", buffer.create(65 * 16), 65, "claim") == "invalid_arg", "more than 64 rows")
    buffer.writeu16(rows, 24, 0)
    assert(spawn("two_roles", rows, 2, "claim") == "invalid_arg", "a repeated ordinal")
    buffer.writeu16(rows, 24, 1)
    buffer.writeu16(rows, 26, 1)
    assert(spawn("two_roles", rows, 2, "claim") == "invalid_arg", "a nonzero reserved field")
    assert(spawn("one_role", buffer.create(16), 1, "claim") == "invalid_arg", "a null entity")

    -- A field sample selects one to four of the channels 0..7; value slots without a channel are 0.
    local sampleBuf = buffer.create(32)
    for _, mask in { 0, 0x1F, 0x100 } do
        buffer.writeu32(sampleBuf, 12, mask)
        assert(not pcall(h.env.Fields.sample_batch, sampleBuf, 1), "an invalid channel mask must fail")
    end
    buffer.writeu32(sampleBuf, 12, 0b10010001)
    buffer.writef32(sampleBuf, 28, 7)
    assert(h.env.Fields.sample_batch(sampleBuf, 1) == 1 and buffer.readf32(sampleBuf, 28) == 0)
    -- A bad second row leaves the first row unchanged.
    local twoRows = buffer.create(64)
    buffer.writeu32(twoRows, 12, 1)
    buffer.writef32(twoRows, 28, 7)
    buffer.writeu32(twoRows, 32 + 12, 0x1F)
    assert(not pcall(h.env.Fields.sample_batch, twoRows, 2) and buffer.readf32(twoRows, 28) == 7, "a malformed request writes no row")

    -- A posted contract returns its ID in the keyed result event; without a key no event arrives.
    local contracts: { Handle64 } = {}
    h.env.Rule.on(h.env.Events.Economy.contract_result, { key = "wheat_deal" }, function(ev)
        table.insert(contracts, ev.contract :: Handle64)
    end)
    local Economy = h.env.Economy
    assert(Economy.post_contract(1, { amount = 5 }, "wheat_deal") == nil and #contracts == 0)
    assert(Economy.post_contract(1, { amount = 5 }) == nil and Economy.create_obligation(1, { amount = 5 }, "") == "invalid_arg")
    h.stepTicks(1)
    assert(#contracts == 1 and Economy.settle_debt(contracts[1], { amount = 5 }) == nil)
    assert(Economy.settle_debt(V5.makeHandle("ContractId", 99, 1), {}) == "stale_handle")

    -- Bound world rows are read-only inside a living kernel.
    h.seedCitizenHotTable("ws/citizens_hot", {
        { hunger_q8 = 1, energy_q8 = 1, mood_q15 = 5, wealth_q16 = 1, district_id = 1, entity_id = 1 },
    })
    local writer = h.env.Jobs.define("contract/writer", { max_cmds_per_chunk_mc = 1, max_cmds_per_chunk_da = 1 },
        function(c: CitizenHotRow, _u: DistrictJobUniforms, _cmds: SimCmdEmitter)
            -- Wrong type on purpose: strict mode refuses a write to a `read` field, so the test takes the field as writable.
            local writable = (c :: unknown) :: { mood_q15: number }
            writable.mood_q15 = 0
        end)
    assert(not pcall(h.env.Jobs.dispatch_living_batch, writer, buffer.create(16), buffer.create(32), 1), "a lane write must fail")
    local reader = h.env.Jobs.define("contract/reader", { max_cmds_per_chunk_mc = 64, max_cmds_per_chunk_da = 64 },
        function(_c: CitizenHotRow, _u: DistrictJobUniforms, _cmds: SimCmdEmitter) end)
    local ok, okErr = h.env.Jobs.dispatch_living_batch(reader, buffer.create(16), buffer.create(32), 1)
    local bad, badErr = h.env.Jobs.dispatch_living_batch(reader, buffer.create(16), buffer.create(31), 1)
    assert(ok == 0 and okErr == nil and bad == 0 and badErr == "invalid_arg")

    -- Collect complete proposals before publication, including the harness-only generation word.
    local pair = h.env.Jobs.define("contract/pair", { max_cmds_per_chunk_mc = 2, max_cmds_per_chunk_da = 2 },
        function(_c: CitizenHotRow, _u: DistrictJobUniforms, cmds: SimCmdEmitter)
            cmds:emit(3, 1, -48, 123, V5.vec3(0, 0, 0), 0)
            cmds:emit(1, 1, -48, 456, V5.vec3(0, 0, 0), 0)
        end)
    local dst, uniforms = buffer.create(96), buffer.create(16)
    buffer.fill(dst, 0, 0xBC)
    local marker, before = buffer.tostring(dst), #h.emittedJobCmds()
    local function refused(src: buffer, cap: number, reason: string)
        local n, err = h.env.Jobs.dispatch_living_batch(pair, src, dst, cap)
        assert(n == 0 and err == reason and buffer.tostring(dst) == marker and #h.emittedJobCmds() == before)
    end
    refused(dst, 2, "invalid_arg")
    refused(uniforms, 2.5, "invalid_arg")
    refused(uniforms, 1, "batch_overflow")
    h.setFaultOnCmd("Jobs.dispatch_living_batch")
    refused(uniforms, 2, "cmd_ring_full")
    h.setFaultOnCmd(nil)
    local n, err = h.env.Jobs.dispatch_living_batch(pair, uniforms, dst, 2)
    assert(n == 2 and err == nil and buffer.readu32(dst, 64) == 0xBCBCBCBC)
    for i = 0, 1 do
        local off = 32 * i
        assert(buffer.readu32(dst, off) == 1 and buffer.readu32(dst, off + 4) == 0)
        assert(buffer.readu32(dst, off + 8) == 1 + 2 * i and buffer.readu32(dst, off + 12) == 1)
        assert(buffer.readu32(dst, off + 16) == 0 and buffer.readu32(dst, off + 20) == 0)
        assert(buffer.readi32(dst, off + 24) == -48 and buffer.readi32(dst, off + 28) == (if i == 0 then 456 else 123))
    end
    assert(h.env.Social.submit_batch(dst, n) == nil)

    -- MobileCompact admits 32 chunks with a cap of 64 commands, not 33.
    local rowsFor = function(count: number): { CitizenHotRow }
        local out: { CitizenHotRow } = {}
        for i = 1, count do
            table.insert(out, { hunger_q8 = 1, energy_q8 = 1, mood_q15 = 5, wealth_q16 = 1, district_id = 1, entity_id = i })
        end
        return out
    end
    h.seedCitizenHotTable("ws/citizens_hot", rowsFor(32 * 64))
    assert((pcall(h.env.Jobs.dispatch_living_batch, reader, buffer.create(16), buffer.create(32), 1)))
    h.seedCitizenHotTable("ws/citizens_hot", rowsFor(32 * 64 + 1))
    assert(not pcall(h.env.Jobs.dispatch_living_batch, reader, buffer.create(16), buffer.create(32), 1), "SAP040 McCommandFootprint")
end

do
    -- ActorMask names slots 0..255 and is valid only in the hook that made it. to_mask64 stops at slot 63.
    local h = V5.createSimHost()
    local caster = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "player")
    for i = 2, 256 do
        h.spawnActor(i, V5.vec3(if i == 256 then 500 else 100, 0, 0), 100, "npc")
    end
    local Query, Arcane, beat = h.env.Query, h.env.Arcane, h.env.Events.World.beat
    local kept: ActorMask? = nil
    h.env.Rule.on(beat, {}, function(_ev)
        local far = Query.actors_near(V5.vec3(500, 0, 0), 1)
        assert(not pcall(far.to_mask64, far), "slot 255 does not fit in 64 bits")
        local mask = far:to_actor_mask()
        assert(far:count() == 1 and mask.words[8] == 0x80000000, "slot 255 is bit 31 of word 8")
        assert(Arcane.time_volume(caster, V5.vec3(0, 0, 0), 5, 0.5, mask, 60) == nil)
        local near = Query.actors_near(V5.vec3(0, 0, 0), 1)
        assert(V5.maskLo(near:to_mask64()) == 1)
        assert(Arcane.time_volume(caster, V5.vec3(0, 0, 0), 5, 0.5, near:to_mask64(), 60) == nil)
        kept = mask
    end)
    h.env.Rule.on(beat, {}, function(_ev)
        assert(not pcall(Arcane.time_volume, caster, V5.vec3(0, 0, 0), 5, 0.5, kept, 60), "a mask from another hook is stale")
        local near = Query.actors_near(V5.vec3(0, 0, 0), 1)
        for _ = 1, 8 do near:to_actor_mask() end
        assert(not pcall(near.to_actor_mask, near), "the ninth mask in one hook must fail")
        h.env.World.set_flag("mask_checked", true)
    end)
    h.deliver(beat, { tick = 1 }, true)
    assert(h.env.World.flag("mask_checked") == true)

    -- Timer and claim handlers are hooks of their own: a mask of a rule is stale there, and each one can make 8 masks.
    local hooks: { string } = {}
    local function checkOwnHook(name: string)
        assert(not pcall(Arcane.time_volume, caster, V5.vec3(0, 0, 0), 5, 0.5, kept, 60), "a mask of a rule is stale in a " .. name)
        local near = Query.actors_near(V5.vec3(0, 0, 0), 1)
        for _ = 1, 8 do near:to_actor_mask() end
        table.insert(hooks, name)
    end
    h.env.Timer.define("mask/armed", function(_target, _payload) checkOwnHook("named timer") end)
    h.env.Rule.on(h.env.Events.Mounts.tame_complete, {
        key = "mask_claim",
        on_result = function(_res) checkOwnHook("claim handler") end,
    }, function(_ev)
        kept = Query.actors_near(V5.vec3(0, 0, 0), 1):to_actor_mask()
        h.env.Timer.arm("mask/armed", caster, 1)
        h.env.Timer.after(1, function() checkOwnHook("closure timer") end)
    end)
    h.deliver(h.env.Events.Mounts.tame_complete, { rider = caster, mount = caster }, true)
    h.stepTicks(1)
    h.deliver(h.env.Events.Mounts.tame_complete, { rider = caster, mount = caster }, true)
    h.settleClaim("mask_claim", { key = "mask_claim", operation = "mount", outcome = "accepted", current = true, seat = 1 })
    assert(table.concat(hooks, ", ") == "named timer, closure timer, claim handler", table.concat(hooks, ", "))
end

-- Harness contract: a busy request key is refused until its result, a ray miss keeps its row, and a field value
-- outside the window is the canonical quiet NaN.
do
    local h = V5.createSimHost()
    local env = h.env
    local rider = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "player")
    local mount = h.spawnActor(2, V5.vec3(1, 0, 0), 200, "mount")
    local results: { string } = {}
    local function claim(seat: number, key: string)
        table.insert(results, tostring(env.Mounts.mount(rider, mount, seat, key)))
    end
    env.Rule.on(env.Events.Mounts.tame_complete, {}, function(_ev)
        claim(65535, "seat")
        claim(1, "seat")
        claim(65536, "other")
        claim(1.5, "other")
        claim(1, "")
    end)
    h.deliver(env.Events.Mounts.tame_complete, { rider = rider, mount = mount }, true)
    assert(table.concat(results, " ") == "nil cooldown invalid_arg invalid_arg invalid_arg", table.concat(results, " "))
    h.settleClaim("seat", { key = "seat", operation = "mount", outcome = "accepted", current = true, seat = 1 })
    table.clear(results)
    h.deliver(env.Events.Mounts.tame_complete, { rider = rider, mount = mount }, true)
    assert(results[1] == "nil", "the result frees the key")

    local req, out = buffer.create(96), buffer.create(96)
    buffer.writef32(req, 2 * 32 + 16, -4) -- only the last ray has a length
    assert(env.Physics.raycast_batch(req, out, 3) == 3, "one row for each ray")
    assert(buffer.readu32(out, 0) == 0 and buffer.readf32(out, 8) == -1 and buffer.readu16(out, 32 + 30) == 0)
    assert(buffer.readu32(out, 64) ~= 0 and buffer.readf32(out, 72) == 2.5 and buffer.readu16(out, 94) == 1)

    local row = buffer.create(32)
    buffer.writef32(row, 0, 1000)
    buffer.writeu32(row, 12, 0x21)
    assert(env.Fields.sample_batch(row, 1) == 1 and buffer.readu32(row, 12) == 0x21)
    assert(buffer.readu32(row, 16) == 0x7FC00000 and buffer.readu32(row, 20) == 0x7FC00000 and buffer.readu32(row, 24) == 0)
end

-- Harness contract: a LivingCmd32 batch takes only the ops of its domain, as in the host kernel.
do
    local env = V5.createSimHost({}).env
    local cmds = buffer.create(64)
    for off = 0, 32, 32 do -- the subject is row 1, generation 1
        buffer.writeu32(cmds, off + 8, 1)
        buffer.writeu32(cmds, off + 12, 1)
    end
    local function check(submit: (buffer, number) -> string?, op: number, otherOp: number)
        local function second(value: number): string?
            buffer.writeu16(cmds, 32, value)
            return submit(cmds, 2)
        end
        buffer.writeu16(cmds, 0, op)
        assert(second(op) == nil and second(0x8000) == "so6_denied")
        assert(second(0) == "invalid_arg" and second(otherOp) == "invalid_arg")
        buffer.writeu16(cmds, 34, 1)
        assert(second(op) == "invalid_arg", "flags are 0")
        buffer.writeu16(cmds, 34, 0)
        buffer.writeu32(cmds, 44, 0)
        assert(second(op) == "invalid_arg", "a null subject")
        buffer.writeu32(cmds, 44, 1)
        assert(second(op) == nil)
    end
    check(env.Social.submit_batch, 1, 5)
    check(env.Living.submit_batch, 4, 1)
    check(env.Politics.submit_batch, 5, 8)
    check(env.Fields.inject_batch, 7, 4)
    check(env.Economy.submit_batch, 8, 7)

    -- A batch has 512 commands at most.
    local many = buffer.create(513 * 32)
    for i = 0, 512 do
        buffer.writeu16(many, i * 32, 8)
        buffer.writeu32(many, i * 32 + 12, 1)
    end
    assert(env.Economy.submit_batch(many, 512) == nil and env.Economy.submit_batch(many, 513) == "batch_overflow")

    -- Both FIELD_INJECT deltas must be finite, in every command.
    buffer.writeu16(cmds, 0, 7)
    buffer.writeu16(cmds, 32, 7)
    for offset = 32 + 24, 32 + 28, 4 do
        for _, bad in { 0 / 0, math.huge, -math.huge } do
            buffer.writef32(cmds, offset, bad)
            assert(env.Fields.inject_batch(cmds, 2) == "invalid_arg")
        end
        buffer.writef32(cmds, offset, -1.5)
        assert(env.Fields.inject_batch(cmds, 2) == nil)
    end
end

print("v5_sim_suite OK", 14)
