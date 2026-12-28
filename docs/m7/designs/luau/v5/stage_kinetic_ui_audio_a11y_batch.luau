--!strict
--@stage
--@grants ui, audio, foley, loc, a11y, input, events, sim_read, platform

-- SapphireHostApi v5.6 zero-alloc Stage UX, Kinetic UI, Interactive Audio, Foley, Loc & A11y showcase:
-- UiPatchCmd32, UiSpringCmd32, AudioCmd32/AudioRtpcCmd16, LocFormatReq32, A11yNodeCmd32/SdhCueCmd32,
-- pause-immune Menu TTS, local-only haptics, and ST8 strobe-safe motion springs.

local uiPatchBuf = buffer.create(16 * Stage.ui.UI_PATCH_STRIDE)
local uiSpringBuf = buffer.create(16 * Stage.ui.UI_SPRING_STRIDE)
local audioCmdBuf = buffer.create(16 * Stage.audio.AUDIO_CMD_STRIDE)
local foleyCmdBuf = buffer.create(Stage.audio.AUDIO_CMD_STRIDE)
local rtpcBuf = buffer.create(8 * Stage.audio.AUDIO_RTPC_STRIDE)
local locReqBuf = buffer.create(4 * Stage.loc.LOC_FORMAT_REQ_STRIDE)
local locTextBuf = buffer.create(256)
local a11yNodeBuf = buffer.create(8 * Stage.a11y.A11Y_NODE_STRIDE)
local sdhCueBuf = buffer.create(4 * Stage.a11y.SDH_CUE_STRIDE)
local hapticCurveBuf = buffer.create(32)

local LOC_TOAST_READY = Stage.loc.resolve_id("ui.hud.combat_ready")
local LOC_SPEAKER_WARDEN = Stage.loc.resolve_id("npc.warden.name")
local LOC_CAPTION_BREACH = Stage.loc.resolve_id("sdh.sanctum.portal_breach")
local LOC_MENU_TITLE = Stage.loc.resolve_id("a11y.menu.tactical_hud")

-- Startup theme lens, HDR paper-white nits, HRTF/DRC audio setup & local-only adaptive trigger.
Stage.ui.set_theme_lens("tactical_grid", 0.25)
Stage.ui.set_paper_white_nits(220)
Stage.ui.set_layout_isolated(101, true)
Stage.ui.focus_widget("hud_primary_action")
Stage.audio.set_listener_hrtf(true)
Stage.audio.set_drc_profile("home")
Stage.input.set_local_trigger_effect("right", "feedback", 0.35, 0.70)
Stage.input.play_local_haptic_curve(hapticCurveBuf)

local patchHandle = Stage.audio.spawn_sound_patch("patch:arcane_portal_hum", vector.create(0, 2, 0))
if patchHandle then
    Stage.audio.set_sound_patch_param(patchHandle, 0, 0.65)
end

Stage.events.frame_ui(function(ev: StageUiFrame)
    local _inTop, _inBot, _inLeft, _inRight = Stage.platform.safe_area_insets_fast()
    local _dispW, _dispH, _hz, _nits, _hdr, _scalePct = Stage.platform.display_metrics_fast()
    local _flashes, _maxFlashes, reducedFlashes, _daltonMode = Stage.a11y.strobe_budget_fast()
    local _prefsMask, _uiScale, _camShake, _headBob, _blur, _speedlines = Stage.a11y.prefs_fast()
    local _x, _y, _w, _h, _opacity, _dirtyGen = Stage.ui.hud_layout_fast(101)
    local _paperNits, _contrast, _lensId, _dpi = Stage.ui.theme_metrics_fast()
    local _imeActive, _ix, _iy, _iw, _ih = Stage.ui.ime_state_fast()

    -- Batch 4 UI patch commands + 4 kinetic spring commands (1 FFI call each; bit15 ST8 bypass NEVER set!).
    local springFlags = if reducedFlashes then 2 else 3
    for i = 0, 3 do
        Stage.ui.pack_patch_cmd(uiPatchBuf, i, 101 + i, Stage.ui.UI_OP_RECT, 24 + i * 64, 32, 56, 24, 1.0, 0, 0)
        Stage.ui.pack_spring_cmd(uiSpringBuf, i, 101 + i, 0, 1.0, 0.0, 280.0, 26.0, springFlags)
    end
    Stage.ui.submit_patch_batch(uiPatchBuf, 4)
    Stage.ui.submit_spring_batch(uiSpringBuf, 4)

    -- Zero-alloc .sloc v3.1 batch formatting into caller scratch buffer.
    buffer.writeu32(locReqBuf, 0, LOC_TOAST_READY)
    buffer.writeu16(locReqBuf, 4, 1)
    buffer.writeu16(locReqBuf, 6, 64)
    buffer.writeu32(locReqBuf, 8, 0)
    buffer.writeu32(locReqBuf, 12, ev.tick)
    local _written = Stage.loc.format_batch_buf(locReqBuf, 1, locTextBuf)
    local _chainA, _chainB, _gen = Stage.loc.active_chain_fast()
    local _wmode = Stage.loc.writing_mode()

    -- Zero-alloc AccessKit node sync + spatial SDH captions + LocId toast.
    Stage.a11y.pack_node_cmd(a11yNodeBuf, 0, 101, 0, LOC_MENU_TITLE, 2, 1, 24, 32, 240, 48, 1.0, 1)
    Stage.a11y.submit_nodes_batch(a11yNodeBuf, 1)

    buffer.writeu32(sdhCueBuf, 0, LOC_SPEAKER_WARDEN)
    buffer.writeu32(sdhCueBuf, 4, LOC_CAPTION_BREACH)
    buffer.writeu32(sdhCueBuf, 8, 0x0000000F)
    buffer.writeu32(sdhCueBuf, 12, 2400)
    buffer.writeu16(sdhCueBuf, 16, 2)
    Stage.a11y.submit_sdh_batch(sdhCueBuf, 1)

    Stage.ui.show_toast_id("combat_ready", LOC_TOAST_READY, 1.5, ev.tick)
    Stage.ui.show_caption_id(LOC_SPEAKER_WARDEN, LOC_CAPTION_BREACH, 2.0)
end)

Stage.events.tick_receipts(function(ev: StageTickReceipts)
    local foleyCount = Stage.foley.contact_count_fast(ev.batch, 1)
    local peakNs = 0.0
    if foleyCount > 0 then
        local _matA, _matB, _cue, ns = Stage.foley.contact_at_fast(ev.batch, 1, 1)
        peakNs = ns
    end
    local _bpm, _beat, _bar, _phase, _cueHash, _quantNext = Stage.audio.beat_info_fast()
    local _activeVoices, _virtualVoices, _busLoadUs, _lufs, _underruns = Stage.audio.mixer_stats_fast()

    -- Batch audio + RTPC + Foley submissions (zero per-voice FFI loop).
    Stage.audio.pack_cmd(audioCmdBuf, 0, Stage.audio.AUD_OP_POST, 401, ev.target, ev.pos, peakNs, 0)
    Stage.audio.pack_cmd(foleyCmdBuf, 0, Stage.audio.AUD_OP_FOLEY_TRIGGER, 402, ev.target, ev.pos, foleyCount, 0)
    Stage.audio.submit_batch(audioCmdBuf, 1)
    Stage.foley.submit_batch(foleyCmdBuf, 1)

    Stage.audio.pack_rtpc(rtpcBuf, 0, 12, 401, math.min(1.0, peakNs / 100.0), 40)
    Stage.audio.submit_rtpc_batch(rtpcBuf, 1)
end)

Stage.events.when(Stage.events.audio_beat_bar, function(ev)
    local bar: number = ev.bar
    if bar % 4 == 0 then
        Stage.audio.quantize_cue("cue:sanctum_climax", "bar", 0.35)
    end
end)

Stage.events.when(Stage.events.a11y_prefs_changed, function(ev)
    Stage.a11y.set_daltonize(ev.daltonize, 0.8)
    Stage.a11y.set_comfort_sliders(0.2, 0.1, 0.0, 0.25, ev.reduce_motion)
    local flags: BitMask64<A11yFlag> = ev.flags
    if BitMask.contains(flags, A11yFlag.MENU_TTS) then
        Stage.a11y.speak_menu(LOC_MENU_TITLE, 1, true)
    else
        Stage.a11y.flush_tts()
    end
end)

Stage.events.when(Stage.events.locale_swapped, function(ev)
    Stage.a11y.announce_loc(LOC_MENU_TITLE, false, ev.slab_gen)
end)
