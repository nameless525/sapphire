--!strict
--@sim
Rule.when(Events.phase)
    :where(function(ev)
        return ev.phase == 1 and ev.health > 0
    end)
    :run(function(ev)
        local err = Tx.run(function(tx)
            tx:check(Ai.set_brain(ev.actor, "tolling"))
            tx:check(Combat.force_move(ev.actor, "phase_shift"))
        end)
        if err then return end
    end)
