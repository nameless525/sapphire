--!strict
--@sim
local state = Save.state("witness", { fact = nil :: FactId? })
Rule.when(Events.fact_learned):run(function(ev)
    local prior = state.fact
    if prior and Social.knows_fact(ev.citizen, prior) then
        local err = World.set_flag("shared_witness", true)
        if err then return end
    end
    state.fact = ev.fact
end)
