--!strict
--@sim
--@grants world, coop, save, liveops, ugc, events, flow

-- SapphireHostApi v5.6 deterministic Co-op, Save & LiveOps showcase:
-- CoopPeerRow32 batch reads, confirmed_only calendar votes & save checkpoints, dirty-stripe tracking, and deterministic LiveOps schedules.

local peerBuf = buffer.create(4 * Coop.COOP_PEER_ROW_STRIDE)

-- This rule also runs on predicted ticks. It must not call Coop.is_confirmed_tick(): that call is an input barrier,
-- which undoes the attempt and waits for the complete inputs. Use confirmed_only for work that needs them.
Rule.on(Events.World.beat, {
    priority = "early",
    coalesce = "per_tick",
}, function(_ev)
    -- 100% deterministic Co-op profile, session limits & CoopPeerRow32 batch read (0 RTT/loss leakage!).
    local _profileId, maxPlayers, _activeCount, _epoch = Coop.profile_fast()
    local _maxRollback, _tierCap, _voteQuorum, _voteTimeout = Coop.session_limits_fast()
    local peerCount = Coop.read_peers_batch(peerBuf, math.min(maxPlayers, 4))
    World.set_counter("coop_peer_count", peerCount)

    -- Inspect canonical actor for slot 0 via Coop.player_actor (replaces deprecated Coop.player_at).
    local hostActor = Coop.player_actor(0)
    World.set_flag("coop_host_present", hostActor ~= nil)

    -- Zero-alloc Save & LiveOps fast telemetry (strictly deterministic across all peers).
    local saveGen, _schemaVer, _lastTick, _walCount = Save.snapshot_meta_fast()
    local dirtyStripes, _dirtyBytes, _maxStripes = Save.dirty_stripes_fast()
    local contentRev, _patchCount, _flagMask = LiveOps.content_revision_fast()
    local festivalActive, daysLeft = LiveOps.event_schedule_active("ev:solstice_market")
    local _ugcUsed, _ugcCap, _ugcSlots = LiveOps.ugc_quota_fast()

    World.set_counter("save_gen", saveGen)
    World.set_counter("save_dirty_stripes", dirtyStripes)
    World.set_counter("liveops_rev", contentRev)
    World.set_flag("liveops_solstice_active", festivalActive and LiveOps.feature_flag("solstice_festival"))
    World.set_counter("liveops_solstice_days_left", daysLeft)
    World.set_flag("liveops_patch_applied", LiveOps.has_patch("patch:v56_balance"))
end)

Rule.on(Events.Coop.action_pressed, {
    where = function(ev) return ev.key == "request_solstice_skip" end,
    confirmed_only = true,
}, function(_ev)
    local active, _votesFor, _votesAgainst, _quorum, _remTicks = Coop.time_vote_state_fast()
    if active then
        Coop.cancel_time_vote()
    else
        Coop.request_calendar_vote(3, "analytical_exact")
    end
end)

Rule.on(Events.Coop.calendar_vote_resolved, {
    confirmed_only = true,
}, function(ev)
    if ev.passed then
        World.add_counter("coop_votes_passed", 1)
        Save.request_checkpoint("post_calendar_vote")
        local profileId = Coop.profile_fast()
        if profileId == 1 and Save.kv_has("temp_vote_banner") then
            Save.kv_delete("temp_vote_banner")
        end
    end
end)

Rule.on(Events.Save.checkpoint_completed, {
    confirmed_only = true,
}, function(ev)
    World.set_counter("last_checkpoint_gen", ev.save_gen)
end)

Rule.on(Events.LiveOps.schedule_transition, {
    where = function(ev) return ev.event_key == "ev:solstice_market" end,
}, function(ev)
    World.set_flag("liveops_solstice_active", ev.active)
    World.set_counter("liveops_transition_day", ev.sim_day)
end)
