--!strict
-- End-to-end Luau 0.740 runtime suite for 11 SapphireHostApi v5 Stage showcases (0 `any` escapes).
-- Assembled with v5_harness.luau + live designs/luau/v5/{stage_hud_vfx,stage_profiler_debug,stage_anim_v51,
-- stage_physics_debug_fx,stage_parallel_visual_flock,stage_living_world_map_debug,stage_pbr_lighting_post,
-- stage_render_batch_256,stage_kinetic_ui_audio_a11y_batch,stage_studio_causal_debug_mcp,
-- stage_procgen_mesh_tex_wfc}.luau by test_m7_luau_v5.py.
-- stage_cinema_anime_hero_rig and stage_openworld_env_crowd_splats run only in test_m7_luau_v5_native.py.

type StageEnv = typeof((V5.createStageHost()).Stage)

-- Payloads with the fields that a test does not care about filled in.
local function uiFrame(tick: number, focusPos: Vec3, navPoints: { Vec3 }): StageUiFrame
    return { tick = tick, focus_pos = focusPos, markers = {}, nav_points = navPoints }
end

local function renderView(tick: number, frameIndex: number): StageFrameRenderView
    return {
        tick = tick, dt_sec = 0.016, frame_index = frameIndex, camera_pos = V5.vec3(0, 5, 10), camera_fwd = V5.vec3(0, 0, -1),
        thermal_tier = 0, hdr_active = true, display_w = 1920, display_h = 1080,
    }
end

local function display(thermalTier: number, hdrActive: boolean): StageDisplayChangedView
    return { width = 1920, height = 1080, refresh_hz = 120, hdr_max_nits = 1000, hdr_active = hdrActive, thermal_tier = thermalTier }
end

local function install_stage_hud_vfx(Stage: StageEnv)
    -- <starter:stage_hud_vfx>
end

local function install_stage_profiler_debug(Stage: StageEnv)
    -- <starter:stage_profiler_debug>
end

local function install_stage_anim_v51(Stage: StageEnv)
    -- <starter:stage_anim_v51>
end

local function install_stage_physics_debug_fx(
    Stage: StageEnv,
    PhysicsDebugFlag: typeof(V5.PhysicsDebugFlag),
    BitMask: typeof(V5.BitMask)
)
    -- <starter:stage_physics_debug_fx>
end

local function install_stage_parallel_visual_flock(Stage: StageEnv)
    -- <starter:stage_parallel_visual_flock>
end

local function install_stage_living_world_map_debug(
    Stage: StageEnv,
    LivingDebugFlag: typeof(V5.LivingDebugFlag)
)
    -- <starter:stage_living_world_map_debug>
end

local function install_stage_pbr_lighting_post(Stage: StageEnv)
    -- <starter:stage_pbr_lighting_post>
end

local function install_stage_render_batch_256(
    Stage: StageEnv,
    MaterialParam: typeof(V5.MaterialParam)
)
    -- <starter:stage_render_batch_256>
end

local function install_stage_kinetic_ui_audio_a11y_batch(
    Stage: StageEnv,
    A11yFlag: typeof(V5.A11yFlag),
    BitMask: typeof(V5.BitMask)
)
    -- <starter:stage_kinetic_ui_audio_a11y_batch>
end

local function install_stage_studio_causal_debug_mcp(
    Stage: StageEnv,
    StudioOverlayFlag: typeof(V5.StudioOverlayFlag)
)
    -- <starter:stage_studio_causal_debug_mcp>
end

local function install_stage_procgen_mesh_tex_wfc(
    Stage: StageEnv,
    KernelMath: typeof((V5.createStageHost()).KernelMath)
)
    -- <starter:stage_procgen_mesh_tex_wfc>
end

-- 1. stage_hud_vfx: Zero-VM fast-binds + thermal-aware presentation + zero-alloc Stage.loc.format_args.
do
    local sim = V5.createSimHost()
    local stage = V5.createStageHost({ isDev = false, thermalTier = 0 })
    install_stage_hud_vfx(stage.Stage)

    assert(#stage.binds == 3, "expected 3 Zero-VM declarative binds (target, panel, vfx)")
    assert(stage.binds[1].kind == "ui.target" and stage.binds[1].key == "hud_target")
    assert(stage.binds[2].kind == "ui.panel" and stage.binds[2].key == "raid_banner")
    assert(stage.binds[3].kind == "vfx.receipt" and stage.binds[3].key == "rift_surge")

    local target = V5.makeHandle("Actor", 10, 1)
    local contactEv: StageTickReceipts = {
        tick = 1,
        target = target,
        hit_zone = "torso",
        impulse = 42.0,
        origin = V5.vec3(0, 1, 0),
        pos = V5.vec3(2, 1, 0),
        control_count = 1,
        batch = { count = 3, bytes = 48 },
    }
    -- Thermal tier 0: full trauma 0.35 + spark_arc beam spawned + zero-alloc loc.format_args.
    stage.emit(stage.tickReceipts, contactEv)
    local sawTrauma, sawBeam, sawToast, sawPreset = 0, 0, "", ""
    for _, entry in stage.log do
        if entry.op == "camera.add_trauma" then sawTrauma = entry.args[1] :: number end
        if entry.op == "vfx.spawn_beam" then sawBeam += 1 end
        if entry.op == "ui.show_toast" then sawToast = entry.args[2] :: string end
        if entry.op == "render.set_style_preset" then sawPreset = entry.args[1] :: string end
    end
    assert(sawTrauma == 0.35 and sawBeam == 1 and sawToast == "ui.combat.surge_hit:3" and sawPreset == "sanctum_dusk")

    -- Thermal tier 3: throttled trauma 0.15 + beam suppressed + low preset!
    table.clear(stage.log)
    stage.setThermalTier(3)
    stage.emit(stage.tickReceipts, contactEv)
    local throttledTrauma, throttledBeam, lowPreset = 0, 0, ""
    for _, entry in stage.log do
        if entry.op == "camera.add_trauma" then throttledTrauma = entry.args[1] :: number end
        if entry.op == "vfx.spawn_beam" then throttledBeam += 1 end
        if entry.op == "render.set_style_preset" then lowPreset = entry.args[1] :: string end
    end
    assert(throttledTrauma == 0.15 and throttledBeam == 0 and lowPreset == "sanctum_low", "thermal tier 3 must throttle")

    -- The contact summary holds numbers only. Single contacts come from the scalar calls; there is no raw buffer.
    local loops = 0
    local kept: ReceiptBatch? = nil
    stage.Stage.events.tick_receipts(function(ev: StageTickReceipts)
        local foley = stage.Stage.foley
        for i = 1, ev.control_count do
            local summary = foley.contacts(ev.batch, i)
            for field, value in summary :: { [string]: HarnessVal } do
                assert(type(value) == "number", "Stage.foley.contacts must not expose " .. field)
            end
            assert(summary.count == foley.contact_count_fast(ev.batch, i))
            for ordinal = 1, summary.count do
                local matA, matB, cue, impulseNs = foley.contact_at_fast(ev.batch, i, ordinal)
                assert(matA and matB and cue and impulseNs > 0)
                loops += 1
            end
            assert(not pcall(foley.contact_at_fast, ev.batch, i, 0) and not pcall(foley.contact_at_fast, ev.batch, i, 17))
        end
        assert(not pcall(foley.contact_count_fast, ev.batch, 0) and not pcall(foley.contacts, ev.batch, ev.control_count + 1))
        kept = ev.batch
    end)
    stage.emit(stage.tickReceipts, {
        tick = 2, target = target, hit_zone = "torso", impulse = 10,
        origin = V5.vec3(0, 0, 0), pos = V5.vec3(1, 0, 0), control_count = 4,
        batch = { count = 64, bytes = 512, controls = { 16, 16, 16, 16 } },
    })
    assert(loops == 64, "4 controls with 16 contacts each")
    local expired = assert(kept)
    assert(not pcall(stage.Stage.foley.contacts, expired, 1), "a batch is valid only in its own callback")
    assert(sim.tick() == 0 and #sim.journal() == 0)
end

-- 2. stage_profiler_debug: Stage.IS_DEV == false => 0 B shipping; IS_DEV == true => zero-alloc draw_text_id + scope_begin/end.
do
    local shipping = V5.createStageHost({ isDev = false })
    install_stage_profiler_debug(shipping.Stage)
    assert(shipping.listenerCount(shipping.frameUi) == 0 and #shipping.log == 0, "IS_DEV=false must register nothing")

    local dev = V5.createStageHost({ isDev = true, hookAllocs = 0 })
    install_stage_profiler_debug(dev.Stage)
    assert(dev.listenerCount(dev.frameUi) == 1)

    local frameEv: StageUiFrame = {
        tick = 1,
        markers = { V5.vec3(1, 0, 0), V5.vec3(2, 0, 0), V5.vec3(3, 0, 0), V5.vec3(4, 0, 0) },
        focus_pos = V5.vec3(10, 0, -5),
        nav_points = { V5.vec3(0, 0, 0), V5.vec3(5, 0, -2), V5.vec3(10, 0, -5) },
    }
    dev.emit(dev.frameUi, frameEv)
    assert(dev.counters["visible_markers"] == 4)
    local drewBytes, drewAllocs = -1, -1
    for _, entry in dev.log do
        if entry.op == "debug.draw_text_id" then
            drewBytes = entry.args[3] :: number
            drewAllocs = entry.args[4] :: number
        end
    end
    assert(drewBytes == 14336 and drewAllocs == 0, "unexpected zero-alloc draw_text_id stats")

    -- Non-zero hook allocation must be caught by Stage.profiler.assert_zero_allocs().
    dev.setHookAllocs(1)
    local allocOk = pcall(function()
        dev.emit(dev.frameUi, frameEv)
    end)
    assert(not allocOk, "assert_zero_allocs must fail when hook_allocs > 0")
end

-- 3. stage_anim_v51: Full Stage.anim v5.1 AnimCore v2 showcase (Motion Matching, Chooser, Warping, Dead Blend, PBIK, 52-FACS, Cadence, batch_submit).
do
    local stage = V5.createStageHost({ isDev = false })
    install_stage_anim_v51(stage.Stage)
    assert(#stage.binds == 1 and stage.binds[1].kind == "ui.viewmodel", "expected Stage.ui.bind_viewmodel bind")
    assert(stage.listenerCount(stage.Stage.events.anim_notify) == 1)

    local hero = V5.makeHandle("Actor", 42, 1)
    stage.emit(stage.Stage.events.anim_notify, {
        actor = hero,
        notify_id = "cleave_peak",
        phase = 0.5,
        tick = 1,
        chooser_mask = V5.makeMask64(0x0F, 0),
        limb_mask = V5.makeMask64(0x30, 0),
        vel = V5.vec3(0, 0, 4.5),
        yaw_rad = 0.5,
        target_pos = V5.vec3(1, 1.2, 2),
    })
    local ops: { [string]: boolean } = {}
    for _, entry in stage.log do
        ops[entry.op] = true
    end
    for _, req in {
        "anim.set_motion_db", "anim.set_chooser_tags", "anim.set_trajectory_hint",
        "anim.force_pose_search", "anim.set_warp_target", "anim.play_montage",
        "anim.crossfade_inertial", "anim.set_ik_target", "anim.set_foot_lock",
        "anim.set_facial_weights_buf", "anim.set_cadence", "anim.trigger_smear",
        "anim.set_physics_profile", "anim.batch_submit", "audio.set_music_stem",
    } do
        assert(ops[req], "missing Stage.anim v5.1 call: " .. req)
    end
end

-- 4. stage_physics_debug_fx (v5.3): IS_DEV-gated PhysicsDebugFlag overlay/body/polyline + D3/D9/D10 physics_contact_fx.
do
    local hero = V5.makeHandle("Actor", 51, 1)

    -- Shipping (IS_DEV = false): zero Stage.debug calls, while D3/D9/D10 contact FX still executes!
    local shipping = V5.createStageHost({ isDev = false, localPlayer = hero })
    install_stage_physics_debug_fx(shipping.Stage, shipping.PhysicsDebugFlag, shipping.BitMask)
    assert(#shipping.log == 0, "IS_DEV=false must not call Stage.debug.set_physics_overlay")

    local frame = uiFrame(1, V5.vec3(0, 0, 0), { V5.vec3(0, 0, 0), V5.vec3(1, 1, 0), V5.vec3(2, 0.5, 1) })
    shipping.emit(shipping.frameUi, frame)
    assert(#shipping.log == 0, "IS_DEV=false frame_ui must not emit Stage.debug calls")

    shipping.emit(shipping.tickReceipts, {
        tick = 1,
        control_count = 1,
        batch = { count = 2, bytes = 32 },
        target = hero,
        hit_zone = "torso",
        impulse = 40.0,
        origin = V5.vec3(0, 0, 0),
        pos = V5.vec3(1, 0, 0),
    })

    local contactBuf = buffer.create(48) -- ContactEvent48
    buffer.writef32(contactBuf, 28, 85.0) -- impulse_ns >= 60.0
    buffer.writef32(contactBuf, 32, 0.0)
    buffer.writef32(contactBuf, 36, 1.0)
    buffer.writef32(contactBuf, 40, 0.0)
    shipping.emit(shipping.Stage.events.physics_contact_fx, {
        contacts_buf = contactBuf,
        count = 1,
    })
    local shipOps: { [string]: boolean } = {}
    for _, entry in shipping.log do
        shipOps[entry.op] = true
    end
    for _, req in {
        "anim.set_response_level",
        "anim.scale_response_strength",
        "anim.set_cloth_pin_mask",
        "anim.apply_soft_tissue_impulse",
        "anim.spawn_fluid_strand",
    } do
        assert(shipOps[req], "missing v5.3 Stage.anim contact FX call: " .. req)
    end

    -- Dev (IS_DEV = true): activates Jolt PhysicsDebugFlag overlay + body wireframe + polyline buffer + stats text!
    local dev = V5.createStageHost({ isDev = true, localPlayer = hero })
    install_stage_physics_debug_fx(dev.Stage, dev.PhysicsDebugFlag, dev.BitMask)
    dev.emit(dev.frameUi, frame)
    local devOps: { [string]: boolean } = {}
    for _, entry in dev.log do
        devOps[entry.op] = true
    end
    for _, req in {
        "debug.set_physics_overlay",
        "debug.draw_physics_body",
        "debug.draw_polyline_buf",
        "debug.draw_text_id",
    } do
        assert(devOps[req], "missing v5.3 Stage.debug call in IS_DEV=true: " .. req)
    end
end

-- 5. stage_parallel_visual_flock (v5.4 SC11): L5 Stage.jobs visual-only flock/VFX, StageCmd32 closed 8-op allowlist,
-- mandatory ST8 strobe clamp, G8 thermal-tier scaling, and 0 L4 Sim mutation!
do
    local sim = V5.createSimHost()
    local stage = V5.createStageHost({ isDev = false, thermalTier = 0, reducedFlashes = false })
    install_stage_parallel_visual_flock(stage.Stage)

    local boids: { FlockRow } = {}
    for i = 1, 12 do
        table.insert(boids, {
            pos = V5.vec3(i * 1.5, 4.0, -2.0),
            vel = V5.vec3(0.5, 0.0, 0.5),
            phase = if i <= 4 then 0.96 else 0.40,
            color_id = i,
        })
    end
    stage.seedFlockTable("visual_flock", boids)

    local renderEv = renderView(1, 1)
    -- With ST8 reduced_flashes_active == false: emits MESH_INSTANCE + VFX_SPAWN_PARTICLE + LIGHT_UPDATE!
    stage.emit(stage.frameRender, renderEv)
    local meshCount, vfxCount, lightCount = 0, 0, 0
    for _, c in stage.stageJobCmds() do
        if c.op == 1 then meshCount += 1 end
        if c.op == 3 then vfxCount += 1 end
        if c.op == 6 then lightCount += 1 end
    end
    assert(meshCount == 12 and vfxCount == 4 and lightCount == 4, "expected 12 mesh + 4 vfx + 4 light StageCmd32 emissions")

    -- With ST8 reduced_flashes_active == true: suppresses ALL LIGHT_UPDATE commands (ST8 clamp)!
    table.clear(stage.stageJobCmds())
    stage.setReducedFlashes(true)
    stage.setThermalTier(3)
    stage.seedFlockTable("visual_flock", boids)
    stage.emit(stage.frameRender, renderEv)
    local clampedLights = 0
    for _, c in stage.stageJobCmds() do
        if c.op == 6 then clampedLights += 1 end
    end
    assert(clampedLights == 0, "ST8 reduced_flashes_active must clamp STG_LIGHT_UPDATE to 0")
    assert(sim.tick() == 0 and #sim.journal() == 0, "G8: L5 Stage.jobs must never mutate L4 Sim state")
end

-- 6. stage_living_world_map_debug (v5.5): calendar/ticker/polity fast-reads, territory & MapPinCmd32 overlays, IS_DEV debug/profiler.
do
    local district = V5.makeHandle("DistrictId", 1, 1)
    local prevPolity = V5.makeHandle("PolityId", 1, 1)
    local newPolity = V5.makeHandle("PolityId", 2, 1)
    local lwEv = {
        tick = 10,
        citizen_deltas_buf = buffer.create(64),
        market_deltas_buf = buffer.create(64),
        polity_deltas_buf = buffer.create(64),
        counts_packed = 4,
    }
    local borderEv = {
        tick = 10,
        district_id = district,
        prev_polity = prevPolity,
        new_polity = newPolity,
    }

    -- Shipping (IS_DEV = false): runs territory & map pins batch + border ticker read with ZERO Stage.debug / Stage.profiler calls!
    local shipping = V5.createStageHost({ isDev = false })
    install_stage_living_world_map_debug(shipping.Stage, shipping.LivingDebugFlag)
    shipping.emit(shipping.Stage.events.living_world_receipts, lwEv)
    shipping.emit(shipping.Stage.events.polity_border_changed, borderEv)
    local shipOps: { [string]: boolean } = {}
    for _, entry in shipping.log do
        shipOps[entry.op] = true
    end
    assert(shipOps["map.set_territory_overlay"] and shipOps["map.submit_pins_batch"], "missing v5.5 Stage.map batch calls")
    assert(not shipOps["debug.set_living_world_overlay"] and not shipOps["debug.draw_living_batch"], "IS_DEV=false must skip Stage.debug LW overlays")

    -- Dev (IS_DEV = true): activates LivingDebugFlag overlay, draw_living_batch, and worldsim_stats_fast + border ticker counters!
    local dev = V5.createStageHost({ isDev = true })
    install_stage_living_world_map_debug(dev.Stage, dev.LivingDebugFlag)
    dev.emit(dev.Stage.events.living_world_receipts, lwEv)
    dev.emit(dev.Stage.events.polity_border_changed, borderEv)
    local devOps: { [string]: boolean } = {}
    for _, entry in dev.log do
        devOps[entry.op] = true
    end
    assert(devOps["debug.set_living_world_overlay"] and devOps["debug.draw_living_batch"], "IS_DEV=true must emit Stage.debug LW calls")
    assert(dev.counters["lw_stage_year"] == 3 and dev.counters["lw_stage_day"] == 42)
    assert(dev.counters["lw_active_citizens"] == 256 and dev.counters["lw_gov_util_bps"] == 3200)
    assert(dev.counters["lw_border_ticker_rows"] == 4)
end

-- 7. stage_pbr_lighting_post (v5.2): multi-workflow PBR/anime lighting, HeroLightRig16 & ST8-safe impact frame.
do
    local stage = V5.createStageHost({ isDev = false, thermalTier = 0, reducedFlashes = false })
    install_stage_pbr_lighting_post(stage.Stage)
    stage.emit(stage.Stage.events.display_changed, display(0, true))
    stage.emit(stage.tickReceipts, {
        tick = 1,
        target = V5.makeHandle("Actor", 7, 1),
        hit_zone = "torso",
        impulse = 50,
        origin = V5.vec3(0, 0, 0),
        pos = V5.vec3(1, 0, 0),
        control_count = 1,
        batch = { count = 1, bytes = 16 },
    })
    local ops: { [string]: boolean } = {}
    for _, entry in stage.log do ops[entry.op] = true end
    for _, req in {
        "render.set_workflow_defaults", "light.set_sky_atmo", "light.submit_hero_rigs_batch",
        "post.set_tonemap", "post.set_hdr_output", "post.trigger_impact_frame", "material.set_emissive",
    } do
        assert(ops[req], "missing stage_pbr_lighting_post call: " .. req)
    end
end

-- 8. stage_render_batch_256 (v5.2/v5.6): MatParamCmd16, InstanceXform48, DecalCmd48 & zero-alloc render_graph_stats_fast!
do
    local dev = V5.createStageHost({ isDev = true, hookAllocs = 0 })
    install_stage_render_batch_256(dev.Stage, dev.MaterialParam)
    dev.emit(dev.tickReceipts, {
        tick = 1,
        target = V5.makeHandle("Actor", 8, 1),
        hit_zone = "torso",
        impulse = 20,
        origin = V5.vec3(0, 0, 0),
        pos = V5.vec3(1, 0, 0),
        control_count = 1,
        batch = { count = 1, bytes = 16 },
    })
    dev.emit(dev.frameRender, renderView(1, 2))
    assert(dev.counterIds[42] == 3800, "stage_render_batch_256 must log zero-alloc counter_id(42, gpu_us)")
end

-- 9. stage_kinetic_ui_audio_a11y_batch (v5.6): UiPatchCmd32, UiSpringCmd32, AudioCmd32/Rtpc16, LocFormatReq32, A11yNodeCmd32/SdhCueCmd32, pause-immune Menu TTS.
do
    local stage = V5.createStageHost({ isDev = false, thermalTier = 0, reducedFlashes = false })
    install_stage_kinetic_ui_audio_a11y_batch(stage.Stage, stage.A11yFlag, stage.BitMask)
    stage.emit(stage.frameUi, uiFrame(5, V5.vec3(0, 0, 0), {}))
    stage.emit(stage.tickReceipts, {
        tick = 5,
        target = V5.makeHandle("Actor", 9, 1),
        hit_zone = "torso",
        impulse = 45,
        origin = V5.vec3(0, 0, 0),
        pos = V5.vec3(2, 1, 0),
        control_count = 1,
        batch = { count = 2, bytes = 32 },
    })
    stage.emit(stage.Stage.events.audio_beat_bar, { bar = 4, beat = 1, bpm_mbpm = 128000, cue_hash = 42 })
    stage.emit(stage.Stage.events.a11y_prefs_changed, {
        flags = V5.A11yFlag.mask(V5.A11yFlag.MENU_TTS),
        daltonize = "deuteranopia" :: DaltonizeMode,
        ui_scale_pct = 125,
        reduce_motion = true,
    })
    stage.emit(stage.Stage.events.locale_swapped, { locale_hash = 1, direction = "ltr" :: "ltr" | "rtl", writing_mode = "horizontal_tb" :: TextWritingMode, slab_gen = 2 })
    local ops: { [string]: boolean } = {}
    for _, entry in stage.log do ops[entry.op] = true end
    for _, req in {
        "ui.submit_patch_batch", "ui.submit_spring_batch", "ui.show_toast_id", "ui.show_caption_id",
        "loc.format_batch_buf", "a11y.submit_nodes_batch", "a11y.submit_sdh_batch", "a11y.speak_menu",
        "audio.submit_batch", "audio.submit_rtpc_batch", "foley.submit_batch", "audio.quantize_cue",
        "input.set_local_trigger_effect", "input.play_local_haptic_curve",
    } do
        assert(ops[req], "missing stage_kinetic_ui_audio_a11y_batch call: " .. req)
    end
    for _, entry in stage.log do
        if entry.op == "audio.submit_batch" or entry.op == "foley.submit_batch" then
            assert(entry.args[1] == 1, "one audio record and one foley record; the foley record must not play twice")
        end
    end
    local input = stage.Stage.input
    assert(input.set_local_trigger_effect("right", "weapon", 0.2, 0.5) == nil)
    assert(not pcall(input.set_local_trigger_effect, "right", "resistance", 0.2, 0.5), "an unknown trigger effect mode must fail")
    local sealed = V5.createStageHost({ hapticsSealed = true })
    local sealedInput = sealed.Stage.input
    assert(sealedInput.play_local_haptic_curve(buffer.create(16)) == "so6_denied")
    assert(sealedInput.set_local_trigger_effect("right", "weapon", 0.2, 0.5) == "so6_denied")
    assert(#sealed.log == 0, "a refused haptic call must not reach the device")
end

-- 10. stage_studio_causal_debug_mcp (v5.6): 0 B shipping when IS_DEV == false; full StudioTx/CCS/SpeculativeDiff/CausalTrace when IS_DEV == true.
do
    local shipping = V5.createStageHost({ isDev = false })
    install_stage_studio_causal_debug_mcp(shipping.Stage, shipping.StudioOverlayFlag)
    assert(shipping.listenerCount(shipping.frameUi) == 0 and #shipping.log == 0, "IS_DEV=false must strip Studio/Debug/MCP to 0 B")

    local dev = V5.createStageHost({ isDev = true, hookAllocs = 0 })
    install_stage_studio_causal_debug_mcp(dev.Stage, dev.StudioOverlayFlag)
    dev.emit(dev.frameUi, uiFrame(12, V5.vec3(1, 2, 3), {}))
    dev.emit(dev.Stage.events.studio_selection_changed, { count = 1, primary_lo = 101, primary_hi = 0, tx_epoch = 1 })
    dev.emit(dev.Stage.events.studio_hot_reload, { reload_epoch = 3, prep_us = 180, tier = 1, migrated = true })
    dev.emit(dev.tickReceipts, {
        tick = 12,
        target = V5.makeHandle("Actor", 12, 1),
        hit_zone = "torso",
        impulse = 10,
        origin = V5.vec3(0, 0, 0),
        pos = V5.vec3(1, 0, 0),
        control_count = 1,
        batch = { count = 1, bytes = 16 },
    })
    assert(dev.counterIds[5608] == 128, "expected CCS query length recorded in counter_id 5608")
    assert(dev.counterIds[5610] == 183, "expected hot reload counter_id 5610")
    local devOps: { [string]: boolean } = {}
    for _, entry in dev.log do devOps[entry.op] = true end
    for _, req in {
        "studio.set_studio_overlay", "studio.begin_tx", "studio.submit_field_patch_batch", "studio.commit_tx",
        "studio.mcp_invoke_tool", "debug.submit_trace_batch", "debug.mcp_query_ccs_buf",
        "debug.mcp_speculative_diff", "debug.causal_trace_buf", "debug.causal_mark_event",
    } do
        assert(devOps[req], "missing stage_studio_causal_debug_mcp call: " .. req)
    end

    -- mcp_speculative_diff writes one SpeculativeDiffReceipt64, or nothing for a bad argument.
    local diff = dev.Stage.debug.mcp_speculative_diff
    local patch, receipt = buffer.create(32), buffer.create(64)
    buffer.writeu32(receipt, 0, 7)
    for _, bad in { { -1, 4 }, { 1, 0 }, { 1, 601 } } do
        local written, err = diff(patch, bad[1], bad[2], receipt)
        assert(written == 0 and err == "invalid_arg" and buffer.readu32(receipt, 0) == 7)
    end
    local short, shortErr = diff(patch, 1, 4, buffer.create(63))
    assert(short == 0 and shortErr == "invalid_arg", "a buffer under 64 B is invalid")
    local written, err = diff(patch, 1, 600, receipt)
    assert(written == 64 and err == nil and buffer.readu32(receipt, 0) == 0 and buffer.readu32(receipt, 60) == 1)
end

-- 11. stage_procgen_mesh_tex_wfc (v5.7): DynamicMeshHandle/CoreVertexMl16, DynamicTexHandle, cross-mode KernelMath.noise_*, Desktop DL/DH compute + ML fallback & cleanup.
do
    local wfcSess = V5.makeHandle("WfcSessionHandle", 1, 1)
    local pgEv = { session = wfcSess, cell_count = 16, commit_tick = 4, dirty_chunks = 1 }

    -- Desktop DH path: dispatches compute & custom pass, uploads dynamic mesh & texture, binds zero-PSO override, then releases on thermal tier 3.
    local dh = V5.createStageHost({ isDev = false, activeTier = "DH" })
    install_stage_procgen_mesh_tex_wfc(dh.Stage, dh.KernelMath)
    dh.emit(dh.Stage.events.procgen_ready, pgEv)
    dh.emit(dh.Stage.events.display_changed, display(3, false))
    -- A second thermal event must not release the pooled handles again, and no later event may use them.
    local released = #dh.log
    dh.emit(dh.Stage.events.display_changed, display(3, false))
    dh.emit(dh.Stage.events.procgen_ready, pgEv)
    assert(#dh.log == released, "released pooled handles must not be used again")
    local liveMeshes, liveBytes = dh.Stage.mesh.dynamic_mesh_stats_fast()
    assert(liveMeshes == 0 and liveBytes == 0)
    local dhOps: { [string]: boolean } = {}
    for _, entry in dh.log do dhOps[entry.op] = true end
    for _, req in {
        "mesh.create_dynamic_mesh", "mesh.upload_dynamic_mesh", "mesh.extrude_spline_mesh",
        "mesh.submit_dynamic_uploads_batch", "mesh.release_dynamic_mesh",
        "render.create_dynamic_texture", "render.upload_texture_rect", "render.submit_texture_uploads_batch",
        "render.generate_texture_mips", "render.dispatch_compute", "render.submit_custom_pass",
        "render.release_dynamic_texture", "material.set_texture_override", "material.clear_texture_override",
    } do
        assert(dhOps[req], "missing stage_procgen_mesh_tex_wfc DH call: " .. req)
    end
    for _, entry in dh.log do
        if entry.op == "mesh.upload_dynamic_mesh" then
            assert(entry.args[2] == 4 and entry.args[4] == 3, "the quad must use all four vertices")
            -- The last cell is at x = 3 m of a 32 m box: round(3 / 32 * 65535) = 6144.
            assert(entry.args[5] == 6144 and entry.args[6] == 0 and entry.args[7] == 0, "positions must be 0..1 inside the bounds")
        elseif entry.op == "mesh.submit_dynamic_uploads_batch" then
            assert(entry.args[1] == 1 and entry.args[2] == 4 and entry.args[3] == 6, "one record with 4 vertices and 6 indices")
        elseif entry.op == "render.submit_texture_uploads_batch" then
            assert(entry.args[1] == 1 and entry.args[2] == 16 * 16 * 4, "one record with 16 x 16 rgba8 texels")
        end
    end

    -- Mobile ML path: skips Desktop custom compute/pass cleanly and runs CPU tile fallback (0 custom compute PSOs!).
    local ml = V5.createStageHost({ isDev = false, activeTier = "ML" })
    install_stage_procgen_mesh_tex_wfc(ml.Stage, ml.KernelMath)
    ml.emit(ml.Stage.events.procgen_ready, pgEv)
    local mlOps: { [string]: boolean } = {}
    for _, entry in ml.log do mlOps[entry.op] = true end
    assert(mlOps["render.upload_texture_rect"] and mlOps["mesh.upload_dynamic_mesh"], "ML fallback must upload dynamic mesh & texture")
    assert(not mlOps["render.dispatch_compute"] and not mlOps["render.submit_custom_pass"], "ML must never dispatch Desktop custom WGSL compute/pass")
end

-- Harness contracts: Stage job caps, and dynamic mesh and texture rules that the showcases above rely on.
do
    local jobs = V5.createStageHost({ isDev = false }).Stage.jobs
    local function idle(_lane: FlockRow, _u: StageJobUniforms, _cmds: StageCmdEmitter) end
    assert(jobs.define("contract/cap_64", { max_cmds_per_chunk_mc = 32, max_cmds_per_chunk_da = 64 }, idle).dom == 1)
    assert(not pcall(jobs.define, "contract/cap_65", { max_cmds_per_chunk_mc = 32, max_cmds_per_chunk_da = 65 }, idle), "SAP040 Stage cap")
end

do
    local dh = V5.createStageHost({ isDev = false, activeTier = "DH" })
    local mesh, render = dh.Stage.mesh, dh.Stage.render
    local vtx = buffer.create(32)
    mesh.pack_vertex_ml16(vtx, 1, V5.vec3(0, 0.5, 1), 0x7F00, 1, 2)
    assert(buffer.readu16(vtx, 16) == 0 and buffer.readu16(vtx, 18) == 32768 and buffer.readu16(vtx, 20) == 65535)
    assert(buffer.readu16(vtx, 22) == 0x7F00 and buffer.readu32(vtx, 24) == 1 and buffer.readu32(vtx, 28) == 2)
    mesh.pack_vertex_ml16(vtx, 0, V5.vec3(-1, 0 / 0, math.huge), 0, 0, 0)
    assert(buffer.readu32(vtx, 0) == 0 and buffer.readu16(vtx, 4) == 0, "below range clamps to 0; NaN and infinity give 0")

    local handle = assert((mesh.create_dynamic_mesh(4, 6)))
    local idx = buffer.create(12)
    assert(mesh.upload_dynamic_mesh(handle, vtx, 1, idx, 6, V5.vec3(0, 0, 0), V5.vec3(1, 0, 1)) == nil, "a flat box is valid")
    assert(mesh.upload_dynamic_mesh(handle, vtx, 1, idx, 6, V5.vec3(0, 1, 0), V5.vec3(1, 0, 1)) == "invalid_arg")
    assert(mesh.upload_dynamic_mesh(handle, vtx, 1, idx, 6, V5.vec3(0, 0, 0), V5.vec3(0 / 0, 1, 1)) == "invalid_arg")
    local tex = assert((render.create_dynamic_texture(4, 4, "rgba8_unorm")))
    local cmd = buffer.create(32)
    assert(mesh.submit_dynamic_uploads_batch(cmd, vtx, idx, 1) == "stale_handle", "an unpacked record names no mesh")
    assert(render.submit_texture_uploads_batch(cmd, vtx, 1) == "stale_handle", "an unpacked record names no texture")
    -- A record field is { offset, value }; the 32 B record is packed again for each case.
    local function pack(target: Handle64, u32s: { { number } }, u16s: { { number } })
        buffer.fill(cmd, 0, 0)
        render.pack_handle(cmd, 0, target)
        for _, f in u32s do buffer.writeu32(cmd, f[1], f[2]) end
        for _, f in u16s do buffer.writeu16(cmd, f[1], f[2]) end
    end
    local function meshUpload(vtxOff: number, vtxCount: number, idxOff: number, idxCount: number, flags: number): string?
        pack(handle, { { 8, vtxOff }, { 12, vtxCount }, { 16, idxOff }, { 20, idxCount } }, { { 24, flags } })
        return mesh.submit_dynamic_uploads_batch(cmd, vtx, idx, 1)
    end
    assert(meshUpload(0, 2, 0, 6, 0) == nil and meshUpload(1, 1, 3, 3, 0) == nil and meshUpload(0, 2, 0, 3, 1) == nil)
    assert(meshUpload(0, 0, 0, 6, 0) == "invalid_arg", "a record without vertices")
    assert(meshUpload(1, 2, 0, 6, 0) == "invalid_arg", "vertices outside the 2-vertex buffer")
    assert(meshUpload(0, 2, 1, 6, 0) == "invalid_arg", "indices outside the 6-index buffer")
    assert(meshUpload(0, 2, 0, 6, 1) == "invalid_arg", "flag bit 0 selects 4 B indices")
    assert(meshUpload(0, 2, 0, 6, 0x8000) == "so6_denied")

    local px = buffer.create(64) -- 4 x 4 rgba8
    local function texUpload(x: number, y: number, w: number, h: number, srcOff: number, stride: number, format: number, flags: number): string?
        pack(tex, { { 16, srcOff }, { 20, stride } }, { { 8, x }, { 10, y }, { 12, w }, { 14, h }, { 24, format }, { 26, flags } })
        return render.submit_texture_uploads_batch(cmd, px, 1)
    end
    assert(texUpload(0, 0, 4, 4, 0, 16, 1, 0) == nil and texUpload(0, 0, 4, 4, 0, 0, 1, 0) == nil and texUpload(2, 3, 2, 1, 56, 0, 1, 0) == nil)
    assert(texUpload(0, 0, 0, 4, 0, 0, 1, 0) == "invalid_arg" and texUpload(0, 0, 4, 0, 0, 0, 1, 0) == "invalid_arg", "an empty rectangle")
    assert(texUpload(1, 0, 4, 1, 0, 0, 1, 0) == "invalid_arg" and texUpload(0, 1, 1, 4, 0, 0, 1, 0) == "invalid_arg", "outside the texture")
    assert(texUpload(0, 0, 4, 4, 4, 0, 1, 0) == "invalid_arg" and texUpload(0, 0, 4, 4, 0, 20, 1, 0) == "invalid_arg", "outside the pixel buffer")
    assert(texUpload(0, 0, 4, 1, 0, 8, 1, 0) == "invalid_arg", "a row stride below one row")
    assert(texUpload(0, 0, 1, 1, 0, 0, 3, 0) == "invalid_arg", "an unknown format")
    assert(texUpload(0, 0, 1, 1, 0, 0, 0, 0) == "invalid_arg", "not the format of the texture")
    assert(texUpload(0, 0, 1, 1, 0, 0, 1, 0x8000) == "so6_denied")

    -- Stage.foley.submit_batch takes op 10 (AUD_OP_FOLEY_TRIGGER) only, in every record.
    local foleyCmd = buffer.create(64)
    buffer.writeu16(foleyCmd, 0, 10)
    assert(dh.Stage.foley.submit_batch(foleyCmd, 1) == nil)
    assert(dh.Stage.foley.submit_batch(foleyCmd, 2) == "invalid_arg", "a record with another op must fail")
    assert(mesh.release_dynamic_mesh(handle) == nil and mesh.release_dynamic_mesh(handle) == "stale_handle")
    assert(render.release_dynamic_texture(tex) == nil and render.release_dynamic_texture(tex) == "stale_handle")
end

print("v5_stage_suite OK", 11)
