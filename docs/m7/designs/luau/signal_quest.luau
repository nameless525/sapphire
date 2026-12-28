--!strict
--@cook
Define.quest({
    key = "signal_watch",
    repeatable = true,
    objectives = {
        {key = "answer", count = 2, on_action = "whistle"},
    },
})

Stage.define.ui("watch_progress", {
    anchor = "top_left",
    size = {240, 18},
    radius = 6,
    theme_token = "accent_crimson",
})
