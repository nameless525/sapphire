--!strict
--@stage
Stage.ui.bind_panel("ward_reply", {
    visible_when = {flag = "ward_answered", equals = 1},
})
