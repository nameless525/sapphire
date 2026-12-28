--!strict
--@sim
local journal = Save.state("beacon_log", { watches = 0 })

Rule.when(Events.objective_changed, { key = "harbor_watch" })
    :where(function(ev)
        return ev.objective == "recover_lens" and ev.outcome == "failed"
    end)
    :confirmed_only()
    :atomic()
    :run(function(ev)
        if not Quest.is_active(ev.quest) then return end
        if not Codex.is_discovered("beacon_diagram") then return end
        Quest.advance(ev.quest, "light_beacon", 1)
        World.set_flag("used_diagram", true)
    end)

Rule.when(Events.quest_completed, { key = "harbor_watch" })
    :confirmed_only()
    :atomic()
    :run(function()
        if journal.watches == 2 then return end
        Codex.discover("beacon_diagram")
        journal.watches += 1
        if journal.watches == 2 then World.set_flag("harbor_veteran", true) end
    end)
