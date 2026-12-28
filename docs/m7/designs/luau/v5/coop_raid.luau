--!strict
--@sim
--@grants sapphire.world, sapphire.actor, sapphire.events, sapphire.coop, sapphire.flow, sapphire.progression, sapphire.save

-- 4-player co-op raid rally: confirmed action RPC, exact u48 resource pool, world rollback anchor & S3-safe vote count.
local state = Save.state_v2("coop_raid", 2, { rally_mask = 0, rally_votes = 0 })

Rule.on(Events.Coop.action_pressed, {
    where = function(ev)
        return ev.key == "raid_rally"
    end,
    confirmed_only = true,
}, function(ev)
    local actor = Coop.player_actor(ev.slot)
    if not actor or not Actor.is_alive(actor) then return end

    local pool = Progression.resource_pool(actor, "aether_essence")
    if pool.current < 250 then
        World.add_counter("raid_rally_insufficient", 1)
        return
    end

    Progression.delta_resource_pool(actor, "aether_essence", -250)
    Progression.create_rollback_anchor("raid_phase_gate")
    World.realm_hop(actor, "sanctum_spire", { preserve_party = true })
    World.add_counter("raid_hops", 1)
end)

Rule.on(Events.Coop.coop_action_rpc, {
    confirmed_only = true,
}, function(ev)
    if ev.key ~= "rally_confirm" or Coop.active_player_count() < 2 then return end
    -- One vote per slot. The count lives in Save state because World.counter is not updated until the commit.
    local bit = bit32.lshift(1, ev.slot)
    if bit32.band(state.rally_mask, bit) ~= 0 then return end
    local nextVotes = state.rally_votes + 1
    state.rally_mask = bit32.bor(state.rally_mask, bit)
    state.rally_votes = nextVotes
    World.add_counter("raid_rally_votes", 1)
    if nextVotes >= Coop.active_player_count() then
        World.set_flag("raid_gate_open", true)
    end
end)
