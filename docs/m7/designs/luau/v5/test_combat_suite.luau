--!strict
--@test
--@grants sapphire.world, sapphire.actor, sapphire.combat, sapphire.social, sapphire.events, sapphire.test, sapphire.stealth

-- Deterministic v5.1 test case: RuleIr lowering, SoA cycle budget, mobile budget, SO6 & real zero-alloc proof.
Test.case("knell_and_so6_contract", function(t)
    local boss = t:actor("core:knell_colossus")
    t:mock_event(Events.Combat.phase, {
        actor = boss,
        phase = 1,
        health = 500,
    })
    t:step_ticks(1)

    t:assert_rule_ir_lowered("knell_phase_shift")
    t:assert_near(World.counter("boss_phases_entered"), 1, 0)
    t:assert_table_eq(t:last_commands(), { "Ai.set_brain", "Combat.force_move", "World.add_counter" })
    t:bench_cycles("knell_phase_shift", 400)
    t:assert_mobile_budget({ max_us = 180, max_allocs = 0, tier = "ML" })

    local npc = t:npc("aria_verified_adult")
    local npcActor = assert(Social.actor(npc))
    t:assert_eq(Actor.citizen(npcActor), npc)
    t:assert_eq(Stealth.incapacitate(npcActor, "unconscious", Ticks.min(2)), nil)
    t:step_ticks(1)

    local player = t:player_citizen(0)
    t:assert_so6_rejected(Social.propose_offer_sheet(player, npc, "marital_union"))

    t:stage_step_frame()
    t:assert_stage_sim_invariant()
    t:assert_zero_fixed_step_allocs()
end)
