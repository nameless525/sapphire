--!strict
--@sim
Rule.when(Events.action_pressed)
    :where(function(ev)
        return ev.key == "whistle"
    end)
    :run(function()
        local err = World.set_flag("signal_heard", true)
        if err then return end
    end)
