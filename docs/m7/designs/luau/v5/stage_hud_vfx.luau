--!strict
--@stage
--@grants Stage.sim_read, Stage.camera, Stage.anim, Stage.audio, Stage.ui, Stage.vfx, Stage.render, Stage.events, Stage.foley, Stage.material, Stage.loc, Stage.platform

-- Zero-VM HUD/VFX fast-binds + zero-alloc thermal-aware combat presentation across 11 Stage domains.
Stage.ui.bind_target("hud_target", {
    hp = "hp_ratio",
    name = "name_loc_id",
})

Stage.ui.bind_panel("raid_banner", {
    visible_when = { flag = "raid_gate_open", equals = true },
})

Stage.vfx.bind_receipt("rift_surge", {
    effect = "vfx:arcane/rift_surge",
    scale_by = "gauge_ratio",
})

Stage.events.tick_receipts(function(ev)
    local tier = Stage.platform.thermal_tier()
    Stage.render.set_style_preset(if tier >= 2 then "sanctum_low" else "sanctum_dusk")
    Stage.camera.add_trauma(if tier >= 2 then 0.15 else 0.35)
    Stage.camera.set_fov_kick(if tier >= 2 then 2.0 else 5.5, 0.18)
    Stage.anim.play_combat_contact(ev.target, ev.hit_zone, ev.impulse)
    Stage.audio.post_event("sfx:combat/arcane_clash", ev.pos)
    Stage.audio.music_cue("boss_phase_two", 1.0)
    Stage.material.set_wetness(ev.target, 0.25)

    -- Per-control summary. Loop single contacts with contact_count_fast and contact_at_fast.
    local contacts = Stage.foley.contacts(ev.batch, 1)
    if contacts.count > 0 and tier < 3 then
        Stage.vfx.spawn_beam("vfx:arcane/spark_arc", ev.origin, ev.pos, 0.22)
    end

    -- Zero-alloc primitive varargs formatting (no table literal allocation).
    local label = Stage.loc.format_args("ui.combat.surge_hit", contacts.count)
    Stage.ui.show_toast("combat_banner", label, 1.5)
    Stage.ui.push_screen("boss_phase_overlay")
end)
