--!strict
--@sim
--@grants world, flow, craft, politics, save, events

-- SapphireHostApi v5.7 deterministic L4 Sim PCG showcase:
-- Pure-integer Q16.16 KernelMath.noise_* & NoiseTileReq32 batching (0 float noise, 0 FMA),
-- async Craft.solve_wfc -> Events.Craft.wfc_solve_ready + WfcCellOut16 readback,
-- and confirmed_only Politics.stamp_modular_settlement -> Events.Politics.settlement_stamped.

local state = Save.state_v2("pcg_settlement", 2, {
    polity = nil :: PolityId?,
    last_cells = 0,
})
local noiseReqBuf = buffer.create(KernelMath.NOISE_TILE_REQ_STRIDE)
local noiseTileBuf = buffer.create(16 * 16 * 4)
local wfcCellsBuf = buffer.create(64 * Craft.WFC_CELL_STRIDE)

Rule.on(Events.Politics.law_enacted, {
    where = function(ev) return ev.statute == "charter:valley_fort" end,
    confirmed_only = true,
}, function(ev)
    state.polity = ev.polity_id
    local worldSeed, epochSalt, tick = World.pcg_seed_fast()
    local siteSeed = KernelMath.noise_hash2_u32(worldSeed, epochSalt, tick)

    -- Pure-integer Q16.16 scalar noise probes for site elevation & biome moisture (G2 bit-exact).
    local elevVal = KernelMath.noise_value2_q16(siteSeed, 65536, 131072)
    local elevGrad = KernelMath.noise_grad2_q16(siteSeed, 65536, 131072)
    local caveGrad = KernelMath.noise_grad3_q16(siteSeed, 65536, 32768, 131072)
    local wF1, wF2 = KernelMath.noise_worley2_q16(siteSeed, 65536, 131072, "euclidean_sq")
    local ridgeQ16 = KernelMath.noise_fbm2_q16(siteSeed, 65536, 131072, 4, 131072, 32768, true)

    -- Batch 16x16 terrain noise tile via NoiseTileReq32 in 1 zero-alloc fastcall (SAP063-clean).
    buffer.writeu32(noiseReqBuf, 0, siteSeed)
    buffer.writei32(noiseReqBuf, 4, 0)
    buffer.writei32(noiseReqBuf, 8, 0)
    buffer.writei32(noiseReqBuf, 12, 4096)
    buffer.writeu16(noiseReqBuf, 16, 16)
    buffer.writeu16(noiseReqBuf, 18, 16)
    buffer.writeu8(noiseReqBuf, 20, 5) -- fbm2
    buffer.writeu8(noiseReqBuf, 21, 4) -- octaves
    buffer.writeu16(noiseReqBuf, 22, 16384) -- gain_q15
    buffer.writeu32(noiseReqBuf, 24, 131072) -- lacunarity_q16
    buffer.writeu32(noiseReqBuf, 28, 0)
    local writtenTexels = KernelMath.noise_fill_tile_buf(noiseReqBuf, noiseTileBuf, 1)

    World.set_counter("pcg_site_elev_q16", elevVal + elevGrad + caveGrad + wF1 + wF2 + ridgeQ16)
    World.set_counter("pcg_noise_texels_written", writtenTexels)

    -- Async off-step WFC solve (request_tick -> commit_tick = request_tick + 4; 0 immediate read!).
    local session, solveErr = Craft.solve_wfc("ruleset:valley_fort", siteSeed, vector.create(8, 1, 8), 4)
    if session ~= nil and solveErr == nil then
        World.add_counter("wfc_sessions_started", 1)
    end
end)

Rule.on(Events.Craft.wfc_solve_ready, {
    confirmed_only = true,
}, function(ev)
    local status, readyCells, commitTick = Craft.wfc_status_fast(ev.session)
    if status == "ready" and ev.solvable then
        local count = Craft.wfc_result_buf(ev.session, wfcCellsBuf, 64)
        state.last_cells = count
        World.set_counter("wfc_cells_committed", count)
        World.set_counter("wfc_ready_cells", readyCells)
        World.set_counter("wfc_commit_tick", commitTick)

        local polity = state.polity
        if polity ~= nil then
            local worldSeed, _salt, _tick = World.pcg_seed_fast()
            local stampSeed = KernelMath.noise_hash2_u32(worldSeed, count, commitTick)
            Politics.stamp_modular_settlement(polity, "mstamp:valley_keep", vector.create(32, 0, 32), stampSeed)
        end
    end
end)

Rule.on(Events.Politics.settlement_stamped, {
    confirmed_only = true,
}, function(ev)
    World.set_counter("settlement_buildings_stamped", ev.building_count)
    World.set_flag("valley_fort_stamped", ev.building_count > 0)
end)
