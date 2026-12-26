// Falling rain, snow, hail and dust (M6 W6 and Y5; `sapphire_render::precipitation`, whose docs have the
// design): one instanced draw a layer of the weather's precipitation, four vertices a drop and nothing
// kept between frames but the far sheets' phases, which the CPU sums. Each drop is a hash of its index
// and its slot's cycle (`procedural_particles.wgsl`), in a box about the camera that the world's drops
// wrap through, so the camera moving moves none of them; it falls and drifts in the wind (`wind.wgsl`)
// as it blew when the drop was born, for one cycle of its slot, and is born again elsewhere, so a gust
// bends the rain without any drop leaping. Below the shelter's height it collapses, a splash on the
// occluder's top standing in for the first moments of its fall past it, and a hailstone hops once
// off it; below the water's surface it collapses with no splash, the water's own rain rings standing
// in for one. A layer's first instances are its far sheets: large veils behind the box, facing the
// camera, under its drops. The program is frame.wgsl, materials.wgsl, wind.wgsl,
// procedural_particles.wgsl, then this file.

// `precipitation::AFTER_RESOLVE_CONSTANT`: this pipeline draws over temporal AA's resolved frame, at
// the output's size, unjittered, testing depth by hand against the scene prepass's; otherwise at the
// end of the main pass, against its depth.
override PRECIPITATION_AFTER_RESOLVE: bool = false;
// `precipitation::STORM_CONSTANT` (M6 Y5): hail, dust and the far sheets. Off, everything Y5 added
// compiles out and the draw is W6's to the instruction (`--precipitation-kinds rain-snow`).
override PRECIPITATION_STORM: bool = false;
// `precipitation::CURL_CONSTANT` (M6 Y5, the tier's): a drop's drift takes its kind's share of the
// stateless include's ABC flow, by the field's turbulence. Off on Mobile-Low.
override PRECIP_CURL: bool = false;
// `precipitation::SPLASHES_CONSTANT` (the tier's, M6 Z3): rain splashes and hail hops on what it lands
// on. Off on Mobile-Low, where the drops beneath the shelter's top collapse and nothing compiles in.
override PRECIPITATION_SPLASHES: bool = true;
// `precipitation::WATER_CONSTANT` (M6 H6b): a drop ends at the water's rest surface, the stage's map of it about
// the eye (`precipitation_water`). Set where the pipeline takes the water's fog, so a zone without water compiles
// none of it.
override PRECIPITATION_WATER: bool = false;
// `precipitation::SHEET_TABLE_CONSTANT` (M6 Y5e, the tier's `sheet_streaks`, the arm `--sheet-streaks table`): the
// far sheets' streaks read their columns' draws from the kind's table (`precipitation_streaks`) where it holds them,
// the hash's bits; off, as on every tier since its kill line (line 78), they hash at every pixel.
override PRECIPITATION_SHEET_TABLE: bool = false;

// A layer's kind (`PrecipitationKind`'s order).
const PRECIPITATION_RAIN: u32 = 0u;
const PRECIPITATION_SNOW: u32 = 1u;
const PRECIPITATION_HAIL: u32 = 2u;
const PRECIPITATION_DUST: u32 = 3u;
// What a drop draws as. A far sheet is `PRECIPITATION_SHEET` with its index above the low four bits.
const PRECIPITATION_STREAK: u32 = 0u;
const PRECIPITATION_FLAKE: u32 = 1u;
const PRECIPITATION_SPLASH: u32 = 2u;
const PRECIPITATION_PELLET: u32 = 3u;
const PRECIPITATION_SHEET: u32 = 4u;
// The hash's draws a drop takes: where it starts, and its slot's phase.
const PRECIPITATION_DRAW_X: u32 = 0u;
const PRECIPITATION_DRAW_Y: u32 = 1u;
const PRECIPITATION_DRAW_Z: u32 = 2u;
const PRECIPITATION_DRAW_PHASE: u32 = 3u;
const PRECIPITATION_DRAW_SWAY: u32 = 4u;
// Over what share of its cycle a drop fades in and out, and of the box's half it fades at an edge.
const PRECIPITATION_CYCLE_FADE: f32 = 0.1;
const PRECIPITATION_EDGE_FADE: f32 = 0.15;
// The narrowest a drop draws, in output pixels: thinner, it would shimmer between pixels.
const PRECIPITATION_MIN_PIXELS: f32 = 0.6;
// The least share of its opacity a far streak keeps as it thins to the narrowest a pixel holds (M6 N16).
const PRECIPITATION_FAR_RAIN: f32 = 0.35;
// How far a drop may lie behind a surface and still show, in meters of view depth.
const PRECIPITATION_SOFT: f32 = 0.1;
// How much of the sky's light a drop gives back, and of the key light: a streak of rain reads paler than
// what stands behind it (M6 N16), and a snowflake's ice scatters the light back whiter still.
const PRECIPITATION_RAIN_LIGHT: vec2<f32> = vec2<f32>(2.4, 0.2);
const PRECIPITATION_SNOW_LIGHT: vec2<f32> = vec2<f32>(1.6, 0.4);
// Hail is ice, bright as snow in the key light; dust is matte, the sky's and the sun's light alike.
const PRECIPITATION_HAIL_LIGHT: vec2<f32> = vec2<f32>(1.5, 0.6);
const PRECIPITATION_DUST_LIGHT: vec2<f32> = vec2<f32>(1.0, 0.35);
// Hail's hop: the pull that brings it down, m/s², and the share of its drift it carries on across.
const PRECIPITATION_GRAVITY: f32 = 9.81;
const PRECIPITATION_HOP_CARRY: f32 = 0.5;
// The most a drop's shelter test steps upwind, meters across a meter down (M6 Y5).
const PRECIPITATION_STEP_MOST: f32 = 2.0;
// The curl: the flow's cells a meter, and how fast the field drifts through them, cells a second.
const PRECIPITATION_CURL_CELLS: f32 = 0.16;
const PRECIPITATION_CURL_DRIFT: f32 = 0.12;
// The far sheets: the nearest's and the farthest's distance from the eye, meters (a layer's sheets
// spaced evenly in the ratio between them), their height over their distance, and how far behind a
// surface a sheet still shows, meters of view depth.
const PRECIPITATION_SHEET_NEAR: f32 = 30.0;
const PRECIPITATION_SHEET_FAR: f32 = 150.0;
const PRECIPITATION_SHEET_HEIGHT: f32 = 0.6;
const PRECIPITATION_SHEET_SOFT: f32 = 8.0;
// Over how many meters above the shelter's top (the ground, or a roof) a sheet fades out.
const PRECIPITATION_SHEET_GROUND: f32 = 3.0;
// A sheet's pattern: streaks' spacing and length for rain and hail, billows' size for snow and dust,
// in meters, and how fast the billows churn, cells a second.
const PRECIPITATION_SHEET_SPACING: f32 = 1.5;
const PRECIPITATION_SHEET_LENGTH: f32 = 7.0;
// The far sheets whose streaks the kind's table holds, and the columns a sheet holds there, its stride (M6 Y5e,
// `precipitation::STREAK_SHEETS` and `STREAK_COLUMNS`): the most sheets a tier draws, and more columns than any of
// them rounds its ring to.
const PRECIPITATION_STREAK_SHEETS: u32 = 3u;
const PRECIPITATION_STREAK_COLUMNS: u32 = 512u;
const PRECIPITATION_SHEET_BILLOW: f32 = 14.0;
const PRECIPITATION_SHEET_CHURN: f32 = 0.04;
// The billows' weights on the read (0.25) of their two octaves' sums (the second at half the first), and the
// square root of 2, by which a sine and a cosine of one angle sum to one sine an eighth of a turn on (M6 Y5b).
const PRECIPITATION_BILLOW_FIRST: f32 = 0.125;
const PRECIPITATION_BILLOW_SECOND: f32 = 0.0625;
const PRECIPITATION_SQRT_2: f32 = 1.41421356237310;

// One layer (`precipitation::GpuLayer`, 144 bytes at a 256-byte stride): the draw's uniform.
struct PrecipitationLayer {
    // x: the kind; y: its drops; z: 0 (splashes are `PRECIPITATION_SPLASHES`, M6 Z3); w: its kind's seed.
    counts: vec4<u32>,
    // x: fall speed along the path, m/s (snow keeps its starting speed here);
    // y: meters a second of drift a unit of wind; z: a drop's half width, m;
    // w: a streak's length in seconds of its fall.
    motion: vec4<f32>,
    // x: the box's half width; y: its half height; z: how far above the eye its centre is; w: opacity.
    shape: vec4<f32>,
    // rgb: how much light it gives back; a: a splash's seconds.
    color: vec4<f32>,
    // The shelter map's place (frame.wgsl's `shelter_height`).
    shelter: vec4<f32>,
    // M6 Y5. x: the curl's reach at full turbulence, m; y: its far sheets, before its drops; z: a sheet's
    // opacity; w: hail's speed off what it lands on, m/s (0 for the other kinds).
    storm: vec4<f32>,
    // M6 Y5, the far sheets' phases, summed on the CPU a frame so a change of speed or wind never
    // jumps them. x: how far the pattern has fallen, m, wrapped to whole periods; y: the first carry's
    // weight, the second's its rest. z (M6 Z3): the drops' cycles, the same fall in the box's heights,
    // wrapped to whole periods of the hash's 256, so a blend of speed and the clock's wrap move no drop.
    // w: the seconds one of those cycles takes at the layer's speed now (snow's too, whose path keeps its
    // starting speed).
    phases: vec4<f32>,
    // M6 Y5: the wind's two carries of the sheets' pattern, m (xy the first, zw the second), each
    // bounded and set back while its weight is nought.
    carries: vec4<f32>,
    // M6 H6b: the water's map's place, as `shelter` is the shelter's (`frame.wgsl`'s `shelter_height`).
    water: vec4<f32>,
}

@group(2) @binding(8) var<uniform> precipitation: PrecipitationLayer;
@group(2) @binding(9) var<uniform> wind: WindUniforms;
// Read by the drops in the vertex stage and by the far sheets' fragments.
@group(2) @binding(10) var precipitation_shelter: texture_2d<u32>;
// Read only after the resolve.
@group(2) @binding(11) var precipitation_scene_depth: texture_depth_2d;
// The water's rest surface about the eye (M6 H6b), in the shelter's encoding: read by the drops under
// PRECIPITATION_WATER alone.
@group(2) @binding(12) var precipitation_water: texture_2d<u32>;
// The far sheets' streak table of the layer's kind (M6 Y5e, `precipitation::StreakTable`, 12 KiB), selected by a
// dynamic offset: read under PRECIPITATION_SHEET_TABLE alone.
struct PrecipitationStreaks {
    // Each column's two hashes, its draws' words, entry `sheet * PRECIPITATION_STREAK_COLUMNS + column`, two entries a
    // vector (the even one's in xy).
    words: array<vec4<u32>, 768>,
}
@group(2) @binding(13) var<uniform> precipitation_streaks: PrecipitationStreaks;
// Froxel fog's gathered light and its sampler (M6 V14b, `froxel_lookup.wgsl`), which only
// `fs_precipitation_froxels` reads: its pipeline's group 3 alone binds them.
@group(3) @binding(0) var precipitation_froxels: texture_3d<f32>;
@group(3) @binding(1) var precipitation_froxel_sampler: sampler;

struct PrecipitationVaryings {
    @builtin(position) clip_position: vec4<f32>,
    // x across the drop, y along it, each -1 to 1.
    @location(0) uv: vec2<f32>,
    // rgb: its light, fogged; a: its opacity, or a far sheet's churn (`precipitation_sheet_churn`), whose opacity
    // is its layer's (M6 Y5b).
    @location(1) color: vec4<f32>,
    // What it draws as; a far sheet's index above the low four bits.
    @location(2) @interpolate(flat) shape: u32,
}

fn precipitation_clip(world: vec3<f32>) -> vec4<f32> {
    if PRECIPITATION_AFTER_RESOLVE {
        return view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
    }
    return view.clip_from_world * vec4<f32>(world, 1.0);
}

// A drop that draws nothing: every corner at one point outside the view.
fn precipitation_none() -> PrecipitationVaryings {
    return PrecipitationVaryings(vec4<f32>(2.0, 2.0, 2.0, 1.0), vec2<f32>(0.0), vec4<f32>(0.0), PRECIPITATION_STREAK);
}

// A far sheet's place (M6 Y5): a level quad facing the camera's level forward, `sheet` of the layer's
// `count` spaced from PRECIPITATION_SHEET_NEAR to _FAR, wide enough to fill the view there and as tall
// as its distance times PRECIPITATION_SHEET_HEIGHT above and below the eye. A function of the eye and
// its heading alone, which the fragment stage takes again to find where on the sheet it is.
struct PrecipitationSheet {
    center: vec3<f32>,
    across: vec3<f32>,
    // Its half width and half height, meters.
    half: vec2<f32>,
    // How far it stands from the eye, meters.
    distance: f32,
}

fn precipitation_sheet_place(sheet: u32, count: u32) -> PrecipitationSheet {
    let share = (f32(sheet) + 0.5) / f32(max(count, 1u));
    let distance = PRECIPITATION_SHEET_NEAR * pow(PRECIPITATION_SHEET_FAR / PRECIPITATION_SHEET_NEAR, share);
    let half_width = 1.5 * distance / view.clip_from_view[0][0] + 4.0;
    return precipitation_sheet_at(precipitation_sheet_forward(), distance, half_width);
}

// The camera's level forward, (x, z): where every far sheet faces from. It looks down its -Z: level, or along -Z
// where it looks straight down.
fn precipitation_sheet_forward() -> vec2<f32> {
    let v = view.view_from_world;
    let level = -vec2<f32>(v[0].z, v[2].z);
    let level_length = length(level);
    return select(vec2<f32>(0.0, -1.0), level / max(level_length, 1e-6), level_length > 1e-4);
}

// The sheet `distance` meters along the level `forward`, `half_width` meters to each side (what the fused sheets'
// fragments take from their flat varyings, M6 Y5c).
fn precipitation_sheet_at(forward: vec2<f32>, distance: f32, half_width: f32) -> PrecipitationSheet {
    var place: PrecipitationSheet;
    place.center = view.position.xyz + vec3<f32>(forward.x, 0.0, forward.y) * distance;
    place.across = vec3<f32>(-forward.y, 0.0, forward.x);
    place.distance = distance;
    place.half = vec2<f32>(half_width, PRECIPITATION_SHEET_HEIGHT * distance);
    return place;
}

// Where on its sheet a corner coordinate lies, in the world.
fn precipitation_sheet_point(place: PrecipitationSheet, uv: vec2<f32>) -> vec3<f32> {
    return place.center + place.across * (uv.x * place.half.x) + vec3<f32>(0.0, uv.y * place.half.y, 0.0);
}

// How much of the sky's and the key light a kind gives back.
fn precipitation_light_shares(kind: u32) -> vec2<f32> {
    var shares = PRECIPITATION_RAIN_LIGHT;
    if kind == PRECIPITATION_SNOW {
        shares = PRECIPITATION_SNOW_LIGHT;
    } else if kind == PRECIPITATION_HAIL {
        shares = PRECIPITATION_HAIL_LIGHT;
    } else if kind == PRECIPITATION_DUST {
        shares = PRECIPITATION_DUST_LIGHT;
    }
    return shares;
}

// The light a far sheet of the layer gives back, before the fog: as its drops'.
fn precipitation_sheet_light() -> vec3<f32> {
    let shares = precipitation_light_shares(precipitation.counts.x);
    return precipitation.color.rgb
        * (ambient_light(vec3<f32>(0.0, 1.0, 0.0)) * shares.x + frame.sun_radiance.rgb * shares.y);
}

// The share of far sheet `sheet`'s billows that is the same at every one of its pixels (M6 Y5b): the two octaves'
// churn through time, the ABC flow's terms that read its third cell, which the vertex stage pays once for the
// sheet's four corners in place of every pixel of it. 0.25 of `particles_abc_flow`'s x and z summed, of the cells
// `precipitation_sheet_billows` reads.
fn precipitation_sheet_churn(sheet: u32) -> f32 {
    let cell = frame.time.x * PRECIPITATION_SHEET_CHURN + f32(sheet) * 0.37;
    let twice = cell * 2.0 + STATELESS_OCTAVE_OFFSET.z;
    return PRECIPITATION_BILLOW_FIRST * sin(PARTICLES_TAU * fract(cell))
        + PRECIPITATION_BILLOW_SECOND * sin(PARTICLES_TAU * fract(twice));
}

// Far sheet `sheet` of the layer (M6 Y5), lit as its drops are and fogged at each corner.
fn precipitation_sheet(vertex: u32, sheet: u32) -> PrecipitationVaryings {
    let place = precipitation_sheet_place(sheet, u32(precipitation.storm.y));
    let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u)) * 2.0 - 1.0;
    let world = precipitation_sheet_point(place, corner);
    let light = precipitation_sheet_light();
    var out: PrecipitationVaryings;
    out.clip_position = precipitation_clip(world);
    out.uv = corner;
    out.color = vec4<f32>(fogged_anywhere(light, world, 1.0), precipitation_sheet_churn(sheet));
    out.shape = PRECIPITATION_SHEET | (sheet << 4u);
    return out;
}

@vertex
fn vs_precipitation(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> PrecipitationVaryings {
    // A layer's far sheets are the first instances of its uniform's draw, farthest first (M6 Y5). A lone layer
    // draws its sheets and drops in that one call; in a blend, its drops draw after every layer's sheets,
    // through a copy of its uniform that names none (M6 Y6; a lone layer's copy is written but unused), so they
    // blend over every sheet, as the nearer over the farther, and keep the index, and the hash, they had past
    // them.
    var index = instance;
    if PRECIPITATION_STORM {
        let sheets = u32(precipitation.storm.y);
        if index < sheets {
            return precipitation_sheet(vertex, sheets - 1u - index);
        }
        index -= sheets;
    }
    let layer = precipitation;
    let kind = layer.counts.x;
    let fall = layer.motion.x;
    let half = vec3<f32>(layer.shape.x, layer.shape.y, layer.shape.x);
    let center = view.position.xyz + vec3<f32>(0.0, layer.shape.z, 0.0);

    // Its slot's cycle: one fall through the box's height, from a phase of its own. The layer's falls
    // are summed on the CPU (`layer.phases.z`), never the clock times the speed, so a change of speed
    // changes how fast the drops fall, never where they are (M6 Z3).
    let slot = particles_hash(index ^ layer.counts.w);
    let period = 2.0 * half.y / fall;
    let cycles = layer.phases.z + particles_unit(slot, PRECIPITATION_DRAW_PHASE);
    let cycle = floor(cycles);
    let share = cycles - cycle;
    let age = share * period;
    let wrapped = cycle - 256.0 * floor(cycle / 256.0);
    let key = particles_hash(slot ^ particles_hash(u32(wrapped)));
    let unit = vec3<f32>(
        particles_unit(key, PRECIPITATION_DRAW_X),
        particles_unit(key, PRECIPITATION_DRAW_Y),
        particles_unit(key, PRECIPITATION_DRAW_Z),
    );
    let start = (unit * 2.0 - 1.0) * half;

    // Falling, and drifting in the air where it falls, its gust and turbulence as they blew when the drop was
    // born. Its place is its speed times its age, so air changing under it would shove it by its whole age's
    // worth of the change: late in a slow fall, several times faster than the wind and as often against it.
    // Born before the wind clock's wrap, its time is below 0, where every oscillator still reads its own cycle.
    let still = particles_wrap(start + vec3<f32>(0.0, -fall * age, 0.0), center, half);
    var birth = wind.current;
    birth.time.x -= share * layer.phases.w;
    let air = wind_air(birth, 0u, still) * layer.motion.y;
    let velocity = vec3<f32>(air.x, -fall, air.z);
    var position = start + velocity * age;
    if kind == PRECIPITATION_SNOW {
        // A flake flutters across its fall.
        let sway = particles_turn(fract(age * 0.35 + particles_unit(key, PRECIPITATION_DRAW_SWAY)));
        position += vec3<f32>(sway.x, 0.0, sway.y) * 0.25;
    }
    if PRECIP_CURL {
        // Curling (M6 Y5): its kind's share of the include's ABC flow where it falls, the flow's cells
        // drifting with the frame's time, scaled by the field's turbulence: a displacement, not a speed,
        // so a drop late in its fall moves no faster than one early, and calm air curls nothing.
        let cells = still * PRECIPITATION_CURL_CELLS
            + vec3<f32>(0.0, -1.0, 0.5) * (PRECIPITATION_CURL_DRIFT * frame.time.x);
        position += particles_abc_flow(cells) * (layer.storm.x * wind.current.time.z);
    }
    let offset = position - center;
    let wrapped_offset = offset - 2.0 * half * floor(offset / (2.0 * half) + 0.5);
    position = center + wrapped_offset;
    let edge = clamp((half - abs(wrapped_offset)) / (half * PRECIPITATION_EDGE_FADE), vec3<f32>(0.0), vec3<f32>(1.0));
    let born = saturate(share / PRECIPITATION_CYCLE_FADE) * saturate((1.0 - share) / PRECIPITATION_CYCLE_FADE);
    var opacity = layer.shape.w * min(min(edge.x, edge.y), edge.z) * born;

    // Under the shelter: collapsed, or a splash on its top for the first moments past it. A drop is
    // tested by its lowest point, so a streak whose middle is still above a roof never reaches under it.
    let slant = velocity.xz / fall;
    // Whether it fell through the box's floor this cycle: wrapped back up above where it started.
    let top = start.y - center.y;
    let fell_through = wrapped_offset.y > top - 2.0 * half.y * floor(top / (2.0 * half.y) + 0.5);
    var shape = select(PRECIPITATION_STREAK, PRECIPITATION_FLAKE, kind == PRECIPITATION_SNOW);
    // A mote of dust is soft and round as a flake is; a hailstone a short pellet along its fall.
    let mote = PRECIPITATION_STORM && kind == PRECIPITATION_DUST;
    let hail = PRECIPITATION_STORM && kind == PRECIPITATION_HAIL;
    if mote {
        shape = PRECIPITATION_FLAKE;
    } else if hail {
        shape = PRECIPITATION_PELLET;
    }
    var axis = normalize(velocity);
    var half_size = vec2<f32>(layer.motion.z, 0.5 * length(velocity) * layer.motion.w);
    var reach = select(half_size.y * abs(axis.y), half_size.x, kind == PRECIPITATION_SNOW);
    if mote {
        reach = half_size.x;
    }
    // How far a drop reads the shelter upwind of it: its slant, but no farther than
    // PRECIPITATION_STEP_MOST meters across a meter down (dust on a gale), so a mote under a roof never
    // reads the open ground tens of meters upwind of it (M6 Y5).
    var step = slant;
    if PRECIPITATION_STORM {
        step = slant * min(1.0, PRECIPITATION_STEP_MOST / max(length(slant), 1e-6));
    }
    var low = position.y - reach;
    let above = shelter_height(precipitation_shelter, layer.shelter, position.xz);
    var back = position.xz - step * max(above - low, 0.0);
    var roof = shelter_height(precipitation_shelter, layer.shelter, back);
    if hail && fell_through && low >= roof && PRECIPITATION_SPLASHES {
        // A hailstone that fell through the box's floor this cycle came back in at its top: while the hop
        // it would have made, had it fallen on a box's height lower, lasts (and it landed this cycle, above
        // the box floor's fade, so the hop shows in full), the hop draws in its place; otherwise, and on a tier with
        // no hops, it falls (M6 Y5). Landing in the box and this cycle already implies it fell through.
        let fallen = low - 2.0 * half.y;
        let fallen_back = position.xz - step * max(above - fallen, 0.0);
        let fallen_roof = shelter_height(precipitation_shelter, layer.shelter, fallen_back);
        let fallen_past = (fallen_roof - fallen) / fall;
        let shows = fallen_roof >= center.y - half.y * (1.0 - PRECIPITATION_EDGE_FADE);
        let hopping = fallen_past > 0.0 && fallen_past < 2.0 * layer.storm.w / PRECIPITATION_GRAVITY;
        if shows && hopping && fallen_past <= age {
            low = fallen;
            back = fallen_back;
            roof = fallen_roof;
        }
    }
    if PRECIPITATION_WATER {
        // Under the water's rest surface, where no roof stands over it: collapsed whole, as under a roof, its
        // splash the rings the rain draws on the water itself (M6 H6 and H6b). A drop is tested by its lowest point
        // at its own column, so a streak touching the surface ends there.
        let surface = shelter_height(precipitation_water, layer.water, position.xz);
        if low < surface && surface >= roof {
            return precipitation_none();
        }
    }
    if low < roof {
        let past = (roof - low) / fall;
        if hail {
            // One hop off the occluder's top, in closed form from the moment it landed: up at the
            // layer's speed off it, down under gravity, carrying on across with half its drift, and
            // gone when it lands again, faded by where the hop is, not where the hidden fall is.
            // Mobile-Low, without splashes, has no hop either.
            let hop = layer.storm.w;
            let lasts = 2.0 * hop / PRECIPITATION_GRAVITY;
            // A hop is of a landing this cycle: a slot born under the shelter shows none.
            if !PRECIPITATION_SPLASHES || past >= lasts || past > age {
                return precipitation_none();
            }
            let rise = past * (hop - 0.5 * PRECIPITATION_GRAVITY * past);
            let carried = back + velocity.xz * (PRECIPITATION_HOP_CARRY * past);
            position = vec3<f32>(carried.x, roof + layer.motion.z + rise, carried.y);
            shape = PRECIPITATION_FLAKE;
            half_size = vec2<f32>(layer.motion.z);
            let hopped = clamp(
                (half - abs(position - center)) / (half * PRECIPITATION_EDGE_FADE),
                vec3<f32>(0.0),
                vec3<f32>(1.0),
            );
            opacity = layer.shape.w * min(min(hopped.x, hopped.y), hopped.z) * born
                * saturate((lasts - past) / (0.3 * lasts));
        } else {
            let splashing = kind == PRECIPITATION_RAIN && PRECIPITATION_SPLASHES && past < layer.color.a;
            if !splashing {
                return precipitation_none();
            }
            let grown = past / layer.color.a;
            position = vec3<f32>(back.x, roof + 0.02, back.y);
            shape = PRECIPITATION_SPLASH;
            axis = vec3<f32>(0.0, 1.0, 0.0);
            half_size = vec2<f32>(0.05 + 0.1 * grown, 0.02 + 0.03 * grown) * (layer.motion.z / 0.006);
            opacity *= 1.0 - grown;
        }
    } else if kind == PRECIPITATION_SNOW || mote {
        half_size = vec2<f32>(layer.motion.z);
    }

    // At least the narrowest a pixel holds, at its distance.
    let to_eye = view.position.xyz - position;
    let distance = length(to_eye);
    // After the resolve it draws at the output's size, `view.lines.x` times the scene's.
    let rows = select(view.viewport.y, view.viewport.y * view.lines.x, PRECIPITATION_AFTER_RESOLVE);
    let pixel = 2.0 * distance / (view.clip_from_view[1][1] * rows);
    let drawn = max(half_size.x, PRECIPITATION_MIN_PIXELS * pixel);
    if kind == PRECIPITATION_RAIN {
        // A streak drawn wider than it is thins, so the rain fades with distance (M6 N16): by the square root of
        // how much wider, and never below a share, so the far rain over the sky still reads (the fresh review).
        opacity *= max(sqrt(half_size.x / drawn), PRECIPITATION_FAR_RAIN);
    }
    half_size.x = drawn;
    if PRECIPITATION_STORM && shape == PRECIPITATION_PELLET {
        // A hailstone stays a pellet at any distance: at least as long as it is wide.
        half_size.y = max(half_size.y, half_size.x);
    }
    let v = view.view_from_world;
    var across = vec3<f32>(v[0].x, v[1].x, v[2].x);
    var along = vec3<f32>(v[0].y, v[1].y, v[2].y);
    if shape == PRECIPITATION_STREAK || (PRECIPITATION_STORM && shape == PRECIPITATION_PELLET) {
        let side = cross(axis, to_eye / max(distance, 1e-6));
        across = select(across, normalize(side), dot(side, side) > 1e-8);
        along = axis;
    }
    let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u)) * 2.0 - 1.0;
    let world = position + across * corner.x * half_size.x + along * corner.y * half_size.y;

    // Lit by the sky above and a little of the key light, fogged on its way to the eye.
    var shares = select(PRECIPITATION_RAIN_LIGHT, PRECIPITATION_SNOW_LIGHT, kind == PRECIPITATION_SNOW);
    if PRECIPITATION_STORM {
        shares = precipitation_light_shares(kind);
    }
    let light = layer.color.rgb
        * (ambient_light(vec3<f32>(0.0, 1.0, 0.0)) * shares.x + frame.sun_radiance.rgb * shares.y);
    var out: PrecipitationVaryings;
    out.clip_position = precipitation_clip(world);
    out.uv = corner;
    out.color = vec4<f32>(fogged_anywhere(light, position, 1.0), opacity);
    out.shape = shape;
    return out;
}

// How much of far sheet `sheet` shows at its corner coordinates `uv` (M6 Y5): a pattern scrolled along
// the fall and carried around the eye by the global wind, read by bearing, so it stands still in the
// world as the camera turns and wraps whole around the eye; faded out toward its top and its sides, and
// over the last meters above the shelter's top where its foot lies on the shelter map (off the map the
// line stays hard), and showing nowhere under a roof. Its columns and cells come from the sheet's own
// distance, the same across it, and its scroll and carry are the phases the CPU sums a frame
// (`layer.phases`, `layer.carries`), so a change of wind or speed never jumps it. The carry is two,
// cross-faded, each set back while it is faded out, so the pattern is never carried more than a few
// meters and never shears however long the wind blows. `churn` is the vertex stage's share of the billows
// (`precipitation_sheet_churn`). Where its fades leave nothing, it reads no pattern (M6 Y5b).
fn precipitation_sheet_cover(sheet: u32, uv: vec2<f32>, churn: f32) -> f32 {
    return precipitation_sheet_cover_at(precipitation_sheet_place(sheet, u32(precipitation.storm.y)), sheet, uv, churn);
}

// `precipitation_sheet_cover` of far sheet `sheet` at `place` (M6 Y5c: the fused sheets' fragments take the place
// from their flat varyings, not again a pixel).
fn precipitation_sheet_cover_at(place: PrecipitationSheet, sheet: u32, uv: vec2<f32>, churn: f32) -> f32 {
    let layer = precipitation;
    let world = precipitation_sheet_point(place, uv);
    let fade = (1.0 - smoothstep(-0.2, 1.0, uv.y)) * saturate(5.0 * (1.0 - abs(uv.x)));
    let over = world.y - shelter_height(precipitation_shelter, layer.shelter, world.xz);
    // One exit (no per-pixel early return: WARP's JIT, `conventions.md`).
    var cover = 0.0;
    if fade > 0.0 && over > 0.0 {
        let to = world - view.position.xyz;
        let radius = max(length(to.xz), 1.0);
        let ring = PARTICLES_TAU * place.distance;
        // Turns about the eye, and those each carry has moved the pattern along the ring.
        let bearing = atan2(to.x, to.z) / PARTICLES_TAU;
        let tangent = vec2<f32>(to.z, -to.x) / (radius * ring);
        let falling = world.y + layer.phases.x;
        // Read back against each carry, so the pattern moves with the wind.
        let first = fract(bearing - dot(layer.carries.xy, tangent));
        let second = fract(bearing - dot(layer.carries.zw, tangent));
        var pattern: f32;
        let kind = layer.counts.x;
        if kind == PRECIPITATION_RAIN || kind == PRECIPITATION_HAIL {
            pattern = mix(
                precipitation_sheet_streaks(sheet, ring, second, falling),
                precipitation_sheet_streaks(sheet, ring, first, falling),
                layer.phases.y,
            );
        } else {
            pattern = precipitation_sheet_billows(ring, first, second, falling, churn);
        }
        cover = pattern * fade * saturate(over / PRECIPITATION_SHEET_GROUND);
    }
    return cover;
}

// A far sheet's streaks at `turns` about the eye and `falling` meters down its scroll (M6 Y5): a whole number of
// columns around the sheet's `ring`, each a dashed line of its own, set across and along by its column's two draws.
fn precipitation_sheet_streaks(sheet: u32, ring: f32, turns: f32, falling: f32) -> f32 {
    let columns = max(round(ring / PRECIPITATION_SHEET_SPACING), 1.0);
    let u = turns * columns;
    let column = u32(min(floor(u), columns - 1.0));
    let draws = precipitation_sheet_draws(sheet, column);
    let across = abs(fract(u) - 0.5 - (draws.x - 0.5) * 0.5);
    let along = fract(falling / PRECIPITATION_SHEET_LENGTH + draws.y);
    let dash = smoothstep(0.0, 0.25, along) * (1.0 - smoothstep(0.55, 1.0, along));
    return 0.5 + 0.5 * saturate(1.0 - 6.0 * across) * dash;
}

// Far sheet `sheet`'s column `column`'s two draws, `particles_unit(key, 0u)` and `(key, 1u)` of its key, a hash of
// the layer's seed, the sheet and the column (M6 Y5). Under PRECIPITATION_SHEET_TABLE (M6 Y5e) the two hashes the
// draws take their 24 bits from, their words, come from the kind's table where it holds them, the first
// PRECIPITATION_STREAK_SHEETS sheets' first PRECIPITATION_STREAK_COLUMNS columns: integers the CPU hashes alike, so the
// hash's own bits. Hashed past it, and everywhere without it: four hashes a column. Either way the words become draws
// below, after the branch: a table of the draws themselves moved Metal's streaks by an ulp, its compiler arranging the
// hash's arithmetic, which it could see, apart from the table's.
fn precipitation_sheet_draws(sheet: u32, column: u32) -> vec2<f32> {
    var words: vec2<u32>;
    if PRECIPITATION_SHEET_TABLE && sheet < PRECIPITATION_STREAK_SHEETS && column < PRECIPITATION_STREAK_COLUMNS {
        let entry = sheet * PRECIPITATION_STREAK_COLUMNS + column;
        let pair = precipitation_sheet_pair(entry >> 1u);
        words = select(pair.xy, pair.zw, (entry & 1u) != 0u);
    } else {
        let key = particles_hash(precipitation.counts.w ^ particles_hash(column ^ (sheet << 24u)));
        words = vec2<u32>(particles_hash(key), particles_hash(key + 0x9E3779B9u));
    }
    // `particles_unit`'s 24 bits over 2^24.
    return vec2<f32>(f32(words.x >> 8u), f32(words.y >> 8u)) * (1.0 / 16777216.0);
}

// The streak table's pair of entries at `index` (M6 Y5e): two columns' words, the even one's in xy.
fn precipitation_sheet_pair(index: u32) -> vec4<u32> {
    return precipitation_streaks.words[index];
}

// A far sheet's billows at the two carries' turns about the eye, `first` and `second`, `falling` meters down its
// scroll, cross-faded by the first's weight (M6 Y5): two octaves of the include's ABC flow, a whole number of cells
// around the sheet's `ring`, read 0.6 plus 0.25 of the flow's x and z. Those two sum a sine of the cells' first and
// third coordinates and a sine and a cosine of their second each octave, so the flow is the sum of three parts
// (M6 Y5b): `churn`, the third coordinate's (the time's), the same over the sheet, from the vertex stage; the
// second's (the fall's), the same for both carries, its sine and cosine one sine; and the first's (the bearing's),
// the carry's own. Six sines a pixel for both carries, where the flow read whole for each took sixteen.
fn precipitation_sheet_billows(ring: f32, first: f32, second: f32, falling: f32, churn: f32) -> f32 {
    let around = max(round(ring / PRECIPITATION_SHEET_BILLOW), 1.0);
    let down = falling / PRECIPITATION_SHEET_BILLOW;
    let twice = down * 2.0 + STATELESS_OCTAVE_OFFSET.y;
    let steady = churn
        + PRECIPITATION_SQRT_2 * (PRECIPITATION_BILLOW_FIRST * sin(PARTICLES_TAU * (fract(down) + 0.125))
            + PRECIPITATION_BILLOW_SECOND * sin(PARTICLES_TAU * (fract(twice) + 0.125)));
    let one = saturate(0.6 + steady + precipitation_sheet_billows_across(first * around));
    let other = saturate(0.6 + steady + precipitation_sheet_billows_across(second * around));
    return mix(other, one, precipitation.phases.y);
}

// The billows' part read at `cell` cells around the ring (`precipitation_sheet_billows`), both octaves'.
fn precipitation_sheet_billows_across(cell: f32) -> f32 {
    return PRECIPITATION_BILLOW_FIRST * cos(PARTICLES_TAU * fract(cell))
        + PRECIPITATION_BILLOW_SECOND * cos(PARTICLES_TAU * fract(cell * 2.0 + STATELESS_OCTAVE_OFFSET.x));
}

// How much of a drop's quad it covers at its corner coordinates, times its opacity: a far sheet's its layer's,
// since its varying's alpha carries its churn (M6 Y5b).
fn precipitation_opacity(in: PrecipitationVaryings) -> f32 {
    let r = in.uv;
    var opacity: f32;
    if PRECIPITATION_STORM && (in.shape & 15u) == PRECIPITATION_SHEET {
        opacity = precipitation_sheet_cover(in.shape >> 4u, r, in.color.a) * precipitation.storm.z;
    } else {
        var coverage = saturate(1.0 - dot(r, r));
        if in.shape == PRECIPITATION_STREAK {
            // Thin across, tapering to its ends.
            coverage = saturate(1.0 - abs(r.x)) * saturate(1.0 - r.y * r.y);
        }
        opacity = coverage * in.color.a;
    }
    return opacity;
}

// In the main pass, whose depth test has hidden it behind the scene's surfaces.
@fragment
fn fs_precipitation(in: PrecipitationVaryings) -> @location(0) vec4<f32> {
    let alpha = precipitation_opacity(in);
    return vec4<f32>(in.color.rgb * alpha, alpha);
}

// Over temporal AA's frame, with no depth test: how much shows past the scene's surfaces, by the view
// depth to the surfaces around the pixel, as the effects test theirs (`vfx.wgsl`'s `vfx_scene_fade`). An
// entry of its own, so the main pass's pipeline never binds the scene's depth.
@fragment
fn fs_precipitation_resolved(in: PrecipitationVaryings) -> @location(0) vec4<f32> {
    let uv = in.clip_position.xy * view.lines.zw;
    let fade = precipitation_fade(in, uv);
    var drop = vec4<f32>(0.0);
    // Premultiplied zero leaves the scene intact. Skip the sheet pattern on hidden quads.
    if !PRECIPITATION_STORM || quad_any(fade > 0.0) {
        drop = precipitation_resolved(in, fade);
    }
    return drop;
}

fn precipitation_fade(in: PrecipitationVaryings, uv: vec2<f32>) -> f32 {
    let depths = textureGather(precipitation_scene_depth, character_sampler, uv);
    let near = view.clip_from_view[3][2];
    let own = near / in.clip_position.z;
    let scene = near / max(depths, vec4<f32>(1e-9));
    var soft = PRECIPITATION_SOFT;
    if PRECIPITATION_STORM && (in.shape & 15u) == PRECIPITATION_SHEET {
        // A far sheet fades into what it meets over meters, not a drop's centimeters.
        soft = PRECIPITATION_SHEET_SOFT;
    }
    return dot(saturate((scene - vec4<f32>(own)) / soft), vec4<f32>(0.25));
}

fn precipitation_resolved(in: PrecipitationVaryings, fade: f32) -> vec4<f32> {
    let alpha = precipitation_opacity(in) * fade;
    return vec4<f32>(in.color.rgb * alpha, alpha);
}

// `fs_precipitation_resolved` over froxel fog's grid (M6 V14b), on a frame that lights it: a drop covers what's
// behind it, so the light the grid gathered in front of it, which the composite added to what's behind, joins its
// light, read at its pixel and its own depth, to cover what it hides. A pixel of its own: the drops are thin.
@fragment
fn fs_precipitation_froxels(in: PrecipitationVaryings) -> @location(0) vec4<f32> {
    let uv = in.clip_position.xy * view.lines.zw;
    let fade = precipitation_fade(in, uv);
    var result = vec4<f32>(0.0);
    if !PRECIPITATION_STORM || quad_any(fade > 0.0) {
        let own = view.clip_from_view[3][2] / in.clip_position.z;
        let in_front = froxel_in_front(precipitation_froxels, precipitation_froxel_sampler, uv, own);
        let drop = precipitation_resolved(in, fade);
        // A shadowed volume's correction can take back at most the light this drop holds.
        result = vec4<f32>(max(drop.rgb + in_front * drop.a, vec3<f32>(0.0)), drop.a);
    }
    return result;
}

// The fused far sheets (M6 Y5c, `precipitation`'s "Far sheets in one draw"): after the resolve, a layer's sheets draw
// through a pipeline of their own, `PRECIPITATION_SHEET_GROUP` to an instance, farthest group first, before every
// layer's drops. An instance rasterizes its group's nearest sheet's quad alone: each sheet is the nearest's scaled
// about the eye (its centre on the eye's level, its height and its distance in one ratio) but for a width a little
// narrower in the view, so its pixels all lie inside the nearest's, its height on its sheet the same, its place
// across it the nearest's times a ratio and its depth the nearest's times the ratio of their distances. So a pixel
// gathers the scene's depth once, reads each sheet of its group as the quads did and blends them, farthest first,
// in one blend: the same sum the quads' blends made, rounded once where they rounded at each. A farther sheet's
// light is its four corners' fogged light, handed on flat and laid over its quad as the rasterizer laid it, by its
// two triangles. The place of each, the same over the group, is flat too, never found again a pixel.
const PRECIPITATION_SHEET_GROUP: u32 = 3u;

// A farther sheet of a group: each corner's light, fogged (`precipitation_sheet`'s corners, 0 to 3), and in their
// w its churn (`precipitation_sheet_churn`), its distance, its half width and how many of its half widths the
// nearest's reaches (the ratio its place across it is the nearest's times).
struct PrecipitationSheetCorners {
    first: vec4<f32>,
    second: vec4<f32>,
    third: vec4<f32>,
    fourth: vec4<f32>,
}

struct PrecipitationSheetVaryings {
    @builtin(position) clip_position: vec4<f32>,
    // The group's nearest sheet's corner coordinates, x across, y up, each -1 to 1, as a quad's.
    @location(0) uv: vec2<f32>,
    // Its light fogged at its corners, and its churn, as a quad's (`precipitation_sheet`).
    @location(1) color: vec4<f32>,
    // x: the group's nearest sheet; y: how many sheets it holds, 1 to PRECIPITATION_SHEET_GROUP.
    @location(2) @interpolate(flat) sheets: vec2<u32>,
    // The nearest's place: xy the camera's level forward, z its distance, w its half width.
    @location(3) @interpolate(flat) place: vec4<f32>,
    // The group's second sheet, where it holds one.
    @location(4) @interpolate(flat) second_first: vec4<f32>,
    @location(5) @interpolate(flat) second_second: vec4<f32>,
    @location(6) @interpolate(flat) second_third: vec4<f32>,
    @location(7) @interpolate(flat) second_fourth: vec4<f32>,
    // Its third, where it holds one.
    @location(8) @interpolate(flat) third_first: vec4<f32>,
    @location(9) @interpolate(flat) third_second: vec4<f32>,
    @location(10) @interpolate(flat) third_third: vec4<f32>,
    @location(11) @interpolate(flat) third_fourth: vec4<f32>,
}

// Far sheet `sheet` of `count` as a farther sheet of a group whose nearest is `nearest`.
fn precipitation_sheet_corners(sheet: u32, count: u32, nearest: PrecipitationSheet) -> PrecipitationSheetCorners {
    let place = precipitation_sheet_place(sheet, count);
    let light = precipitation_sheet_light();
    let fog = fogged_anywhere(light, precipitation_sheet_point(place, vec2<f32>(-1.0, -1.0)), 1.0);
    var corners: PrecipitationSheetCorners;
    corners.first = vec4<f32>(fog, precipitation_sheet_churn(sheet));
    corners.second = vec4<f32>(
        fogged_anywhere(light, precipitation_sheet_point(place, vec2<f32>(1.0, -1.0)), 1.0),
        place.distance,
    );
    corners.third = vec4<f32>(
        fogged_anywhere(light, precipitation_sheet_point(place, vec2<f32>(-1.0, 1.0)), 1.0),
        place.half.x,
    );
    corners.fourth = vec4<f32>(
        fogged_anywhere(light, precipitation_sheet_point(place, vec2<f32>(1.0, 1.0)), 1.0),
        nearest.half.x * place.distance / (nearest.distance * place.half.x),
    );
    return corners;
}

@vertex
fn vs_precipitation_sheets(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> PrecipitationSheetVaryings {
    let count = u32(precipitation.storm.y);
    let groups = (count + PRECIPITATION_SHEET_GROUP - 1u) / PRECIPITATION_SHEET_GROUP;
    // The farthest group first, as the quads drew the farthest sheet first.
    let first = (groups - 1u - instance) * PRECIPITATION_SHEET_GROUP;
    let held = min(count - first, PRECIPITATION_SHEET_GROUP);
    let quad = precipitation_sheet(vertex, first);
    let nearest = precipitation_sheet_place(first, count);
    var out: PrecipitationSheetVaryings;
    out.clip_position = quad.clip_position;
    out.uv = quad.uv;
    out.color = quad.color;
    out.sheets = vec2<u32>(first, held);
    out.place = vec4<f32>(precipitation_sheet_forward(), nearest.distance, nearest.half.x);
    var second = PrecipitationSheetCorners(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    var third = second;
    if held > 1u {
        second = precipitation_sheet_corners(first + 1u, count, nearest);
    }
    if held > 2u {
        third = precipitation_sheet_corners(first + 2u, count, nearest);
    }
    out.second_first = second.first;
    out.second_second = second.second;
    out.second_third = second.third;
    out.second_fourth = second.fourth;
    out.third_first = third.first;
    out.third_second = third.second;
    out.third_third = third.third;
    out.third_fourth = third.fourth;
    return out;
}

// A farther sheet's light at its corner coordinates `uv`: its corners' laid over its quad's two triangles, (0, 1, 2)
// below the diagonal from corner 1 to corner 2 and (1, 2, 3) above it, each straight across in `uv`, as the
// rasterizer lays a quad's light.
fn precipitation_sheet_light_at(corners: PrecipitationSheetCorners, uv: vec2<f32>) -> vec3<f32> {
    let c0 = corners.first.rgb;
    let c1 = corners.second.rgb;
    let c2 = corners.third.rgb;
    let c3 = corners.fourth.rgb;
    let below = c0 + (c1 - c0) * (0.5 * (uv.x + 1.0)) + (c2 - c0) * (0.5 * (uv.y + 1.0));
    let above = c3 + (c2 - c3) * (0.5 * (1.0 - uv.x)) + (c1 - c3) * (0.5 * (1.0 - uv.y));
    return select(above, below, uv.x + uv.y <= 0.0);
}

// What each sheet of a pixel's group gives: its light times its alpha, and its alpha, none where it lies behind the
// scene or the group holds no such sheet; its view depth; and whether any shows.
struct PrecipitationSheetsOver {
    nearest: vec4<f32>,
    second: vec4<f32>,
    third: vec4<f32>,
    owns: vec3<f32>,
    shows: bool,
}

// One sheet at a pixel: `light` times its alpha, and its alpha, by its cover at `uv` and how far in front of the
// scene's surfaces around the pixel (`scene`) its depth `own` lies, as `fs_precipitation_resolved` gave a sheet.
fn precipitation_sheet_over(
    place: PrecipitationSheet,
    sheet: u32,
    uv: vec2<f32>,
    churn: f32,
    light: vec3<f32>,
    own: f32,
    scene: vec4<f32>,
) -> vec4<f32> {
    let fade = dot(saturate((scene - vec4<f32>(own)) / PRECIPITATION_SHEET_SOFT), vec4<f32>(0.25));
    var over = vec4<f32>(0.0);
    if fade > 0.0 {
        let alpha = precipitation_sheet_cover_at(place, sheet, uv, churn) * precipitation.storm.z * fade;
        over = vec4<f32>(light * alpha, alpha);
    }
    return over;
}

// Each sheet of the pixel's group (`PrecipitationSheetsOver`), its scene's depth gathered once.
fn precipitation_sheets_over(in: PrecipitationSheetVaryings) -> PrecipitationSheetsOver {
    let depths = textureGather(
        precipitation_scene_depth,
        character_sampler,
        in.clip_position.xy * view.lines.zw,
    );
    let near = view.clip_from_view[3][2];
    let own = near / in.clip_position.z;
    let scene = near / max(depths, vec4<f32>(1e-9));
    let forward = in.place.xy;
    let nearest = precipitation_sheet_at(forward, in.place.z, in.place.w);
    var over: PrecipitationSheetsOver;
    over.nearest = precipitation_sheet_over(nearest, in.sheets.x, in.uv, in.color.a, in.color.rgb, own, scene);
    over.second = vec4<f32>(0.0);
    over.third = vec4<f32>(0.0);
    over.owns = vec3<f32>(own);
    if in.sheets.y > 1u {
        let corners = PrecipitationSheetCorners(in.second_first, in.second_second, in.second_third, in.second_fourth);
        let place = precipitation_sheet_at(forward, corners.second.w, corners.third.w);
        let uv = vec2<f32>(in.uv.x * corners.fourth.w, in.uv.y);
        over.owns.y = own * (place.distance / nearest.distance);
        let light = precipitation_sheet_light_at(corners, uv);
        over.second = precipitation_sheet_over(place, in.sheets.x + 1u, uv, corners.first.w, light, over.owns.y, scene);
    }
    if in.sheets.y > 2u {
        let corners = PrecipitationSheetCorners(in.third_first, in.third_second, in.third_third, in.third_fourth);
        let place = precipitation_sheet_at(forward, corners.second.w, corners.third.w);
        let uv = vec2<f32>(in.uv.x * corners.fourth.w, in.uv.y);
        over.owns.z = own * (place.distance / nearest.distance);
        let light = precipitation_sheet_light_at(corners, uv);
        over.third = precipitation_sheet_over(place, in.sheets.x + 2u, uv, corners.first.w, light, over.owns.z, scene);
    }
    over.shows = over.nearest.a > 0.0 || over.second.a > 0.0 || over.third.a > 0.0;
    return over;
}

// The group's sheets blended farthest first, as the quads' blends laid each over the one behind it (`BLEND`): the
// light each nearer one adds over what the farther ones left, and their alpha the same way, so a pixel only the
// nearest sheet covers gives its light and its alpha to the bit.
fn precipitation_sheets_blend(over: PrecipitationSheetsOver) -> vec4<f32> {
    var light = over.third.rgb;
    var alpha = over.third.a;
    light = over.second.rgb + (1.0 - over.second.a) * light;
    alpha = over.second.a + (1.0 - over.second.a) * alpha;
    light = over.nearest.rgb + (1.0 - over.nearest.a) * light;
    alpha = over.nearest.a + (1.0 - over.nearest.a) * alpha;
    return vec4<f32>(light, alpha);
}

// The fused sheets over temporal AA's frame. A pixel no sheet shows at is cut, at the one exit.
@fragment
fn fs_precipitation_sheets(in: PrecipitationSheetVaryings) -> @location(0) vec4<f32> {
    let over = precipitation_sheets_over(in);
    if !over.shows {
        discard;
    }
    return precipitation_sheets_blend(over);
}

// A sheet's light over froxel fog's grid (M6 V14b): the light the grid gathered in front of its depth, for the share
// it covers, as `fs_precipitation_froxels` gave a sheet's quad.
fn precipitation_sheet_froxels(over: vec4<f32>, uv: vec2<f32>, own: f32) -> vec4<f32> {
    var lit = over;
    if over.a > 0.0 {
        let in_front = froxel_in_front(precipitation_froxels, precipitation_froxel_sampler, uv, own);
        lit = vec4<f32>(max(over.rgb + in_front * over.a, vec3<f32>(0.0)), over.a);
    }
    return lit;
}

// `fs_precipitation_sheets` over froxel fog's grid (M6 V14b), on a frame that lights it: each sheet takes the grid's
// light in front of its own depth before the blend.
@fragment
fn fs_precipitation_sheets_froxels(in: PrecipitationSheetVaryings) -> @location(0) vec4<f32> {
    var over = precipitation_sheets_over(in);
    let uv = in.clip_position.xy * view.lines.zw;
    over.nearest = precipitation_sheet_froxels(over.nearest, uv, over.owns.x);
    over.second = precipitation_sheet_froxels(over.second, uv, over.owns.y);
    over.third = precipitation_sheet_froxels(over.third, uv, over.owns.z);
    if !over.shows {
        discard;
    }
    return precipitation_sheets_blend(over);
}
