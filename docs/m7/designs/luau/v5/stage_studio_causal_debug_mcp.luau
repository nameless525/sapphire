--!strict
--@stage
--@grants studio, debug, profiler, sim_read, platform, events, ui

-- SapphireHostApi v5.6 dev-only Studio, Causal Blame, AI Compact Columnar Snapshot (CCS),
-- Speculative Edit-Simulate-Diff & zero-alloc Profiler showcase (0 B shipping when IS_DEV == false).
if not Stage.IS_DEV then
    return
end

local traceBuf = buffer.create(16 * Stage.debug.DEBUG_TRACE_STRIDE)
local causalOutBuf = buffer.create(256)
local ccsOutBuf = buffer.create(1024)
local patchBuf = buffer.create(8 * Stage.studio.STUDIO_PATCH_STRIDE)
local diffOutBuf = buffer.create(64) -- one SpeculativeDiffReceipt64
local selIdsBuf = buffer.create(64)
local mcpArgsBuf = buffer.create(64)
local mcpOutBuf = buffer.create(256)

local OVERLAY = StudioOverlayFlag.mask(
    StudioOverlayFlag.OFPA_CELLS,
    StudioOverlayFlag.UI_DAMAGE_TILES,
    StudioOverlayFlag.CAUSAL_LINKS,
    StudioOverlayFlag.HEATMAP_T17A
)
Stage.studio.set_studio_overlay(OVERLAY)
Stage.studio.set_lookdev_mode("lit", 0.0)

Stage.events.frame_ui(function(ev: StageUiFrame)
    Stage.profiler.scope_begin(56)

    -- Zero-alloc fast telemetry & profiler counters (no allocating *View tables!).
    local rttMs, jitterMs, lossBps, _ackTick, _rbDepth, _bwKbps = Stage.sim_read.coop_net_telemetry_fast()
    local _actBodies, _sleepBodies, _contacts, _islands, _bpEpoch = Stage.sim_read.physics_stats_fast()
    local stageUs, budgetUs, _zeroVmPct, _cmds = Stage.profiler.frame_budget_fast()
    local liveBytes, hookAllocs, _fuelUsed, _slabCap = Stage.profiler.vm_stats_fast()
    local gpuUs, _passes, _transB, _savedB, _dramMb = Stage.profiler.render_graph_stats_fast()
    local _jobChunks, _jobCmds, _jobFuel, _jobStrobe = Stage.profiler.job_fuel_stats_fast()
    local _audioUs, _uiUs, _voices, _springs = Stage.profiler.audio_ui_stats_fast()

    Stage.profiler.counter_id(5601, stageUs)
    Stage.profiler.counter_id(5602, budgetUs)
    Stage.profiler.counter_id(5603, liveBytes)
    Stage.profiler.counter_id(5604, gpuUs)
    Stage.profiler.counter_id(5605, rttMs + jitterMs)
    Stage.profiler.counter_id(5606, lossBps)
    Stage.profiler.counter_id(5607, hookAllocs)

    -- Zero-alloc DebugTraceCmd32 batch + flight-recorder crumb + desync digest check.
    Stage.debug.pack_trace_cmd(traceBuf, 0, 1, 5601, ev.focus_pos, stageUs, gpuUs, 0x33CCFFFF)
    Stage.debug.pack_trace_cmd(traceBuf, 1, 5, 5602, ev.focus_pos, rttMs, lossBps, 0xFFCC33FF)
    Stage.debug.submit_trace_batch(traceBuf, 2)
    Stage.debug.flight_crumb_id(5601, ev.tick, stageUs)

    local diverged, firstTick, _loDigest, _hiDigest = Stage.debug.digest_diff_fast(0, ev.tick)
    if diverged then
        Stage.debug.request_srepro_capture("desync_tick")
        Stage.debug.mcp_emit_event(1, firstTick, traceBuf, 32)
    end

    -- Zero-copy Compact Columnar Snapshot (CCS) projection for AI-native debugging.
    local ccsLen = Stage.debug.mcp_query_ccs_buf(0x3F, ccsOutBuf, 1024)
    Stage.profiler.counter_id(5608, ccsLen)

    -- Pack-delivery local telemetry (strictly L5 presentation-only).
    local _packState, packBps = Stage.platform.delivery_pack_status("pack:hd_audio")
    Stage.profiler.counter_id(5609, packBps)

    Stage.profiler.assert_zero_allocs()
    Stage.profiler.scope_end(56)
end)

Stage.events.when(Stage.events.studio_selection_changed, function(ev)
    local selCount = Stage.studio.selection_buf(selIdsBuf, 8)
    local _locked, _ownerId, _cellEpoch = Stage.studio.ofpa_cell_lock_fast(0, 0)
    local _pieActive, _piePaused, _pieTick = Stage.studio.pie_state_fast()
    if selCount <= 0 then return end

    local tx = Stage.studio.begin_tx("nudge_selected_prefab")
    if not tx then return end
    Stage.studio.pack_field_patch(patchBuf, 0, ev.primary_lo, ev.primary_hi, 0x51A2B3C4, 1, 0.5, 0.0, 0.0, 1.0)
    local _diffBytes, diffErr = Stage.debug.mcp_speculative_diff(patchBuf, 1, 4, diffOutBuf)
    if diffErr then
        Stage.studio.abort_tx(tx)
        return
    end
    Stage.studio.submit_field_patch_batch(tx, patchBuf, 1)
    Stage.studio.commit_tx(tx)

    local _mcpBytes, _mcpErr = Stage.studio.mcp_invoke_tool("query_live_ccs", mcpArgsBuf, 0, mcpOutBuf)
end)

Stage.events.when(Stage.events.studio_hot_reload, function(ev)
    local _epoch, prepUs, _tier, _migrated = Stage.studio.hot_reload_stats_fast()
    local reloadEpoch: number = ev.reload_epoch
    Stage.profiler.counter_id(5610, prepUs + reloadEpoch)
end)

Stage.events.tick_receipts(function(ev: StageTickReceipts)
    local hops = Stage.debug.causal_trace_buf(ev.target, 4, causalOutBuf)
    Stage.debug.causal_mark_event(10, ev.target, hops)
end)
