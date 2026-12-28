// The water surface (M6 W3b; `sapphire_render::water`, whose docs have the design): a lake's or a river's
// cooked mesh (`sapphire_zone::water::drawn`), drawn in the main pass after the transparent surfaces and before
// the fog cards, blended over what the pass drew under it and writing no depth. The program is frame.wgsl,
// materials.wgsl, lights.wgsl, ambient.wgsl, the probes' read and reflections.wgsl (the light, fog and probe
// helpers it shares with the environment, called as they stand), then rings.wgsl (W7's ring include), waves.wgsl
// (H1a's waves), ocean_grid.wgsl (H1b's ring grid), water_caustics.wgsl (H4's caustics) and this file.
//
// - **The sea** (M6 H1b) draws through its own pair of pipelines: `vs_ocean` stands each ring's vertex of the grid
//   that follows the camera (`ocean_grid.wgsl`) at the sea's height (`WaterBody::shape.y`), and the same
//   fragments shade it, its info texture the coast's band (M6 H2), ringed by land on its landward side: outside
//   it the pixels' depth, shore distance and flow read open sea on every side (`water_info_at`), while the vertex
//   stage, the pixels' slope and their crest foam read the band's nearest edge texel (`shore_info`).
// - **The coast** (M6 H2, `OCEAN_SHORE`): on the sea's pipelines alone, the grid's vertices take the breakers and
//   the swash (`waves.wgsl`'s `shore_moved`, the train in `WaterBody::shape.zw`) from the info texture read at each
//   rest point in the vertex stage, and its pixels the breakers' slope, their crests' foam where they break, and a
//   sheet of foam over the sand where the swash lifts the sea over it, its wet film as far as the swash runs
//   (`water_shore_foam`); a flat sea (Mobile-Low) draws its foam line alone, breathing with the swash's period.
// - **Waves** (M6 H1a): each cooked vertex moves by the body's waves at the frame's sea state (`waves.wgsl`,
//   `WATER_WAVES` of them at most, the tier's), and each pixel bends by their slope at its rest point, which the
//   vertex stage passes on; the CPU's twin (`sapphire_look::water::ResolvedWaves`) sums the same. A calm body sums
//   none and draws as flat water did.
// - **Depth:** the bed's, from the body's info texture (R, metres), and where the frame has a readable
//   scene depth (`WATER_SCENE_DEPTH`: the desktops, whose temporal AA runs the scene prepass) the water's own
//   thickness down to whatever the prepass holds behind it, if that's shallower: a rock, a pier's post, a
//   swimmer's body. Alpha follows it (`water_alpha`), so every shore and everything standing in the water fades
//   in without a seam, on every tier.
// - **Bands:** the bed's colour through the shallows (`WATER_BED_BAND`: all but Mobile-Low, which starts at
//   the middle band), the middle and the deep, their edges soft; or a ramp's row across depth.
// - **The info texture** is sampled bilinearly at `(xz − origin) / (size · texel)`. Its G is a signed distance
//   to the shore in metres, which across a straight shore is linear in position whatever its direction, so the
//   filtered value draws a diagonal river's banks (2 m texels on the desktops) straight, never stair-stepped.
// - **Ripples:** a normal map read at two sizes scrolling two ways (`WATER_RIPPLE_LAYERS`, one on Mobile-Low), or
//   with none bound, the renderer's own gradient noise, each octave fading to its mean, flat water, where a pixel
//   outgrows its cells (M6 H8a), the sun's glint widening by what it loses; then the waves' slope (`water_wave_slope`) and the live
//   rings' slopes (`rings.wgsl`).
// - **Rain on water** (M6 H6): where the pipelines ring (`RAIN_RINGS`, `WATER_RAIN_RINGS` of the frame's ring
//   layers at most, the tier's), the rain's rings bend the slope as they do a puddle's, faded where a pixel is wider
//   than their waves (`ring_fade`), where the rain roughens the ripples by its rate instead, and gone under shelter:
//   the world's shelter map read a little above the surface (`shelter_open`), so a bridge or a pier's roof keeps
//   the water under it still.
// - **Ring events at points** (M6 W5): where the pipelines read them (`WATER_RING_EVENTS`, the tier's most), the
//   frame's events (`water_ring_events`, the stage's that show most: a swimmer's strokes, entries, dives and
//   leaves, and the points of her wake) each bend the slope by their own ring (`rings.wgsl`'s `event_ring`),
//   faded where a pixel is wider than their waves, their crests drawing pale foam as the rain's lips do.
// - **The storm sea** (M6 H6): past half the sea's share its storm's share (`probe.y`'s bits) roughens the
//   ripples where a pixel can show them, greys and darkens the bands, and on the sea's grid where the tier draws
//   them (`WATER_WHITECAPS`) breaks whitecaps on the waves' crests (`waves_crest`: where they reach a share of the
//   steepest they rise together), drawn as the foam is.
// - **Running water** (M6 H3b): where the body's info texture holds a current (its flow scale, `flow.x`, above 0:
//   a river's), the ripples ride it along the ribbon's `v` at the current's speed (B and A's length), in
//   `WATER_FLOW_PHASES` phases half a cycle apart, each point's start moved by a slow noise so the stretch never
//   starts over at once (`water_ride`); where the river ends in a lake its speed comes to rest before it enters
//   the lake, or past a fall's foam at its mouth on into it (`flow.zw`), and the phases close on one pattern over
//   at least `WATER_CLOSE_LEAST` metres ending where the rest ends, so the ripples meet the lake's still ones.
//   Foam gathers where it runs fast and shallow near the shore or a rock, by the river cook's thresholds
//   (`water_rapids`), and each fall (`water_body.falls`, the cook's lip and foot along the river) draws its sheet and
//   the foam where it lands. Still water takes none of it: a lake's pixels are as they were.
// - **A fall** (M6 H8b, under `WATER_LOOK`): the cook curves its sheet down from the lip; the face takes its slope
//   from the drawn triangles (the world position's screen derivatives), so a vertex carries no normal. Its face
//   draws a sheet over the water (`water_fall_sheet`): thin threads riding down in two layers (one where the tier
//   rides one ripple layer), gaps that widen toward the foot, ragged sides, teal where it pours thick over the lip
//   and white once thrown, lit on its drawn slope. Where it lands, whole foam and a broken ring spreading over the
//   pool (`water_foot_foam`). As a pixel outgrows the threads their cover fades to its expected share
//   (`water_sheet_cover`) and the foam's pattern to its mean, so far off it is a veil keeping its gaps' share over
//   the cliff and a pale ring, never a glitter, a solid block or nothing.
// - **Light:** the bands lit by the key light (its cascades' shadow, tinted) and the frame's ambient; the sun's
//   highlight; **sparkles**, footprint-sized glints of the sun, one a world cell where its hash passes the
//   threshold, their edges filtered over the pixel's footprint so a turn of the camera moves their light little
//   (`WATER_SPARKLES`, off on the phones); a foam line by the shore distance, and where the scene depth is read
//   one around what stands in the water by the ray's run through the water to it (M6 W4), both only where the water
//   moves (`water_moving`, and the sea's by its swell; M6 H8a).
// - **The bank** (M6 H8a): the water's own surface lies flat; the draw's second instance is a copy of the margin
//   (`WaterVaryings::copy`; on the sea's grid, each ring's second record, `w` past 1.5) whose vertices on the land
//   past the shore stand on the ground beside it (`water_bank_lift`, the info texture's R below 0), so its pixels lie
//   over the bank instead of under it, and whose vertices no square of which reaches the bank sink out of the depth
//   test (`water_bank_far`). Each of its pixels is carried back along its ray to the water's plane (`water_margin`):
//   where the ray meets the ground first, it draws the wet film over it (`water_bank`): darker, a little glossy at a
//   low look, its landward edge broken; anywhere else nothing, so the flat surface draws each water pixel once. A
//   lake's or a river's reaches half a metre; a beach's metres, as far as the swash runs. Under the water's edge the
//   film is gone within 0.3 m, so the shallows ease to the bed's band.
// - **Reflection:** Fresnel's share of the body's reflection probe, through its box (`WATER_REFLECTION` 2, the
//   desktops), along the reflected ray as it is (1, Mobile-High), or the sky alone (0, Mobile-Low), and the sky
//   where the body has no probe shown. On the desktops (`SCREEN_REFLECTIONS`, M6 W10) the frame's traced
//   reflection goes over that by its confidence and the water's roughness (`water_reflection_over`): the march
//   started the pixel's ray on the body's rest surface, facing up (`vs_water_rest`'s depth, or the sea's rest
//   plane), and the read moves by the waves' and ripples' tilt, so the bank and whoever stands on it waver in the
//   lake as its probe does; where the trace misses or leaves the screen, the probe, its box or the sky stays.
// - **Caustics** (M6 H4, `WATER_CAUSTICS`: all but Mobile-Low): the sun's light in lines on the bed, seen through the
//   surface where it lets the bed show (`water_caustics`), the pattern read once, riding a river's current.
// - **Out:** premultiplied, `One, OneMinusSrcAlpha`: the background keeps what neither the water's body nor the
//   reflection covers. The fog in front covers it as it does any surface, for the share it covers. Scene
//   colour's alpha (post's character mask) is kept.
// - **The underside** (`fs_water_underside`, its own pipeline, culling the faces that look up) draws only from
//   below: Snell's window of the sky through the surface, total reflection of the deep band past it.

// - **The debug views** (M6 H7, `fs_water_debug`, a pipeline of the debug views' replay): the info texture's values
//   where the surface draws, for `debug_view.wgsl` to colour: the bed's depth, the signed shore distance, the
//   current's speed, and arrows along the current, one a square of `WATER_DEBUG_CELL` on the zone's grid, longer as
//   it runs faster against the body's flow scale.

// The body's reflection probe when it has none shown (`water::NO_PROBE`).
const NO_WATER_PROBE: u32 = 0xffffffffu;
// The band map's and the normal map's slots (`WaterMaterial::BAND_MAP`, `NORMAL_MAP`).
const WATER_BAND_MAP: u32 = 0u;
const WATER_NORMAL_MAP: u32 = 1u;
// The shaders' clock's period (`material::SHADER_TIME_PERIOD`): drifts are whole cycles in it.
const WATER_TIME_PERIOD: f32 = 3600.0;
// Water's reflectance head on (Schlick's F0 for an index of 1.33).
const WATER_F0: f32 = 0.02;
// How far onto the bank the foam fades out, in metres.
const WATER_FOAM_BANK: f32 = 0.1;
// How dark the wet film on the bank is at the waterline, and how much of the bank it covers there.
const WATER_WET_FILM: f32 = 0.35;
// Over how many metres of depth the reflection and highlights fade in from the waterline, so the edge is soft.
const WATER_EDGE: f32 = 0.08;
// The sparkles' twinkle, in cycles a second: whole cycles an hour.
const WATER_TWINKLE: f32 = 0.5;
// How sharp a sparkle's sun lobe is.
const WATER_SPARKLE_LOBE: f32 = 64.0;
// How far above the surface the shelter map is read for the rain's rings, in metres (M6 H6): past the water's own.
const WATER_SHELTER_REACH: f32 = 0.25;
// How much stronger the ripples are in the heaviest rain where a pixel is too wide for its rings (M6 H6).
const WATER_RAIN_CHOP: f32 = 0.6;
// The pixel footprints, metres, over which the storm's and the rain's roughening fade out (M6 H6), so they never
// sharpen ripples finer than a pixel can show into grain.
const WATER_CHOP_FADE: vec2<f32> = vec2<f32>(0.03, 0.1);
// The foam a ring's lip draws at its steepest (M6 H6): the pale circles the rain leaves on still water in the
// reference games, where Fresnel's share alone barely moves under the rain's even overcast.
const WATER_RING_LIP: f32 = 0.25;
// At a storm's whole share (M6 H6): how much stronger the ripples are, how far the bands grey toward their own
// brightness, and how much darker they are.
const WATER_STORM_CHOP: f32 = 1.0;
const WATER_STORM_GREY: f32 = 0.6;
const WATER_STORM_DARK: f32 = 0.35;
// The whitecaps (M6 H6, the sea's grid alone): the crest's share over which they come in (`waves_crest`), the
// noise that breaks them, its first octave's cells a third of a metre (on the rest surface, turned off the grid, so
// the waves break into flecks rather than cresting white across a reach), how far it moves their edge, the depth
// over which they come in from the waterline (none on the margin past the shore), and the pixel footprints,
// metres, over which the noise fades to its mean and the whitecaps to half, so no fleck is finer than a pixel.
const WATER_WHITECAP: vec2<f32> = vec2<f32>(0.6, 0.9);
const WATER_WHITECAP_NOISE: f32 = 3.0;
const WATER_WHITECAP_BREAK: f32 = 0.8;
const WATER_WHITECAP_DEPTH: f32 = 0.3;
const WATER_WHITECAP_FADE: vec2<f32> = vec2<f32>(0.05, 0.15);
// Air into water's index ratio, and the critical angle's cosine past which the underside reflects whole.
const WATER_IOR: f32 = 1.33;
// The most falls a body draws (`water::MAX_FALLS`).
const WATER_MAX_FALLS: u32 = 4u;
// The river cook's rapids thresholds (`sapphire_zone::water::river`'s `RAPIDS_SLOW` to `RAPIDS_NEAR`): a current's
// speed, metres a second; the bed's depth, metres; the distance to the shore or a rock, metres.
const WATER_RAPIDS_SLOW: f32 = 1.5;
const WATER_RAPIDS_FAST: f32 = 4.0;
const WATER_RAPIDS_DEEP: f32 = 1.5;
const WATER_RAPIDS_SHALLOW: f32 = 0.3;
const WATER_RAPIDS_FAR: f32 = 3.0;
const WATER_RAPIDS_NEAR: f32 = 0.5;
// The score the river cook keeps a rapids site at (`RAPIDS_MIN`): the drawn foam ramps in from half of it to twice
// it, so a strong site lies in foam and a weak one in a little.
const WATER_RAPIDS_KEPT: f32 = 0.2;
// Below what speed, metres a second, the phases close on one pattern (`water_phase_close`), so the crossfade's
// dimming fades as the water nears rest, and still water reads one pattern, unmoving.
const WATER_RIDE_STILL: f32 = 0.25;
// Over how many metres at the least the phases close on one pattern where a river comes to rest, ending where its
// rest ends (`water_close_reach`), so a short rest doesn't warp the second phase's (`sapphire_zone`'s
// `FLOW_JOIN_LEAST`). The reach may begin on a fall's foam or before the river's start, closing the phases a
// little early there, smoothly.
const WATER_CLOSE_LEAST: f32 = 12.0;
// How wide the noise that moves each point's start of a ride is, metres: wide, so a ride hardly bends the ripples.
const WATER_RIDE_NOISE: f32 = 24.0;
// How far apart a second phase's ripples are read, metres, so the two phases never show the same ripples while
// the water runs.
const WATER_PHASE_JUMP: vec2<f32> = vec2<f32>(1.37, 2.61);
// How long a fall's lip band reaches either side of it, and its foot's band past its foot at the least, metres, or
// that share of the foot's width where further (`sapphire_zone::water::river`'s `FOOT_BAND` and `FOOT_SHARE`, which
// start a river's rest past it).
const WATER_LIP_BAND: f32 = 0.6;
const WATER_FOOT_BAND: f32 = 2.5;
const WATER_FOOT_SHARE: f32 = 0.3;
// A fall's sheet (M6 H8b): its threads' cells a metre across and along the ribbon's `v`, the coarser layer's then the
// finer's, which rides faster by `WATER_SHEET_FAST` (Mobile-Low, one ripple layer, draws the coarser alone).
const WATER_SHEET_THREADS: vec4<f32> = vec4<f32>(2.5, 0.35, 6.0, 0.7);
const WATER_SHEET_FAST: f32 = 1.6;
// How far its edges wander in or out, metres, on a noise of this many cells a metre along: no straight side.
const WATER_SHEET_RAG: f32 = 0.6;
const WATER_SHEET_RAG_CELLS: f32 = 0.8;
// Below what share of its threads' noise the sheet opens, at the lip and at the foot, so its gaps widen as it falls
// and the cliff shows through; and how soft a thread's edge is, of that noise.
const WATER_SHEET_GAPS: vec2<f32> = vec2<f32>(0.08, 0.62);
const WATER_SHEET_SOFT: f32 = 0.12;
// The share of the threads' value noise above a threshold, for a threshold a share of it below the middle: 0.5 at the
// middle, a line through the noise's measured shares at 0.35 (0.70) and 0.62 (0.34).
const WATER_SHEET_SHARE: f32 = 1.35;
// How white the sheet is where it pours thick over the lip, the water's own teal showing, and once it has fallen
// a share of the way.
const WATER_SHEET_WHITE: vec2<f32> = vec2<f32>(0.3, 1.0);
const WATER_SHEET_THROWN: f32 = 0.4;
// How far the key light wraps round the sheet: a falling sheet is lit through and scatters, so a face turned from the
// sun still reads bright, never a grey slab.
const WATER_SHEET_WRAP: f32 = 0.7;
// The foam where a fall lands (M6 H8b, `water_foot_foam`): its whole core's radius and its broken ring's outer and
// inner, shares of the foot's half width across and its foam's reach along; and the broken pattern's contrast about
// its mean.
const WATER_FOOT_CORE: f32 = 0.35;
const WATER_FOOT_RING: vec2<f32> = vec2<f32>(0.55, 1.0);
const WATER_FOOT_CONTRAST: f32 = 2.5;
// The water debug views' values (M6 H7, `fs_water_debug`; `debug_view.wgsl`'s `DEBUG_DRAWN_WATER` and
// `DEBUG_DRAWN_WATER_ARROW`): what drew the pixel, water or one of the flow's arrows over it.
const WATER_DEBUG_DRAWN: f32 = 4.0;
const WATER_DEBUG_ARROW: f32 = 5.0;
// The flow's arrows: one a square of this side, metres, on the zone's grid, each along the current at its middle.
const WATER_DEBUG_CELL: f32 = 2.0;
// Below what speed, metres a second, a square draws no arrow.
const WATER_DEBUG_STILL: f32 = 0.05;

// The sea's coast (M6 H2): how much wider its foam line grows at the swash's height; the breakers' amplitude
// offshore, metres, at which their foam is whole (a calmer sea's is less); how much foam a broken crest and the
// swash's sheet over the sand hold.
const WATER_SHORE_BREATH: f32 = 1.5;
const WATER_SHORE_SWELL: f32 = 0.1;
const WATER_SHORE_CREST: f32 = 0.85;
const WATER_SHORE_SHEET: f32 = 0.6;

// Foam only where the water moves (M6 H8a): the current's speeds, metres a second, over which the foam along the
// shore and round what stands in the water comes in; the sea's comes by its swell; a storm's is the surf's and the
// whitecaps'.
const WATER_MOVING: vec2<f32> = vec2<f32>(1.2, 2.8);
// Over how many metres from the shore the water's depth comes in, so a steep bank's edge is as soft as a beach's.
const WATER_SHORE_SOFT: f32 = 0.4;
// The wet bank (M6 H8a): the land past the waterline the water wets, drawn by the water's own margin, whose vertices
// stand on the ground there: how far over it, metres; the most of its height they climb, on a lake's or a river's
// bank and on the sea's beach; and how far inland, metres, at least: past the wet band's reach by a square of the
// lakes' meshes (2 m, 4 on the phones), so the squares across its edge cover it.
const WATER_BANK_LIFT: f32 = 0.08;
const WATER_BANK_CLIMB: vec2<f32> = vec2<f32>(0.6, 1.5);
const WATER_BANK_INLAND: vec2<f32> = vec2<f32>(5.0, 10.0);
// How far the band reaches: on a lake's or a river's bank, metres, and the height over the water it wets there; on
// the sea's beach, metres, at rest and as the swash stands highest.
const WATER_BANK_REACH: f32 = 0.5;
const WATER_BANK_HEIGHT: f32 = 0.35;
const WATER_BEACH_REACH: vec2<f32> = vec2<f32>(3.0, 6.0);
// How much of the ground's light the band takes at the waterline (a lake's or a river's bank, whose grass is dark
// already; the sea's sand), how broken its landward edge is, the size of what breaks it, metres, and how much of the
// sky it takes at a grazing look, of the band's share: wet ground is darker and a little glossier, never a pale rim.
const WATER_BANK_FILM: vec2<f32> = vec2<f32>(0.12, 0.36);
const WATER_BANK_BREAK: f32 = 0.5;
const WATER_BANK_CELL: f32 = 0.9;
const WATER_BANK_GLOSS: f32 = 0.35;
// How far a low look may carry a pixel of the margin along its ray to the water's plane, metres.
const WATER_BANK_SHIFT: f32 = 6.0;
// Over which heights of the reflected ray (its rise, 0 to 1) the hour's own sky takes the place of a body's probe's
// (M6 H8a).
const WATER_SKY_HIGH: vec2<f32> = vec2<f32>(0.2, 0.7);
// The turn of the second ripple layer's lattice off the first's (M6 H8a), 37°.
const WATER_RIPPLE_TURN: mat2x2<f32> = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
// How rough the ripples a pixel is too wide to show make the sun's glint, a multiple of their strength.
const WATER_GLINT_CALM: f32 = 0.5;
// Running water's streaks (M6 H8a): the pattern's cells a metre across and along the current, how much paler they are,
// and the current's speeds, metres a second, over which they come in; how slow the water runs at its banks and how
// fast in the middle, a multiple of its current, and how far from the bank the middle is, metres.
const WATER_STREAK: vec2<f32> = vec2<f32>(1.1, 0.12);
const WATER_STREAK_PALE: f32 = 0.16;
const WATER_STREAK_SPEED: vec2<f32> = vec2<f32>(0.3, 1.2);
const WATER_MID_RIVER: vec2<f32> = vec2<f32>(0.6, 1.25);
const WATER_MID_REACH: f32 = 4.0;
// How much of their length across the current running water's ripples keep along it: drawn out twice as long.
const WATER_RIDDEN_DRAWN: f32 = 0.5;

// Whether the frame's scene prepass depth is read (the desktops).
override WATER_SCENE_DEPTH: bool = false;
// 0 the sky alone, 1 the body's probe along the reflected ray, 2 through the probe's box.
override WATER_REFLECTION: u32 = 0u;
// How many ripple layers are read: 1 or 2.
override WATER_RIPPLE_LAYERS: u32 = 2u;
// Whether sparkles are drawn.
override WATER_SPARKLES: bool = false;
// Whether the bed's band is drawn (all but Mobile-Low).
override WATER_BED_BAND: bool = false;
// The most Gerstner waves summed, 0 to 4 (M6 H1a; `WaterSettings::waves`).
override WATER_WAVES: u32 = 4u;
// The sea's grid's squares a ring side (M6 H1b; `OceanSettings::cells`).
override OCEAN_CELLS: u32 = 64u;
// The phases running water's ripples ride in, 1 or 2 (M6 H3b; `WaterSettings::flow_phases`).
override WATER_FLOW_PHASES: u32 = 2u;
// The sea's coast (M6 H2; `OceanSettings::shore`): 0 none (every lake's and river's pipelines, and the sea's with
// shore waves off), 1 its foam line breathing with the swash (a flat sea), 2 breakers and swash.
override OCEAN_SHORE: u32 = 0u;
// The bed bent through the surface from the refraction copy (M6 W4; `WaterSettings::refracts`): the desktops, where
// `WATER_SCENE_DEPTH` reads the scene prepass's depth.
override WATER_REFRACTION: bool = false;
// How many metres of depth bend the bed at the most (`water::REFRACTION_REACH`), how much of the slope's lean a
// metre of it takes, and over how many metres of depth the bent picture fades in from the shore
// (`water::REFRACTION_FADE`).
const WATER_REFRACTION_REACH: f32 = 2.0;
const WATER_REFRACTION_BEND: f32 = 0.5;
const WATER_REFRACTION_FADE: f32 = 0.3;
// Foam against what stands in the water (M6 W4, where `WATER_SCENE_DEPTH`): the scene's depth meets the surface
// over the cooked bed by more than the first and whole past the second, metres, so a bank the cook and the drawn
// ground place a little apart draws none, and a rock, a post or a wading leg draws the material's foam line
// around it, as wide in metres of the ray's run through the water to it as the shore's is in metres from the
// shore; what stays under the surface is at least its depth away, so it takes none under a line as wide as that.
const WATER_CONTACT_LOW: f32 = 0.25;
const WATER_CONTACT_HIGH: f32 = 0.5;
// Where the surface's own face slopes past 50° (a fall's, `sapphire_zone::water::river`'s), none, and whole under
// 40°: the cosines of those slopes.
const WATER_CONTACT_STEEP: f32 = 0.643;
const WATER_CONTACT_LEVEL: f32 = 0.766;
// What the water's ray meets takes no contact foam where its own face is flatter than 30° from level, and whole
// foam where it is steeper than 45° (M6 W5): the cosines of those slopes, its normal's |y|. A swimmer's back just under
// the surface is a top facing up; a leg, a post or a rock's side rises through it.
const WATER_CONTACT_FLAT: vec2<f32> = vec2<f32>(0.707, 0.866);
// The most of the rain's ring layers the water walks, under the frame's (M6 H6; `WaterSettings::rain_rings`).
override WATER_RAIN_RINGS: u32 = 0u;
// Whether a storm's waves break in whitecaps (M6 H6; `WaterSettings::whitecaps`).
override WATER_WHITECAPS: bool = false;
// The most ring events at points the water reads (M6 W5; `WaterSettings::ring_events`): 0 compiles their loop out.
override WATER_RING_EVENTS: u32 = 0u;
// The foam a ring event's crest draws at its steepest (M6 W5): the white rings a stroke and a wake leave.
const WATER_EVENT_LIP: f32 = 0.4;
// Whether the bed shows the sun's caustics through the surface (M6 H4; `WaterSettings::caustics`).
override WATER_CAUSTICS: bool = false;
// Screen-space reflections are read (M6 W10, `screen_reflections::override_constant::READ`): a renderer that
// traces them, the desktops'.
override SCREEN_REFLECTIONS: bool = false;
// The characters mirrored in water are read (M6 W11, `planar_reflection::override_constant::READ`): a renderer that
// mirrors them, Mobile-High's, which traces nothing.
override PLANAR_REFLECTIONS: bool = false;

// The water's look (M6 H8a; `WaterSettings::look`): ripples that calm where a pixel is wider than they are, foam only
// where the water moves, the current's streaks and the wet bank. Off, only for a measurement (the sandbox's
// `--water-look off`), the surface as it drew before.
override WATER_LOOK: bool = true;

// Whether the pipeline draws running water, a current and its falls (M6 H8d): every cooked body's does, and the sea's
// grid, whose body never runs (its flow is 0, `Renderer::upload_sea`), compiles none of it, so the sea's pipelines
// carry none of its code.
override WATER_RUNS: bool = true;

// A fall's sheet over its face (M6 H8b), with the look; off only for a measurement (M6 H8d; `WaterSettings::sheet`,
// the sandbox's `--water-sheet off`), the falls drawn without it, their foam where they land as with it.
override WATER_SHEET: bool = true;

// One body's uniforms (`water::GpuWaterBody`). 512 bytes.
struct WaterBody {
    params: WaterParams,
    // xy: the info texture's origin (x, z), metres; zw: one over its width and its height, metres.
    info: vec4<f32>,
    // x: how far the drawn surface runs onto land, metres; y: the sea's height, metres; zw: the sea's breakers
    // (M6 H2), their amplitude offshore, metres, and their whole cycles in the hour, else 0.
    shape: vec4<f32>,
    // x: the body's reflection probe, its place among the probes shown, or `NO_WATER_PROBE`; y: the storm's share,
    // 0 to 1, past half the sea's (M6 H6), its `f32` bits (`water_storm`; `shape.zw` is H2's); z: a cooked mesh's
    // longest edge, metres, its `f32` bits (M6 H8a, the bank's copy's reach; 0 for the sea); w: 0.
    probe: vec4<u32>,
    // Running water (M6 H3b): x the info texture's flow scale, metres a second (0 for still water, which draws
    // none of it); y its falls, as a float; z, w where its current comes to rest along it (the ribbon's `v`), w 0
    // for nowhere: a river ending in no lake runs to its end.
    flow: vec4<f32>,
    // Each fall (M6 H3b): x, y its lip's and its foot's place along the river (the ribbon's `v`), metres; z, w
    // the river's width at each.
    falls: array<vec4<f32>, 4>,
}

// The shelter map about the camera (M6 W6, `rain_surfaces::SHELTER_BINDING`), which the rain's rings read (M6 H6):
// the renderer's 1 x 1 open map while none is laid.
@group(0) @binding(23) var shelter_map: texture_2d<u32>;

@group(2) @binding(0) var<uniform> water_body: WaterBody;
// The body's info texture: R the bed's depth, G the signed shore distance, B and A the flow.
@group(2) @binding(1) var water_info: texture_2d<f32>;
// The scene prepass's depth where `WATER_SCENE_DEPTH`, else a 1×1 stand-in nothing reads.
@group(2) @binding(2) var water_scene_depth: texture_depth_2d;
// Linear and clamped, level 0.
@group(2) @binding(3) var water_info_sampler: sampler;
// The refraction copy where `WATER_REFRACTION` and a surface draws (M6 W4), a half-sized copy of the scene's colour,
// else a 1×1 stand-in nothing reads; and in the copy's own pass, the scene's colour it copies.
@group(2) @binding(4) var water_refraction: texture_2d<f32>;

// The frame's ring events at points (M6 W5, `water::RingEvent`): `count.x` of them, those that show most first.
// Each its start (xyz) and age (w, seconds), then its swimmer's velocity along X and Z, its strength and its size.
// The header's other words: `count.y` and `count.z` the characters' mirror's plane height and gate width (M6 W11,
// f32 bits, `Water::set_mirror`; width 0 reads none); `count.w` is free.
struct WaterRingEvent {
    place: vec4<f32>,
    motion: vec4<f32>,
}

struct WaterRingEvents {
    count: vec4<u32>,
    // The disc along the ground that holds every event's ring (M6 H6c): its centre's X and Z, and its radius, metres.
    reach: vec4<f32>,
    events: array<WaterRingEvent, 32>,
}

@group(2) @binding(5) var<storage, read> water_ring_events: WaterRingEvents;

// The water family's group 3 (`WaterMaterial::TEXTURE_SLOTS`).
@group(3) @binding(0) var water_band_map: texture_2d<f32>;
@group(3) @binding(1) var water_normal_map: texture_2d<f32>;
@group(3) @binding(8) var material_sampler: sampler;
@group(3) @binding(9) var ramp_sampler: sampler;

struct WaterVertex {
    // On the rest surface, in the zone's space.
    @location(0) position: vec3<f32>,
    // A lake's (x, z); a river's (across, along), metres.
    @location(1) uv: vec2<f32>,
}

struct WaterVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // Where the point was at rest (world X and Z), which the waves' slope is read at.
    @location(2) rest: vec2<f32>,
    // Its height at rest, before the waves (M6 W11): the characters' mirror's gate.
    @location(3) rest_height: f32,
    // How far the bank's copy of the margin stands over the water there, on the ground of the bank, metres (M6 H8a):
    // 0 where the water itself draws.
    @location(4) bank: f32,
    // 1 on the bank's copy of the margin (M6 H8a), which draws the wet bank alone, never the water; 0 on the water's
    // own surface, which lies flat.
    @location(5) @interpolate(flat) copy: u32,
}

// How far a vertex of the bank's copy of the margin on the land past the shore is lifted onto its ground (M6 H8a),
// metres: `shore` its signed distance from the shore, `ground` the ground's height over the water at rest, `moved`
// how far the waves and the swash lift the water there, so a trough never sinks it under the bank. 0 in the water,
// and past the margin, which lies under the land.
fn water_bank_lift(shore: f32, ground: f32, moved: f32, sea: bool) -> f32 {
    let climb = select(WATER_BANK_CLIMB.x, WATER_BANK_CLIMB.y, sea);
    let inland = select(WATER_BANK_INLAND.x, WATER_BANK_INLAND.y, sea);
    let beside = WATER_LOOK && shore < 0.0 && shore > -inland && ground < climb;
    return select(0.0, max(ground + WATER_BANK_LIFT - moved, 0.0), beside);
}

// Whether a vertex of the bank's copy lies too far from the bank for any of its squares to reach it (M6 H8a): out in
// the water or deep inland by more than its mesh's longest edge (`side` metres) past the band's reach. The
// copy sinks such a vertex far under the bed, so the squares that only touch the water fail the depth test there.
fn water_bank_far(shore: f32, side: f32, sea: bool) -> bool {
    let inland = select(WATER_BANK_INLAND.x, WATER_BANK_INLAND.y, sea);
    let past = 1.5 * side;
    return shore > past || shore < -(inland + past);
}

// How far the bank's copy sinks a vertex no square of which reaches the bank, metres.
const WATER_BANK_SINK: f32 = 1000.0;

// The waves (M6 H1a): how far the rest surface's point `rest` moves at `time`, metres.
fn water_displacement(rest: vec3<f32>, time: f32) -> vec3<f32> {
    return waves_displacement(water_body.params.waves, WATER_WAVES, rest.xz, time);
}

// The waves: the surface's slope (rise per metre along world X and Z) where the point at rest at `rest` has moved
// to at `time`, as far as a pixel `footprint` metres wide shows it; at the sea's coast, its breakers' (M6 H2).
fn water_wave_slope(rest: vec2<f32>, time: f32, footprint: f32) -> vec2<f32> {
    var slope = waves_slope(water_body.params.waves, WATER_WAVES, rest, time, select(0.0, footprint, WATER_LOOK));
    if OCEAN_SHORE == 2u {
        let info = shore_info(water_info, water_body.info, rest);
        let train = water_body.shape.zw;
        let keep = ocean_shore_keep(info, train, length(rest - view.position.xz), f32(OCEAN_CELLS) / 16.0);
        slope = shore_slope(slope, info, train, time, keep);
    }
    return slope;
}

@vertex
fn vs_water(vertex: WaterVertex, @builtin(instance_index) instance: u32) -> WaterVaryings {
    var world = vertex.position + water_displacement(vertex.position, frame.time.x);
    var out: WaterVaryings;
    out.bank = 0.0;
    out.copy = 0u;
    if instance > 0u {
        // The bank's copy of the margin (M6 H8a, the draw's second instance): past the shore it stands on the bank,
        // where it draws the ground the water wets, unmoved along the ground; the water's own surface stays flat.
        out.copy = 1u;
        let info = shore_info(water_info, water_body.info, vertex.position.xz);
        out.bank = water_bank_lift(info.shore, info.ground, world.y - vertex.position.y, false);
        if out.bank > 0.0 {
            world = vec3<f32>(vertex.position.x, world.y, vertex.position.z);
        }
        world.y += out.bank;
        if water_bank_far(info.shore, bitcast<f32>(water_body.probe.z), false) {
            world.y -= WATER_BANK_SINK;
        }
    }
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.world_position = world;
    out.uv = vertex.uv;
    out.rest = vertex.position.xz;
    out.rest_height = vertex.position.y;
    return out;
}

// The cooked body's rest surface (M6 W10, `water::REST_PASS`): where screen-space reflections' march starts water's
// rays, unmoved by the waves, into a depth of its own.
@vertex
fn vs_water_rest(vertex: WaterVertex) -> @builtin(position) vec4<f32> {
    return view.clip_from_world * vec4<f32>(vertex.position, 1.0);
}

// The sea's grid (M6 H1b): vertex `index` of the ring this draw's instance names (xy its −X −Z corner, z its
// squares' side, w 1 where a coarser ring meets its outer edge), at the sea's height.
@vertex
fn vs_ocean(@builtin(vertex_index) index: u32, @location(0) ring: vec4<f32>) -> WaterVaryings {
    let record = vec4<f32>(ring.xyz, select(ring.w, ring.w - 2.0, ring.w > 1.5));
    let body_waves = water_body.params.waves;
    let point = ocean_point(index, record, OCEAN_CELLS, body_waves, WATER_WAVES, view.position.xz, frame.time.x);
    var moved = point.moved;
    var out: WaterVaryings;
    out.bank = 0.0;
    out.copy = select(0u, 1u, ring.w > 1.5);
    if OCEAN_SHORE > 0u {
        // The coast (M6 H2): its breakers and swash at the rest point, from the sea's info texture; and, on the bank's
        // copy of the rings (their records' `w` past 1.5, M6 H8a), the sand past the swash, which it stands on to
        // wet it, unmoved along the sand.
        let info = shore_info(water_info, water_body.info, point.rest);
        if OCEAN_SHORE == 2u {
            let train = water_body.shape.zw;
            let keep = ocean_shore_keep(info, train, length(point.rest - view.position.xz), f32(OCEAN_CELLS) / 16.0);
            moved = shore_moved(moved, info, train, frame.time.x, keep);
        }
        if out.copy != 0u {
            out.bank = water_bank_lift(info.shore, info.ground, moved.y, true);
            if out.bank > 0.0 {
                moved = vec3<f32>(0.0, moved.y, 0.0);
            }
            moved.y += out.bank;
            if water_bank_far(info.shore, ring.z, true) {
                moved.y -= WATER_BANK_SINK;
            }
        }
    }
    let world = vec3<f32>(point.rest.x, water_body.shape.y, point.rest.y) + moved;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.world_position = world;
    out.uv = point.rest;
    out.rest = point.rest;
    out.rest_height = water_body.shape.y;
    return out;
}

// What the body's info texture says at a point: the bed's depth and the signed shore distance, metres, the
// current, (x, z) metres a second, and how far the ground stands over the surface, metres, 0 in the water.
struct WaterInfo {
    depth: f32,
    shore: f32,
    flow: vec2<f32>,
    ground: f32,
}

fn water_info_at(ground: vec2<f32>) -> WaterInfo {
    let uv = (ground - water_body.info.xy) * water_body.info.zw;
    var info: WaterInfo;
    // The sea's coast (M6 H2): outside its band the sea's pixels read open sea on every side, so past the land's
    // far edge, where no ground covers it, the sea is drawn (the band's ring of land would draw it see-through).
    // Its vertex stage, its slope and its crest foam read the land there (`shore_info`), so there it is drawn
    // still and flat, resting as under the sand. A lake's or a river's mesh lies inside its texture, never read
    // outside it.
    if OCEAN_SHORE > 0u && (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        info.depth = WATER_INFO_REACH;
        info.shore = WATER_INFO_REACH;
        return info;
    }
    let texel = textureSampleLevel(water_info, water_info_sampler, uv, 0.0);
    info.depth = max(texel.r, 0.0);
    info.shore = texel.g;
    info.flow = texel.ba;
    info.ground = max(-texel.r, 0.0);
    return info;
}

// 0 below `edge0`, 1 above `edge1`, eased; a step where they meet.
fn water_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = saturate((x - edge0) / max(edge1 - edge0, 1e-6));
    return t * t * (3.0 - 2.0 * t);
}

// The bands' colour `depth` metres down, without a band map (`material::band_color`, the CPU model): the bed's
// through the shallows where `bed_band`, the middle, the deep, each edge `params.deep.a` wide.
fn water_band(params: WaterParams, depth: f32, bed_band: bool) -> vec3<f32> {
    let soft = max(params.deep.a, 1e-4);
    var shallow = params.middle.rgb;
    if bed_band {
        shallow = mix(params.bed.rgb, params.middle.rgb, water_step(params.bed.a - 0.5 * soft, params.bed.a + 0.5 * soft, depth));
    }
    return mix(shallow, params.deep.rgb, water_step(params.middle.a - 0.5 * soft, params.middle.a + 0.5 * soft, depth));
}

// How much of what's behind the water hides at `depth` metres (`material::depth_alpha`).
fn water_alpha(params: WaterParams, depth: f32) -> f32 {
    let t = saturate(depth / max(params.depths.x, 1e-4));
    return t * (2.0 - t);
}

// How much foam covers a point `shore` metres from the shore in the water (`material::foam_cover`).
fn water_foam(params: WaterParams, shore: f32) -> f32 {
    let width = params.foam.a;
    let soft = clamp(params.surface.x, 1e-4, max(width, 1e-4));
    // None on the bank past the waterline's tenth of a metre: the drawn margin there is the wet film's.
    let bank = water_step(-WATER_FOAM_BANK, 0.0, shore);
    return select(0.0, (1.0 - water_step(width - soft, width, max(shore, 0.0))) * bank, width > 0.0);
}

// How much the water moves, 0 to 1 (M6 H8a), which its foam comes by: a current of `speed` metres a second, or the
// storm's share. A calm lake or pond draws none.
fn water_moving(speed: f32) -> f32 {
    return select(1.0, water_step(WATER_MOVING.x, WATER_MOVING.y, speed), WATER_LOOK);
}

// The foam the sea's coast adds at a pixel `shore` metres from the shore whose rest point is `rest` (M6 H2): its
// foam line widened as the swash rises, on every tier that draws the coast; where the sea moves (`OCEAN_SHORE` 2),
// its breakers' crests where they've broken, and over the sand, where the swash lifts the sea, a sheet of foam.
// x the foam; y the share of the sea's own waves that give way to the breaker there (its envelope; 0 on a flat
// sea), which the storm's whitecaps give way by too (M6 H6).
fn water_shore_foam(params: WaterParams, shore: f32, rest: vec2<f32>, time: f32) -> vec2<f32> {
    let train = water_body.shape.zw;
    let swell = saturate(train.x / WATER_SHORE_SWELL);
    let width = params.foam.a * (1.0 + WATER_SHORE_BREATH * shore_rise(train, time) * swell);
    let soft = clamp(params.surface.x, 1e-4, max(width, 1e-4));
    let bank = water_step(-WATER_FOAM_BANK, 0.0, shore);
    // A calm sea draws no line (M6 H8a): it comes with the swell.
    let line = select(0.0, (1.0 - water_step(width - soft, width, max(shore, 0.0))) * bank, width > 0.0);
    var foam = line * select(1.0, swell, WATER_LOOK);
    var envelope = 0.0;
    if OCEAN_SHORE == 2u {
        let info = shore_info(water_info, water_body.info, rest);
        let breaker = shore_breaker(train, info, time);
        envelope = breaker.envelope;
        let keep = ocean_shore_keep(info, train, length(rest - view.position.xz), f32(OCEAN_CELLS) / 16.0);
        let broken = saturate((breaker.reach / max(breaker.amplitude, 1e-4) - 0.9) * 10.0);
        let crest = water_step(0.2, 0.9, sin(breaker.phase)) * broken * breaker.envelope * keep;
        let sheet = WATER_SHORE_SHEET * f32(shore < 0.0) * (1.0 - water_step(0.0, SHORE_SWASH_LANDWARD, -shore));
        foam = max(foam, max(WATER_SHORE_CREST * crest, sheet) * swell);
    }
    return vec2<f32>(foam, envelope);
}

// An integer hash of a lattice point, 0 to 1, the same on every backend.
fn water_hash(cell: vec2<i32>, salt: u32) -> f32 {
    var h = (bitcast<u32>(cell.x) * 0x8da6b343u) ^ (bitcast<u32>(cell.y) * 0xd8163841u) ^ (salt * 0xcb1ab31fu);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// Value noise's gradient at `p`, quintic between lattice points: the renderer's own ripples.
fn water_noise_slope(p: vec2<f32>, salt: u32) -> vec2<f32> {
    let cell = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let a = water_hash(cell, salt);
    let b = water_hash(cell + vec2<i32>(1, 0), salt);
    let c = water_hash(cell + vec2<i32>(0, 1), salt);
    let d = water_hash(cell + vec2<i32>(1, 1), salt);
    return du * vec2<f32>(b - a + (a - b - c + d) * u.y, c - a + (a - b - c + d) * u.x);
}

// Value noise at `p`, 0 to 1, quintic between lattice points.
fn water_value_noise(p: vec2<f32>, salt: u32) -> f32 {
    let cell = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = water_hash(cell, salt);
    let b = water_hash(cell + vec2<i32>(1, 0), salt);
    let c = water_hash(cell + vec2<i32>(0, 1), salt);
    let d = water_hash(cell + vec2<i32>(1, 1), salt);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Running water's ride (M6 H3b): how far phase `phase`'s ripples have ridden the current downstream at `time`,
// metres, at `speed` metres a second, `rate` cycles a second, a point whose start the noise moves by `start` of
// a cycle; and its share of the blend, rising from 0 as it starts over to 1 half a cycle on. Each phase rides
// from half a cycle upstream to half a cycle down, so a ride bends the ripples least where it shows most. The
// time is the shaders' clock, so two frame rates at one time ride alike; the rate is whole cycles an hour.
fn water_ride(time: f32, rate: f32, speed: f32, start: f32, phase: u32) -> vec2<f32> {
    let t = fract(rate * time + start + 0.5 * f32(phase));
    let reach = speed / max(rate, 1e-4);
    return vec2<f32>((t - 0.5) * reach, 1.0 - abs(2.0 * t - 1.0));
}

// How much of its current a river keeps `v` metres along it (M6 H3b), 1 to 0: all of it, or easing to none over
// `rest`, `[from, to]` (`water_body.flow.zw`), where it ends in a lake, so its ripples meet the lake's still ones
// at rest; `to` 0 for none.
fn water_rest(rest: vec2<f32>, v: f32) -> f32 {
    return select(1.0, 1.0 - water_step(rest.x, rest.y, v), rest.y > 0.0);
}

// The reach a river's phases close over as it comes to rest over `rest` (M6 H3b): the rest, or where that's shorter
// than `WATER_CLOSE_LEAST`, that much ending where it ends. A jump closing over a few metres would stretch or fold
// the second phase's pattern. It may begin on a fall's foam or before the river's start, closing the phases a
// little early there, smoothly.
fn water_close_reach(rest: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(min(rest.x, rest.y - WATER_CLOSE_LEAST), rest.y);
}

// How far a pixel's phases stand apart (M6 H3b), 0 to 1 of `WATER_PHASE_JUMP`: by its ridden speed before the
// rest, `base`, below `WATER_RIDE_STILL`, and by `kept`, its share of its closing reach (`water_close_reach`).
// Never by the rested speed itself: it falls over a few metres where a fast river comes to rest, and a jump
// closing by it would stretch or fold the second phase's pattern there; the closing reach's share eases over 12 m
// at the least, and `base` changes only from one river point to the next.
fn water_phase_close(base: f32, kept: f32) -> f32 {
    return saturate(base / WATER_RIDE_STILL) * kept;
}

// A phase's share of the blend (M6 H3b): one phase alone (Mobile-Low) is read whole; two blend by their shares,
// which add to 1, so a phase starting over has none at any speed.
fn water_phase_weight(ride: vec2<f32>) -> f32 {
    return select(ride.y, 1.0, WATER_FLOW_PHASES == 1u);
}

// How far from the first phase's place a phase reads its pattern (M6 H3b), metres: `WATER_PHASE_JUMP` apart
// while the water runs, closing to 0 with `close` (`water_phase_close`), so slow and resting water's phases show
// one pattern a ride apart (a ride's reach, the speed over the rate, falls to 0 with the speed), its crossfade's
// dimming fading as it nears rest; a phase starting over has no share, so the jump closing never pops.
fn water_phase_jump(close: f32, phase: u32) -> vec2<f32> {
    return f32(phase) * close * WATER_PHASE_JUMP;
}

// The ripples' slope at running water: each phase's layers read where its ride has carried them, blended.
// `speed` is the ridden speed, `start` the ride's start noise at the pixel, `close` how far its phases stand apart.
fn water_ridden_ripples(
    in: WaterVaryings,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    speed: f32,
    start: f32,
    close: f32,
) -> vec2<f32> {
    let params = water_body.params;
    var slope = vec2<f32>(0.0);
    var weights = 0.0;
    // Drawn out along the current (M6 H8a), the ripples' slope along it as much gentler.
    let drawn = vec2<f32>(1.0, select(1.0, WATER_RIDDEN_DRAWN, WATER_LOOK));
    let dx = uv_dx * drawn;
    let dy = uv_dy * drawn;
    for (var phase = 0u; phase < WATER_FLOW_PHASES; phase++) {
        let ride = water_ride(frame.time.x, params.flow.y, speed, start, phase);
        let weight = water_phase_weight(ride);
        let uv = (in.uv - vec2<f32>(0.0, ride.x) + water_phase_jump(close, phase)) * drawn;
        var layers = water_ripple(uv, params.ripple_sizes.x, params.ripple_scroll.xy, 0u, dx, dy);
        if WATER_RIPPLE_LAYERS > 1u {
            layers += water_ripple(uv, params.ripple_sizes.y, params.ripple_scroll.zw, 1u, dx, dy);
        }
        layers *= drawn;
        slope += weight * layers;
        weights += weight;
    }
    return slope / max(weights, 1e-4);
}

// How much the rapids' score is at a point (the river cook's `rapids` rule, by `RAPIDS_*`): the current's speed
// times the bed's shallowness times nearness to the shore or a rock, each 0 to 1. The cook asks for a solid
// standing in the water; the info texture's shore distance can't tell a rock from a bank, so a fast, shallow
// bank foams too, and a strong site lies in foam.
fn water_rapids(speed: f32, depth: f32, shore: f32) -> f32 {
    let fast = saturate((speed - WATER_RAPIDS_SLOW) / (WATER_RAPIDS_FAST - WATER_RAPIDS_SLOW));
    let shallow = saturate((WATER_RAPIDS_DEEP - depth) / (WATER_RAPIDS_DEEP - WATER_RAPIDS_SHALLOW));
    let near = saturate((WATER_RAPIDS_FAR - shore) / (WATER_RAPIDS_FAR - WATER_RAPIDS_NEAR));
    return fast * shallow * near;
}

// Foam's broken pattern riding the current, 0 to 1: value noise stretched along the flow, each phase read where
// its ride has carried it, blended as the ripples are; the second phase's own noise closes on the first's with
// `close`, as its jump does.
fn water_ridden_noise(uv: vec2<f32>, speed: f32, start: f32, close: f32, scale: vec2<f32>, salt: u32) -> f32 {
    return water_ridden_spread(uv, speed, start, close, scale, salt).x;
}

// `water_ridden_noise` and its spread about its mean as a share of one value noise's (M6 H8b): the phases' weighted
// mean of noises read apart is narrower than one, `sqrt(Σ w²) / Σ w` of it (a half at an even crossfade), taken as
// independent, as they are while the water runs (not quite in a river's closing reach before a lake, where `close`
// draws the second phase toward the first's noise).
fn water_ridden_spread(uv: vec2<f32>, speed: f32, start: f32, close: f32, scale: vec2<f32>, salt: u32) -> vec2<f32> {
    let rate = water_body.params.flow.y;
    var noise = 0.0;
    var weights = 0.0;
    var squares = 0.0;
    for (var phase = 0u; phase < WATER_FLOW_PHASES; phase++) {
        let ride = water_ride(frame.time.x, rate, speed, start, phase);
        let weight = water_phase_weight(ride);
        let at = (uv - vec2<f32>(0.0, ride.x) + water_phase_jump(close, phase)) * scale;
        var value = water_value_noise(at, salt + phase);
        if phase > 0u && close < 1.0 {
            value = mix(water_value_noise(at, salt), value, close);
        }
        noise += weight * value;
        weights += weight;
        squares += weight * weight;
    }
    return water_phases_spread(noise, weights, squares);
}

// The phases' weighted mean, from the sum of their weighted noises, of their weights and of their weights' squares,
// and its spread as a share of one noise's: `sqrt(Σ w²) / Σ w` (M6 H8b). The sheet's cover test reads it too.
fn water_phases_spread(noise: f32, weights: f32, squares: f32) -> vec2<f32> {
    let total = max(weights, 1e-4);
    return vec2<f32>(noise / total, sqrt(squares) / total);
}

// Running water's streaks at a pixel (M6 H8a), 0 to 1: pale threads drawn out along the current, riding it, so a river
// reads as running the way it runs, faster in its middle (`water_running`), fading where a pixel is wider than they are.
fn water_streaks(uv: vec2<f32>, shore: f32, running: vec3<f32>, footprint: f32) -> f32 {
    let shown = water_step(WATER_STREAK_SPEED.x, WATER_STREAK_SPEED.y, running.x) * water_octave(footprint * WATER_STREAK.x);
    if shown <= 0.0 {
        return 0.0;
    }
    let speed = running.x * water_body.params.flow.x * water_mid_river(shore);
    return shown * water_step(0.5, 0.85, water_ridden_noise(uv, speed, running.y, running.z, WATER_STREAK, 37u));
}

// 1 from `before` metres ahead of `at` along `v` to `after` past it, easing out over half a metre either side.
fn water_band_at(v: f32, at: f32, before: f32, after: f32) -> f32 {
    return water_step(at - before - 0.5, at - before, v) * (1.0 - water_step(at + after, at + after + 0.5, v));
}

// A noise's value `value`, 0 to 1 about a mean of a half, as a pixel covering `cells` of its cells shows it (M6 H8b):
// itself where the pixel is small, its mean where it would glitter, so what it draws keeps its mean at every distance.
fn water_toward_mean(value: f32, cells: f32) -> f32 {
    return mix(0.5, value, water_octave(cells));
}

// A fall's sheet at a pixel (M6 H8b).
struct WaterSheet {
    // How much the pixel is a fall's face, 0 to 1: from a lip band before its lip to its foot.
    face: f32,
    // How much of what's behind the face the sheet hides: its threads, its gaps and its ragged edges.
    cover: f32,
    // How white it is: the water's teal where it pours thick over the lip, white once thrown.
    white: f32,
}

// The sheet a body's falls draw at `uv`, the ribbon's (across, along) (M6 H8b): two thin layers of threads riding down
// at the current's `speed` and faster (`WATER_SHEET_THREADS`; one on Mobile-Low), opening in gaps that widen toward the
// foot so the cliff shows through, its sides wandering on noise, and every noise fading to its mean where the pixel,
// `footprint` metres wide, outgrows it, so a far fall is a paler veil, never a glitter or nothing. `start` and `close`
// are the ride's (`water_running`).
fn water_fall_sheet(uv: vec2<f32>, speed: f32, start: f32, close: f32, footprint: f32) -> WaterSheet {
    var sheet = WaterSheet(0.0, 0.0, 0.0);
    let count = min(u32(water_body.flow.y), WATER_MAX_FALLS);
    for (var index = 0u; index < count; index++) {
        let fall = water_body.falls[index];
        let span = max(fall.y - fall.x, 1e-3);
        let face = water_band_at(uv.y, fall.x, WATER_LIP_BAND, span);
        if face <= 0.0 {
            continue;
        }
        let t = saturate((uv.y - fall.x) / span);
        // Each side wanders on a noise of its own, read beside the river.
        let side = vec2<f32>(select(-8.0, 8.0, uv.x > 0.0), uv.y);
        let rag = water_ridden_noise(side, speed, start, close, vec2<f32>(1.0, WATER_SHEET_RAG_CELLS), 47u);
        let wander = 2.0 * water_toward_mean(rag, footprint * WATER_SHEET_RAG_CELLS) - 1.0;
        let edge = 0.5 * mix(fall.z, fall.w, t) + WATER_SHEET_RAG * wander;
        let across = 1.0 - water_step(edge - 0.4 - footprint, edge + footprint, abs(uv.x));
        if across <= 0.0 {
            sheet.face = max(sheet.face, face);
            continue;
        }
        // The coarse threads drawn as they are while they show; the finer, which fade first, toward their mean; the
        // two at one noise's contrast.
        let coarse = water_ridden_spread(uv, speed, start, close, WATER_SHEET_THREADS.xy, 41u);
        var fine = vec2<f32>(0.5, 1.0);
        if WATER_RIPPLE_LAYERS > 1u {
            fine = water_ridden_spread(uv, speed * WATER_SHEET_FAST, start, close, WATER_SHEET_THREADS.zw, 43u);
        }
        var threads = water_sheet_threads(
            coarse, fine, water_octave(footprint * WATER_SHEET_THREADS.z), WATER_RIPPLE_LAYERS
        );
        let shown = water_octave(footprint * WATER_SHEET_THREADS.x);
        let gaps = mix(WATER_SHEET_GAPS.x, WATER_SHEET_GAPS.y, water_step(0.1, 1.0, t));
        let cover = water_sheet_cover(threads, gaps, shown);
        threads = mix(0.5, saturate(threads), shown);
        let white = mix(WATER_SHEET_WHITE.x, WATER_SHEET_WHITE.y, water_step(0.0, WATER_SHEET_THROWN, t));
        sheet.face = max(sheet.face, face);
        sheet.cover = max(sheet.cover, face * across * cover);
        sheet.white = max(sheet.white, white * (0.8 + 0.4 * (threads - 0.5)));
    }
    return sheet;
}

// A fall's threads' noise at a pixel (M6 H8b), about a mean of a half at one value noise's contrast: the coarse
// layer's `coarse` (its value and its spread, `water_ridden_spread`'s) and, with two `layers`, 0.6 of it and 0.4 of
// the fine layer's `fine`, that shown by `fine_shown` (fading toward its mean as a pixel outgrows it), rescaled about
// the half by the mix's spread. So the share passing any threshold is one noise's, `WATER_SHEET_SHARE`'s, at one
// layer or two, at a phase's peak or the crossfade, near or between the layers' fades.
fn water_sheet_threads(coarse: vec2<f32>, fine: vec2<f32>, fine_shown: f32, layers: u32) -> f32 {
    var off = coarse.x - 0.5;
    var spread = coarse.y;
    if layers > 1u {
        off = 0.6 * off + 0.4 * fine_shown * (fine.x - 0.5);
        spread = length(vec2<f32>(0.6 * coarse.y, 0.4 * fine_shown * fine.y));
    }
    return 0.5 + off / max(spread, 1e-3);
}

// The share of a fall's sheet a pixel covers (M6 H8b), 0 to 1: where its threads' noise, `threads`, passes `gaps`,
// softly; and as the pixel outgrows the threads (`shown` falling from 1 to 0, `water_octave`'s), the share the noise
// passes `gaps` by on average (`WATER_SHEET_SHARE`), so a far sheet keeps its gaps' share instead of turning solid
// where they are narrow and empty where they are wide.
fn water_sheet_cover(threads: f32, gaps: f32, shown: f32) -> f32 {
    let drawn = water_step(gaps - WATER_SHEET_SOFT, gaps + WATER_SHEET_SOFT, threads);
    let expected = saturate(0.5 + (0.5 - gaps) * WATER_SHEET_SHARE);
    return mix(expected, drawn, shown);
}

// The foam where a fall lands (M6 H8b), 0 to 1, at `at`: metres across from the river's middle and along past its foot.
// The foot is `half` metres wide either side and its foam reaches `reach` metres downstream (a lip band upstream,
// under the sheet): whole foam where the sheet lands and a ring about it broken by `broken`, the noise riding the
// current, so it spreads and breaks up over the pool. Its edges soften by the pixel's `footprint` metres either way
// alike and its broken pattern fades to its mean as the pixel outgrows it, so from across the valley it is the same
// pale ring, never nothing.
fn water_foot_foam(at: vec2<f32>, half: f32, reach: f32, broken: f32, footprint: f32) -> f32 {
    let along = at.y / select(WATER_LIP_BAND, reach, at.y > 0.0);
    let r = length(vec2<f32>(at.x / max(half, 1e-3), along));
    let soft = footprint / max(min(half, reach), 1e-3);
    let core = 1.0 - water_step(WATER_FOOT_CORE - soft, WATER_FOOT_CORE + soft, r);
    let ring = 1.0 - water_step(WATER_FOOT_RING.x - soft, WATER_FOOT_RING.y + soft, r);
    let shown = water_octave(footprint * 0.9);
    let pattern = saturate(0.5 + (broken - 0.5) * WATER_FOOT_CONTRAST * shown);
    return max(core, ring * pattern);
}

// The foam running water gathers at a pixel (M6 H3b), 0 to 1: its rapids' and where its falls land (M6 H8b), riding
// the current. `uv` is the ribbon's (across, along); `current` the current's speed, `start` the ride's start noise,
// `close` how far its phases stand apart; `footprint` the pixel's width, metres. Each noise is read only where it
// shows.
fn water_running_foam(info: WaterInfo, uv: vec2<f32>, current: f32, start: f32, close: f32, footprint: f32) -> f32 {
    let params = water_body.params;
    let speed = current * params.flow.x;
    // Rapids: the cook's score, ramping in from half what it keeps, broken by foam riding the current.
    let score = water_rapids(current, info.depth, info.shore);
    var foam = 0.0;
    var broken = 0.0;
    if score > 0.5 * WATER_RAPIDS_KEPT {
        broken = water_ridden_noise(uv, speed, start, close, vec2<f32>(0.9, 0.35), 17u);
        let kept = water_step(0.5 * WATER_RAPIDS_KEPT, 2.0 * WATER_RAPIDS_KEPT, score);
        foam = params.flow.z * kept * water_step(0.3, 0.6, broken + score * 0.5);
    }
    // Falls (M6 H8b): the foam where each lands, its sheet drawn by `water_fall_sheet`.
    let count = min(u32(water_body.flow.y), WATER_MAX_FALLS);
    for (var index = 0u; index < count; index++) {
        let fall = water_body.falls[index];
        let reach = max(WATER_FOOT_BAND, WATER_FOOT_SHARE * fall.w);
        let at = vec2<f32>(uv.x, uv.y - fall.y);
        if at.y < -WATER_LIP_BAND - footprint || at.y > reach + footprint || abs(at.x) > 0.5 * fall.w + footprint {
            continue;
        }
        if score <= 0.5 * WATER_RAPIDS_KEPT {
            broken = water_ridden_noise(uv, speed, start, close, vec2<f32>(0.9, 0.35), 17u);
        }
        foam = max(foam, params.flow.w * water_foot_foam(at, 0.5 * fall.w, reach, broken, footprint));
    }
    return saturate(foam);
}

// How much of a noise's octave a pixel covering `cells` of its cells shows (M6 H8a): all of it under a quarter of one,
// none past three quarters, where point samples of it would glitter: it fades to its mean, a calm surface.
fn water_octave(cells: f32) -> f32 {
    return select(1.0, 1.0 - smoothstep(0.25, 0.75, cells), WATER_LOOK);
}

// A ripple octave's slope: the noise's at `p`, whose pixel covers `cells` of its cells, read only where it shows.
fn water_ripple_octave(p: vec2<f32>, salt: u32, cells: f32) -> vec2<f32> {
    let shown = water_octave(cells);
    if shown <= 0.0 {
        return vec2<f32>(0.0);
    }
    return shown * water_noise_slope(p, salt);
}

// One ripple layer's slope at `uv` (metres along the surface's UV), drifting at `rate` repeats a second, `dx` and `dy`
// the UV's steps to the next pixels. With no map, two octaves of noise, a repeat four cells wide, read as a height's
// slope: the second layer turned off the first's lattice (M6 H8a), so no grid shows in their sum.
fn water_ripple(uv: vec2<f32>, size: f32, rate: vec2<f32>, layer: u32, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    let scale = 1.0 / max(size, 1e-3);
    let repeats = round(rate * WATER_TIME_PERIOD);
    let drift = repeats * (frame.time.x / WATER_TIME_PERIOD);
    var slope: vec2<f32>;
    if material_has_texture(water_body.params.modes, WATER_NORMAL_MAP) {
        let at = uv * scale + fract(drift);
        let sampled = material_sample(water_normal_map, material_sampler, MaterialUv(at, dx * scale, dy * scale));
        let n = material_swizzle(sampled, water_body.params.swizzles, WATER_NORMAL_MAP).xy * 2.0 - 1.0;
        slope = n;
    } else {
        // The noise never repeats as a map does, so its drift runs on past a repeat: held to one, every ripple would
        // change at once each time it started over. The hours the clock has wrapped carry it on over each wrap. A layer
        // drifting back starts a repeat on, where a map's does.
        let run = repeats * frame.time.z + drift;
        let at = uv * scale + run + select(vec2<f32>(0.0), vec2<f32>(1.0), repeats < vec2<f32>(0.0));
        let wide = max(length(dx), length(dy)) * scale;
        let turned = WATER_LOOK && layer == 1u;
        let p = select(at, WATER_RIPPLE_TURN * at, turned);
        slope = 0.25 * water_ripple_octave(p * 4.0, layer, wide * 4.0)
            + 0.125 * water_ripple_octave(p * 8.0 + 0.37, layer + 2u, wide * 8.0);
        slope = select(slope, slope * WATER_RIPPLE_TURN, turned);
    }
    return slope;
}

// The share of a sparkle's light a pixel at `ground` takes, whose footprint is `footprint` metres across: one
// disc a world cell, `size` metres across, where the cell's hash passes `threshold`, its edge filtered over the
// footprint, so its light holds as the camera turns.
fn water_sparkle_cover(ground: vec2<f32>, size: f32, threshold: f32, footprint: f32) -> f32 {
    let cells = ground / max(size * 2.0, 1e-3);
    let cell = vec2<i32>(floor(cells));
    let centre = vec2<f32>(water_hash(cell, 7u), water_hash(cell, 11u)) * 0.5 + 0.25;
    let reach = length(fract(cells) - centre) * size * 2.0;
    let radius = 0.5 * size;
    let edge = max(0.5 * footprint, 1e-4);
    let disc = 1.0 - water_step(radius - edge, radius + edge, reach);
    return select(0.0, disc, water_hash(cell, 3u) >= threshold);
}

// How bright a cell's sparkle is at `time`: a twinkle at its own phase, whole cycles an hour.
fn water_twinkle(ground: vec2<f32>, size: f32, time: f32) -> f32 {
    let cell = vec2<i32>(floor(ground / max(size * 2.0, 1e-3)));
    let phase = water_hash(cell, 5u);
    let wave = max(sin(6.2831853 * fract(WATER_TWINKLE * time + phase)), 0.0);
    return wave * wave;
}

// GGX's distribution for the sun's highlight, its 1 / pi kept. The highlight takes a flat 0.25 for the visibility on
// purpose: the material's glint sets how bright it is.
fn water_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let alpha = max(roughness * roughness, 2e-3);
    let alpha2 = alpha * alpha;
    let d = n_dot_h * n_dot_h * (alpha2 - 1.0) + 1.0;
    return alpha2 / (3.14159265 * d * d);
}

// Opposing light and view have no half vector and no glint.
fn water_glint_distribution(normal: vec3<f32>, sum: vec3<f32>, roughness: f32) -> f32 {
    if dot(sum, sum) <= 1e-12 {
        return 0.0;
    }
    return water_ggx(saturate(dot(normal, normalize(sum))), roughness);
}

// The light the surface reflects along `reflected` at `roughness` at `position`: the body's probe where it has
// one shown and the tier reads probes, through its box on the desktops, else the sky.
fn water_reflection(position: vec3<f32>, reflected: vec3<f32>, roughness: f32) -> vec3<f32> {
    var light = sky_color(reflected);
    let index = water_body.probe.x;
    if WATER_REFLECTION != 0u && index < reflection.cells.w {
        let probe = reflection.probes[index];
        var direction = reflected;
        if WATER_REFLECTION == 2u {
            let distance = probe_exit(probe, position, reflected);
            direction = position + reflected * distance - probe.position.xyz;
        }
        let level = roughness * (probe_cube_levels() - 1.0);
        let probed = probe_cube_sample(direction, index, level);
        // The hour's own sky high up the reflection (M6 H8a), where the probe holds the sky alone and greyer: in its
        // place, never over it, and none down at the horizon, where the probe holds what stands round the water.
        let sky = water_step(WATER_SKY_HIGH.x, WATER_SKY_HIGH.y, reflected.y);
        light = mix(probed, light, select(0.0, sky, WATER_LOOK));
    }
    return light;
}

// The reach of running water's ride, metres, from which the caustics' contrast goes all the way down where a phase
// starts over: one shorter moves them by less than their edges are wide.
const WATER_CAUSTIC_REACH: f32 = 0.005;

// The caustics' ride on running water (M6 H4): how far down the current the pattern lies at `time`, metres, and how
// much of its contrast shows, at `speed`, `rate` and `start` as `water_ride` takes them. The pattern rides the leading
// phase alone, so it's read once, easing to its mean where the next takes over and it starts over half a reach
// upstream; by the ride's reach, so water coming to rest, whose ride is nothing, keeps its whole pattern. The
// lines go out twice a cycle, so a material's shorter than a second (`flow.cycle` goes down to a quarter) is taken as
// one: they never go out more than twice a second.
fn water_caustic_ride(time: f32, rate: f32, speed: f32, start: f32) -> vec2<f32> {
    let calm = min(rate, 1.0);
    let first = water_ride(time, calm, speed, start, 0u);
    let second = water_ride(time, calm, speed, start, 1u);
    let ride = select(second, first, first.y >= second.y);
    let eased = water_step(0.0, WATER_CAUSTIC_REACH, speed / max(calm, 1e-4));
    return vec2<f32>(ride.x, mix(1.0, 2.0 * ride.y - 1.0, eased));
}

// The caustics' light on the bed `depth` metres under the surface at `position`, seen along `dir` (M6 H4), before what
// the water lets through of it: the sun's light on a level bed (`sun`) in the pattern's lines, coloured by the body's
// bed. On running water the pattern rides the current (`running` from `water_running`).
fn water_caustics(
    position: vec3<f32>,
    dir: vec3<f32>,
    flow: vec2<f32>,
    running: vec3<f32>,
    depth: f32,
    footprint: f32,
    sun: vec3<f32>,
) -> vec3<f32> {
    let params = water_body.params;
    var bed = position.xz + dir.xz * (depth / max(abs(dir.y), 0.1));
    var shown = 1.0;
    if WATER_RUNS && water_body.flow.x > 0.0 {
        let ride = water_caustic_ride(frame.time.x, params.flow.y, running.x * params.flow.x, running.y);
        bed -= flow / max(length(flow), 1e-4) * ride.x;
        shown = ride.y;
    }
    let gathered = mix(CAUSTIC_MEAN, caustic_gathered(bed, depth, footprint), shown);
    let light = CAUSTIC_THROUGH * gathered * smoothstep(0.0, CAUSTIC_FOCUS, depth);
    return params.bed.rgb * sun * (light * saturate(frame.sun_direction.y));
}

// A premultiplied colour with the frame's fog in front of it, for the share of the pixel it covers: at a point on
// the pixel's own ray, so only the fog volumes the view can see (`fog_pixel_ray`, M6 W28b).
fn water_fogged(color: vec4<f32>, position: vec3<f32>) -> vec4<f32> {
    return water_fogged_over(color, position, view.fog_volumes.x);
}

// `water_fogged` at a point that may lie off the pixel's ray, by every fog volume (M6 W28b): the bank's, which stands
// over the ground under the margin's pixel, up to `WATER_BANK_SHIFT` from where its ray meets the water.
fn water_fogged_anywhere(color: vec4<f32>, position: vec3<f32>) -> vec4<f32> {
    return water_fogged_over(color, position, FOG_EVERY_VOLUME);
}

// `water_fogged` taking the fog volumes whose bits `volumes` has (`fog_ray_over`).
fn water_fogged_over(color: vec4<f32>, position: vec3<f32>, volumes: u32) -> vec4<f32> {
    var result = color;
    if fog_on() {
        let offset = position - view.position.xyz;
        let distance = length(offset);
        let ray = fog_ray_over(view.position.xyz, offset / max(distance, 1e-6), distance, 1.0, volumes);
        let fog = (ray.light + ray.sun) * (1.0 - ray.transmittance);
        result = vec4<f32>(color.rgb * ray.transmittance + fog * color.a, color.a);
    }
    return result;
}

// Running water's ride at a pixel (M6 H3b): its current's speed, metres a second, coming to rest where the river
// ends in a lake; its ride's start noise; and how far its phases stand apart (`water_phase_close`). Read only
// where the body runs (`flow.x` above 0).
fn water_running(info: WaterInfo, uv: vec2<f32>) -> vec3<f32> {
    let base = length(info.flow);
    let rest = water_body.flow.zw;
    let kept = water_rest(rest, uv.y);
    let closing = water_rest(water_close_reach(rest), uv.y);
    let start = water_value_noise(uv / WATER_RIDE_NOISE, 13u);
    return vec3<f32>(base * kept, start, water_phase_close(base * water_body.params.flow.x, closing));
}

// How much faster than its current a river's surface rides `shore` metres from its bank (M6 H8a): slower at its banks
// than in its middle. Its ripples and streaks alone: the foam keeps the cook's speeds.
fn water_mid_river(shore: f32) -> f32 {
    return select(1.0, mix(WATER_MID_RIVER.x, WATER_MID_RIVER.y, water_step(0.0, WATER_MID_REACH, shore)), WATER_LOOK);
}

// A still reach keeps the ribbon's direction. The world tangent at constant U points
// downstream (increasing V) after accounting for the sign of the UV determinant.
fn water_river_direction(
    flow: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    dx: vec2<f32>,
    dy: vec2<f32>,
) -> vec2<f32> {
    let speed = length(flow);
    if speed >= 1e-4 {
        return flow / speed;
    }
    let det = uv_dx.x * uv_dy.y - uv_dy.x * uv_dx.y;
    let tangent = (dy * uv_dx.x - dx * uv_dy.x) * sign(det);
    if dot(tangent, tangent) > 1e-20 {
        return normalize(tangent);
    }
    return vec2<f32>(0.0, 1.0);
}

// The surface's slope at a pixel: the ripples (riding the current on running water, `running` from
// `water_running`), roughened by the storm's share; the waves; and the rain's rings, faded where the pixel,
// `footprint` metres wide, is wider than they show, the ripples roughened by the rain there instead, and none of
// either under shelter (M6 H6). `lip` takes the rings' lips' foam, 0 where no ring shows.
fn water_slope(
    in: WaterVaryings,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    dx: vec2<f32>,
    dy: vec2<f32>,
    info: WaterInfo,
    running: vec3<f32>,
    footprint: f32,
    lip: ptr<function, f32>,
) -> vec2<f32> {
    let params = water_body.params;
    var slope: vec2<f32>;
    if WATER_RUNS && water_body.flow.x > 0.0 {
        slope = water_ridden_ripples(in, uv_dx, uv_dy, running.x * params.flow.x * water_mid_river(info.shore), running.y, running.z);
        if WATER_LOOK {
            // From across and along the river to the world's X and Z (M6 H8a), by the way the current runs.
            let way = water_river_direction(info.flow, uv_dx, uv_dy, dx, dy);
            slope = slope.x * vec2<f32>(-way.y, way.x) + slope.y * way;
        }
    } else {
        slope = water_ripple(in.uv, params.ripple_sizes.x, params.ripple_scroll.xy, 0u, uv_dx, uv_dy);
        if WATER_RIPPLE_LAYERS > 1u {
            slope += water_ripple(in.uv, params.ripple_sizes.y, params.ripple_scroll.zw, 1u, uv_dx, uv_dy);
        }
    }
    // The storm's and the rain's roughening, none where the pixel is too wide for the ripples it would sharpen.
    let near = 1.0 - smoothstep(WATER_CHOP_FADE.x, WATER_CHOP_FADE.y, footprint);
    var strength = params.surface.y * (1.0 + WATER_STORM_CHOP * water_storm() * near);
    var rings = vec2<f32>(0.0);
    let layers = min(rain_ring_layers(), WATER_RAIN_RINGS);
    if layers > 0u {
        let probe = in.world_position + vec3<f32>(0.0, WATER_SHELTER_REACH, 0.0);
        let open = shelter_open(shelter_map, frame.shelter, probe);
        let fade = ring_fade(footprint);
        // Where a pixel is too wide for the rings, the rain roughens the ripples by its rate instead.
        strength *= 1.0 + WATER_RAIN_CHOP * frame.rain.y * open * (1.0 - fade) * near;
        // The lip is its packet's strength (M6 H8a), a smooth crest that shows past where the waves in it do: by their
        // slope it broke at every half wave, so it had to end before they did.
        // Without the look, the lip by the slope, and only where the waves show.
        let crests = select(fade, ring_crest_fade(footprint), WATER_LOOK) * open;
        if crests > 0.0 {
            var layered = vec3<f32>(0.0);
            for (var ring = 0u; ring < layers; ring++) {
                layered += ring_layer(ring, in.world_position.xz, frame.time.x);
            }
            rings = layered.xy * (fade * open);
            *lip = select(
                WATER_RING_LIP * saturate(length(rings) / RING_TILT) * ring_fade(2.0 * footprint),
                WATER_RING_LIP * saturate(layered.z) * crests,
                WATER_LOOK,
            );
        }
    }
    slope *= strength;
    slope += water_wave_slope(in.rest, frame.time.x, footprint);
    if WATER_RING_EVENTS > 0u {
        rings += water_event_rings(in.world_position, footprint, lip);
    }
    return slope + rings;
}

// The frame's ring events' slope at `point` (M6 W5), faded where the pixel, `footprint` metres wide, is wider than
// their waves; `lip` takes their crests' foam where it is more than the rain's.
fn water_event_rings(point: vec3<f32>, footprint: f32, lip: ptr<function, f32>) -> vec2<f32> {
    let count = min(water_ring_events.count.x, WATER_RING_EVENTS);
    let crests = select(event_ring_fade(footprint), event_ring_crest_fade(footprint), WATER_LOOK);
    // Outside the disc that holds every event's ring none raises anything (M6 H6c): the loop's reads skipped there.
    let reach = water_ring_events.reach;
    let away = point.xz - reach.xy;
    if count == 0u || crests <= 0.0 || dot(away, away) > reach.z * reach.z {
        return vec2<f32>(0.0);
    }
    var marks = vec3<f32>(0.0);
    for (var index = 0u; index < count; index++) {
        let event = water_ring_events.events[index];
        marks += event_ring(point, event.place, event.motion);
    }
    // The lip is the packets' strength, as the rain's is; without the look, by the slope.
    let faded = marks.xy * event_ring_fade(footprint);
    let by_slope = WATER_EVENT_LIP * saturate(length(faded) / EVENT_RING_TILT) * event_ring_fade(2.0 * footprint);
    *lip = max(*lip, select(by_slope, WATER_EVENT_LIP * saturate(marks.z) * crests, WATER_LOOK));
    return faded;
}

// The storm's share of this body, 0 to 1 (M6 H6): `probe.y`'s bits, since `shape.zw` is H2's breakers.
fn water_storm() -> f32 {
    return bitcast<f32>(water_body.probe.y);
}

// The bands at a storm's share `storm` (M6 H6): greyed toward their own brightness and darkened, so the storm sea
// reads in colour as well as height.
fn water_storm_band(band: vec3<f32>, storm: f32) -> vec3<f32> {
    let grey = vec3<f32>(dot(band, vec3<f32>(0.2126, 0.7152, 0.0722)));
    return mix(band, grey, WATER_STORM_GREY * storm) * (1.0 - WATER_STORM_DARK * storm);
}

// The whitecaps on a storm's waves at the point at rest at `rest`, `depth` metres deep, its pixel `footprint`
// metres wide, 0 to 1 (M6 H6): where the waves' crest (`waves_crest`) passes its threshold, its edge broken by two
// octaves of noise riding the rest surface, which fade where the pixel is wider than their cells; by the storm's
// share, and faded in from the waterline.
fn water_whitecap(rest: vec2<f32>, depth: f32, footprint: f32, storm: f32) -> f32 {
    let crest = waves_crest(water_body.params.waves, WATER_WAVES, rest, frame.time.x);
    let p = mat2x2<f32>(0.8, -0.6, 0.6, 0.8) * rest * WATER_WHITECAP_NOISE;
    let far = smoothstep(WATER_WHITECAP_FADE.x, WATER_WHITECAP_FADE.y, footprint);
    let fine = 1.0 - smoothstep(WATER_WHITECAP_FADE.x, WATER_WHITECAP_FADE.y, footprint * 2.3);
    var broken = 0.65 * (water_value_noise(p, 23u) - 0.5) * (1.0 - far);
    if fine > 0.0 {
        broken += 0.35 * (water_value_noise(p * 2.3, 29u) - 0.5) * fine;
    }
    let open = water_step(0.0, WATER_WHITECAP_DEPTH, depth) * (1.0 - 0.5 * far);
    return storm * open * water_step(WATER_WHITECAP.x, WATER_WHITECAP.y, crest + WATER_WHITECAP_BREAK * broken);
}

// How level the face is that the scene's depth holds behind the water at `pixel` (M6 W5), |y| of its normal, from the
// prepass's depths there and at the pixels beside it: each a point along its ray, `offset` the ray to the surface at
// `pixel` and `along_x`, `along_y` its step to the next pixels', `surface` its view depth and `surface_dx`,
// `surface_dy` that depth's steps, the surface being flat across a pixel. Each way, the neighbour whose depth lies
// nearer the pixel's is taken, so the edge of a thing in front of the sky or of another reads its own face; where
// neither does (a pixel alone on the sky), 0: level enough for no foam is only what the depths agree on.
fn water_scene_up(
    pixel: vec2<f32>,
    offset: vec3<f32>,
    along_x: vec3<f32>,
    along_y: vec3<f32>,
    surface: f32,
    surface_dx: f32,
    surface_dy: f32,
) -> f32 {
    let at = vec2<i32>(pixel);
    let middle = water_scene_point(at, offset, surface);
    let right = water_scene_point(at + vec2<i32>(1, 0), offset + along_x, surface + surface_dx);
    let left = water_scene_point(at - vec2<i32>(1, 0), offset - along_x, surface - surface_dx);
    let down = water_scene_point(at + vec2<i32>(0, 1), offset + along_y, surface + surface_dy);
    let up = water_scene_point(at - vec2<i32>(0, 1), offset - along_y, surface - surface_dy);
    // w is the point's view depth, 0 where the depth holds the sky.
    let across = select(middle.xyz - left.xyz, right.xyz - middle.xyz, abs(right.w - middle.w) <= abs(middle.w - left.w));
    let along = select(middle.xyz - up.xyz, down.xyz - middle.xyz, abs(down.w - middle.w) <= abs(middle.w - up.w));
    let sky = middle.w <= 0.0 || (right.w <= 0.0 && left.w <= 0.0) || (down.w <= 0.0 && up.w <= 0.0);
    let normal = cross(across, along);
    return select(abs(normal.y) / max(length(normal), 1e-12), 0.0, sky);
}

// The scene prepass's point at pixel `at` (held to the target) from the eye, xyz, run on from `offset`, the ray to the
// water's surface there at view depth `surface`; and its view depth, w: 0, and a point a long way off, where the depth
// holds the sky, which no near neighbour is taken over.
fn water_scene_point(at: vec2<i32>, offset: vec3<f32>, surface: f32) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(water_scene_depth)) - 1;
    let depth = textureLoad(water_scene_depth, clamp(at, vec2<i32>(0), last), 0);
    if depth <= 0.0 {
        return vec4<f32>(offset * 1e6, 0.0);
    }
    let scene = view.clip_from_view[3][2] / depth;
    return vec4<f32>(offset * (scene / max(surface, 1e-6)), scene);
}

// The margin at a pixel (M6 H8a): what its ray meets, the water or the bank it stands on.
struct WaterMargin {
    // Where the ray meets the water's plane under the lifted margin.
    surface: vec3<f32>,
    // Whether it meets the bank before that, where (world X and Z), and how far over the water, metres.
    on_bank: bool,
    ground: vec2<f32>,
    rise: f32,
}

// The margin's pixel `in` seen along `dir`, `scene_point` what the frame's depth holds there (`WATER_SCENE_DEPTH`). The
// margin's squares reach from the water up onto the bank, so a pixel of one stands over the water's plane: it is
// carried along its ray down to it, and there it is the water as if no square had been lifted, or past the shore, the
// bank: the desktops' by the depth itself, the phones' where the ray passes under the ground the info texture holds, by
// one straight step between the two.
fn water_margin(in: WaterVaryings, dir: vec3<f32>, scene_point: vec3<f32>) -> WaterMargin {
    var margin: WaterMargin;
    let fall = min(in.bank / max(-dir.y, 1e-3), WATER_BANK_SHIFT);
    let shift = dir * fall;
    margin.surface = in.world_position + shift;
    let level = in.world_position.y - in.bank;
    if WATER_SCENE_DEPTH {
        margin.on_bank = dot(scene_point - margin.surface, dir) < 0.0;
        margin.ground = scene_point.xz;
        margin.rise = scene_point.y - level;
    } else {
        let info = water_info_at(margin.surface.xz);
        margin.on_bank = info.shore < 0.0;
        let over = max(in.bank - water_info_at(in.world_position.xz).ground, 0.0);
        let under = max(info.ground, 1e-3);
        let share = over / (over + under);
        margin.ground = in.world_position.xz + shift.xz * share;
        margin.rise = in.bank * (1.0 - share);
    }
    return margin;
}

// How much of the ground's light the water that wet it takes (M6 H8a), at `ground` (world X and Z), `shore` metres
// from the shore (negative on land) and `rise` metres over the water, its pixel `footprint` metres wide: whole at the
// waterline and fading out up the bank over an edge the noise breaks, a lake's and a river's within half a metre; a
// beach's metres wide, as far as the swash runs, darker while it stands high; and under the water gone within its
// first 0.3 m, so the shallows ease to the bed's band.
fn water_bank_film(ground: vec2<f32>, shore: f32, rise: f32, depth: f32, footprint: f32) -> f32 {
    var reach = WATER_BANK_REACH;
    var height = WATER_BANK_HEIGHT;
    var fresh = 1.0;
    if OCEAN_SHORE > 0u {
        let train = water_body.shape.zw;
        let swell = saturate(train.x / WATER_SHORE_SWELL);
        let run = shore_rise(train, frame.time.x);
        reach = mix(WATER_BEACH_REACH.x, WATER_BEACH_REACH.y, swell * (0.5 + 0.5 * run));
        height = WATER_BANK_HEIGHT + 1.5 * train.x;
        fresh = mix(0.85, 1.0, run * swell);
    }
    var broken = 0.0;
    let cells = footprint / WATER_BANK_CELL;
    if shore < 0.0 && cells < 0.75 {
        broken = (water_value_noise(ground / WATER_BANK_CELL, 31u) - 0.5) * WATER_BANK_BREAK * water_octave(cells);
    }
    let land = max(-shore, 0.0) / reach;
    let up = 1.0 - water_step(0.5, 1.0, rise / height);
    let band = (1.0 - water_step(0.45, 1.0, land + broken * saturate(4.0 * land))) * up * fresh;
    // Under the water it eases out as the water deepens, and within the band's reach of the line: wet ground, not
    // a shallow far from any shore.
    let under = (1.0 - water_step(0.0, 0.3, depth)) * (1.0 - water_step(0.0, reach, shore));
    return water_bank_strength() * band * under;
}

// How much of the ground's light the film takes at the waterline (M6 H8a): the sea's beach's, else a bank's.
fn water_bank_strength() -> f32 {
    return select(WATER_BANK_FILM.x, WATER_BANK_FILM.y, OCEAN_SHORE > 0u);
}

// The wet bank at a pixel (M6 H8a): the ground darkened by the film, and a little of the sky or the probe over it at a
// low look; in the fog.
fn water_bank(margin: WaterMargin, dir: vec3<f32>, footprint: f32) -> vec4<f32> {
    let info = water_info_at(margin.ground);
    let position = vec3<f32>(margin.ground.x, margin.surface.y + margin.rise, margin.ground.y);
    var film = water_bank_film(margin.ground, min(info.shore, 0.0), margin.rise, 0.0, footprint);
    if WATER_SCENE_DEPTH {
        // Only the ground takes it: what stands on the bank is over the ground the texture holds.
        film *= 1.0 - water_step(0.1, 0.3, margin.rise - info.ground);
    }
    if film <= 0.0 {
        return vec4<f32>(0.0);
    }
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let grazing = pow(1.0 - saturate(-dir.y), 5.0);
    let gloss = WATER_BANK_GLOSS * grazing * film;
    let light = water_reflection(position, vec3<f32>(dir.x, abs(dir.y), dir.z), 0.45);
    return water_fogged_anywhere(vec4<f32>(light * gloss, 1.0 - (1.0 - film) * (1.0 - gloss)), position);
}

// What a water pixel's shading takes in uniform control flow, before the bank's copy of the margin leaves it (M6
// H8a): the maps' and the surface's derivatives, how wide the pixel is, metres, its ray, and what the frame's depth
// holds behind it.
struct WaterPixel {
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    along_x: vec3<f32>,
    along_y: vec3<f32>,
    footprint: f32,
    surface_dx: f32,
    surface_dy: f32,
    dir: vec3<f32>,
    // View depth to what the frame's depth holds behind the pixel, the sky's where nothing does.
    scene: f32,
    // Metres along the ray for a metre of view depth.
    slant: f32,
}

fn water_pixel(vertex: WaterVaryings) -> WaterPixel {
    var pixel: WaterPixel;
    // Derivatives first, in uniform control flow: the maps are sampled on branches.
    pixel.uv_dx = dpdx(vertex.uv);
    pixel.uv_dy = dpdy(vertex.uv);
    pixel.along_x = dpdx(vertex.world_position);
    pixel.along_y = dpdy(vertex.world_position);
    pixel.footprint = max(length(pixel.along_x), length(pixel.along_y));
    // Reverse-Z with an infinite far plane: view depth is near / depth.
    let near = view.clip_from_view[3][2];
    let vertex_surface = near / vertex.clip_position.z;
    pixel.surface_dx = dpdx(vertex_surface);
    pixel.surface_dy = dpdy(vertex_surface);

    let vertex_offset = vertex.world_position - view.position.xyz;
    let vertex_distance = max(length(vertex_offset), 1e-6);
    pixel.dir = vertex_offset / vertex_distance;
    pixel.scene = FOG_SKY_DISTANCE;
    if WATER_SCENE_DEPTH {
        // A pixel nothing covered (depth 0) is as far as the sky.
        let behind = textureLoad(water_scene_depth, vec2<i32>(vertex.clip_position.xy), 0);
        pixel.scene = select(FOG_SKY_DISTANCE, near / behind, behind > 0.0);
    }
    pixel.slant = vertex_distance / max(vertex_surface, 1e-6);
    return pixel;
}

@fragment
fn fs_water(vertex: WaterVaryings) -> @location(0) vec4<f32> {
    let pixel = water_pixel(vertex);
    if vertex.copy != 0u {
        // The bank's copy draws the wet bank where its ray meets the bank before the water's plane, and nothing else:
        // where the ray reaches the water, the flat surface draws it, once.
        let dir = pixel.dir;
        let footprint = pixel.footprint;
        if WATER_LOOK && vertex.bank > 0.0 {
            let margin = water_margin(vertex, dir, view.position.xyz + dir * (pixel.scene * pixel.slant));
            if margin.on_bank {
                return water_bank(margin, dir, footprint);
            }
        }
        discard;
    }
    return water_surface(vertex, pixel, true);
}

// The water's own surface alone, with none of the bank's code (M6 line 49): WARP's, Windows' software D3D12
// rasterizer, whose shader compiler crashes on `fs_water`'s bank (`water_margin` and `water_bank`) on the first frame
// with water, whether or not a pixel reaches it. Its surface draws no bank's copy (`water.rs`'s
// `draws_no_bank`); one that came would draw nothing.
@fragment
fn fs_water_flat(vertex: WaterVaryings) -> @location(0) vec4<f32> {
    let pixel = water_pixel(vertex);
    if vertex.copy != 0u {
        discard;
    }
    return water_surface(vertex, pixel, false);
}

// The water's own surface at a pixel: `fs_water`'s, past the bank's copy. Where a fall's sheet covers the pixel's face
// whole (M6 H8d), the water's own colour under it is never seen (the sheet's `mix` takes none of it), so it isn't worked
// out where `skip_under_sheet`; WARP's `fs_water_flat` passes false, so no read stands behind that per-pixel branch
// there (outline.wgsl), and draws the same.
fn water_surface(in: WaterVaryings, pixel: WaterPixel, skip_under_sheet: bool) -> vec4<f32> {
    let params = water_body.params;
    let uv_dx = pixel.uv_dx;
    let uv_dy = pixel.uv_dy;
    let along_x = pixel.along_x;
    let along_y = pixel.along_y;
    let footprint = pixel.footprint;
    let surface_dx = pixel.surface_dx;
    let surface_dy = pixel.surface_dy;
    let dir = pixel.dir;
    let scene = pixel.scene;
    let slant = pixel.slant;
    let offset = in.world_position - view.position.xyz;
    let distance = max(length(offset), 1e-6);
    let surface = distance / slant;
    let info = water_info_at(in.world_position.xz);
    var depth = info.depth;
    if WATER_LOOK {
        depth *= water_step(0.0, WATER_SHORE_SOFT, info.shore);
    }
    var contact = 0.0;
    if WATER_SCENE_DEPTH {
        // The view depth between the surface and what lies behind it, along the ray and then straight down.
        let run = max(scene - surface, 0.0) * slant;
        let through = run * abs(dir.y);
        depth = min(depth, through);
        // The foam's distance is the ray's whole run through the water to what it meets: a ring keeps its width in
        // metres along the ray however low the camera looks, narrowing across the water as the look steepens, and a
        // top under the surface takes none where its run is longer than the line, as one deeper than the line is.
        // A fall's face isn't the flat water things stand in: its cliff behind it is no rock in the stream.
        let face = cross(along_x, along_y);
        let level = abs(face.y) / max(length(face), 1e-12);
        contact = water_foam(params, run) * water_step(WATER_CONTACT_LOW, WATER_CONTACT_HIGH, info.depth - through)
            * water_step(WATER_CONTACT_STEEP, WATER_CONTACT_LEVEL, level);
    }

    var running = vec3<f32>(0.0);
    if WATER_RUNS && water_body.flow.x > 0.0 {
        running = water_running(info, in.uv);
    }
    let moving = water_moving(running.x);
    var lip = 0.0;
    let slope = water_slope(in, uv_dx, uv_dy, along_x.xz, along_y.xz, info, running, footprint, &lip);
    let n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    let v = -dir;
    let n_dot_v = saturate(dot(n, v));
    let l = frame.sun_direction.xyz;
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let lit = cascade_visibility(in.world_position, up);
    let sun = frame.sun_radiance.rgb * mix(frame.shadow_tint.rgb, vec3<f32>(1.0), lit);
    // A fall's sheet (M6 H8b), first (M6 H8d): where it covers the face whole, the water under it isn't worked out.
    var sheet = WaterSheet(0.0, 0.0, 0.0);
    if WATER_LOOK && WATER_SHEET && WATER_RUNS && water_body.flow.y > 0.0 {
        sheet = water_fall_sheet(in.uv, running.x * params.flow.x, running.y, running.z, footprint);
    }
    var surface_color = vec4<f32>(0.0);
    if !skip_under_sheet || sheet.face < 1.0 {
        // What lies flat under the surface (a swimmer's back just under it, M6 W5) stands through nothing: only what
        // rises through the surface takes foam, so a top facing up takes none, by the scene's own normal there.
        if WATER_SCENE_DEPTH && contact > 0.0 {
            let scene_up = water_scene_up(in.clip_position.xy, offset, along_x, along_y, surface, surface_dx, surface_dy);
            contact *= 1.0 - water_step(WATER_CONTACT_FLAT.x, WATER_CONTACT_FLAT.y, scene_up);
        }

        // The water's body: its band at this depth, lit; foam along the shore over it.
        var band: vec3<f32>;
        if material_has_texture(params.modes, WATER_BAND_MAP) {
            var u = saturate(depth / max(params.depths.y, 1e-4));
            if !WATER_BED_BAND {
                // The phones draw no bed band: the ramp is read from where the middle band begins.
                u = max(u, saturate(params.bed.a / max(params.depths.y, 1e-4)));
            }
            let size = vec2<f32>(textureDimensions(water_band_map));
            let at = vec2<f32>((u * (size.x - 1.0) + 0.5) / size.x, (params.depths.z + 0.5) / size.y);
            let sampled = textureSampleLevel(water_band_map, ramp_sampler, at, 0.0);
            band = material_swizzle(sampled, params.swizzles, WATER_BAND_MAP).rgb;
        } else {
            band = water_band(params, depth, WATER_BED_BAND);
        }
        let storm = water_storm();
        if storm > 0.0 {
            band = water_storm_band(band, storm);
        }
        var foam = 0.0;
        if OCEAN_SHORE == 0u || !WATER_LOOK {
            foam = water_foam(params, info.shore) * moving;
        }
        if WATER_RUNS && water_body.flow.x > 0.0 {
            if WATER_LOOK {
                let streaks = WATER_STREAK_PALE * water_streaks(in.uv, info.shore, running, footprint);
                band = mix(band, params.foam.rgb, streaks);
            }
            foam = max(foam, water_running_foam(info, in.uv, running.x, running.y, running.z, footprint));
        }
        // Where the sea gives way to its breakers (M6 H2), so do its whitecaps (M6 H6): the coast's read, once.
        var give_way = 1.0;
        if OCEAN_SHORE > 0u {
            let shore = water_shore_foam(params, info.shore, in.rest, frame.time.x);
            foam = max(foam, shore.x);
            give_way = 1.0 - shore.y;
        }
        if WATER_SCENE_DEPTH {
            // Round what stands in water that moves: the sea's by its swell.
            let swell = saturate(water_body.shape.z / WATER_SHORE_SWELL);
            foam = max(foam, contact * max(moving, select(0.0, swell, OCEAN_SHORE > 0u)));
        }
        if WATER_WHITECAPS && storm > 0.0 {
            foam = max(foam, give_way * water_whitecap(in.rest, depth, footprint, storm));
        }
        foam = max(foam, lip);
        let diffuse_light = sun * saturate(dot(up, l)) + ambient_light(up);
        let body = mix(band, params.foam.rgb, foam) * diffuse_light;
        let cover = max(water_alpha(params, depth), foam);

        // What it reflects: Fresnel's share of the probe or the sky, the sun's highlight and sparkles, all fading in
        // from the waterline.
        let edge = water_step(0.0, WATER_EDGE, depth) * (1.0 - foam);
        let reflected_dir = reflect(dir, n);
        let roughness = params.surface.z;
        let fresnel = (WATER_F0 + (1.0 - WATER_F0) * pow(1.0 - n_dot_v, 5.0)) * params.surface.w * edge;
        var env = water_reflection(in.world_position, vec3<f32>(reflected_dir.x, abs(reflected_dir.y), reflected_dir.z), roughness);
        if SCREEN_REFLECTIONS {
            if WATER_LOOK {
                env = water_reflection_over(env, in.world_position, dir, n, up, roughness);
            } else {
                env = screen_reflection_over(env, in.clip_position.xy, n, up, roughness);
            }
        }
        // The characters mirrored in water (M6 W11): only water whose rest height lies on the mirrored body's plane,
        // whatever its waves do, the plane's height and the gate's width in the ring-events header's second and third
        // words (0 wide on a frame that mirrors nothing); whole within half the width, fading out to its edge.
        if PLANAR_REFLECTIONS {
            let plane = bitcast<f32>(water_ring_events.count.y);
            let width = bitcast<f32>(water_ring_events.count.z);
            let off = abs(in.rest_height - plane);
            if width > 0.0 && off < width {
                let over = planar_reflection_over(env, in.clip_position.xy, n, up, roughness);
                let share = 1.0 - smoothstep(0.5 * width, width, off);
                env = select(mix(env, over, share), over, share >= 1.0);
            }
        }
        // The sun's glint, painted: its size a multiple of the roughness, its peak stepped into bands where the
        // material asks, tinted and scaled (the defaults give the plain lobe).
        // What the pixel is too wide to show of the ripples widens it instead (M6 H8a), so far water holds a calm band of
        // light where its ripples would glitter.
        let calmed = select(0.0, params.surface.y * WATER_GLINT_CALM * (1.0 - water_octave(4.0 * footprint / max(params.ripple_sizes.x, 1e-3))), WATER_LOOK);
        let glint_roughness = max(sqrt(roughness * roughness + calmed * calmed) * params.depths.w, 0.02);
        var lobe_d = water_glint_distribution(n, l + v, glint_roughness);
        let steps = params.ripple_sizes.w;
        if steps > 0.0 {
            let peak = water_ggx(1.0, glint_roughness);
            lobe_d = peak * floor(saturate(lobe_d / peak) * steps + 0.5) / steps;
        }
        let tint = unpack4x8unorm(params.modes.y).rgb * params.ripple_sizes.z;
        let highlight = lobe_d * saturate(dot(n, l)) * 0.25;
        var shine = sun * tint * (highlight * fresnel);
        if WATER_SPARKLES {
            let sparkle = params.sparkles;
            let lobe = pow(saturate(dot(reflect(-l, n), v)), WATER_SPARKLE_LOBE);
            let glint = water_sparkle_cover(in.world_position.xz, sparkle.x, sparkle.y, footprint)
                * water_twinkle(in.world_position.xz, sparkle.x, frame.time.x);
            shine += sun * (sparkle.z * glint * lobe * edge * lit);
        }

        // The bank inside the drawn margin: a wet film, darker at the waterline.
        let margin = max(water_body.shape.x, 1e-3);
        var film = WATER_WET_FILM * (1.0 - water_step(0.0, margin, -info.shore)) * f32(info.shore < 0.0);
        var gloss = 0.0;
        if WATER_LOOK {
            film = water_bank_film(in.world_position.xz, info.shore, 0.0, depth, footprint);
            // The wet ground's gloss as the bank draws it, where the water's own reflection hasn't come in yet, so the
            // waterline is no darker than the ground either side of it.
            gloss = WATER_BANK_GLOSS * pow(1.0 - saturate(-dir.y), 5.0) * film * (1.0 - edge);
        }

        let water_cover = 1.0 - (1.0 - cover) * (1.0 - fresnel);
        var rgb = body * cover * (1.0 - fresnel) + env * fresnel + shine;
        if WATER_CAUSTICS {
            // Of the share of the bed the surface lets through, none on the bank past the shore, and as the hour and the
            // storm have it (`frame.time.y`, M6 H4): worked out only where some of it shows.
            let open = (1.0 - water_cover) * water_step(0.0, WATER_EDGE, info.shore);
            let shown = open * lit * frame.time.y;
            if shown > 0.0 {
                rgb += shown * water_caustics(in.world_position, dir, info.flow, running, depth, footprint, sun);
            }
        }
        // Foam lies on the water, over the film.
        film *= 1.0 - foam;
        let alpha = 1.0 - (1.0 - water_cover) * (1.0 - film) * (1.0 - gloss);
        surface_color = vec4<f32>(rgb * (1.0 - film) + env * gloss, alpha);
    }
    if sheet.face > 0.0 {
        // A fall's face (M6 H8b) draws its sheet over the water, lit on its own curve: the drawn triangle's face,
        // turned to the eye, leaning downstream where it bends over and falls, so it is white where it catches the
        // sun. Over a face whole, the sheet alone (M6 H8d): what the `mix` gives there.
        let drawn = cross(along_x, along_y);
        let face = select(vec3<f32>(0.0, 1.0, 0.0), normalize(drawn), dot(drawn, drawn) > 1e-20);
        let lean = select(face, -face, dot(face, dir) > 0.0);
        let wrapped = saturate((dot(lean, l) + WATER_SHEET_WRAP) / (1.0 + WATER_SHEET_WRAP));
        let light = sun * wrapped + ambient_light(lean);
        let tint = mix(params.middle.rgb, params.foam.rgb, sheet.white) * light;
        let over = vec4<f32>(tint * sheet.cover, sheet.cover);
        if skip_under_sheet && sheet.face >= 1.0 {
            surface_color = over;
        } else {
            surface_color = mix(surface_color, over, sheet.face);
        }
    }
    var color = water_fogged(surface_color, in.world_position);
    if WATER_REFRACTION {
        color = water_refracted(color, in.clip_position, in.world_position, n, depth);
    }
    return color;
}

// A bend behind the eye has no projected pixel. Keep the original sample there.
fn water_bent_pixel(clip: vec4<f32>, size: vec2<f32>, pixel: vec2<f32>) -> vec2<f32> {
    if clip.w <= 0.0 {
        return pixel;
    }
    let moved = (clip.xy / clip.w * vec2<f32>(0.5, -0.5) + 0.5) * size;
    return clamp(moved, vec2<f32>(0.5), size - 0.5);
}

// The bed seen through the surface, bent (M6 W4): of what the frame drew behind the water, the share the surface
// lets through is read from the refraction copy at the pixel the slope's lean moves it to, so many metres of it as
// the water is deep, at most `WATER_REFRACTION_REACH`; the rest of the frame behind is left as it is, as the blend
// leaves it. Where the scene's depth at the moved pixel stands in front of the surface, the pixel's own is read, so
// nothing in front leaks in; and the share fades in over the first `WATER_REFRACTION_FADE` of depth, so the shore
// meets the unbent frame with no seam. Both are already fogged to their own distance, as the frame behind is.
fn water_refracted(
    color: vec4<f32>,
    pixel: vec4<f32>,
    position: vec3<f32>,
    n: vec3<f32>,
    depth: f32,
) -> vec4<f32> {
    let lean = n.xz * (WATER_REFRACTION_BEND * min(depth, WATER_REFRACTION_REACH));
    let clip = view.clip_from_world * vec4<f32>(position + vec3<f32>(lean.x, 0.0, lean.y), 1.0);
    var at = water_bent_pixel(clip, view.viewport.xy, pixel.xy);
    // Reverse-Z: a greater depth is nearer.
    let behind = textureLoad(water_scene_depth, vec2<i32>(at), 0);
    if behind > pixel.z {
        at = pixel.xy;
    }
    let seen = textureSampleLevel(water_refraction, water_info_sampler, at * view.viewport.zw, 0.0).rgb;
    let share = (1.0 - color.a) * water_step(0.0, WATER_REFRACTION_FADE, depth);
    return vec4<f32>(color.rgb + seen * share, color.a + share);
}

// The refraction copy's pass (M6 W4): a triangle over its half-sized target, each pixel the mean of the scene's
// four under it by one filtered read.
struct RefractionCopyVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_refraction_copy(@builtin(vertex_index) index: u32) -> RefractionCopyVaryings {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return RefractionCopyVaryings(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}

@fragment
fn fs_refraction_copy(in: RefractionCopyVaryings) -> @location(0) vec4<f32> {
    return textureSampleLevel(water_refraction, water_info_sampler, in.uv, 0.0);
}

@fragment
fn fs_water_underside(in: WaterVaryings) -> @location(0) vec4<f32> {
    let params = water_body.params;
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let along_x = dpdx(in.world_position);
    let along_y = dpdy(in.world_position);
    let footprint = max(length(along_x), length(along_y));
    let offset = in.world_position - view.position.xyz;
    let distance = max(length(offset), 1e-6);
    let dir = offset / distance;
    var running = vec3<f32>(0.0);
    var info: WaterInfo;
    if WATER_RUNS && water_body.flow.x > 0.0 {
        info = water_info_at(in.world_position.xz);
        running = water_running(info, in.uv);
    }
    var lip = 0.0;
    let slope = water_slope(in, uv_dx, uv_dy, along_x.xz, along_y.xz, info, running, footprint, &lip);
    // Seen from below, the surface's normal looks down.
    let n = normalize(vec3<f32>(slope.x, -1.0, slope.y));
    let cos_in = saturate(dot(-dir, n));
    // Snell's window: inside the critical angle the sky shows through, bent; past it the deep band reflects whole.
    let sin_out = WATER_IOR * sqrt(max(1.0 - cos_in * cos_in, 0.0));
    let window = 1.0 - water_step(0.92, 1.0, sin_out);
    let through = refract(dir, n, WATER_IOR);
    let sky = sky_color(select(vec3<f32>(0.0, 1.0, 0.0), through, dot(through, through) > 0.0));
    // With the camera in the water (M6 W4), the deep it reflects is the water's own light, dimmed by the camera's
    // depth as its fog is, so past the window the surface and the water around it are one colour where they meet.
    let deep = select(params.deep.rgb * ambient_light(vec3<f32>(0.0, -1.0, 0.0)), under_water_light(reflect(dir, n)), under_water_on());
    let color = mix(deep, sky, window);
    return water_fogged(vec4<f32>(color, 1.0), in.world_position);
}

// Whether the point `ground` (world X and Z) lies on the arrow of its square of the zone's grid (M6 H7): a shaft and
// a head along the current read at the square's middle, the arrow longer the nearer that runs to the body's flow
// scale; none where it's slower than `WATER_DEBUG_STILL`.
fn water_debug_arrow(ground: vec2<f32>) -> bool {
    let middle = (floor(ground / WATER_DEBUG_CELL) + 0.5) * WATER_DEBUG_CELL;
    let flow = water_info_at(middle).flow;
    let speed = length(flow);
    let along = flow / max(speed, 1e-6);
    let q = (ground - middle) / WATER_DEBUG_CELL;
    let a = dot(q, along);
    let b = abs(dot(q, vec2<f32>(-along.y, along.x)));
    let reach = 0.42 * mix(0.4, 1.0, saturate(speed / max(water_body.flow.x, 1e-6)));
    let head = 0.18;
    let shaft = a > -reach && a < reach - head && b < 0.04;
    let tip = a >= reach - head && a < reach && b < (reach - a) * 0.9;
    return speed > WATER_DEBUG_STILL && (shaft || tip);
}

// The debug views' values (M6 H7), where the surface draws: x what drew it (`WATER_DEBUG_DRAWN`, or
// `WATER_DEBUG_ARROW` on a running body's arrow), y the bed's depth and z the signed shore distance, metres, and w the
// current's speed, metres a second: the info texture as cooked, read where the main pass reads it.
@fragment
fn fs_water_debug(in: WaterVaryings) -> @location(0) vec4<f32> {
    let info = water_info_at(in.world_position.xz);
    let arrow = water_body.flow.x > 0.0 && water_debug_arrow(in.world_position.xz);
    return vec4<f32>(select(WATER_DEBUG_DRAWN, WATER_DEBUG_ARROW, arrow), info.depth, info.shore, length(info.flow));
}
