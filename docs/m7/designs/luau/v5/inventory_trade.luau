--!strict
--@sim
--@grants sapphire.world, sapphire.entity, sapphire.actor, sapphire.economy, sapphire.events, sapphire.craft, sapphire.flow, sapphire.inventory

-- Inventory (Sim bit 31), ObjectCore wear/residue inspection, transactional trade & S3-safe synthesis continuation.
-- Cooked id of Define.commodity "silver_ingot".
local SILVER_INGOT_ID = 12

Rule.on(Events.Economy.trade_closed, {
    atomic = false,
}, function(ev)
    if not Inventory.has(ev.buyer, "silver_ingot", 2) then return end

    local core = Entity.object_core(ev.catalyst)
    if core.wear_q8 > 200 or core.residue_mask ~= 0 then
        local _ = World.add_counter("trade_rejected_wear", 1)
        return
    end

    local seller = Actor.citizen(ev.seller)
    local district = if seller then Economy.home_district(seller) else nil
    if not district then return end
    local price = Economy.market_quote_fast(district, SILVER_INGOT_ID)
    local _ = Tx.run(function(tx)
        tx:check(Inventory.remove(ev.buyer, "silver_ingot", 2))
        tx:check(Economy.execute_trade(ev.buyer, ev.seller, "silver_ingot", 2, price))
        local _ = Craft.synthesize(ev.buyer, "warded_blade", { catalyst = ev.catalyst })
        tx:check(World.add_counter("blades_forged", 1))
    end)
end)

-- Equip the synthesized ObjectId only after the S3 commit emits Events.Craft.item_synthesized.
Rule.on(Events.Craft.item_synthesized, {
    where = function(ev)
        return ev.recipe_key == "warded_blade"
    end,
}, function(ev)
    Inventory.add(ev.actor, ev.item, 1)
    Inventory.equip(ev.actor, ev.item, "main_hand")
end)
