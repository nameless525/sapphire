--!strict
--@stage
--@grants sim_read, map, debug, profiler, events

-- SapphireHostApi v5.5 Stage Living-World Presentation, Map Overlays & IS_DEV Diagnostics Showcase:
-- Consumes Stage.events.living_world_receipts and Stage.events.polity_border_changed,
-- updates territory colors & MapPinCmd32 map pins in 1 batch call, and gates
-- Stage.debug living-world overlays & Stage.profiler.worldsim_stats_fast strictly behind Stage.IS_DEV.

local MAX_MARKET_ROWS = 16
local MAX_POLITY_ROWS = 8
local MAX_MAP_PINS = 16
local MAX_DISTRICTS = 8

local marketTickerBuf = buffer.create(MAX_MARKET_ROWS * 32)
local politySummaryBuf = buffer.create(MAX_POLITY_ROWS * 48)
local territoryColorBuf = buffer.create(MAX_DISTRICTS * 4)
local mapPinsBuf = buffer.create(MAX_MAP_PINS * Stage.map.MAP_PIN_STRIDE)
local debugLivingBuf = buffer.create(MAX_MAP_PINS * Stage.map.MAP_PIN_STRIDE)

if Stage.IS_DEV then
    Stage.debug.set_living_world_overlay(
        LivingDebugFlag.mask(
            LivingDebugFlag.DISTRICTS,
            LivingDebugFlag.POLITY_BORDERS,
            LivingDebugFlag.MARKETS,
            LivingDebugFlag.UNREST
        )
    )
end

Stage.events.when(Stage.events.living_world_receipts, function(ev)
    local year, day, _hour, _min, _season, _tick = Stage.sim_read.calendar_fast()
    local _polCount = Stage.sim_read.polity_summary_buf(politySummaryBuf, MAX_POLITY_ROWS)
    local pinCount = math.min(MAX_MAP_PINS, math.max(1, bit32.band(ev.counts_packed, 0xFF)))

    -- Write deterministic territory RGBA colors and submit territory overlay + map pins in batch:
    for i = 0, pinCount - 1 do
        if i < MAX_DISTRICTS then
            buffer.writeu32(territoryColorBuf, i * 4, 0x3A78C2FF + i * 0x101000)
        end
        local off = i * Stage.map.MAP_PIN_STRIDE
        buffer.writef32(mapPinsBuf, off + 0, i * 64.0)
        buffer.writef32(mapPinsBuf, off + 4, 0.0)
        buffer.writef32(mapPinsBuf, off + 8, i * 32.0)
        buffer.writeu32(mapPinsBuf, off + 12, 0xFFD166FF)
        buffer.writeu32(mapPinsBuf, off + 16, 1)
        buffer.writeu32(mapPinsBuf, off + 20, i + 1)
        buffer.writeu32(mapPinsBuf, off + 24, 65536)
        buffer.writeu32(mapPinsBuf, off + 28, 0)
    end
    Stage.map.set_territory_overlay(territoryColorBuf, math.min(MAX_DISTRICTS, pinCount))
    Stage.map.submit_pins_batch(mapPinsBuf, pinCount)

    if Stage.IS_DEV then
        local activeCits, govUtilBps, _tier0, _tier1, _receipts = Stage.profiler.worldsim_stats_fast()
        buffer.copy(debugLivingBuf, 0, mapPinsBuf, 0, pinCount * Stage.map.MAP_PIN_STRIDE)
        Stage.debug.draw_living_batch(debugLivingBuf, pinCount)
        Stage.profiler.counter("lw_stage_year", year)
        Stage.profiler.counter("lw_stage_day", day)
        Stage.profiler.counter("lw_active_citizens", activeCits)
        Stage.profiler.counter("lw_gov_util_bps", govUtilBps)
    end
end)

Stage.events.when(Stage.events.polity_border_changed, function(ev)
    local rows = Stage.sim_read.market_ticker_buf(ev.district_id, marketTickerBuf, MAX_MARKET_ROWS)
    if Stage.IS_DEV then
        Stage.profiler.counter("lw_border_ticker_rows", rows)
    end
end)
