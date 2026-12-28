--!strict
--@stage
--@grants anim, debug, sim_read, foley, events, ui

-- SapphireHostApi v5.3 Stage physics debug overlays (IS_DEV gated) & D3/D9/D10 contact FX bridge:
-- zero-alloc ContactEvent48 receipt unpacking, PhysicsDebugFlag BitMask64, polyline buffer draw,
-- Stage.sim_read.physics_stats, D3 cloth pins/response level, D9 soft-tissue impulse & D10 fluid strand.
local POLYLINE_PTS = buffer.create(16 * 12) -- 16 x f32x3 (192 B)
local DEFAULT_PIN_MASK = BitMask.empty() :: BitMask64<ClothPinSlot>

if Stage.IS_DEV then
    local OVERLAY_FLAGS = PhysicsDebugFlag.mask(
        PhysicsDebugFlag.COLLIDERS,
        PhysicsDebugFlag.CONTACTS,
        PhysicsDebugFlag.JOINTS,
        PhysicsDebugFlag.VEHICLE_WHEELS
    )
    Stage.debug.set_physics_overlay(OVERLAY_FLAGS)
end

Stage.events.frame_ui(function(ev: StageUiFrame)
    local stats = Stage.sim_read.physics_stats()
    if Stage.IS_DEV then
        local player = Stage.sim_read.local_player()
        if player then
            Stage.debug.draw_physics_body(player, 0xFF44CCFF)
        end
        local pts = ev.nav_points
        if #pts > 0 then
            local n = math.min(#pts, 16)
            for i = 0, n - 1 do
                local p = pts[i + 1]
                local off = i * 12
                buffer.writef32(POLYLINE_PTS, off + 0, p.x)
                buffer.writef32(POLYLINE_PTS, off + 4, p.y)
                buffer.writef32(POLYLINE_PTS, off + 8, p.z)
            end
            Stage.debug.draw_polyline_buf(POLYLINE_PTS, n, 0xFF00FF88)
        end
        if stats.active_bodies > 0 then
            Stage.debug.draw_text_id(vector.create(24, 24, 0), 101, stats.active_bodies, stats.contact_count)
        end
    end
end)

Stage.events.tick_receipts(function(ev: StageTickReceipts)
    local _fc = Stage.foley.contact_count_fast(ev.batch, 1)
end)

Stage.events.when(Stage.events.physics_contact_fx, function(ev)
    if ev.count <= 0 then return end
    local hero = Stage.sim_read.local_player()
    if not hero then return end

    local peakImpulse = buffer.readf32(ev.contacts_buf, 28)
    local nx = buffer.readf32(ev.contacts_buf, 32)
    local ny = buffer.readf32(ev.contacts_buf, 36)
    local nz = buffer.readf32(ev.contacts_buf, 40)

    if peakImpulse >= 60.0 then
        Stage.anim.set_response_level(hero, "bodies")
        Stage.anim.scale_response_strength(hero, "torso", 1.15, 6)
        Stage.anim.set_cloth_pin_mask(hero, DEFAULT_PIN_MASK, 4)
        Stage.anim.apply_soft_tissue_impulse(
            hero,
            4,
            vector.create(nx * peakImpulse, ny * peakImpulse, nz * peakImpulse),
            0.22
        )
        Stage.anim.spawn_fluid_strand(hero, "chest_impact", hero, "left_hand", "viscous_spark")
    else
        Stage.anim.set_response_level(hero, "springs")
    end
end)
