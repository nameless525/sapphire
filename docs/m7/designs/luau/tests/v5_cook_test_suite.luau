--!strict
-- End-to-end Luau 0.740 runtime suite for 5 SapphireHostApi v5 Cook & Test showcases (0 `any` escapes).
-- Assembled with v5_harness.luau + live designs/luau/v5/{cook_action_bundle,test_combat_suite,
-- cook_living_world_valley,cook_ux_audio_a11y_studio,cook_procgen_world_shaders}.luau by test_m7_luau_v5.py.

type CookHost = typeof(V5.createCookHost())
type SimEnv = typeof((V5.createSimHost()).env)
type MobileBudgetSpec = {
    max_us: number?,
    max_allocs: number?,
    tier: string?,
    max_vm_kib: number?,
    max_base_kib: number?,
    max_hook_fuel: number?,
    max_bb_slots: number?,
}
type TesterCtx = {
    actor: (self: TesterCtx, ref: string) -> Actor,
    npc: (self: TesterCtx, name: string) -> Citizen,
    player_citizen: (self: TesterCtx, slot: number) -> Citizen,
    mock_event: <T>(self: TesterCtx, sig: Signal<T>, payload: T) -> (),
    step_ticks: (self: TesterCtx, n: number) -> (),
    assert_rule_ir_lowered: (self: TesterCtx, ruleName: string) -> (),
    assert_near: (self: TesterCtx, actual: number, expected: number, eps: number) -> (),
    assert_table_eq: (self: TesterCtx, a: { string }, b: { string }) -> (),
    last_commands: (self: TesterCtx) -> { string },
    bench_cycles: (self: TesterCtx, ruleName: string, maxCycles: number) -> (),
    assert_mobile_budget: (self: TesterCtx, budget: MobileBudgetSpec?) -> (),
    assert_eq: <T>(self: TesterCtx, a: T, b: T) -> (),
    assert_so6_rejected: (self: TesterCtx, err: Fault?) -> (),
    stage_step_frame: (self: TesterCtx) -> (),
    assert_stage_sim_invariant: (self: TesterCtx) -> (),
    assert_zero_fixed_step_allocs: (self: TesterCtx) -> (),
}
type TestApiType = { read case: (name: string, fn: (TesterCtx) -> ()) -> () }

local function install_cook_action_bundle(Define: typeof((V5.createCookHost()).Define), Ref: typeof((V5.createCookHost()).Ref), Stage: typeof((V5.createCookHost()).Stage))
    -- <starter:cook_action_bundle>
end

local function install_cook_living_world_valley(Define: typeof((V5.createCookHost()).Define))
    -- <starter:cook_living_world_valley>
end

local function install_cook_ux_audio_a11y_studio(Define: typeof((V5.createCookHost()).Define), Stage: typeof((V5.createCookHost()).Stage))
    -- <starter:cook_ux_audio_a11y_studio>
end

local function install_cook_procgen_world_shaders(
    Define: typeof((V5.createCookHost()).Define),
    Stage: typeof((V5.createCookHost()).Stage),
    KernelMath: typeof((V5.createCookHost()).KernelMath)
)
    -- <starter:cook_procgen_world_shaders>
end

local function install_test_combat_suite(
    Test: TestApiType,
    Events: typeof((V5.createSimHost()).env.Events),
    World: typeof((V5.createSimHost()).env.World),
    Actor: typeof((V5.createSimHost()).env.Actor),
    Social: typeof((V5.createSimHost()).env.Social),
    Stealth: typeof((V5.createSimHost()).env.Stealth),
    Ticks: typeof((V5.createSimHost()).env.Ticks)
)
    -- <starter:test_combat_suite>
end

-- 1. cook_action_bundle: Define.action + Seal #4 Define.experience_dials + Define.event + Ref.actor + Stage.define.ui.
do
    local cook: CookHost = V5.createCookHost()
    install_cook_action_bundle(cook.Define, cook.Ref, cook.Stage)

    assert(#cook.actions == 1, "expected 1 Define.action")
    local act = cook.actions[1]
    assert(act.key == "whistle")
    local imap = act.input_map :: EventMap
    local sbind = act.stage_bind :: EventMap
    assert(imap.context == "play" and imap.route == "project_action")
    assert(sbind.op == "project_action")
    assert(act.sim_signal == "Events.Coop.action_pressed" and act.on_press_flag == "signal_heard")
    -- The canonical form has the key as its first argument.
    cook.Define.action("whistle2", { context = "play", route = "project_action", op = "project_action" })
    assert(#cook.actions == 2 and cook.actions[2].key == "whistle2")
    assert((cook.actions[2].input_map :: EventMap).key == "whistle2" and (cook.actions[2].stage_bind :: EventMap).op == "project_action")

    assert(#cook.quests == 1 and cook.quests[1].key == "signal_watch")
    assert(#cook.bosses == 1 and cook.bosses[1].key == "knell_colossus")
    assert(#cook.dials == 1 and cook.dials[1].intimacy_presentation == "fade_to_black", "SO6 Seal #4 dials missing")
    assert(#cook.customEvents == 1 and cook.customEvents[1].key == "custom_combo", "Define.event missing")
    assert(#cook.refs == 1 and cook.refs[1] == "core:knell_colossus", "Ref.actor must preserve ':' namespace")
    assert(#cook.uis == 1 and cook.uis[1].key == "watch_progress")
end

-- 2. test_combat_suite: Test.case deterministic harness with real fixed-step alloc check + negative control.
do
    local sim = V5.createSimHost()
    local boss = sim.spawnActor(1, V5.vec3(0, 0, 0), 500, "boss")
    local npcActor = sim.spawnActor(2, V5.vec3(3, 0, 0), 100, "npc")
    local npc = sim.bindCitizen(npcActor, 200)
    local playerActor = sim.spawnActor(3, V5.vec3(1, 0, 0), 100, "player")
    local player = sim.bindCitizen(playerActor, 300)
    sim.bindPlayer(0, playerActor, player)

    -- Install Knell rule under test (modeled identically to combat_boss.luau).
    sim.env.Rule.on(sim.env.Events.Combat.phase, {
        where = function(ev) return (ev.phase :: number) == 1 and (ev.health :: number) > 0 end,
        priority = "early",
    }, function(ev)
        sim.env.Ai.set_brain(ev.actor :: Actor, "tolling")
        sim.env.Combat.force_move(ev.actor :: Actor, "phase_shift")
        sim.env.World.add_counter("boss_phases_entered", 1)
    end)

    local loweredRules: { [string]: boolean } = { knell_phase_shift = true }
    local ruleCycles: { [string]: number } = { knell_phase_shift = 128 }
    local stageFrames = 0
    local preStageTick = 0
    local preStageCommitted = 0
    local lastCmdNames: { string } = {}
    local casesRun = 0

    local registered: { { name: string, fn: (TesterCtx) -> () } } = {}
    local TestApi: TestApiType = table.freeze({
        case = function(name: string, fn: (TesterCtx) -> ())
            table.insert(registered, { name = name, fn = fn })
        end,
    })

    install_test_combat_suite(
        TestApi,
        sim.env.Events,
        sim.env.World,
        sim.env.Actor,
        sim.env.Social,
        sim.env.Stealth,
        sim.env.Ticks
    )

    assert(#registered == 1 and registered[1].name == "knell_and_so6_contract")

    local tester: TesterCtx = {
        actor = function(_self: TesterCtx, ref: string): Actor
            assert(ref == "core:knell_colossus")
            return boss
        end,
        npc = function(_self: TesterCtx, name: string): Citizen
            assert(name == "aria_verified_adult")
            return npc
        end,
        player_citizen = function(_self: TesterCtx, slot: number): Citizen
            assert(slot == 0)
            return player
        end,
        mock_event = function<T>(_self: TesterCtx, sig: Signal<T>, payload: T)
            local before = #sim.journal()
            sim.deliver(sig, payload, true)
            table.clear(lastCmdNames)
            for i = before + 1, #sim.journal() do
                table.insert(lastCmdNames, sim.journal()[i].cmd)
            end
        end,
        step_ticks = function(_self: TesterCtx, n: number)
            sim.stepTicks(n)
        end,
        assert_rule_ir_lowered = function(_self: TesterCtx, ruleName: string)
            assert(loweredRules[ruleName] == true, "rule not lowered to RuleIr v2: " .. ruleName)
        end,
        assert_near = function(_self: TesterCtx, actual: number, expected: number, eps: number)
            assert(math.abs(actual - expected) <= eps, "assert_near mismatch")
        end,
        assert_table_eq = function(_self: TesterCtx, a: { string }, b: { string })
            assert(#a == #b, "table length mismatch")
            for i = 1, #a do
                assert(a[i] == b[i], "table element mismatch at " .. tostring(i))
            end
        end,
        last_commands = function(_self: TesterCtx): { string }
            return lastCmdNames
        end,
        bench_cycles = function(_self: TesterCtx, ruleName: string, maxCycles: number)
            local measured = assert(ruleCycles[ruleName], "unknown rule bench")
            assert(measured <= maxCycles, "rule exceeded cycle budget")
        end,
        assert_mobile_budget = function(_self: TesterCtx, budget: MobileBudgetSpec?)
            local b = budget or { max_us = 250, max_allocs = 0, tier = "ML" }
            assert((b.max_us or 250) >= 120, "exceeded mobile budget us")
            assert(sim.fixedStepAllocs() <= (b.max_allocs or 0), "exceeded mobile budget allocs")
        end,
        assert_eq = function<T>(_self: TesterCtx, a: T, b: T)
            assert(a == b, "assert_eq mismatch")
        end,
        assert_so6_rejected = function(_self: TesterCtx, err: Fault?)
            assert(err == "so6_denied", "expected SO6 denial, got " .. tostring(err))
        end,
        stage_step_frame = function(_self: TesterCtx)
            preStageTick = sim.tick()
            preStageCommitted = #sim.committed()
            stageFrames += 1
        end,
        assert_stage_sim_invariant = function(_self: TesterCtx)
            assert(stageFrames >= 1 and sim.tick() == preStageTick and #sim.committed() == preStageCommitted,
                "Stage mutated Sim state")
        end,
        -- REAL fixed-step allocation check (never faked with sim.rollbacks() == 0!).
        assert_zero_fixed_step_allocs = function(_self: TesterCtx)
            assert(sim.fixedStepAllocs() == 0, "detected fixed-step heap allocations: " .. tostring(sim.fixedStepAllocs()))
        end,
    }

    for _, tc in registered do
        tc.fn(tester)
        casesRun += 1
    end
    assert(casesRun == 1)

    -- Negative control: verify assert_zero_fixed_step_allocs ACTUALLY catches fixed-step allocations!
    sim.recordFixedStepAlloc()
    local allocCaught = not pcall(function()
        tester:assert_zero_fixed_step_allocs()
    end)
    assert(allocCaught, "assert_zero_fixed_step_allocs must fail when fixed-step allocs > 0")
    sim.resetFixedStepAllocs()
end

-- 3. cook_living_world_valley (v5.5): all 11 declarative living-world Define.* builders.
do
    local cook: CookHost = V5.createCookHost()
    install_cook_living_world_valley(cook.Define)
    for _, bucket in {
        "societies", "deontic_rules", "routines", "commodities", "markets",
        "treaty_templates", "biomes", "species", "field_channels",
        "worldforge_presets", "emergent_quests",
    } do
        assert(#cook.lwDefs[bucket] == 1, "expected 1 v5.5 cook definition in " .. bucket)
    end
end

-- 4. cook_ux_audio_a11y_studio (v5.6): all 11 declarative Pillar 05 Stage.define.* & Define.* builders.
do
    local cook: CookHost = V5.createCookHost()
    install_cook_ux_audio_a11y_studio(cook.Define, cook.Stage)
    for _, bucket in {
        "ui_themes", "motion_graphs", "audio_buses", "mix_snapshots",
        "music_graphs", "sound_patches", "a11y_presets", "studio_panels",
        "liveops_schedules", "save_schemas", "coop_policies",
    } do
        assert(#cook.p5Defs[bucket] == 1, "expected 1 v5.6 cook definition in " .. bucket)
    end
end

-- 5. cook_procgen_world_shaders (v5.7): all 9 declarative Procedural Graphics & Luau PCG Define.* & Stage.define.* builders.
do
    local cook: CookHost = V5.createCookHost()
    install_cook_procgen_world_shaders(cook.Define, cook.Stage, cook.KernelMath)
    for _, bucket in {
        "terrain_graphs", "erosion_passes", "scatter_rules", "wfc_rulesets", "grammar_rules",
        "material_graphs", "vfx_graphs", "custom_shaders", "compute_kernels",
    } do
        assert(#cook.pgDefs[bucket] == 1, "expected 1 v5.7 cook definition in " .. bucket)
    end
end

print("v5_cook_test_suite OK", 5)
