--!strict
--@sim
--@grants world, nav, ai, stealth, entity, actor, query, physics, save, events, flow

-- SapphireHostApi v5.8 Pillar-02 L4 NavMesh, FlowField & 5-Sense Tactical AI Showcase:
-- NavCutHandle keyed request/release lifecycle, NavPathReq32 -> NavPathPt16 batch paths,
-- multi-floor FlowFieldHandle steering, 5-channel SensoryOcclusionBit portals, WaystoneId
-- state/travel, EqsReq32 -> EqsScorePt16 batch EQS & SensoryReport32 5-sense perception_batch.

local ID_QUAT: Quat = { x = 0, y = 0, z = 0, w = 1 }
local EQS_FLANK_HASH = 0x4069935D -- FNV-1a 32 of "eqs_flank"
local CUT_HALF_EXTENTS = vector.create(2.5, 1.5, 0.8)

local state = Save.state_v2("p2_nav_tactical_ai", 1, {
    cut = nil :: NavCutHandle?,
    flow = nil :: FlowFieldHandle?,
    portal = nil :: PortalHandle?,
    waystone = nil :: WaystoneId?,
    attacker = nil :: Actor?,
    attack_target = nil :: Actor?,
})

local pathReqBuf = buffer.create(16 * Nav.NAV_PATH_REQ_STRIDE)
local pathPtsBuf = buffer.create(256 * Nav.NAV_PATH_PT_STRIDE)
local pathCountsBuf = buffer.create(16 * 2)
local flowPosBuf = buffer.create(16 * 12)
local flowDirBuf = buffer.create(16 * 12)
local eqsReqBuf = buffer.create(8 * Ai.EQS_REQ_STRIDE)
local eqsOutBuf = buffer.create(32 * Ai.EQS_SCORE_PT_STRIDE)
local observersBuf = buffer.create(8 * 8)
local sensoryOutBuf = buffer.create(8 * Ai.SENSORY_REPORT_STRIDE)
local smartObjBuf = buffer.create(16 * 8)

Rule.on(Events.Stealth.anomaly_spotted, {
    coalesce = "per_tick",
    priority = "normal",
}, function(ev)
    Ai.set_alert_level(ev.observer, "alert")
    local gemLum, _shelter = Ai.light_gem_fast(ev.observer)
    local _stHash, _ticksActive, _alert, _varCnt = Ai.statetree_state_fast(ev.observer)
    if gemLum < 0.25 then
        return
    end

    local obsPos = Entity.pos(ev.observer)
    if not obsPos then
        return
    end

    -- 1. 5-sense sound band alert + zero-alloc EQS, SmartObject & 5-sense batch perception.
    Ai.emit_sound_band(ev.pos, 18.0, "muffled", nil)
    local smartCount = Ai.query_smart_objects_buf(ev.pos, 24.0, 0x51A2, smartObjBuf, 8)
    World.set_counter("p2_smart_objects_near", smartCount)

    local nearView = Query.batch_view(ev.pos, 24.0, { max_hits = 8, alive_only = true })
    local nObs = math.min(nearView:count(), 8)
    if nObs > 0 then
        buffer.copy(observersBuf, 0, nearView.entity_buf, 0, nObs * 8)
        local repCount = Ai.perception_batch(observersBuf, sensoryOutBuf, nObs)
        World.set_counter("p2_sensory_reports", repCount)
    end

    Physics.pack_handle(eqsReqBuf, 0, ev.observer)
    buffer.writeu32(eqsReqBuf, 8, EQS_FLANK_HASH)
    buffer.writeu32(eqsReqBuf, 12, 4) -- max_hits = 4 in the low u16, flags = 0
    buffer.writef32(eqsReqBuf, 16, ev.pos.x)
    buffer.writef32(eqsReqBuf, 20, ev.pos.y)
    buffer.writef32(eqsReqBuf, 24, ev.pos.z)
    buffer.writef32(eqsReqBuf, 28, 24.0)
    local eqsHits = Ai.eqs_query_batch(eqsReqBuf, eqsOutBuf, 1)
    World.set_counter("p2_eqs_batch_hits", eqsHits)

    -- A token is an expiring lease. If the lease ended before goal_reached, forget it, so that the rule asks again.
    local heldTarget = state.attack_target
    if heldTarget ~= nil and Ai.attack_token_owner(heldTarget) ~= state.attacker then
        state.attacker = nil
        state.attack_target = nil
    end
    if state.attacker == nil and Ai.request_attack_token(ev.observer, ev.subject, 2) then
        state.attacker = ev.observer
        state.attack_target = ev.subject
    end

    -- 2. Dynamic OBB nav-cut + zero-alloc NavMesh reachability / distance / batch HPA* paths.
    local cutErr = Nav.request_nav_cut("obb", ev.pos, ID_QUAT, CUT_HALF_EXTENTS, 1, "breach_cut")
    if cutErr ~= nil then
        World.add_counter("p2_nav_cut_errors", 1)
    end

    local tileStatus, activeCuts, _cowUsed, _cowCap = Nav.tile_stats_fast(ev.pos)
    World.set_counter("p2_nav_active_cuts", activeCuts)
    if tileStatus ~= "blocked_temp" then
        local reachable, reachErr = Nav.reachable_ex(obsPos, ev.pos, 1)
        local navDist, distErr = Nav.distance_ex(obsPos, ev.pos, 1)
        if reachable and reachErr == nil and navDist ~= nil and distErr == nil then
            Nav.pack_path_req(pathReqBuf, 0, obsPos, ev.pos, 0.45, 1, 16)
            local solved = Nav.find_paths_batch(pathReqBuf, pathPtsBuf, pathCountsBuf, 1)
            World.set_counter("p2_nav_paths_solved", solved)
        end
    end

    -- 3. Polygon flow field subscription + batched steering lookup.
    if state.flow == nil then
        local fh, flowErr = Nav.subscribe_flow_field(ev.pos, 32.0, 1)
        if fh ~= nil and flowErr == nil then
            state.flow = fh
        end
    end
    local activeFlow = state.flow
    if activeFlow ~= nil and nObs > 0 then
        buffer.writef32(flowPosBuf, 0, obsPos.x)
        buffer.writef32(flowPosBuf, 4, obsPos.y)
        buffer.writef32(flowPosBuf, 8, obsPos.z)
        local _sampled = Nav.sample_flow_batch(activeFlow, flowPosBuf, flowDirBuf, 1)
    end

    -- 4. Drawbridge off-mesh link toggle, 5-channel portal occlusion & WaystoneId travel.
    Nav.set_offmesh_link_enabled("drawbridge_north", false)
    local portal = state.portal
    if portal ~= nil then
        Nav.set_portal_occlusion(
            portal,
            SensoryOcclusionBit.mask(
                SensoryOcclusionBit.BLOCKS_SIGHT,
                SensoryOcclusionBit.BLOCKS_SOUND
            )
        )
    end
    local waystone = state.waystone
    if waystone ~= nil then
        local unlocked, blocked, _realm = Nav.waystone_state_fast(waystone)
        if unlocked and not blocked then
            Nav.travel_waystone_id(ev.observer, waystone)
        end
    end
end)

-- The payload type is written out because the solver cannot narrow `ev.handle` of an inferred payload.
Rule.on(Events.Nav.nav_cut_result, { key = "breach_cut" }, function(ev: {
    read key: string,
    read handle: NavCutHandle?,
    read status: NavTileStatus,
    read error: SapphireError?,
})
    if ev.handle ~= nil and ev.error == nil and ev.status ~= "blocked_temp" then
        state.cut = ev.handle
    end
end)

Rule.on(Events.Ai.perception_alert, {}, function(ev)
    -- D18 reports received clarity. A muffled voice conveys presence only.
    if ev.sense == "sight" or (ev.sense == "hearing" and ev.vocal_band == "clear") then
        World.add_counter("p2_perception_alerts", 1)
    end
end)

Rule.on(Events.Nav.tile_rebuilt, {}, function(ev)
    World.set_counter("p2_nav_tile_cuts_after_rebuild", ev.active_cuts)
end)

Rule.on(Events.Nav.goal_reached, {}, function(ev)
    local attacker, target = state.attacker, state.attack_target
    if attacker ~= nil and target ~= nil and attacker == ev.actor then
        Ai.release_attack_token(attacker, target)
        state.attacker = nil
        state.attack_target = nil
    end
    local cutH = state.cut
    if cutH ~= nil then
        Nav.release_nav_cut(cutH)
        state.cut = nil
    end
    local flowH = state.flow
    if flowH ~= nil then
        Nav.release_flow_field(flowH)
        state.flow = nil
    end
    Nav.set_offmesh_link_enabled("drawbridge_north", true)
    World.set_flag("p2_nav_goal_blocked", ev.blocked)
end)
