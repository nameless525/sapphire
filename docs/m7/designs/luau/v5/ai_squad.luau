--!strict
--@sim
--@grants sapphire.world, sapphire.entity, sapphire.actor, sapphire.ai, sapphire.combat, sapphire.events, sapphire.stealth, sapphire.arcane, sapphire.flow

-- Coalesced stealth anomaly response: nil-narrowed pos, EQS flanking, squad order & 6-arg time volume.
Rule.on(Events.Stealth.anomaly_spotted, {
    coalesce = "per_tick",
    priority = "normal",
}, function(ev)
    if Stealth.light_gem(ev.subject) < 0.35 then return end

    local targetPos = Entity.pos(ev.subject)
    if not targetPos then return end
    local flank = Ai.eqs_best_point(ev.observer, "flank_cover", targetPos)
    if not flank then return end

    Combat.command_squad(ev.observer, "flank_target", {
        target = ev.subject,
        anchor = flank,
    })
    Arcane.time_volume(ev.observer, flank, 5.0, 0.5, nil, Ticks.sec(4))
    World.add_counter("squad_flanks", 1)
end)
