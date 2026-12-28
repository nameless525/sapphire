--!strict
--@stage
--@grants Stage.anim, Stage.audio, Stage.events, Stage.ui, Stage.sim_read

-- SapphireHostApi v5.1 Stage.anim AnimCore v2 showcase: Motion Matching, Bitset Chooser,
-- Motion Warping, Dead Blending, Montages, PBIK/Foot-Lock, 52-FACS, PoseCadence & batch_submit.
local facsBuf = buffer.create(52 * 4)
local animBatchBuf = buffer.create(8 * Stage.anim.ANIM_CMD_STRIDE)

Stage.ui.bind_viewmodel("combat_hud", "hero_anim_vm", {
    fields = { cadence = "pose_cadence", poise = "poise_ratio" },
    update_hz = 30,
})

Stage.events.when(Stage.events.anim_notify, function(ev)
    Stage.anim.set_motion_db(ev.actor, "locomotion_combat")
    Stage.anim.set_chooser_tags(ev.actor, ev.chooser_mask)
    Stage.anim.set_trajectory_hint(ev.actor, ev.vel, ev.yaw_rad)
    Stage.anim.force_pose_search(ev.actor)
    Stage.anim.set_warp_target(ev.actor, "strike_anchor", ev.target_pos, ev.yaw_rad)
    Stage.anim.play_montage(ev.actor, "cleave_heavy", { rate = 1.1, blend_in_ticks = 4 })
    Stage.anim.crossfade_inertial(ev.actor, "guard_idle", 0.12)
    Stage.anim.set_ik_target(ev.actor, "right_hand", ev.target_pos, { weight = 0.85, space = "world" })
    Stage.anim.set_foot_lock(ev.actor, true)

    -- 52-FACS buffer + Anime PoseCadence + Smear + Active Ragdoll profile + batch_submit.
    buffer.writef32(facsBuf, 0, 0.75)
    Stage.anim.set_facial_weights_buf(ev.actor, facsBuf, 52)
    Stage.anim.set_cadence(ev.actor, "on2s", true)
    Stage.anim.trigger_smear(ev.actor, ev.limb_mask, 0.65, 3)
    Stage.anim.set_physics_profile(ev.actor, "hit_react_pd", ev.limb_mask, 6)
    for i = 0, 7 do Stage.anim.pack_cmd(animBatchBuf, i, ev.actor, 1, i, ev.target_pos, 1.0, 4) end -- op 1: IK target
    Stage.anim.batch_submit(animBatchBuf, 8)
    Stage.audio.set_music_stem("combat_percussion", 0.9, 0.25)
end)
