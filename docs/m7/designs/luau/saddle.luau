--!strict
--@sim
-- Bind only to a signed lesson where the rider opted into automatic mounting.
Rule.when(Events.tame_complete):run(function(ev)
    local mountErr = Mounts.mount(ev.rider, ev.mount, 1, "take_saddle")
    if mountErr then return end
end)

Rule.when(Events.mount_result, {key = "take_saddle"}):run(function(ev)
    if ev.operation ~= "mount" or ev.outcome ~= "accepted" then return end
    if not ev.current or ev.seat ~= 1 then return end

    local rider, mount = ev.rider, ev.mount
    if not rider or not mount then return end
    local state = Mounts.mount_state(rider)
    if not state or state.mount ~= mount or state.seat ~= ev.seat then return end

    -- Record the ride we observed, even if the rider dismounts later.
    local flagErr = World.set_flag("first_ride", true)
    if flagErr then return end
end)
