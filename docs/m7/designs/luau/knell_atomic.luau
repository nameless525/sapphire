--!strict
--@sim
Rule.when(Events.phase)
    :where(function(ev)
        return ev.phase == 1 and ev.health > 0
    end)
    :atomic()
    :run(function(ev)
        Ai.set_brain(ev.actor, "tolling")
        Combat.force_move(ev.actor, "phase_shift")
    end)
