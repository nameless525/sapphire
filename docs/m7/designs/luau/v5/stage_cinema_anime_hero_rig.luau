--!strict
--@stage
--@grants sim_read, render, cinema, camera, light, post, material, anim, vfx, events, platform

-- SapphireHostApi v5.8 Pillar-02 L5 Cinema, Anime Hero Rig, AnimCmd32, HairV2 & Slash Ribbon Showcase:
-- Zero-alloc rational i64 sequence scrubbing, camera grammar shots, aspect presets, ST8-guarded trigger_cutin,
-- CinemaTrackCmd32 batching, HeroLightRig16 batch packing, AnimCmd32 + Audio-to-FACS + RigOp16 + Creature/Wing/Slime,
-- FluidStrandHandle + ClothPinHandle (BitMask64<ClothPinSlot>), Marschner/Aniso/Transmission materials & RibbonHandle.

local HERO_KEY_DIR = vector.normalize(vector.create(-0.45, 0.72, 0.52))
local HERO_KEY_COLOR = vector.create(1.0, 0.95, 0.88)
local HERO_RIM_COLOR = vector.create(0.42, 0.82, 1.0)
local SEC_HAIR_TINT = vector.create(0.28, 0.52, 0.96)
local SLIME_IMPULSE = vector.create(0.0, 4.5, 2.0)
local PIN_ANCHOR = vector.create(0.0, 1.45, 0.0)
local SLASH_TINT = Color.rgba(255, 210, 120, 255)
local PIN_MASK = ClothPinSlot.mask(ClothPinSlot.CAPE_SHOULDER, ClothPinSlot.HAIR_ROOT)

local heroActorsBuf = buffer.create(4 * 8)
local heroRigsBuf = buffer.create(4 * Stage.light.HERO_LIGHT_RIG_STRIDE)
local animCmdBuf = buffer.create(8 * Stage.anim.ANIM_CMD_STRIDE)
local vfxCmdBuf = buffer.create(8 * Stage.vfx.VFX_SPAWN_CMD_STRIDE)
local ribbonPtsBuf = buffer.create(12 * 16)
local trackCmdBuf = buffer.create(4 * Stage.cinema.CINEMA_TRACK_CMD_STRIDE)
local matParamBuf = buffer.create(4 * 16)

local hairMatInst, _hairMatErr = Stage.material.try_create_instance("mat:hero_hair_v2")
if hairMatInst ~= nil then
    Stage.material.set_hair_marschner(hairMatInst, 0, -0.08, 0.32, SEC_HAIR_TINT)
    Stage.material.set_anisotropy(hairMatInst, 1, 0.65, 0.25)
    Stage.material.set_transmission(hairMatInst, 2, 0.35, 1.48, 0.04)
    Stage.material.pack_param_cmd(matParamBuf, 0, hairMatInst, 0, MaterialParam.RIM_INTENSITY, 0.72, 0)
    Stage.material.set_batch(matParamBuf, 1)
end

local ribbonRail: RibbonHandle? = nil
local activeStrand: FluidStrandHandle? = nil
local activeClothPin: ClothPinHandle? = nil

local function release_stage_fx_handles()
    if ribbonRail ~= nil then
        Stage.vfx.release_ribbon(ribbonRail)
        ribbonRail = nil
    end
    if activeStrand ~= nil then
        Stage.anim.release_fluid_strand(activeStrand)
        activeStrand = nil
    end
    if activeClothPin ~= nil then
        Stage.anim.release_cloth_pin(activeClothPin)
        activeClothPin = nil
    end
end

Stage.events.when(Stage.events.sequence_ready, function(ev)
    local sequence: StageSequence = ev.sequence
    Stage.cinema.set_aspect_preset("scope_2_39", 0.4)
    Stage.cinema.seek_rational_i64(sequence, 120, 0, 24000, 1001)

    local playing, _shotId, _takeId, _flo, _fhi, _rnum, _rden = Stage.cinema.shot_info_fast(sequence)
    if playing then
        Stage.cinema.set_playback_rate(sequence, 1.0)
    else
        Stage.cinema.set_paused(sequence, false)
    end

    -- CinemaTrackCmd32 batch (bit 15 0x8000 ST8 override left strictly 0).
    Stage.render.pack_handle(trackCmdBuf, 0, sequence)
    buffer.writeu32(trackCmdBuf, 8, 120) -- frame_i64 low word
    buffer.writei32(trackCmdBuf, 12, 0) -- frame_i64 high word
    buffer.writeu32(trackCmdBuf, 16, 24000)
    buffer.writeu32(trackCmdBuf, 20, 1001)
    buffer.writeu16(trackCmdBuf, 24, 1) -- op 1 = SEEK
    buffer.writeu16(trackCmdBuf, 26, 0)
    Stage.cinema.submit_track_batch(trackCmdBuf, 1)

    if ribbonRail == nil then
        local rH, rErr = Stage.vfx.try_spawn_ribbon_rail("vfx:sakuga_slash_arc", 12, 0.35, true)
        if rH ~= nil and rErr == nil then
            ribbonRail = rH
        end
    end
end)

Stage.events.when(Stage.events.anim_notify, function(ev)
    local actor: Actor = ev.actor
    -- Zero-alloc AnimCore v2 rational cadence + RigOp16 + Audio-to-FACS + creature/slime controls.
    -- 24 fps base rate. The fast-velocity argument (8.5 m/s) holds slow poses on 2s and plays fast poses on 1s.
    Stage.anim.set_cadence_rational(actor, 24, 1, 8.5, true)
    Stage.anim.set_rig_param(actor, 4, 0.85)
    Stage.anim.set_audio_to_facs(actor, true, 0.90, 0.20)
    Stage.anim.trigger_getup_match(actor, 6)
    Stage.anim.set_creature_ik_target(actor, 0, ev.target_pos, 0.85)
    Stage.anim.set_wing_state(actor, ev.phase, 0.30, 0.25)
    Stage.anim.set_slime_impulse(actor, SLIME_IMPULSE, 0.40)
    Stage.anim.set_cloth_pin_mask(actor, PIN_MASK, 4)

    if activeStrand == nil then
        local stH, stErr = Stage.anim.try_spawn_fluid_strand(actor, "cape_edge", actor, "collar", "ink_drip")
        if stH ~= nil and stErr == nil then
            activeStrand = stH
        end
    end
    if activeClothPin == nil then
        local pinH, pinErr = Stage.anim.try_attach_cloth_pin(actor, "spine_03", PIN_ANCHOR, 0.88)
        if pinH ~= nil and pinErr == nil then
            activeClothPin = pinH
        end
    end

    local px, py, pz, _qx, _qy, _qz, _qw = Stage.anim.get_socket_pose_fast(actor, "weapon_r")
    local _tierA, _tierB, _tierC, _skinUs = Stage.anim.anim_stats_fast()

    local socketPos = vector.create(px, py, pz)
    Stage.anim.pack_cmd(animCmdBuf, 0, actor, 1, 0, socketPos, 1.0, 4)
    Stage.anim.batch_submit(animCmdBuf, 1)

    Stage.render.pack_handle(heroActorsBuf, 0, actor)
    Stage.light.pack_hero_rig(heroRigsBuf, 0, HERO_KEY_DIR, HERO_KEY_COLOR, 1.35, HERO_RIM_COLOR, 0.65, true, 0)
    Stage.light.submit_hero_rigs_batch(heroActorsBuf, heroRigsBuf, 1)

    Stage.vfx.pack_cmd(vfxCmdBuf, 0, 0xA102, socketPos, ev.vel, 1.2, 0.35, SLASH_TINT, 0)
    Stage.vfx.spawn_batch(vfxCmdBuf, 1)

    if ribbonRail ~= nil then
        buffer.writef32(ribbonPtsBuf, 0, px)
        buffer.writef32(ribbonPtsBuf, 4, py)
        buffer.writef32(ribbonPtsBuf, 8, pz)
        buffer.writef32(ribbonPtsBuf, 12, 0.35)
        Stage.vfx.set_ribbon_points_buf(ribbonRail, ribbonPtsBuf, 1)
    end
    local _em, _pa, _tboc, _sharp = Stage.vfx.vfx_stats_fast()

    -- ST8 strobe budget check BEFORE firing D13 N15 combat cut-in!
    local _flashes, _cap, reducedFlashes, _dalton = Stage.post.strobe_budget_fast()
    if not reducedFlashes then
        Stage.cinema.set_camera_grammar_shot("cutin", actor, nil, 0.45)
        local cutinH, cutErr = Stage.cinema.trigger_cutin("cutin:sakuga_finisher", actor, nil, 0.65)
        if cutinH == nil and cutErr ~= nil then
            Stage.cinema.set_aspect_preset("ratio_16_9", 0.2)
        end
    end
end)

Stage.events.when(Stage.events.cinema_cut, function(ev)
    if ev.shot_id == 0 then
        local player = Stage.sim_read.local_player()
        if player ~= nil then
            Stage.cinema.bind_cast_role(ev.sequence, "lead", player)
        end
    else
        Stage.cinema.stop(ev.sequence, 0.25)
        release_stage_fx_handles()
    end
end)

Stage.events.when(Stage.events.display_changed, function(ev)
    if ev.thermal_tier >= 3 then
        release_stage_fx_handles()
    end
end)
