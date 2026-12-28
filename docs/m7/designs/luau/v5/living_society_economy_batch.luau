--!strict
--@sim
--@grants world, social, economy, politics, living, fields, query, quest, events, flow, coop, physics

-- SapphireHostApi v5.5 Zero-Alloc Living-World Batching Showcase:
-- Reads Citizens (CitizenState48), Social Edges (SocialEdge32), Markets (MarketRow32),
-- Polities (PolityState48), Schedules (ScheduleSlot32), Habitats (HabitatRow32), and Fields (FieldSample32)
-- in pre-allocated wire buffers, submits batched LivingCmd32 + TradeOrder32 commands,
-- issues S3-safe keyed Social.request_record_fact & Quest.spawn_emergent, and executes
-- confirmed_only World.time_skip_checked with 0 fixed-step heap allocations.

local CITIZEN_CAP = 32
local MARKET_CAP = 16
local POLITY_CAP = 8
local FIELD_CAP = 8

local idsBuf = buffer.create(CITIZEN_CAP * 8)
local citizensOutBuf = buffer.create(CITIZEN_CAP * Social.CITIZEN_STATE_STRIDE)
local citizensDetailBuf = buffer.create(CITIZEN_CAP * Social.CITIZEN_STATE_STRIDE)
local edgesOutBuf = buffer.create(16 * Social.SOCIAL_EDGE_STRIDE)
local lwCmdBuf = buffer.create(CITIZEN_CAP * Social.LIVING_CMD_STRIDE)

local marketKeysBuf = buffer.create(MARKET_CAP * 4)
local marketsOutBuf = buffer.create(MARKET_CAP * Economy.MARKET_ROW_STRIDE)
local ordersBuf = buffer.create(MARKET_CAP * Economy.TRADE_ORDER_STRIDE)

local polityIdsBuf = buffer.create(POLITY_CAP * 8)
local politiesOutBuf = buffer.create(POLITY_CAP * Politics.POLITY_STATE_STRIDE)

local schedulesOutBuf = buffer.create(CITIZEN_CAP * Living.SCHEDULE_SLOT_STRIDE)
local zonesBuf = buffer.create(FIELD_CAP * 8)
local habitatsOutBuf = buffer.create(FIELD_CAP * Living.HABITAT_ROW_STRIDE)
local fieldsBuf = buffer.create(FIELD_CAP * Fields.FIELD_SAMPLE_STRIDE)
local questBindBuf = buffer.create(16) -- one QuestBindRow16

Rule.on(Events.Economy.price_shock, {
    confirmed_only = true,
}, function(ev)
    local year, _day, _hour, _min, _season, _tick = World.calendar_fast()
    local _polity, _lawEpoch, tariffBps, _flags = Politics.jurisdiction_at_fast(ev.district_id)

    -- 1. Zero-alloc district citizen query -> copy Handle64 bytes into idsBuf before batch reads:
    local citCount = Query.batch_citizens_in_district(ev.district_id, citizensOutBuf, CITIZEN_CAP)
    for i = 0, citCount - 1 do
        buffer.copy(idsBuf, i * 8, citizensOutBuf, i * Social.CITIZEN_STATE_STRIDE, 8)
    end
    local readCits = if citCount > 0 then Social.read_citizens_batch(idsBuf, citizensDetailBuf, citCount) else 0
    local _schedCount = if readCits > 0 then Living.read_schedules_batch(idsBuf, schedulesOutBuf, readCits) else 0
    for i = 0, 3 do
        local off = i * Fields.FIELD_SAMPLE_STRIDE
        buffer.writef32(fieldsBuf, off + 0, i * 32.0)
        buffer.writef32(fieldsBuf, off + 4, 0.0)
        buffer.writef32(fieldsBuf, off + 8, 0.0)
        buffer.writeu32(fieldsBuf, off + 12, 1) -- bit 0 = thermal
    end
    local _fldCount = Fields.sample_batch(fieldsBuf, 4)

    -- 2. Pack (district_id, commodity_id, mint_id) keys into marketKeysBuf and read markets + polities in batch:
    local keyCount = Query.batch_markets(ev.district_id, marketsOutBuf, 4)
    for i = 0, keyCount - 1 do
        buffer.copy(marketKeysBuf, i * 4, marketsOutBuf, i * Economy.MARKET_ROW_STRIDE + 16, 4)
        buffer.writeu8(marketKeysBuf, i * 4 + 3, buffer.readu8(marketsOutBuf, i * Economy.MARKET_ROW_STRIDE + 22)) -- mint
    end
    local polityCount = Query.batch_polities(politiesOutBuf, 2)
    for i = 0, polityCount - 1 do
        buffer.copy(polityIdsBuf, i * 8, politiesOutBuf, i * Politics.POLITY_STATE_STRIDE, 8)
    end
    local _polCount = Politics.read_polities_batch(polityIdsBuf, politiesOutBuf, polityCount)
    local mktCount = Economy.read_markets_batch(marketKeysBuf, marketsOutBuf, keyCount)

    World.set_counter("lw_batch_citizens", readCits)
    World.set_counter("lw_batch_markets", mktCount)
    World.set_counter("lw_calendar_year", year)
    World.set_counter("lw_tariff_bps", tariffBps)
end)

Rule.on(Events.Living.biosphere_shift, {
    confirmed_only = true,
}, function(ev)
    Physics.pack_handle(zonesBuf, 0, ev.zone)
    World.set_counter("lw_habitat_rows", Living.read_habitats_batch(zonesBuf, habitatsOutBuf, 1))
end)

Rule.on(Events.Social.rumor_spread, {
    confirmed_only = true,
}, function(ev)
    local _year, day, _hour, _min, _season, _tick = World.calendar_fast()
    local polity, _lawEpoch, _tariffBps, _flags = Politics.jurisdiction_at_fast(ev.district_id)

    -- 3. Dyadic axes fast read + deontic rule evaluation + zero-alloc batched commands:
    local affinity, trust, _respect, _fear, _fam, _status = Social.dyadic_axes_fast(ev.speaker, ev.listener)
    local _edgeCount = Social.read_edges_batch(ev.speaker, edgesOutBuf, 8)
    if polity then
        local _modality, _sanction = Politics.eval_deontic_law(polity, 1, ev.speaker)
    end
    Social.pack_cmd(lwCmdBuf, 0, Social.LW_OP_NEED_DELTA, 0, 0, ev.speaker, ev.listener, -32, 0)
    Social.submit_batch(lwCmdBuf, 1)

    if trust >= 0 and affinity >= 0 then
        Economy.pack_trade_order(ordersBuf, 0, ev.speaker, 1, 1, 0, 4, 786432, 1, 120, day)
        Economy.submit_orders_batch(ordersBuf, 1)
    end

    -- 4. S3-safe keyed fact record & emergent quest spawn (never capturing raw FactId/QuestId):
    Social.request_record_fact(ev.speaker, 1, ev.district_id, ev.confidence_q15, "grain_shock_witness")
    Physics.pack_handle(questBindBuf, 0, ev.speaker) -- role 0; the ordinal, flags and pad stay zero
    Quest.spawn_emergent("grain_shortage_relief", questBindBuf, 1, "grain_relief_claim")
end)

Rule.on(Events.Social.fact_result, {
    key = "grain_shock_witness",
    confirmed_only = true,
}, function(ev)
    if ev.outcome == "accepted" and ev.fact then
        World.set_flag("shock_fact_committed", true)
    end
end)

Rule.on(Events.Quest.emergent_result, {
    key = "grain_relief_claim",
    confirmed_only = true,
}, function(ev)
    if ev.outcome == "accepted" and ev.quest then
        World.set_flag("relief_quest_spawned", true)
    end
end)

Rule.on(Events.World.time_skip_complete, {
    confirmed_only = true,
}, function(ev)
    World.add_counter("skipped_days_total", ev.days_elapsed)
end)

Rule.on(Events.Coop.action_pressed, {
    where = function(ev)
        return ev.key == "advance_market_week"
    end,
    confirmed_only = true,
}, function(_ev)
    World.time_skip_checked(7, "analytical_exact", "weekly_skip")
end)
