--!strict
--@sim
--@grants sapphire.world, sapphire.entity, sapphire.actor, sapphire.ai, sapphire.combat, sapphire.fields, sapphire.query, sapphire.save, sapphire.events, sapphire.flow

-- Knell Colossus boss phase + 8-target SoA rift_surge (SapphireHostApi v5.1).
local state = Save.state_v2("knell_boss", 2, {
    phase = 1,
    surges = 0,
}, function(prev: { phase: number?, charges: number? })
    return {
        phase = prev.phase or 1,
        surges = prev.charges or 0,
    }
end)

Rule.on(Events.Combat.phase, {
    where = function(ev) return ev.phase == 1 and ev.health > 0 end,
    priority = "early",
}, function(ev)
    Ai.set_brain(ev.actor, "tolling")
    Combat.force_move(ev.actor, "phase_shift")
    World.add_counter("boss_phases_entered", 1)
    state.phase = 2
end)

Rule.on(Events.Fields.field_reaction, {
    where = function(ev)
        return ev.reaction == "rift_surge"
    end,
    cooldown = 30,
}, function(ev)
    local origin = Entity.pos(ev.caster)
    if not origin then return end

    -- Pinned reusable QueryBuffer64/BatchView userdata (LUTAG 5; 0 B fixed-step allocs).
    local hits = Query.batch_actors_near(origin, 8.0, {
        max_hits = 8,
        hostile_only = true,
    })
    local count = hits:count()
    if count == 0 then return end

    local targets = hits:to_mask64()
    Combat.aoe_damage_and_gauge(targets, {
        amount = 24,
        kind = "arcane",
        gauge = "shock",
        gauge_amount = 18,
    })
    state.surges += count
    World.set_counter("last_surge_hits", count)
end)
