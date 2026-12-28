--!strict
--@stage
--@grants Stage.ui, Stage.debug, Stage.events, Stage.map, Stage.profiler

-- Dev-only Stage.profiler (Stage bit 19) & zero-alloc Stage.debug overlay; 0 B shipping when IS_DEV is false.
if not Stage.IS_DEV then
    return
end

local navPolyBuf = buffer.create(64 * 12)

Stage.events.frame_ui(function(ev: StageUiFrame)
    Stage.profiler.begin_zone("hud_debug_overlay")
    Stage.profiler.scope_begin(1)
    Stage.profiler.counter("visible_markers", #ev.markers)

    local screen = Stage.map.world_to_screen(ev.focus_pos)
    Stage.debug.draw_capsule(ev.focus_pos, 0.4, 1.8, "cyan")
    local nPts = math.min(#ev.nav_points, 64)
    for i = 1, nPts do
        local p = ev.nav_points[i]
        local off = (i - 1) * 12
        buffer.writef32(navPolyBuf, off, p.x)
        buffer.writef32(navPolyBuf, off + 4, p.y)
        buffer.writef32(navPolyBuf, off + 8, p.z)
    end
    Stage.debug.draw_polyline_buf(navPolyBuf, nPts, 0xFF32CD32)

    local live_bytes, hook_allocs, _fuel_used, _slab_cap = Stage.profiler.vm_stats_fast()
    -- Zero-alloc format ID draw (no string.format or table allocation before assert_zero_allocs).
    Stage.debug.draw_text_id(screen, 1, live_bytes, hook_allocs)

    Stage.profiler.assert_zero_allocs()
    Stage.profiler.scope_end(1)
    Stage.profiler.end_zone("hud_debug_overlay")
end)
