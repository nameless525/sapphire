--!strict
--@cook
--@grants sapphire.define, Stage.define

-- Single-file Define.action replaces v4's 3-file whistle_map + whistle_input + whistle ceremony.
Define.action({
    key = "whistle", context = "play", route = "project_action",
    op = "project_action", sim_signal = "Events.Coop.action_pressed", on_press_flag = "signal_heard",
})

Define.quest({
    key = "signal_watch",
    repeatable = true,
    objectives = {
        { key = "answer", count = 2, on_action = "whistle" },
    },
})

Define.boss({
    key = "knell_colossus",
    actor = Ref.actor("core:knell_colossus"),
    phases = {
        { id = 1, brain = "tolling", move = "phase_shift" },
        { id = 2, brain = "relentless", move = "rift_surge" },
    },
})

-- SO6 Seal #4 complete experience dials contract (intimacy_presentation = "fade_to_black").
Define.experience_dials({
    intimacy_presentation = "fade_to_black",
    social_norm_enforcement = "canonical",
    tutorial_hint_mode = "minimal",
    difficulty = 1.0,
})

Define.event("custom_combo", {
    fields = { actor = "handle", hits = "number" },
    max_per_tick = 16,
})

Stage.define.ui("watch_progress", {
    anchor = "top_left",
    size = { 240, 18 },
    radius = 6,
    theme_token = "accent_crimson",
})
