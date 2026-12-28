--!strict
--@sim
Rule.when(Events.beat):run(function()
    if World.flag("ward_lit") < 1 then return end
    if World.flag("ward_answered") ~= 0 then return end

    local err = World.set_flag("ward_answered", 1)
    if err then return end
end)
