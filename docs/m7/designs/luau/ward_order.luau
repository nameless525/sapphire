--!strict
--@sim
Rule.when(Events.beat)
    :where(function()
        return World.flag("ward_lit") >= 1 and World.flag("ward_answered") == 0
    end)
    :atomic()
    :run(function()
        local guard = Actor.by_role("ward_guard")
        if not guard or not Actor.is_alive(guard) then return end
        Combat.force_move(guard, "overhead")
        World.set_flag("ward_answered", 1)
    end)
