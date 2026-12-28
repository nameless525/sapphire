--!strict
--@cook
--@grants define, Stage.define

-- SapphireHostApi v5.6 declarative Pillar 05 cook showcase:
-- UI theme & kinetic spring graph, interactive audio buses/mix/music/SoundPatch,
-- accessibility preset, dev studio panel, save schema, co-op policy & deterministic LiveOps schedule.

Stage.define.ui_theme("sanctum_aaa", {
    lens = "high_contrast_aaa",
    paper_white_nits = 220,
    min_contrast_ratio = 7.0,
    font_family = "font:ui/sapphire_sans_sdf",
    high_contrast_aaa = true,
    tokens = {
        surface_primary = 0x10141CFF,
        accent_focus = 0xFFD166FF,
        danger_alert = 0xFF5A5FFF,
    },
})

Stage.define.motion_graph("hud_kinetic_springs", {
    springs = {
        { name = "pill_snap", stiffness = 320.0, damping = 28.0, mass = 1.0, on2s = true },
        { name = "drawer_slide", stiffness = 210.0, damping = 24.0, mass = 1.0, on2s = false },
    },
    respect_reduce_motion = true,
    max_active_springs = 128,
})

Stage.define.audio_bus("bus:menu_tts", {
    parent = "bus:master",
    gain_db = 0.0,
    max_voices = 2,
    lpf_hz = 16000,
    pause_immune = true,
})

Stage.define.mix_snapshot("mix:tactical_pause", {
    bus_gains_db = {
        ["bus:ambience"] = -14.0,
        ["bus:sfx"] = -12.0,
        ["bus:menu_tts"] = 0.0,
    },
    fade_ms = 120,
    drc_profile = "night",
})

Stage.define.music_graph("score:sanctum_boss", {
    bpm = 128,
    beats_per_bar = 4,
    default_grid = "bar",
    stems = { "percussion", "strings", "brass", "choir" },
    pickup_beats = 1,
})

Stage.define.sound_patch("patch:arcane_portal_hum", {
    max_cycles = 256,
    sample_rate_hz = 48000,
    params = { "aperture", "resonance", "lpf_hz" },
    anti_denormal = true,
})

Stage.define.a11y_preset("preset:aaa_comfort", {
    daltonize = "deuteranopia",
    daltonize_severity = 0.75,
    ui_scale_pct = 125,
    reduce_motion = true,
    menu_tts = true,
    sdh_min_priority = "dialogue",
    camera_shake = 0.15,
})

Stage.define.studio_panel("panel:causal_blame", {
    title_loc_key = "studio.panel.causal_blame",
    default_lookdev = "lit",
    dock_slot = "right_inspector",
    dev_only = true,
})

Define.save_schema({
    key = "world_state_v56",
    schema_version = 6,
    max_dirty_stripes = 1024,
    wal_barriers = 2,
    prepared_continue = true,
})

Define.coop_policy({
    key = "sanctum_4p_policy",
    profile = "desktop_aaa_500k",
    max_players = 4,
    time_control = "unanimous_vote",
    max_rollback_ticks = 8,
    allow_solo_coop_switch = true,
})

Define.liveops_schedule({
    key = "season_01_solstice",
    content_revision = 56,
    feature_flags = {
        solstice_festival = true,
        prepared_continue = true,
    },
    windows = {
        { event_key = "ev:solstice_market", start_day = 15, end_day = 29, feature_flag = "solstice_festival" },
    },
})
