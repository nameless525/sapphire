// The renderer's debug views (spec §5.12 "Debug views", M1 F5 part 2; the `debug_view` module):
// the passes that draw what a view gathered over the frame, the stand-in fragment stage of the
// views' replays of the main pass, and the wireframe's line indices. `shaders.rs` puts
// frame.wgsl, materials.wgsl and lights.wgsl before it.
//
// A view draws over the finished frame, after post, so no exposure, grade, bloom or temporal AA
// touches its colors: a pixel's color is its value's on the view's scale, at any hour. What it
// reads is its replay of the main pass's stencil and depth, at the scene's size and
// single-sampled, read texel by texel (a smaller scene shows as blocks); the replay drew through
// the main view without temporal AA's jitter (group 1), so the view holds still under TAA. Every
// view with a scale draws its legend: a bar of one cell per value from the scale's bottom to its
// top along the target's bottom-left corner, framed in black.
//
// - Overdraw (`fs_debug_overdraw`): the main pass replayed into a stencil incremented per
//   fragment shaded, the sky counting one where no surface wrote depth. The heat ramp runs over 1
//   to DEBUG_OVERDRAW_SCALE fragments a pixel, log scaled; beyond is white.
// - Light lists (`fs_debug_cluster_lights`, `fs_debug_object_lights`): the local lights the
//   nearest surface walks there, `min(count, frame.lights.w)` of its list, as the anime
//   character, environment and foliage shaders read it. On the clustered path that is the
//   cluster of the pixel's tile and the depth slice of the surfaces' replayed depth there
//   (`light_list`), on the per-object path its instance's list: the surfaces replayed with each
//   instance's count + 1 as the stencil. The ramp runs from 0 to `frame.lights.w`, the most
//   lights a list holds (`LightStats::list_capacity`), log scaled, so one light reads apart from
//   none and red is a full list; a surface without lights is the legend's first grey. Colors are
//   flat but for silhouettes and creases (`debug_edge_shade`); where there is no surface (the
//   sky) the frame shows, dimmed.
// - Wireframe (`fs_debug_wireframe`): every surface's edges replayed as lines over the depth of
//   those that hide them, each line's pixels tagged in the stencil with its shading family, whose
//   tone it takes, over the frame at a fifth of its light. Its line indices come from
//   `cs_debug_lines`.
// - The material views (`fs_debug_material_ids`, `fs_debug_ramp_rows`,
//   `fs_debug_outline_widths`): the values the anime character pipelines' debug entry points
//   wrote where the main pass draws them (`character_debug_values` in anime_character.wgsl, which
//   this program doesn't include, so their codes are mirrored here): each surface pixel's region
//   or the ramp rows it reads, flat but for silhouettes, creases and the borders between
//   materials, and each outline pixel's the same, darker, or its width. Where no character is, the
//   frame shows, dimmed. Terrain writes its values too (`fs_terrain_debug` in terrain_draw.wgsl, M6
//   W13b), which the material IDs view shows: each pixel in its painted layer's color by index, the
//   regions' colors, darker the steeper the ground, with dark diagonal stripes over the slope rule's
//   share of it, and borders between layers darkened; the other two views show no terrain.
// - The scale views (`fs_debug_levels`, `fs_debug_textures`, `fs_debug_culling`, `fs_debug_runs`,
//   M5 X1): the main view's draws replayed with what it culled, each instance's pixels tagged by
//   the level it drew at, its material's worst streamed texture, the views that drew it, or the
//   runs a shadow drew it in; flat colors but for silhouettes and creases, what the main view
//   didn't draw striped, and where nothing drew the frame shows, dimmed.
// - The water views (`fs_debug_water_depth`, `fs_debug_water_shore`, `fs_debug_water_flow`, M6 H7): the values the
//   water's debug fragment stage wrote where a body's surface draws over the depth of what hides it
//   (`fs_water_debug` in water.wgsl, mirrored here): the bed's depth on the heat ramp from 0 to
//   DEBUG_WATER_DEPTH_SCALE metres, the shore distance from 0 to DEBUG_WATER_SHORE_SCALE metres with the bank inside
//   the drawn margin in its own tone, or the current's speed from 0 to DEBUG_WATER_FLOW_SCALE metres a second with
//   its arrows in white or black, whichever reads; white beyond each top. Where no water is, the frame shows,
//   dimmed.
//
// Fragment stages here have one exit each (WARP's shader compiler crashes on an early return
// under a per-pixel condition).

// The light lists, as the surface shaders declare them (lights.wgsl's header has the layout).
@group(0) @binding(2) var<storage, read> light_lists: array<u32>;

// Group 2: what the view's replay gathered, at the scene's size: its stencil (counts, or tags)
// as unsigned integers, and its depth; the material views' group holds their values in place of
// the stencil.
@group(2) @binding(0) var view_stencil: texture_2d<u32>;
@group(2) @binding(1) var view_depth: texture_depth_2d;
@group(2) @binding(2) var view_values: texture_2d<f32>;

// Fragments a pixel at the top of the overdraw view's scale (`debug_view::OVERDRAW_SCALE`).
const DEBUG_OVERDRAW_SCALE: u32 = 16u;
// The light lists' grey for a surface walking no light (`debug_view::NO_LIGHTS`).
const DEBUG_NO_LIGHTS: f32 = 0.15;
// How much of a flat view color shows along silhouettes and creases (`debug_edge_shade`).
const DEBUG_EDGE_SHADE: f32 = 0.55;

// The material views' values (`character_debug_values` in anime_character.wgsl): what drew the
// pixel (x; 0 nothing), and the band modes' codes in place of ramp rows (z).
const DEBUG_DRAWN_SURFACE: f32 = 1.0;
const DEBUG_DRAWN_LINE: f32 = 2.0;
const DEBUG_TWO_BANDS: f32 = -1.0;
const DEBUG_THREE_BANDS: f32 = -2.0;
// Terrain's (`TERRAIN_DEBUG_DRAWN` in terrain_draw.wgsl, M6 W13b): its layer (y), its slope in degrees (z) and
// the slope rule's share (w).
const DEBUG_DRAWN_TERRAIN: f32 = 3.0;
// The water views' values (`fs_water_debug` in water.wgsl, M6 H7): water drew the pixel, or one of the flow's arrows
// over it (x); the bed's depth (y) and the signed shore distance (z), metres; the current's speed, metres a second
// (w).
const DEBUG_DRAWN_WATER: f32 = 4.0;
const DEBUG_DRAWN_WATER_ARROW: f32 = 5.0;
// The water views' tops (`debug_view::WATER_DEPTH_SCALE`, `WATER_SHORE_SCALE`, `WATER_FLOW_SCALE`), each in
// DEBUG_WATER_CELLS cells of its legend, and the bank's tone (`debug_view::WATER_BANK`).
const DEBUG_WATER_DEPTH_SCALE: f32 = 4.0;
const DEBUG_WATER_SHORE_SCALE: f32 = 8.0;
const DEBUG_WATER_FLOW_SCALE: f32 = 4.0;
const DEBUG_WATER_CELLS: u32 = 8u;
const DEBUG_WATER_BANK: vec3<f32> = vec3<f32>(0.55, 0.42, 0.25);
// How dark vertical ground reads in the material IDs view: level ground keeps its layer's color, a wall this
// share of it.
const DEBUG_SLOPE_SHADE: f32 = 0.5;
// The slope rule's stripes' tone.
const DEBUG_SLOPE_TONE: f32 = 0.12;
// Ramp rows (`character_maps::ramp::ROWS`): the day rows of the material IDs, then their night
// rows.
const DEBUG_RAMP_ROWS: u32 = 16u;
const DEBUG_MATERIAL_IDS: u32 = 8u;
// The share of an outline pixel's color the material ID and ramp-row views keep, so lines read
// as lines.
const DEBUG_LINE_SHADE: f32 = 0.45;
// The width view's top, in pixels on a 1080-row target (`debug_view::OUTLINE_WIDTH_SCALE`), and
// its tone for character surfaces (`debug_view::CHARACTER_TONE`).
const DEBUG_OUTLINE_WIDTH_SCALE: u32 = 8u;
const DEBUG_CHARACTER_TONE: f32 = 0.3;
// The ramp-row view's diagonal stripes, in target pixels: the night row's share of them is time
// of day's blend of the two (`frame.day_night`).
const DEBUG_STRIPES: f32 = 8.0;

struct DebugVaryings {
    @builtin(position) position: vec4<f32>,
    // 0 to 1 across the target, y down.
    @location(0) uv: vec2<f32>,
}

// One triangle over the target at the far plane (reverse-Z depth 0), where the sky's stand-in
// passes the depth test as the sky does: only where no surface wrote depth.
@vertex
fn vs_debug_view(@builtin(vertex_index) index: u32) -> DebugVaryings {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: DebugVaryings;
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(corner.x, 1.0 - corner.y);
    return out;
}

// The replays' stand-in fragment stage, whose pipelines write no color: the sky's in the overdraw
// view's replay, and the one the copies that count every fragment a shader runs for draw with in
// place of the real one, which may discard (`Replay::Invocations`). It reads none of the
// vertex stage's outputs, so it fits any of them, and keeps every fragment.
@fragment
fn fs_debug_stand_in() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

// The views' heat ramp at `t` (0 to 1) as a display (sRGB-encoded) color: deep blue, blue,
// cyan, green, yellow, orange, red. Mirrors `debug_view::heat`.
fn debug_heat(t: f32) -> vec3<f32> {
    var stops = array<vec3<f32>, 7>(
        vec3<f32>(0.06, 0.06, 0.30),
        vec3<f32>(0.10, 0.30, 0.95),
        vec3<f32>(0.10, 0.75, 0.90),
        vec3<f32>(0.20, 0.85, 0.30),
        vec3<f32>(0.95, 0.90, 0.15),
        vec3<f32>(1.00, 0.50, 0.05),
        vec3<f32>(0.85, 0.05, 0.05),
    );
    let x = saturate(t) * 6.0;
    let i = min(u32(x), 5u);
    return mix(stops[i], stops[i + 1u], x - f32(i));
}

// Where `count` lights in a list of at most `capacity` sit on the ramp. Mirrors
// `debug_view::light_position`.
fn debug_light_position(count: u32, capacity: u32) -> f32 {
    return log2(1.0 + f32(count)) / log2(1.0 + f32(max(capacity, 1u)));
}

// Where `fragments` a pixel sit on the overdraw ramp. Mirrors `debug_view::overdraw_position`.
fn debug_overdraw_position(fragments: u32) -> f32 {
    return log2(f32(max(fragments, 1u))) / log2(f32(DEBUG_OVERDRAW_SCALE));
}

// A display color as the linear light the target's sRGB encoding turns back into it.
fn debug_linear(display: vec3<f32>) -> vec3<f32> {
    let low = display / 12.92;
    let high = pow((display + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, display <= vec3<f32>(0.04045));
}

// The scene texel under `uv`, in a texture of `size`.
fn debug_texel(uv: vec2<f32>, size: vec2<u32>) -> vec2<i32> {
    return vec2<i32>(min(vec2<u32>(uv * vec2<f32>(size)), size - 1u));
}

// The legend: a bar of `cells` cells along the bottom-left corner, a third of the target's width
// and a fortieth of its height, framed by a pixel of black, cells parted by one where they are
// at least four pixels wide. The cell under `uv` (0 is the scale's bottom), -1 on the frame or a
// parting, -2 elsewhere. `pixel` is `fwidth(uv)`.
fn debug_legend_cell(uv: vec2<f32>, pixel: vec2<f32>, cells: u32) -> i32 {
    let lower = vec2<f32>(0.02, 0.94);
    let upper = vec2<f32>(0.35, 0.965);
    let x = (uv.x - lower.x) / (upper.x - lower.x) * f32(cells);
    let cell_pixels = (upper.x - lower.x) / (f32(cells) * pixel.x);
    let parting = cell_pixels >= 4.0 && fract(x) * cell_pixels < 1.0 && x >= 1.0;
    let outside = any(uv < lower - pixel) || any(uv > upper + pixel);
    let frame = any(uv < lower) || any(uv > upper) || parting;
    let cell = min(i32(x), i32(cells) - 1);
    return select(select(cell, -1, frame), -2, outside);
}

// How much of a flat view color shows at `texel`, whose replayed depth is `depth`: all of it
// inside a surface, 55% along its silhouettes and creases, where the depth bends between the
// texel and its neighbours. Reverse-Z depth (1/z) is affine across a plane's pixels, so its
// second difference is zero on any plane however steep, and large where surfaces meet.
fn debug_edge_shade(texel: vec2<i32>, depth: f32) -> f32 {
    let last = vec2<i32>(textureDimensions(view_depth)) - 1;
    let left = textureLoad(view_depth, clamp(texel - vec2<i32>(1, 0), vec2<i32>(0), last), 0);
    let right = textureLoad(view_depth, clamp(texel + vec2<i32>(1, 0), vec2<i32>(0), last), 0);
    let up = textureLoad(view_depth, clamp(texel - vec2<i32>(0, 1), vec2<i32>(0), last), 0);
    let down = textureLoad(view_depth, clamp(texel + vec2<i32>(0, 1), vec2<i32>(0), last), 0);
    let bend = max(abs(left + right - 2.0 * depth), abs(up + down - 2.0 * depth));
    return select(1.0, DEBUG_EDGE_SHADE, bend > 0.02 * depth);
}

// A light-list view's color: the legend's cell or its frame, else `count` lights on a
// `surface` shaded `shade` (`debug_edge_shade`), or the frame dimmed where there is no surface.
fn debug_lights(legend: i32, count: u32, capacity: u32, surface: bool, shade: f32) -> vec4<f32> {
    var color = vec4<f32>(0.0, 0.0, 0.0, 0.75);
    if surface {
        let heat = debug_heat(debug_light_position(count, capacity));
        let flat = select(vec3<f32>(DEBUG_NO_LIGHTS), heat, count > 0u);
        color = vec4<f32>(debug_linear(flat * shade), 1.0);
    }
    if legend >= 0 {
        let cell = u32(legend);
        let heat = debug_heat(debug_light_position(cell, capacity));
        color = vec4<f32>(debug_linear(select(vec3<f32>(DEBUG_NO_LIGHTS), heat, cell > 0u)), 1.0);
    }
    if legend == -1 {
        color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return color;
}

@fragment
fn fs_debug_overdraw(in: DebugVaryings) -> @location(0) vec4<f32> {
    // One cell per count from 1 to the scale's top, then one for more.
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), DEBUG_OVERDRAW_SCALE + 1u);
    let counted = textureLoad(view_stencil, debug_texel(in.uv, textureDimensions(view_stencil)), 0).r;
    let fragments = select(counted, u32(max(legend, 0)) + 1u, legend >= 0);
    var color = debug_heat(debug_overdraw_position(fragments));
    if fragments > DEBUG_OVERDRAW_SCALE {
        color = vec3<f32>(1.0);
    }
    if legend == -1 {
        color = vec3<f32>(0.0);
    }
    return vec4<f32>(debug_linear(color), 1.0);
}

@fragment
fn fs_debug_cluster_lights(in: DebugVaryings) -> @location(0) vec4<f32> {
    let capacity = frame.lights.w;
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), capacity + 1u);
    let texel = debug_texel(in.uv, textureDimensions(view_depth));
    let depth = textureLoad(view_depth, texel, 0);
    // The list a surface's pixel there walks: its tile and depth slice, from the pixel's center
    // and depth as its `@builtin(position)` holds them.
    let list = light_list(vec4<f32>(vec2<f32>(texel) + 0.5, depth, 1.0), 0u);
    let surface = depth > 0.0;
    var count = 0u;
    if surface && frame.lights.y == LIGHT_LISTS_CLUSTERS {
        count = min(light_lists[list * frame.lights.z], capacity);
    }
    return debug_lights(legend, count, capacity, surface, debug_edge_shade(texel, depth));
}

@fragment
fn fs_debug_object_lights(in: DebugVaryings) -> @location(0) vec4<f32> {
    let capacity = frame.lights.w;
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), capacity + 1u);
    let texel = debug_texel(in.uv, textureDimensions(view_stencil));
    // 0 where no surface was drawn, else its instance's list's count + 1.
    let tag = textureLoad(view_stencil, texel, 0).r;
    let shade = debug_edge_shade(texel, textureLoad(view_depth, texel, 0));
    return debug_lights(legend, max(tag, 1u) - 1u, capacity, tag > 0u, shade);
}

@fragment
fn fs_debug_wireframe(in: DebugVaryings) -> @location(0) vec4<f32> {
    // Each shading family's tone, by its tag - 1 (`debug_view::WIREFRAME_TONES`): the
    // environment's, foliage's, fog cards' and the anime characters'.
    var tones = array<vec3<f32>, 4>(
        vec3<f32>(0.45, 0.85, 1.0),
        vec3<f32>(0.55, 1.0, 0.4),
        vec3<f32>(0.8, 0.6, 1.0),
        vec3<f32>(1.0, 0.72, 0.3),
    );
    // 0 where no line was drawn, else its family's tag.
    let tag = textureLoad(view_stencil, debug_texel(in.uv, textureDimensions(view_stencil)), 0).r;
    var color = vec4<f32>(0.0, 0.0, 0.0, 0.8);
    if tag > 0u {
        color = vec4<f32>(debug_linear(tones[min(tag, 4u) - 1u]), 1.0);
    }
    return color;
}

// Region `region`'s color in the material ID view, display (`debug_view::REGION_COLORS`).
fn debug_region_color(region: u32) -> vec3<f32> {
    var colors = array<vec3<f32>, 8>(
        vec3<f32>(0.9, 0.3, 0.3),
        vec3<f32>(0.95, 0.62, 0.2),
        vec3<f32>(0.92, 0.88, 0.3),
        vec3<f32>(0.4, 0.8, 0.35),
        vec3<f32>(0.3, 0.8, 0.85),
        vec3<f32>(0.3, 0.5, 0.95),
        vec3<f32>(0.65, 0.4, 0.9),
        vec3<f32>(0.95, 0.5, 0.75),
    );
    return colors[min(region, DEBUG_MATERIAL_IDS - 1u)];
}

// Ramp row `row`'s color, display (`debug_view::ramp_row_color`): a day row its material ID's, a
// night row that halfway to a night blue.
fn debug_row_color(row: u32) -> vec3<f32> {
    let color = debug_region_color(row % DEBUG_MATERIAL_IDS);
    let night = mix(color, vec3<f32>(0.1, 0.12, 0.35), 0.5);
    return select(color, night, row >= DEBUG_MATERIAL_IDS);
}

// The band modes' tones in the ramp-row view, display (`debug_view::BAND_TONES`): two bands
// (`DEBUG_TWO_BANDS`), else three.
fn debug_band_tone(code: f32) -> vec3<f32> {
    return select(vec3<f32>(0.5), vec3<f32>(0.75), code == DEBUG_TWO_BANDS);
}

// A line `width` pixels wide on a 1080-row target, display (`debug_view::outline_width_color`).
fn debug_width_color(width: f32) -> vec3<f32> {
    let scale = f32(DEBUG_OUTLINE_WIDTH_SCALE);
    return select(debug_heat(width / scale), vec3<f32>(1.0), width > scale);
}

// Whether `next`, a neighbour's values, is another material's surface than `values`'.
// On terrain, whether it's another layer.
fn debug_other_material(values: vec4<f32>, next: vec4<f32>) -> bool {
    let surfaces = values.x == DEBUG_DRAWN_SURFACE && next.x == DEBUG_DRAWN_SURFACE && next.w != values.w;
    let terrain = values.x == DEBUG_DRAWN_TERRAIN && next.x == DEBUG_DRAWN_TERRAIN && next.y != values.y;
    return surfaces || terrain;
}

// Whether `values` are an anime character's, a surface's or a line's: what the ramp-row and outline-width views
// show.
fn debug_character_drawn(values: vec4<f32>) -> bool {
    return values.x > 0.0 && values.x < DEBUG_DRAWN_TERRAIN;
}

// How much of a character surface's flat color shows at `texel`, whose values are `values`: as
// `debug_edge_shade`, and darkened where the material changes to the right or below too.
fn debug_surface_shade(texel: vec2<i32>, values: vec4<f32>) -> f32 {
    let last = vec2<i32>(textureDimensions(view_values)) - 1;
    let right = textureLoad(view_values, min(texel + vec2<i32>(1, 0), last), 0);
    let below = textureLoad(view_values, min(texel + vec2<i32>(0, 1), last), 0);
    let border = debug_other_material(values, right) || debug_other_material(values, below);
    let edge = debug_edge_shade(texel, textureLoad(view_depth, texel, 0));
    return min(edge, select(1.0, DEBUG_EDGE_SHADE, border));
}

// A material view's color: the legend's cell or its frame (`cell` its cell's color), else
// `tone` where a character drew (`drawn`), else the frame dimmed.
fn debug_values_color(legend: i32, cell: vec3<f32>, drawn: bool, tone: vec3<f32>) -> vec4<f32> {
    var color = vec4<f32>(0.0, 0.0, 0.0, 0.75);
    if drawn {
        color = vec4<f32>(debug_linear(tone), 1.0);
    }
    if legend >= 0 {
        color = vec4<f32>(debug_linear(cell), 1.0);
    }
    if legend == -1 {
        color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return color;
}

@fragment
fn fs_debug_material_ids(in: DebugVaryings) -> @location(0) vec4<f32> {
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), DEBUG_MATERIAL_IDS);
    let texel = debug_texel(in.uv, textureDimensions(view_values));
    let values = textureLoad(view_values, texel, 0);
    let line = values.x == DEBUG_DRAWN_LINE;
    let shade = select(debug_surface_shade(texel, values), DEBUG_LINE_SHADE, line);
    var tone = debug_region_color(u32(max(values.y, 0.0))) * shade;
    // Terrain (M6 W13b): its layer's color, darker the steeper, striped dark over the slope rule's share.
    let slope = mix(1.0, DEBUG_SLOPE_SHADE, clamp(values.z / 90.0, 0.0, 1.0));
    let stripe = fract((in.position.x + in.position.y) / DEBUG_STRIPES) < values.w;
    let terrain = select(tone * slope, vec3<f32>(DEBUG_SLOPE_TONE) * shade, stripe);
    tone = select(tone, terrain, values.x == DEBUG_DRAWN_TERRAIN);
    let cell = debug_region_color(u32(max(legend, 0)));
    return debug_values_color(legend, cell, values.x > 0.0, tone);
}

@fragment
fn fs_debug_ramp_rows(in: DebugVaryings) -> @location(0) vec4<f32> {
    // A cell per row, the day rows and then the night rows, then the band modes'.
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), DEBUG_RAMP_ROWS + 2u);
    let texel = debug_texel(in.uv, textureDimensions(view_values));
    let values = textureLoad(view_values, texel, 0);
    // The day row, or in stripes over time of day's share of the blend, the night row.
    let rows = u32(max(values.z, 0.0));
    let stripe = fract((in.position.x + in.position.y) / DEBUG_STRIPES);
    let row = select(rows % DEBUG_RAMP_ROWS, rows / DEBUG_RAMP_ROWS, stripe < frame.day_night);
    let flat = select(debug_band_tone(values.z), debug_row_color(row), values.z >= 0.0);
    let line = values.x == DEBUG_DRAWN_LINE;
    let tone = flat * select(debug_surface_shade(texel, values), DEBUG_LINE_SHADE, line);
    let index = u32(max(legend, 0));
    let band = select(DEBUG_TWO_BANDS, DEBUG_THREE_BANDS, index > DEBUG_RAMP_ROWS);
    let cell = select(debug_band_tone(band), debug_row_color(index), index < DEBUG_RAMP_ROWS);
    return debug_values_color(legend, cell, debug_character_drawn(values), tone);
}

@fragment
fn fs_debug_outline_widths(in: DebugVaryings) -> @location(0) vec4<f32> {
    // A cell per pixel of width up to the scale's top, then one for wider.
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), DEBUG_OUTLINE_WIDTH_SCALE + 1u);
    let texel = debug_texel(in.uv, textureDimensions(view_values));
    let values = textureLoad(view_values, texel, 0);
    let line = values.x == DEBUG_DRAWN_LINE;
    let surface = vec3<f32>(DEBUG_CHARACTER_TONE) * debug_surface_shade(texel, values);
    let tone = select(surface, debug_width_color(values.w), line);
    let cell = debug_width_color(f32(max(legend, 0)) + 0.5);
    return debug_values_color(legend, cell, debug_character_drawn(values), tone);
}

// Whether `values` are the water's (M6 H7).
fn debug_water_drawn(values: vec4<f32>) -> bool {
    return values.x == DEBUG_DRAWN_WATER || values.x == DEBUG_DRAWN_WATER_ARROW;
}

// `value` on the heat ramp from 0 to `top`, white beyond (`debug_view::water_color`).
fn debug_water_ramp(value: f32, top: f32) -> vec3<f32> {
    return select(debug_heat(value / top), vec3<f32>(1.0), value > top);
}

// The shore view's color for a signed distance `shore` (`debug_view::shore_color`): the bank's tone on land, else the
// ramp.
fn debug_shore_color(shore: f32) -> vec3<f32> {
    return select(debug_water_ramp(shore, DEBUG_WATER_SHORE_SCALE), DEBUG_WATER_BANK, shore < 0.0);
}

// A water view's flat tone at `texel`, whose values are `values`: `flat` shaded along silhouettes and creases.
fn debug_water_tone(texel: vec2<i32>, flat: vec3<f32>) -> vec3<f32> {
    return flat * debug_edge_shade(texel, textureLoad(view_depth, texel, 0));
}

@fragment
fn fs_debug_water_depth(in: DebugVaryings) -> @location(0) vec4<f32> {
    // A cell per step up to the top, then one for deeper.
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), DEBUG_WATER_CELLS + 1u);
    let texel = debug_texel(in.uv, textureDimensions(view_values));
    let values = textureLoad(view_values, texel, 0);
    let tone = debug_water_tone(texel, debug_water_ramp(values.y, DEBUG_WATER_DEPTH_SCALE));
    let step = DEBUG_WATER_DEPTH_SCALE / f32(DEBUG_WATER_CELLS);
    let cell = debug_water_ramp((f32(max(legend, 0)) + 0.5) * step, DEBUG_WATER_DEPTH_SCALE);
    return debug_values_color(legend, cell, debug_water_drawn(values), tone);
}

@fragment
fn fs_debug_water_shore(in: DebugVaryings) -> @location(0) vec4<f32> {
    // The bank's cell, a cell per step up to the top, then one for further.
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), DEBUG_WATER_CELLS + 2u);
    let texel = debug_texel(in.uv, textureDimensions(view_values));
    let values = textureLoad(view_values, texel, 0);
    let tone = debug_water_tone(texel, debug_shore_color(values.z));
    let step = DEBUG_WATER_SHORE_SCALE / f32(DEBUG_WATER_CELLS);
    let cell = debug_shore_color((f32(legend) - 0.5) * step);
    return debug_values_color(legend, cell, debug_water_drawn(values), tone);
}

@fragment
fn fs_debug_water_flow(in: DebugVaryings) -> @location(0) vec4<f32> {
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), DEBUG_WATER_CELLS + 1u);
    let texel = debug_texel(in.uv, textureDimensions(view_values));
    let values = textureLoad(view_values, texel, 0);
    let flat = debug_water_ramp(values.w, DEBUG_WATER_FLOW_SCALE);
    // Its arrows in white over the darker half of the ramp, black over the lighter.
    let light = dot(flat, vec3<f32>(0.2126, 0.7152, 0.0722)) > 0.5;
    let arrow = select(vec3<f32>(1.0), vec3<f32>(0.0), light);
    let tone = select(debug_water_tone(texel, flat), arrow, values.x == DEBUG_DRAWN_WATER_ARROW);
    let step = DEBUG_WATER_FLOW_SCALE / f32(DEBUG_WATER_CELLS);
    let cell = debug_water_ramp((f32(max(legend, 0)) + 0.5) * step, DEBUG_WATER_FLOW_SCALE);
    return debug_values_color(legend, cell, debug_water_drawn(values), tone);
}

// The scale views (M5 X1): the main view's draws replayed unculled (`Walk::Unculled`), each
// instance's pixels tagged in the stencil by what the frame did with it, 1 to the legend's cells; 0
// where nothing drew. A cell's w is 1 where it is striped: what the main view didn't draw, shown in
// diagonal stripes of its color and black so it never reads as a drawn surface.
fn debug_striped(cell: vec4<f32>, position: vec2<f32>) -> vec3<f32> {
    let black = cell.w > 0.5 && fract((position.x + position.y) / DEBUG_STRIPES) >= 0.5;
    return select(cell.rgb, vec3<f32>(0.0), black);
}

// A scale view's color: the legend's cell or its frame (`cell` its cell's), else the pixel's
// `tagged` cell shaded `shade` (`debug_edge_shade`) where a surface drew (`tag` > 0), else the frame
// dimmed.
fn debug_scale_color(
    legend: i32,
    cell: vec4<f32>,
    tag: u32,
    tagged: vec4<f32>,
    shade: f32,
    position: vec2<f32>,
) -> vec4<f32> {
    var color = vec4<f32>(0.0, 0.0, 0.0, 0.75);
    if tag > 0u {
        color = vec4<f32>(debug_linear(debug_striped(tagged, position) * shade), 1.0);
    }
    if legend >= 0 {
        color = vec4<f32>(debug_linear(debug_striped(cell, position)), 1.0);
    }
    if legend == -1 {
        color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return color;
}

// Cells of the levels view's (`debug_view::LEVELS_LEGEND`): level 0, 1, 2, 3 and coarser, held at level 0 by
// rule, culled.
@fragment
fn fs_debug_levels(in: DebugVaryings) -> @location(0) vec4<f32> {
    var cells = array<vec4<f32>, 6>(
        vec4<f32>(0.62, 0.62, 0.62, 0.0),
        vec4<f32>(0.35, 0.78, 0.35, 0.0),
        vec4<f32>(0.95, 0.85, 0.25, 0.0),
        vec4<f32>(0.9, 0.18, 0.15, 0.0),
        vec4<f32>(0.3, 0.55, 0.95, 0.0),
        vec4<f32>(0.95, 0.25, 0.8, 1.0),
    );
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), 6u);
    let texel = debug_texel(in.uv, textureDimensions(view_stencil));
    let tag = textureLoad(view_stencil, texel, 0).r;
    let shade = debug_edge_shade(texel, textureLoad(view_depth, texel, 0));
    let tagged = cells[min(max(tag, 1u), 6u) - 1u];
    return debug_scale_color(legend, cells[u32(max(legend, 0))], tag, tagged, shade, in.position.xy);
}

// Cells of the texture view's (`debug_view::TEXTURES_LEGEND`), by a material's worst streamed texture: as
// wanted, finer than wanted, one, two, three or more levels coarse, not streamed, culled.
@fragment
fn fs_debug_textures(in: DebugVaryings) -> @location(0) vec4<f32> {
    var cells = array<vec4<f32>, 7>(
        vec4<f32>(0.62, 0.62, 0.62, 0.0),
        vec4<f32>(0.3, 0.75, 0.95, 0.0),
        vec4<f32>(0.95, 0.85, 0.25, 0.0),
        vec4<f32>(0.95, 0.55, 0.15, 0.0),
        vec4<f32>(0.9, 0.18, 0.15, 0.0),
        vec4<f32>(0.6, 0.45, 0.9, 0.0),
        vec4<f32>(0.95, 0.25, 0.8, 1.0),
    );
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), 7u);
    let texel = debug_texel(in.uv, textureDimensions(view_stencil));
    let tag = textureLoad(view_stencil, texel, 0).r;
    let shade = debug_edge_shade(texel, textureLoad(view_depth, texel, 0));
    let tagged = cells[min(max(tag, 1u), 7u) - 1u];
    return debug_scale_color(legend, cells[u32(max(legend, 0))], tag, tagged, shade, in.position.xy);
}

// Cells of the culling view's (`debug_view::CULLING_LEGEND`): drawn by the main view and a shadow, the
// main view alone, a shadow alone; culled by the frustum, distance or size.
@fragment
fn fs_debug_culling(in: DebugVaryings) -> @location(0) vec4<f32> {
    var cells = array<vec4<f32>, 6>(
        vec4<f32>(0.62, 0.62, 0.62, 0.0),
        vec4<f32>(0.35, 0.78, 0.35, 0.0),
        vec4<f32>(0.95, 0.55, 0.15, 0.0),
        vec4<f32>(0.95, 0.25, 0.8, 1.0),
        vec4<f32>(0.3, 0.55, 0.95, 1.0),
        vec4<f32>(0.95, 0.85, 0.25, 1.0),
    );
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), 6u);
    let texel = debug_texel(in.uv, textureDimensions(view_stencil));
    let tag = textureLoad(view_stencil, texel, 0).r;
    let shade = debug_edge_shade(texel, textureLoad(view_depth, texel, 0));
    let tagged = cells[min(max(tag, 1u), 6u) - 1u];
    return debug_scale_color(legend, cells[u32(max(legend, 0))], tag, tagged, shade, in.position.xy);
}

// Cells of the runs view's (`debug_view::RUNS_LEGEND`): in a run of 2, of 3 to 8, of 9 or more; alone in
// its call, no shadow, culled.
@fragment
fn fs_debug_runs(in: DebugVaryings) -> @location(0) vec4<f32> {
    var cells = array<vec4<f32>, 6>(
        vec4<f32>(0.35, 0.78, 0.35, 0.0),
        vec4<f32>(0.95, 0.85, 0.25, 0.0),
        vec4<f32>(0.9, 0.18, 0.15, 0.0),
        vec4<f32>(0.62, 0.62, 0.62, 0.0),
        vec4<f32>(0.3, 0.32, 0.42, 0.0),
        vec4<f32>(0.95, 0.25, 0.8, 1.0),
    );
    let legend = debug_legend_cell(in.uv, fwidth(in.uv), 6u);
    let texel = debug_texel(in.uv, textureDimensions(view_stencil));
    let tag = textureLoad(view_stencil, texel, 0).r;
    let shade = debug_edge_shade(texel, textureLoad(view_depth, texel, 0));
    let tagged = cells[min(max(tag, 1u), 6u) - 1u];
    return debug_scale_color(legend, cells[u32(max(legend, 0))], tag, tagged, shade, in.position.xy);
}

// The wireframe's line indices (`debug_view::LineIndices`): the mesh pool's indices in use,
// copied, and each triangle's three edges, two indices each at twice the triangle's position.
// Bindings past the frame group's, which this file's other entry points use.
@group(0) @binding(20) var<storage, read> debug_triangles: array<u32>;
@group(0) @binding(21) var<storage, read_write> debug_lines: array<u32>;

// One triangle per invocation; those past the copied indices write past every draw's range.
@compute @workgroup_size(128)
fn cs_debug_lines(@builtin(global_invocation_id) id: vec3<u32>) {
    let first = id.x * 3u;
    if first + 2u < arrayLength(&debug_triangles) {
        let a = debug_triangles[first];
        let b = debug_triangles[first + 1u];
        let c = debug_triangles[first + 2u];
        let line = id.x * 6u;
        debug_lines[line] = a;
        debug_lines[line + 1u] = b;
        debug_lines[line + 2u] = b;
        debug_lines[line + 3u] = c;
        debug_lines[line + 4u] = c;
        debug_lines[line + 5u] = a;
    }
}
