// Pass 3: the sky (M1 W2; spec §5.12 "Sky"), on a fullscreen triangle at the far plane (depth 0
// in reverse-Z). It is drawn after the opaque passes with depth test `Equal`, so only pixels no
// geometry covered run the fragment shader, which saves fill on mobile. The same shader draws the
// sky cube's faces, without the discs (`SKY_DISCS` off). The `sky` module's docs describe the
// layers and their data; the comments here say how each is drawn.
//
// Back to front, over the gradient (`sky_color()` in frame.wgsl, unchanged, which the anime
// character shader also reads for ambient light): stars, the Milky Way and the nebula on the
// celestial sphere, the sun's and moon's glows, their discs, the cirrus plane, and the band of
// card clouds around the horizon, painted or lit by the key light; and in a storm (M6 Y4) its
// cells on the horizon and its low deck over everything; and the optics (M6 V11): the aurora over the
// stars, a halo about the sun or moon, a rainbow over the card clouds and the moon's phase. Stars, the
// nebula, clouds, lit clouds, the storm and the optics are pipeline variants (below); within one, every layer is a branch every pixel takes
// alike, so a layer at zero is skipped and leaves the gradient exactly as it was. The sky shades
// most of the screen, so every instruction counts: per-draw constants are worked out on the CPU
// (`SkyUniforms`), and edges are linear ramps. Pixels also skip what
// can't reach them, leaving their color exactly as drawing it would: under the horizon nothing
// but the glows' fringe adds anything, so there the layers are skipped (the clouds per 2 × 2
// quad, whose derivatives need it), and a cloud layer paints only where its texel covers the
// pixel. Last, the frame's fog covers it all as at infinite distance (`fogged_sky`, M1 W3): a
// band along the horizon, all fog at and below it, so the sky meets fogged geometry without a
// seam.

struct SkyUniforms {
    // xyz: unit vector toward the sun; w: its disc's angular radius (0: a dark disc, skipped).
    sun: vec4<f32>,
    // rgb: the disc's radiance; w: the width of its edge, in radians.
    sun_disc: vec4<f32>,
    // rgb: the glow at its center; w: the glow's angular radius (0: none).
    sun_glow: vec4<f32>,
    moon: vec4<f32>,
    moon_disc: vec4<f32>,
    moon_glow: vec4<f32>,
    // The moon face's axes on the sky, as the viewer sees it: right, and up toward the zenith.
    moon_right: vec4<f32>,
    moon_up: vec4<f32>,
    // World directions into the celestial sphere's frame, where the stars stay put.
    celestial: mat3x3<f32>,
    // x: star brightness; y: twinkle, 0 to 1.
    stars: vec4<f32>,
    // rgb: the clouds' lit tone; w: card cloud coverage (0 skips the layer).
    cloud_lit: vec4<f32>,
    // rgb: their shade tone; w: cirrus coverage (0 skips the layer, as `SKY_CIRRUS` off does).
    cloud_shade: vec4<f32>,
    // rgb: their rim.
    cloud_rim: vec4<f32>,
    // x: card cloud repeats around the horizon; y: dissolve softness; z: drift, in repeats.
    clouds: vec4<f32>,
    // x: cirrus scale; y: dissolve softness; zw: what the drift adds to where the map is read, in repeats.
    cirrus: vec4<f32>,
    // x: the sky material's bound texture slots; y: the slots whose swizzle is the identity.
    modes: vec4<u32>,
    swizzles: vec4<u32>,
    // The glows' shapes, sun then moon: x, z the inverse of the radius; y, w how much a vertical
    // offset counts, squared, less one (spreading a low body's glow along the horizon).
    glow_shape: vec4<f32>,
    // rgb: the nebula's colors (M1 X1 part 2e), for its map's R (broad clouds), G (wisps) and B
    // (accents).
    nebula_clouds: vec4<f32>,
    nebula_wisps: vec4<f32>,
    nebula_accents: vec4<f32>,
    // The storm (M6 Y4). x: the deck's cover (0 skips it and the cells); y: its darkness; z: its
    // base over the camera, in metres; w: 0 (its detail is `SKY_STORM_DETAIL`, M6 Z3).
    storm: vec4<f32>,
    // xy: the deck's drift, in noise tiles (0 to 10); z: noise tiles a metre; w: 0 (the cells drawn are
    // `SKY_STORM_CELLS`).
    storm_drift: vec4<f32>,
    // xyz: toward the brightest flash under the deck; w: its weight (0: none).
    storm_flash: vec4<f32>,
    // Each storm cell: x its azimuth (as `band_texel` measures it, 0 to τ), y half its width in
    // radians, z its top's height (0: none), w its core's glow.
    storm_cells: array<vec4<f32>, 4>,
    // The rainbow (M6 V11): xyz toward the antisolar point; w its strength (0: none).
    rainbow: vec4<f32>,
    // The halo: xyz toward its body; w its strength (0: none). rgb: its light.
    halo: vec4<f32>,
    halo_color: vec4<f32>,
    // The aurora: x its strength (0: none); y, z its curtains' and rays' drift, in turns of their noise's
    // period (0 to 1); w: 0 (the bands drawn are `SKY_AURORA_BANDS`, M6 Z3).
    aurora: vec4<f32>,
    // The moon's phase: xyz the sunlight on its face in the face's frame (x right, y up, z toward the
    // viewer); w 1 to light the face by it.
    moon_phase: vec4<f32>,
}

// Binding 2: frame.wgsl declares the scene group's bindings 0 and 1, which the sky doesn't read.
@group(2) @binding(2) var<uniform> sky: SkyUniforms;
// The storm's tiling noise (M6 Y4, `sky::storm`): R the deck's body, G its detail, B the cells'
// billows; a texel of grey until a storm is first declared.
@group(2) @binding(3) var storm_noise: texture_2d<f32>;
@group(2) @binding(4) var storm_sampler: sampler;

// The sky family's group 3 (`SkyMaterial::TEXTURE_SLOTS`): slot `i` at binding `i`, each unbound
// one a white 1×1 fallback, and the material's trilinear repeating sampler.
@group(3) @binding(0) var moon_map: texture_2d<f32>;
@group(3) @binding(1) var stars_map: texture_2d<f32>;
@group(3) @binding(2) var milky_way_map: texture_2d<f32>;
@group(3) @binding(3) var clouds_map: texture_2d<f32>;
@group(3) @binding(4) var cirrus_map: texture_2d<f32>;
@group(3) @binding(5) var nebula_map: texture_2d<f32>;
@group(3) @binding(8) var sky_sampler: sampler;

// Texture slots (`SkyMaterial::TEXTURE_SLOTS`).
const SKY_SLOT_MOON: u32 = 0u;
const SKY_SLOT_STARS: u32 = 1u;
const SKY_SLOT_MILKY_WAY: u32 = 2u;
const SKY_SLOT_CLOUDS: u32 = 3u;
const SKY_SLOT_CIRRUS: u32 = 4u;
const SKY_SLOT_NEBULA: u32 = 5u;

// Pipeline variants, so a frame compiles only the layers it draws (and the plainest sky keeps
// the registers of the plainest shader). The discs are off for the sky cube: they are the key
// light, which shading adds itself. Stars and clouds are on while time of day gives them a
// brightness or a coverage; within the clouds' variant, each layer still skips itself at zero.
// The nebula is on while time of day gives it a color (with the night sky's variant, which
// draws it), and lit clouds while the sky material's card clouds are lit by the key light (with
// the clouds' variant): neither is in a pipeline a sky without them uses.
override SKY_DISCS: bool = true;
override SKY_STARS: bool = true;
override SKY_CLOUDS: bool = true;
override SKY_NEBULA: bool = true;
override SKY_LIT_CLOUDS: bool = true;
// The storm's deck and cells (M6 Y4), while the weather gives the deck a cover: built only for a
// load whose weather may storm.
override SKY_STORM: bool = true;
// The optics (M6 V11), while the frame has a rainbow, a halo, an aurora or a moon that isn't full: built
// only for a load whose weather or day may show one. Never in the cube, which they would only light.
override SKY_OPTICS: bool = true;
// The tier's sky (`SkySettings`, M6 Z3: a tier's difference is a constant, never a uniform), in every
// variant: the cirrus (M1 W2), how many storm cells stand on the horizon and whether the deck takes its
// finer detail (M6 Y4), and how many bands of curtains the aurora draws (M6 V11).
override SKY_CIRRUS: bool = true;
override SKY_STORM_CELLS: u32 = 4u;
override SKY_STORM_DETAIL: bool = true;
override SKY_AURORA_BANDS: u32 = 3u;
// The layers skipped under a whole storm deck (M6 W4c, `SkySettings::deck_skip`): where the deck covers every
// pixel of a 2 × 2 quad, nothing under it shows, so the quad paints none of it. Off only for its probe's arm;
// the frame is the same to the byte either way.
override SKY_DECK_SKIP: bool = true;
// The measurement counters' (M6 W4c, `RenderSettings::measure_sky_deck`, a counted run's alone): the main
// pass's sky writes 16 into scene colour's alpha, 17 where its quad lies under a whole deck, which
// `measure.wgsl` counts.
override MEASURE_SKY_DECK: bool = false;

const SKY_PI: f32 = 3.14159265;
const SKY_TAU: f32 = 6.28318531;
const SKY_LUMINANCE: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
// The glows fade out this far below the horizon, as a direction's height.
const SKY_GLOW_FRINGE: f32 = 0.08;

// Star grids: cells per cube-face edge, the chance a cell holds a star, the brightest star's
// light (summed over its pixels), and its Gaussian's radius in pixels. A fine grid of faint stars
// and a coarse one of bright ones.
const STAR_FINE_CELLS: f32 = 160.0;
const STAR_FINE_CHANCE: f32 = 0.3;
const STAR_FINE_FLUX: f32 = 1.2;
const STAR_FINE_SIZE: f32 = 0.6;
const STAR_COARSE_CELLS: f32 = 44.0;
const STAR_COARSE_CHANCE: f32 = 0.35;
const STAR_COARSE_FLUX: f32 = 7.0;
const STAR_COARSE_SIZE: f32 = 0.85;
// The nebula's own grid (M5 L17), drawn only by the nebula variant: a finer field of stars, most of
// them faint, crowding into the nebula, its density the nebula map's broad clouds and wisps
// (R + G, full from a half) where the star is, so a sky without the map, or a map with R and G at
// zero, draws as before. At 256 cells
// an edge it fades in as frames grow from about 390 to 780 px tall at the look-dev sky shot's 58°.
const STAR_NEBULA_CELLS: f32 = 256.0;
const STAR_NEBULA_CHANCE: f32 = 0.7;
const STAR_NEBULA_FLUX: f32 = 3.0;
const STAR_NEBULA_SIZE: f32 = 0.6;
// Where a grid's stars are dense: the star map (or even, without one), or the nebula map.
const STAR_DENSITY_STARS: u32 = 0u;
const STAR_DENSITY_NEBULA: u32 = 1u;
// Stars sit this far inside their cell's edges, so few reach past it.
const STAR_MARGIN: f32 = 0.15;
// Grids fade out while their cells shrink from this many pixels to the next, before they crowd.
const STAR_FADE_PIXELS: vec2<f32> = vec2<f32>(3.0, 6.0);
const STAR_COOL: vec3<f32> = vec3<f32>(0.72, 0.84, 1.0);
const STAR_WARM: vec3<f32> = vec3<f32>(1.0, 0.86, 0.68);

// The card cloud band's bottom edge, as a direction's height (about radians of elevation): a
// little under the horizon, so the clouds' bases sit behind it.
const CLOUD_BAND_BASE: f32 = -0.035;
// The painted terminator's softness, in R's units (at least a pixel's change).
const CLOUD_SPLIT_SOFTNESS: f32 = 0.05;
// The rim band inside the dissolving edge, in B's units (at least two pixels' change).
const CLOUD_RIM_WIDTH: f32 = 0.012;
// The rim's strength away from the key light, as a fraction of its strength toward it.
const CLOUD_RIM_AMBIENT: f32 = 0.12;
// Low clouds melt this far into the horizon color.
const CLOUD_HAZE: f32 = 0.35;
// Lit clouds (`CloudShading::Lit`): where the terminator falls in their lobes' N·L and how soft
// it is; how much a lobe's closed parts (A under 1) take off N·L; and the share of a key light
// behind the clouds that darkens their fronts.
const CLOUD_TERMINATOR: f32 = -0.1;
const CLOUD_LIT_SOFTNESS: f32 = 0.2;
const CLOUD_OCCLUSION: f32 = 0.8;
const CLOUD_BACKLIGHT: f32 = 0.25;
// The cirrus plane's directions are lifted this much, so it recedes smoothly to the horizon.
const CIRRUS_LIFT: f32 = 0.15;
const CIRRUS_OPACITY: f32 = 0.6;
// The storm deck (M6 Y4): its plane's directions are lifted like the cirrus's; it thins away over
// the horizon between these heights, leaving a lighter band under it where the cells stand; its
// detail is the noise's G this many times finer, moving its body by this much; its painted bands
// fall at these shares of its thickness, each at least this soft; its rim is this wide inside its
// dissolving edge; it melts into the horizon's color by this much toward the horizon.
const DECK_LIFT: f32 = 0.1;
const DECK_GAP: vec2<f32> = vec2<f32>(0.015, 0.12);
const DECK_DETAIL: f32 = 3.7;
const DECK_DETAIL_AMOUNT: f32 = 0.35;
const DECK_BANDS: vec2<f32> = vec2<f32>(0.3, 0.62);
// The body noise's densities its thickness runs between, thin to thick.
const DECK_THICK: vec2<f32> = vec2<f32>(0.3, 0.8);
const DECK_BAND_SOFTNESS: f32 = 0.03;
const DECK_SOFTNESS: f32 = 0.04;
const DECK_RIM_WIDTH: f32 = 0.05;
const DECK_HAZE: f32 = 0.55;
// The flash from within: how far from over the strike it reaches (a direction's distance), its
// two painted steps, and its color, HDR.
const DECK_FLASH_REACH: f32 = 0.85;
const DECK_FLASH_STEPS: vec2<f32> = vec2<f32>(0.2, 0.5);
const DECK_FLASH_COLOR: vec3<f32> = vec3<f32>(1.1, 1.15, 1.45);
// Storm cells: their towers widen to an anvil from these shares of their height, the noise's B
// billows their edges by this much, and they melt into the horizon by this much; their cores glow
// in two painted steps, in this color.
const CELL_ANVIL: vec2<f32> = vec2<f32>(0.6, 0.95);
const CELL_TRUNK: f32 = 0.65;
const CELL_SPREAD: f32 = 1.5;
const CELL_BILLOW: f32 = 0.6;
const CELL_BILLOW_SCALE: f32 = 6.0;
const CELL_HAZE: f32 = 0.4;
const CELL_CORE_STEPS: vec2<f32> = vec2<f32>(0.25, 0.55);
const CELL_GLOW_COLOR: vec3<f32> = vec3<f32>(0.95, 0.85, 1.25);
// The noise lies in [-0.5, 0.5] after centering. The highest crown is at
// the tower's center. Both rejection tests also allow half a pixel for filtering.
const CELL_MAX_HEIGHT: f32 = 0.2;
const CELL_LIFT: f32 = 0.3 * CELL_BILLOW;
const CELL_MAX_TOP: f32 = 1.0 + 0.5 * CELL_LIFT;
const CELL_CEILING: f32 = CELL_MAX_HEIGHT * CELL_MAX_TOP;

// The rainbow (M6 V11): its bows' radii about the antisolar point, in radians (42° and 51°, the
// primary's red outer edge and the secondary's red inner one), each band's width, painted in six hues
// red to violet, each step this soft (in a band's share), its edges a pixel. The secondary is this
// faint; the sky between the bows (Alexander's band) darkens by this much over this soft an edge, and
// inside the primary lightens by this much, fading inward over this far. Its light is this share of the
// horizon's brightness, so a bow reads the same at any exposure.
const BOW_PRIMARY: f32 = 0.7330383;
const BOW_SECONDARY: f32 = 0.8901179;
const BOW_WIDTH: vec2<f32> = vec2<f32>(0.0349066, 0.0610865);
const BOW_STEP_SOFTNESS: f32 = 0.1;
const BOW_SECONDARY_SHARE: f32 = 0.45;
const BOW_DARK: f32 = 0.12;
const BOW_DARK_EDGE: f32 = 0.006;
const BOW_INNER: f32 = 0.18;
const BOW_INNER_REACH: f32 = 0.14;
const BOW_LIGHT: f32 = 0.55;
// Every pixel further than this from both bows (its cosine's range about the antisolar point) skips it.
const BOW_REACH: vec2<f32> = vec2<f32>(0.5, 0.88);
const BOW_HUES: array<vec3<f32>, 6> = array<vec3<f32>, 6>(
    vec3<f32>(0.95, 0.18, 0.2),
    vec3<f32>(1.0, 0.55, 0.15),
    vec3<f32>(1.0, 0.92, 0.3),
    vec3<f32>(0.3, 0.9, 0.4),
    vec3<f32>(0.25, 0.5, 1.0),
    vec3<f32>(0.55, 0.3, 0.95),
);
// The halo: its radius about its body (22°), its bright inner edge a pixel sharp, fading outward over
// this width; warm at the edge, white beyond. Pixels further out than its cosine's range skip it.
const HALO_RADIUS: f32 = 0.3839724;
const HALO_WIDTH: f32 = 0.035;
const HALO_WARM: vec3<f32> = vec3<f32>(1.0, 0.72, 0.55);
const HALO_REACH: vec2<f32> = vec2<f32>(0.88, 0.95);
// The aurora: curtains on a high plane over the camera, its directions lifted as the cirrus's so it
// recedes to the horizon, hanging toward +Z, the side the shipped days' moon stands at night. Each
// band's lower edge lies this far away (in the plane's heights), the next this much further,
// wandering by this much along a noise of this many cells a height (a second, finer one by this
// much), a pixel-sharp lower edge and a curtain
// rising toward the viewer this deep, its rays a finer noise along it. The noise repeats every
// `AURORA_PERIOD` cells, so its drift (`aurora.yz`, in turns of it) never jumps. Green at its lower edge
// to violet at its top, this bright, fading toward the horizon.
const AURORA_LIFT: f32 = 0.08;
const AURORA_BASE: f32 = 1.6;
const AURORA_SPACING: f32 = 0.85;
const AURORA_WAVE: vec2<f32> = vec2<f32>(0.9, 0.3);
const AURORA_CELLS: f32 = 0.45;
const AURORA_DEPTH: f32 = 1.1;
const AURORA_EDGE: f32 = 0.06;
const AURORA_RAYS: f32 = 7.0;
const AURORA_PERIOD: f32 = 64.0;
const AURORA_GREEN: vec3<f32> = vec3<f32>(0.12, 0.95, 0.5);
const AURORA_VIOLET: vec3<f32> = vec3<f32>(0.55, 0.25, 0.95);
const AURORA_LIGHT: f32 = 0.3;
// The moon's phase: its terminator's softness, in the face's normal's units (at least a pixel's), and
// the faint earthshine its dark side keeps.
const MOON_TERMINATOR: f32 = 0.06;
const MOON_EARTHSHINE: vec3<f32> = vec3<f32>(0.05, 0.06, 0.085);

struct SkyVaryings {
    // Invariant because the depth test is `Equal`: the position must not vary with how the
    // shader happens to be compiled.
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> SkyVaryings {
    // Vertices (-1, -1), (3, -1), (-1, 3) cover the screen with one triangle.
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    let ndc = corner * 2.0 - 1.0;
    var out: SkyVaryings;
    out.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    out.ndc = ndc;
    return out;
}

// The cloud layers branch per 2 × 2 quad (`quad_any`, frame.wgsl), which WGSL's uniformity
// analysis can't prove uniform: the filter lets their texels' derivatives through, as they stay
// well defined.
@diagnostic(off, derivative_uniformity)
@fragment
fn fs_sky(in: SkyVaryings) -> @location(0) vec4<f32> {
    // Unproject the pixel on the near plane (depth 1); the far plane is at infinity.
    let near = view.world_from_clip * vec4<f32>(in.ndc, 1.0, 1.0);
    let dir = normalize(near.xyz / near.w - view.position.xyz);
    var color = sky_color(dir);
    // The direction's change across the pixel, taken here in uniform control flow: every layer
    // sizes its edges and texture reads by it. `footprint` is the pixel's angular size.
    let ddx = dpdx(dir);
    let ddy = dpdy(dir);
    let footprint = max(max(length(ddx), length(ddy)), 1e-6);
    // How much of the pixel is above the horizon, which hides what sinks below it.
    let above = saturate(0.5 + dir.y / (2.0 * footprint));
    // Whether a cloud layer can show in the pixel's quad: some pixel of it lies less than its
    // footprint under the horizon (with a margin for rounding). Lower, `above` is 0 for the card
    // clouds and the cirrus has faded out, so skipping them leaves the color exactly as it was.
    // One test serves both layers, taken here in uniform control flow, since it reads the quad's
    // other pixels through derivatives.
    let clouds = SKY_CLOUDS && quad_any(dir.y > -1.001 * footprint);
    // The storm (M6 Y4): its deck over everything, nearer than the card clouds, worked out first since it
    // reads nothing under it. Its test is per quad, like the clouds', for its derivatives.
    let deck_quad = SKY_STORM && quad_any(dir.y > DECK_GAP.x - 1.001 * footprint);
    var deck = vec4<f32>(0.0);
    if SKY_STORM && sky.storm.x > 0.0 && deck_quad {
        deck = storm_deck(dir, ddx, ddy);
    }
    // Whether the deck covers every pixel of the quad whole (M6 W4c), taken here in uniform control flow as
    // the other quad tests are: there it hides everything under it, so the quad skips the layers and the
    // cells, and every pixel of it is the deck's color exactly, as drawing them leaves it (`over_deck`).
    let whole = SKY_STORM && (SKY_DECK_SKIP || MEASURE_SKY_DECK) && !quad_any(deck.a < 1.0);
    if !(SKY_DECK_SKIP && whole) {
        // The bodies, the stars and the glows add nothing under the glows' fringe below the horizon.
        if dir.y > -SKY_GLOW_FRINGE {
            var moon = vec4<f32>(0.0);
            if SKY_DISCS {
                moon = moon_face(dir, ddx, ddy, footprint, above);
            }
            if SKY_STARS {
                // The moon hides the stars behind it.
                color += night_sky(dir, footprint) * (1.0 - moon.a);
            }
            // The aurora's curtains (M6 V11), in front of the stars, behind the moon and the clouds:
            // the moon's disc hides them as it hides the stars.
            if SKY_OPTICS && sky.aurora.x > 0.0 && dir.y > 0.0 {
                color += aurora_light(dir, footprint) * (1.0 - moon.a);
            }
            if sky.sun_glow.w > 0.0 || sky.moon_glow.w > 0.0 {
                // The glows light only the sky above the horizon.
                let glows = glow(dir, sky.sun, sky.sun_glow, sky.glow_shape.xy)
                    + glow(dir, sky.moon, sky.moon_glow, sky.glow_shape.zw);
                color += glows * smoothstep(-SKY_GLOW_FRINGE, 0.0, dir.y);
            }
            if SKY_DISCS {
                color += sky.sun_disc.rgb * disc_cover(dir, sky.sun, sky.sun_disc.w, footprint, above);
                color += sky.moon_disc.rgb * moon.rgb * moon.a;
            }
        }
        // The halo (M6 V11), in the high thin cloud with the cirrus.
        if SKY_OPTICS && sky.halo.w > 0.0 {
            color = halo_layer(color, dir, footprint, above);
        }
        if clouds && SKY_CIRRUS && sky.cloud_shade.w > 0.0 {
            color = cirrus_layer(color, dir, ddx, ddy);
        }
        if clouds && sky.cloud_lit.w > 0.0 {
            if SKY_LIT_CLOUDS {
                color = lit_cloud_band(color, dir, ddx, ddy, above);
            } else {
                color = cloud_band(color, dir, ddx, ddy, above);
            }
        }
        // The rainbow (M6 V11), in the rain before the clouds.
        if SKY_OPTICS && sky.rainbow.w > 0.0 {
            color = rainbow_layer(color, dir, footprint, above);
        }
        // The storm's cells on the horizon, under its deck.
        if SKY_STORM && sky.storm.x > 0.0 && dir.y < CELL_CEILING + 0.5 * footprint {
            color = storm_cells(color, dir, footprint, above);
        }
    }
    color = over_deck(color, deck);
    // The frame's fog over all of it (M1 W3), as at infinite distance, so the sky agrees with
    // the fog over distant geometry wherever the two meet. A counted run marks the sky's pixels in
    // alpha, those under a whole deck apart (`MEASURE_SKY_DECK`).
    var marked = 1.0;
    if MEASURE_SKY_DECK {
        marked = select(16.0, 17.0, whole);
    }
    return vec4<f32>(fogged_sky(color, dir), marked);
}

// atan2(y, x) to within 2e-6 radians: a minimax polynomial for the arctangent on [0, 1], with the
// octant folded in. The sky's azimuths and elevations need a texel's precision, about 1e-3, and
// the built-in costs several times as much where GPUs have no native arctangent.
fn sky_atan2(y: f32, x: f32) -> f32 {
    let ax = abs(x);
    let ay = abs(y);
    let t = min(ax, ay) / max(max(ax, ay), 1e-30);
    let s = t * t;
    var angle = t * (0.99997726 + s * (-0.33262347 + s * (0.19354346 + s * (-0.11643287 + s * (0.05265332 - s * 0.0117212)))));
    angle = select(angle, 1.57079633 - angle, ay > ax);
    angle = select(angle, SKY_PI - angle, x < 0.0);
    return select(angle, -angle, y < 0.0);
}

// A texel sampled from texture slot `slot` in its logical channels: as sampled when the slot's
// swizzle is the identity (the CPU marks those in `modes.y`; every sky map of both cooks is),
// else through the swizzle, whose per-component selection is far dearer than the read.
fn sky_texel(sampled: vec4<f32>, slot: u32) -> vec4<f32> {
    if (sky.modes.y & (1u << slot)) != 0u {
        return sampled;
    }
    return material_swizzle(sampled, sky.swizzles, slot);
}

// --- Sun and moon

// The glow around a body at `body.xyz` (toward it): `light.rgb` at its center, fading smoothly to
// nothing at angular radius `light.w`, a wide halo with a brighter core. `shape` is the inverse
// radius and the vertical stretch (`glow_shape`): while the body is low the glow spreads along
// the horizon, as anime skies spread a setting sun's warmth along it. Compact, so a body far out
// of view adds exactly nothing.
fn glow(dir: vec3<f32>, body: vec4<f32>, light: vec4<f32>, shape: vec2<f32>) -> vec3<f32> {
    if light.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let offset = dir - body.xyz;
    let distance = sqrt(dot(offset, offset) + shape.y * offset.y * offset.y);
    let fall = 1.0 - saturate(distance * shape.x);
    let halo = fall * fall * fall;
    let core = halo * halo * halo * halo;
    return light.rgb * (halo + core);
}

// How much of a disc around `body.xyz` of angular radius `body.w` covers the pixel: its edge
// `edge` wide, or a pixel if narrower (a linear ramp, the pixel's own coverage of a straight
// edge), and cut by the horizon, `above` (a setting body sinks behind it).
fn disc_cover(dir: vec3<f32>, body: vec4<f32>, edge: f32, footprint: f32, above: f32) -> f32 {
    if body.w <= 0.0 {
        return 0.0;
    }
    // The chord to the body: its angle, to well under a pixel for discs a few degrees wide.
    let inside = saturate((body.w - length(dir - body.xyz)) / max(edge, footprint) + 0.5);
    return inside * above;
}

// The moon's face where the disc covers the pixel: rgb its color (white without a face map),
// a its coverage, the disc's times the map's alpha, which can paint a crescent.
fn moon_face(dir: vec3<f32>, ddx: vec3<f32>, ddy: vec3<f32>, footprint: f32, above: f32) -> vec4<f32> {
    let cover = disc_cover(dir, sky.moon, sky.moon_disc.w, footprint, above);
    // One exit: this runs under a per-pixel branch (WARP's compiler, see the outline shader).
    var moon = vec4<f32>(0.0);
    if cover > 0.0 {
        var face = vec4<f32>(1.0);
        if material_has_texture(sky.modes, SKY_SLOT_MOON) {
            // The map spans the disc, upright: u across, v down.
            let scale = 0.5 / sky.moon.w;
            let axes = mat2x3<f32>(sky.moon_right.xyz * scale, -sky.moon_up.xyz * scale);
            let uv = vec2<f32>(0.5) + (dir - sky.moon.xyz) * axes;
            let sampled = textureSampleGrad(moon_map, sky_sampler, uv, ddx * axes, ddy * axes);
            face = sky_texel(sampled, SKY_SLOT_MOON);
        }
        if SKY_OPTICS && sky.moon_phase.w > 0.0 {
            face = vec4<f32>(face.rgb * moon_lit(dir, footprint), face.a);
        }
        moon = vec4<f32>(face.rgb, face.a * cover);
    }
    return moon;
}

// --- Stars and the Milky Way

// The night sky's light toward `dir`: the stars of both grids, tinted by the star map where there
// is one, and the Milky Way's glow, at the stars' brightness; and the nebula in its own colors.
// All dim into the haze near the horizon and stop at it.
fn night_sky(dir: vec3<f32>, footprint: f32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    if dir.y > 0.0 {
        // A rotation: the direction stays a unit vector.
        let celestial = sky.celestial * dir;
        // Both grids share the cube face the direction points through.
        let face = cube_face(celestial);
        light = star_grid(celestial, face, footprint, STAR_FINE_CELLS, STAR_FINE_CHANCE, STAR_FINE_FLUX, STAR_FINE_SIZE, 0u, STAR_DENSITY_STARS)
            + star_grid(celestial, face, footprint, STAR_COARSE_CELLS, STAR_COARSE_CHANCE, STAR_COARSE_FLUX, STAR_COARSE_SIZE, 1u, STAR_DENSITY_STARS);
        if SKY_NEBULA {
            // One more grid a night-sky pixel: the cost of a material with a nebula map.
            light += star_grid(celestial, face, footprint, STAR_NEBULA_CELLS, STAR_NEBULA_CHANCE, STAR_NEBULA_FLUX, STAR_NEBULA_SIZE, 2u, STAR_DENSITY_NEBULA);
        }
        if material_has_texture(sky.modes, SKY_SLOT_MILKY_WAY) {
            light += dome_texel(milky_way_map, SKY_SLOT_MILKY_WAY, celestial, footprint).rgb;
        }
        let haze = smoothstep(0.0, 0.25, dir.y);
        light *= sky.stars.x * haze;
        if SKY_NEBULA {
            light += nebula_light(celestial, footprint) * haze;
        }
    }
    return light;
}

// The nebula's light toward celestial direction `c` (M1 X1 part 2e): its map's channels, each a
// density of its own kind of cloud, in time of day's colors for them.
fn nebula_light(c: vec3<f32>, footprint: f32) -> vec3<f32> {
    let density = dome_texel(nebula_map, SKY_SLOT_NEBULA, c, footprint).rgb;
    return sky.nebula_clouds.rgb * density.r + sky.nebula_wisps.rgb * density.g
        + sky.nebula_accents.rgb * density.b;
}

// The cube face a direction `c` points through (+X, −X, +Y, −Y, +Z, −Z): its other two
// components, and the one along the face's axis, which divides them into the point on the face.
// The grids each divide (`star_grid`): sharing the quotient would round some stars differently.
struct CubeFace {
    index: u32,
    across: vec2<f32>,
    along: f32,
}

fn cube_face(c: vec3<f32>) -> CubeFace {
    let a = abs(c);
    var face: CubeFace;
    if a.x >= a.y && a.x >= a.z {
        face = CubeFace(select(1u, 0u, c.x > 0.0), c.yz, a.x);
    } else if a.y >= a.z {
        face = CubeFace(select(3u, 2u, c.y > 0.0), c.xz, a.y);
    } else {
        face = CubeFace(select(5u, 4u, c.z > 0.0), c.xy, a.z);
    }
    return face;
}

// One grid of star cells on a cube around the celestial sphere, `cells` per face edge, each cell
// holding a star with probability `chance` at a hashed spot, brightness, color and twinkle.
// `face` is the cube face `c` points through; `density` says which map scales the chance
// (`STAR_DENSITY_STARS` or `STAR_DENSITY_NEBULA`).
//
// A star is a normalized Gaussian `size` pixels in radius, measured in pixels from the pixel's
// own angular footprint: its light summed over its pixels stays the same wherever it falls
// between them, so sub-pixel camera motion never makes it shimmer, and it is a crisp dot of the
// same size at any resolution. A star is seen only from pixels in its own cell (it sits well
// inside it); that clips a little of its rim the same way every frame, which stays stable too.
//
// One exit: this runs under per-pixel branches (WARP's compiler, see the outline shader).
fn star_grid(c: vec3<f32>, face: CubeFace, footprint: f32, cells: f32, chance: f32, flux: f32, size: f32, seed: u32, density_map: u32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    let fade = smoothstep(STAR_FADE_PIXELS.x, STAR_FADE_PIXELS.y, 2.0 / (cells * footprint));
    // Where on the face, and in which cell.
    let uv = face.across / face.along;
    let cell = min(floor((uv * 0.5 + 0.5) * cells), vec2<f32>(cells - 1.0));
    // One hash of the cell (unique per grid, face and cell: at most 256 cells an edge) places
    // its star, 16 bits a coordinate. Most of a cell's pixels are beyond the star's reach (four
    // radii, where the Gaussian has fallen to e⁻⁸): they stop there, before the rest is hashed.
    let key = star_hash(((seed * 6u + face.index) * 256u + u32(cell.y)) * 256u + u32(cell.x));
    let place = vec2<f32>(f32(key >> 16u), f32(key & 0xffffu)) / 65536.0;
    let spot = (cell + STAR_MARGIN + (1.0 - 2.0 * STAR_MARGIN) * place) / cells * 2.0 - 1.0;
    let star = normalize(cube_face_point(face.index, spot));
    let r = length(c - star) / footprint;
    // A faded grid (cells a few pixels wide) draws nothing.
    if fade > 0.0 && r <= 4.0 * size {
        // Whether the cell has a star (16 bits), its brightness and its warmth (8 each);
        // then its twinkle's rate and phase.
        let more = star_hash(key);
        let twinkling = star_hash(more);
        let random = vec4<f32>(f32(more >> 16u) / 65536.0, f32((more >> 8u) & 255u) / 255.0,
            f32(more & 255u) / 255.0, 0.0);
        let rate = f32(twinkling >> 24u) / 255.0;
        let phase = f32((twinkling >> 16u) & 255u) / 255.0;
        var tint = vec3<f32>(1.0);
        var density = 1.0;
        if density_map == STAR_DENSITY_NEBULA {
            // The nebula's broad clouds and wisps where the star is: none outside them.
            let nebula = dome_texel(nebula_map, SKY_SLOT_NEBULA, star, 2.0 / cells);
            density = saturate(2.0 * (nebula.r + nebula.g));
        } else if material_has_texture(sky.modes, SKY_SLOT_STARS) {
            // The star map tints the stars, and its luminance sets where they are dense
            // (0.5 is the grid's own density), read where the star is so every pixel of it
            // agrees.
            let field = dome_texel(stars_map, SKY_SLOT_STARS, star, 2.0 / cells).rgb;
            let luminance = dot(field, SKY_LUMINANCE);
            density = 2.0 * luminance;
            tint = field / max(luminance, 1e-4);
        }
        if random.x < chance * density {
            let kernel = exp(-0.5 * r * r / (size * size)) / (SKY_TAU * size * size);
            // Many faint stars and a few bright ones; cool and warm whites; each twinkling
            // at its own rate.
            let bright = random.y * random.y;
            let brightness = flux * (0.04 + 0.96 * bright * bright);
            let color = mix(STAR_COOL, STAR_WARM, random.z * random.z);
            let twinkle = 1.0 - sky.stars.y * (0.5 + 0.5 * sin(frame.time.x * (1.5 + 2.5 * rate) + SKY_TAU * phase));
            light = color * tint * (brightness * twinkle * kernel * fade);
        }
    }
    return light;
}

// The point on cube face `face` (+X, −X, +Y, −Y, +Z, −Z) at `uv`, the inverse of `cube_face`.
fn cube_face_point(face: u32, uv: vec2<f32>) -> vec3<f32> {
    let side = select(-1.0, 1.0, (face & 1u) == 0u);
    var point = vec3<f32>(uv.x, uv.y, side);
    if face < 4u {
        point = vec3<f32>(uv.x, side, uv.y);
    }
    if face < 2u {
        point = vec3<f32>(side, uv.x, uv.y);
    }
    return point;
}

// PCG (the RXS-M-XS output of O'Neill's generator), which Jarzynski and Olano ("Hash Functions
// for GPU Rendering", JCGT 2020) recommend for one 32-bit value: well mixed, cheap, and the same
// on every GPU.
fn star_hash(input: u32) -> u32 {
    let state = input * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// A texel of a map wrapped on the celestial sphere (equirectangular: u around the pole, v from
// it down to the opposite pole), at the level whose texels are about `angle` radians: sampled by
// level, so the seam where u wraps needs no derivatives.
fn dome_texel(map: texture_2d<f32>, slot: u32, c: vec3<f32>, angle: f32) -> vec4<f32> {
    let uv = vec2<f32>(sky_atan2(c.z, c.x) / SKY_TAU + 0.5, sky_atan2(length(c.xz), c.y) / SKY_PI);
    let texels = f32(textureDimensions(map).y) / SKY_PI;
    let level = max(log2(angle * texels), 0.0);
    return sky_texel(textureSampleLevel(map, sky_sampler, uv, level), slot);
}

// --- Clouds

// How much of a painted cloud texel in the Genshin scheme covers the pixel, dissolved to
// `coverage`: R the lit amount (its 0.5 line the painted terminator), G a painted rim, B a signed
// distance to the cloud's edge (0.5 on the painted silhouette, rising inward), A opacity.
// `widths` are R's and B's change across the pixel, so the terminator and the silhouette stay a
// pixel sharp at any magnification, or `softness` (B's units) if softer.
//
// Coverage 1 keeps the painted silhouette; lowering it raises the threshold along B, so a cloud
// shrinks toward its core and vanishes past it. Returns the cover (x, the dissolved body times
// A) and the threshold (y), which `paint_cloud` shades by: the layers paint only covered pixels.
fn cloud_cover(texel: vec4<f32>, widths: vec2<f32>, coverage: f32, softness: f32) -> vec2<f32> {
    let edge = max(softness, widths.y);
    let threshold = mix(1.0 + edge, 0.5, coverage);
    // Linear ramps, a pixel or the authored softness wide: edges need no smoother, and the sky
    // pays for every instruction on every pixel it covers.
    let body = saturate((texel.b - threshold) / (2.0 * edge) + 0.5);
    return vec2<f32>(body * texel.a, threshold);
}

struct PaintedCloud {
    // The lit and shade tones' mix.
    color: vec3<f32>,
    // How much rim, 0 to 1.
    rim: f32,
}

// A covered cloud texel shaded (see `cloud_cover`; `threshold` its dissolve threshold). Its
// colors are authored: the lit and shade tones, never a darkened albedo, and a rim (the painted
// one and a band just inside the dissolving edge), which the layer colors.
fn paint_cloud(texel: vec4<f32>, widths: vec2<f32>, threshold: f32) -> PaintedCloud {
    let split = max(CLOUD_SPLIT_SOFTNESS, widths.x);
    let lit = saturate((texel.r - 0.5) / (2.0 * split) + 0.5);
    let rim_band = saturate(1.0 - (texel.b - threshold) / max(CLOUD_RIM_WIDTH, 2.0 * widths.y));
    return PaintedCloud(mix(sky.cloud_shade.rgb, sky.cloud_lit.rgb, lit), max(texel.g, rim_band));
}

// The card band's texel toward `dir`: the map repeated `clouds.x` times a turn and drifting
// around the horizon, its bottom just under it. Up the band, v follows the direction's height
// (the sine of its elevation), not the elevation itself: its texels are square at the horizon
// and taller toward the band's top, by the elevation's secant, for one arctangent less.
// Called in control flow uniform per quad (the layer's branch), so the texel's own screen
// derivatives can size its edges; texture coordinates and their derivatives come from the
// direction's, which stay continuous where the azimuth wraps.
struct BandTexel {
    texel: vec4<f32>,
    // 1 within the band's rows, 0 above and below them.
    inside: f32,
}

fn band_texel(dir: vec3<f32>, ddx: vec3<f32>, ddy: vec3<f32>) -> BandTexel {
    let size = vec2<f32>(textureDimensions(clouds_map));
    let repeats = sky.clouds.x;
    let height = SKY_TAU / repeats * size.y / size.x;
    let flat_squared = max(dir.x * dir.x + dir.z * dir.z, 1e-8);
    let azimuth = sky_atan2(dir.x, -dir.z);
    let uv = vec2<f32>(azimuth / SKY_TAU * repeats + sky.clouds.z, 1.0 - (dir.y - CLOUD_BAND_BASE) / height);
    // d(azimuth) = (x dz − z dx) / (x² + z²) for azimuth = atan2(x, −z).
    let u_scale = repeats / (SKY_TAU * flat_squared);
    let v_scale = -1.0 / height;
    let gx = vec2<f32>((dir.x * ddx.z - dir.z * ddx.x) * u_scale, ddx.y * v_scale);
    let gy = vec2<f32>((dir.x * ddy.z - dir.z * ddy.x) * u_scale, ddy.y * v_scale);
    let texel = sky_texel(textureSampleGrad(clouds_map, sky_sampler, uv, gx, gy), SKY_SLOT_CLOUDS);
    return BandTexel(texel, select(0.0, 1.0, uv.y >= 0.0 && uv.y <= 1.0));
}

// The card clouds in the Genshin scheme (`CloudShading::Painted`): a band of painted cumulus
// around the horizon, rimmed most brightly toward the key light.
fn cloud_band(color: vec3<f32>, dir: vec3<f32>, ddx: vec3<f32>, ddy: vec3<f32>, above: f32) -> vec3<f32> {
    let band = band_texel(dir, ddx, ddy);
    let texel = band.texel;
    let widths = fwidth(texel.rb);
    let cover = cloud_cover(texel, widths, sky.cloud_lit.w, sky.clouds.y);
    let alpha = cover.x * band.inside * above;
    // Clear sky between and above the clouds keeps its color as it is: only covered pixels paint.
    var result = color;
    if alpha > 0.0 {
        let cloud = paint_cloud(texel, widths, cover.y);
        let toward_key = saturate(dot(dir, frame.sun_direction.xyz) * 0.5 + 0.5);
        let facing = CLOUD_RIM_AMBIENT + (1.0 - CLOUD_RIM_AMBIENT) * toward_key * toward_key * toward_key;
        var painted = cloud.color + sky.cloud_rim.rgb * (cloud.rim * facing);
        // Low clouds melt into the horizon, the anime way of showing distance.
        painted = mix(painted, frame.sky_horizon.rgb, CLOUD_HAZE * saturate(1.0 - dir.y / 0.15));
        result = mix(color, painted, alpha);
    }
    return result;
}

// The card clouds lit by the key light (`CloudShading::Lit`, M1 X1 part 2e): the map's R and G
// the normal of the cloud's front lobe, each lobe a sphere facing the viewer, A how open it is to
// the sky. Shaded the anime way, in two authored tones split softly along N·L, with the rim of
// painted clouds.
fn lit_cloud_band(color: vec3<f32>, dir: vec3<f32>, ddx: vec3<f32>, ddy: vec3<f32>, above: f32) -> vec3<f32> {
    let band = band_texel(dir, ddx, ddy);
    let texel = band.texel;
    let edge = fwidth(texel.b);
    // Opaque: the dissolved body is all the cover.
    let cover = cloud_cover(vec4<f32>(texel.rgb, 1.0), vec2<f32>(0.0, edge), sky.cloud_lit.w, sky.clouds.y);
    let alpha = cover.x * band.inside * above;
    var result = color;
    if alpha > 0.0 {
        result = mix(color, lit_cloud(texel, dir, edge, cover.y), alpha);
    }
    return result;
}

// A lit cloud texel's color toward `dir`, `edge` its B's change across the pixel and `threshold`
// its dissolve threshold (`cloud_cover`).
//
// The lobes face the viewer, so the key light is taken into the cloud's own frame there: across
// it (toward growing azimuth), up it and toward the viewer. A low sun beside a cloud lights the
// lobes' sides toward it; the sun high behind the viewer lights them whole, but for the closed
// crevices and bases. Behind a cloud the key light darkens its front only partly
// (`CLOUD_BACKLIGHT`): anime skies keep a backlit cloud's sun side lit, and add the rim.
fn lit_cloud(texel: vec4<f32>, dir: vec3<f32>, edge: f32, threshold: f32) -> vec3<f32> {
    let toward_viewer = -dir;
    // Horizontal. A map tall enough for the band to reach the zenith makes it zero straight up,
    // where any horizontal axis serves: chosen before normalizing, which leaves zero indeterminate.
    let flat = vec3<f32>(-dir.z, 0.0, dir.x);
    let across = normalize(select(vec3<f32>(1.0, 0.0, 0.0), flat, dot(flat, flat) > 1e-12));
    let up = cross(toward_viewer, across);
    let key = frame.sun_direction.xyz;
    var light = vec3<f32>(dot(key, across), dot(key, up), dot(key, toward_viewer));
    light.z *= select(1.0, CLOUD_BACKLIGHT, light.z < 0.0);
    let lobe = texel.rg * 2.0 - 1.0;
    let normal = vec3<f32>(lobe, sqrt(saturate(1.0 - dot(lobe, lobe))));
    let n_dot_l = dot(normal, light) - CLOUD_OCCLUSION * (1.0 - texel.a);
    let lit = saturate((n_dot_l - CLOUD_TERMINATOR) / CLOUD_LIT_SOFTNESS + 0.5);
    var color = mix(sky.cloud_shade.rgb, sky.cloud_lit.rgb, lit);
    // The rim band inside the dissolving edge, as painted clouds have it, strongest toward the
    // key light and on the edges that face it across the sky.
    let rim_band = saturate(1.0 - (texel.b - threshold) / max(CLOUD_RIM_WIDTH, 2.0 * edge));
    let toward_key = saturate(dot(dir, key) * 0.5 + 0.5);
    let facing = CLOUD_RIM_AMBIENT + (1.0 - CLOUD_RIM_AMBIENT) * toward_key * toward_key * toward_key;
    let side = saturate(0.5 + dot(lobe, light.xy));
    color += sky.cloud_rim.rgb * (rim_band * facing * side);
    // Low clouds melt into the horizon, as painted ones do.
    return mix(color, frame.sky_horizon.rgb, CLOUD_HAZE * saturate(1.0 - dir.y / 0.15));
}

// The cirrus: a high layer on a plane over the camera, drifting at the material's own speeds (never the
// wind's field, which only the storm's deck reads), its directions
// lifted a little so the plane recedes smoothly to the horizon, where it fades out before its
// texels shrink below a pixel. Its wisps are too thin for a rim, which would only outline them.
// Called in control flow uniform per quad, like the card clouds.
fn cirrus_layer(color: vec3<f32>, dir: vec3<f32>, ddx: vec3<f32>, ddy: vec3<f32>) -> vec3<f32> {
    let lift = max(dir.y + CIRRUS_LIFT, 0.5 * CIRRUS_LIFT);
    let scale = 0.5 * sky.cirrus.x;
    let uv = dir.xz / lift * scale + sky.cirrus.zw;
    // d(xz / lift) = (d(xz) lift − xz dy) / lift².
    let gx = (ddx.xz * lift - dir.xz * ddx.y) * (scale / (lift * lift));
    let gy = (ddy.xz * lift - dir.xz * ddy.y) * (scale / (lift * lift));
    let texel = sky_texel(textureSampleGrad(cirrus_map, sky_sampler, uv, gx, gy), SKY_SLOT_CIRRUS);
    let widths = fwidth(texel.rb);
    let cover = cloud_cover(texel, widths, sky.cloud_shade.w, sky.cirrus.y);
    let alpha = cover.x * CIRRUS_OPACITY * smoothstep(0.03, 0.3, dir.y);
    var result = color;
    if alpha > 0.0 {
        result = mix(color, paint_cloud(texel, widths, cover.y).color, alpha);
    }
    return result;
}

// --- The storm (M6 Y4)

// The storm cells on the horizon: distant thunderheads, each a flat tower widening to an anvil, its
// edges billowed by the noise, hazed by its distance, with a core that glows in two painted steps
// by its steady light and the strikes near it (`StormSky::light`). Up to four, as the tier says.
// Reads the noise by level, so it needs no derivatives in its per-pixel branches.
fn storm_cells(color: vec3<f32>, dir: vec3<f32>, footprint: f32, above: f32) -> vec3<f32> {
    var result = color;
    let azimuth = sky_atan2(dir.x, -dir.z);
    let darkness = sky.storm.y;
    let tower = mix(sky.cloud_shade.rgb * (1.0 - 0.6 * darkness), frame.sky_horizon.rgb, CELL_HAZE);
    let count = min(SKY_STORM_CELLS, 4u);
    for (var index = 0u; index < count; index += 1u) {
        let cell = sky.storm_cells[index];
        // Its bearing from the pixel's, wrapped to within half a turn.
        let apart = (fract((azimuth - cell.x) / SKY_TAU + 0.5) - 0.5) * SKY_TAU;
        let across = apart / max(cell.y, 1e-4);
        let up = dir.y / max(cell.z, 1e-4);
        let half_pixel = 0.5 * footprint;
        let extent = (CELL_SPREAD + 0.5 * CELL_BILLOW) * cell.y;
        if cell.z > 0.0 && abs(apart) < extent + half_pixel && dir.y < CELL_MAX_TOP * cell.z + half_pixel {
            let place = vec2<f32>(apart, dir.y) * CELL_BILLOW_SCALE + vec2<f32>(cell.x, 0.37 * cell.x);
            let billow = textureSampleLevel(storm_noise, storm_sampler, place, 0.0).b - 0.5;
            let width = mix(CELL_TRUNK, CELL_SPREAD, smoothstep(CELL_ANVIL.x, CELL_ANVIL.y, up)) + CELL_BILLOW * billow;
            let top = 1.0 + CELL_LIFT * billow - 0.15 * across * across;
            // Edges a pixel wide, in each axis's own units.
            let side = saturate((width * cell.y - abs(apart)) / footprint + 0.5);
            let crown = saturate((top * cell.z - dir.y) / footprint + 0.5);
            let inside = side * crown * above;
            if inside > 0.0 {
                // Its core in the tower's middle, in two steps each a pixel wide.
                let core = 1.0 - length(vec2<f32>(across / 0.8, (up - 0.5) / 0.45));
                let pixel = footprint / (0.45 * min(cell.y, cell.z));
                let steps = 0.5 * (saturate((core - CELL_CORE_STEPS.x) / pixel + 0.5)
                    + saturate((core - CELL_CORE_STEPS.y) / pixel + 0.5));
                let body = tower + CELL_GLOW_COLOR * (cell.w * steps);
                result = mix(result, body, inside);
            }
        }
    }
    return result;
}

// The storm deck: a low lid of cloud on a plane `storm.z` metres over the camera, its directions
// lifted so it recedes smoothly to the horizon, where it thins away over a lighter band. Its body is
// the noise's R (and G finer, where the tier takes the detail), dissolved by the cover along its
// value as the card clouds dissolve along their distance, so a storm coming in grows from its
// thickest parts. Painted in three bands by its thickness: the lit tone where it is thin (lit from
// above, the more toward the key light), the shade tone, and its thick cores darkened by its
// darkness; a rim inside its dissolving edge; and the brightest flash lighting it from within over
// where the strike fell, in two painted steps, the more where it is thin. It reads nothing under it:
// rgb its color, a how much of the pixel it covers (0: none, and rgb 0), which `over_deck` lays over
// the sky. Called in control flow uniform per quad, like the cloud layers.
fn storm_deck(dir: vec3<f32>, ddx: vec3<f32>, ddy: vec3<f32>) -> vec4<f32> {
    let lift = max(dir.y + DECK_LIFT, 0.5 * DECK_LIFT);
    let scale = sky.storm.z * sky.storm_drift.z;
    let uv = dir.xz / lift * scale + sky.storm_drift.xy;
    // d(xz / lift) = (d(xz) lift − xz dy) / lift², as the cirrus's.
    let gx = (ddx.xz * lift - dir.xz * ddx.y) * (scale / (lift * lift));
    let gy = (ddy.xz * lift - dir.xz * ddy.y) * (scale / (lift * lift));
    var density = textureSampleGrad(storm_noise, storm_sampler, uv, gx, gy).r;
    if SKY_STORM_DETAIL {
        let detail = textureSampleGrad(storm_noise, storm_sampler, uv * DECK_DETAIL + vec2<f32>(0.31, 0.67), gx * DECK_DETAIL, gy * DECK_DETAIL).g;
        density += DECK_DETAIL_AMOUNT * (detail - 0.5);
    }
    // At full cover even its thinnest parts cover: a lid from horizon to horizon.
    let threshold = 1.0 - 1.3 * sky.storm.x;
    let over = density - threshold;
    let edge = max(fwidth(density), DECK_SOFTNESS);
    // Its thickness is the noise's own, whatever the cover: a full lid keeps its lit gaps and dark belly.
    let thick = saturate((density - DECK_THICK.x) / (DECK_THICK.y - DECK_THICK.x));
    let band = max(fwidth(thick), DECK_BAND_SOFTNESS);
    var flash = 0.0;
    if sky.storm_flash.w > 0.0 {
        let fall = 1.0 - saturate(length(dir - sky.storm_flash.xyz) / DECK_FLASH_REACH);
        flash = fall * fall * (1.2 - thick);
    }
    let flash_band = max(fwidth(flash), DECK_BAND_SOFTNESS);
    let alpha = saturate(over / (2.0 * edge) + 0.5) * smoothstep(DECK_GAP.x, DECK_GAP.y, dir.y);
    var result = vec4<f32>(0.0);
    if 0.0 < alpha {
        let key = frame.sun_direction.xyz;
        let toward_key = saturate(dot(dir, key) * 0.5 + 0.5);
        // The key light through its thin parts, from above: none from under the horizon.
        let through = saturate(key.y * 4.0 + 0.5) * (0.5 + 0.5 * toward_key * toward_key);
        let thin = mix(sky.cloud_shade.rgb, sky.cloud_lit.rgb, through);
        let dark = sky.cloud_shade.rgb * (1.0 - sky.storm.y);
        let shaded = saturate((thick - DECK_BANDS.x) / (2.0 * band) + 0.5);
        let cored = saturate((thick - DECK_BANDS.y) / (2.0 * band) + 0.5);
        var deck = mix(mix(thin, sky.cloud_shade.rgb, shaded), dark, cored);
        // The rim inside the dissolving edge, toward the key light; a full lid has no edge.
        let rim = saturate(1.0 - over / max(DECK_RIM_WIDTH, 2.0 * edge));
        let facing = CLOUD_RIM_AMBIENT + (1.0 - CLOUD_RIM_AMBIENT) * toward_key * toward_key * toward_key;
        deck += sky.cloud_rim.rgb * (rim * facing);
        if sky.storm_flash.w > 0.0 {
            let steps = 0.5 * (saturate((flash - DECK_FLASH_STEPS.x) / (2.0 * flash_band) + 0.5)
                + saturate((flash - DECK_FLASH_STEPS.y) / (2.0 * flash_band) + 0.5));
            deck += DECK_FLASH_COLOR * (sky.storm_flash.w * steps);
        }
        // It melts into the horizon as it recedes, the anime way of showing distance.
        deck = mix(deck, frame.sky_horizon.rgb, DECK_HAZE * saturate(1.0 - dir.y / 0.35));
        result = vec4<f32>(deck, alpha);
    }
    return result;
}

// The deck (`storm_deck`'s) over `color`: where it covers the pixel whole, its color exactly (M6 W4c),
// since a mix at 1 taken as `a + (b - a) * 1` may round off `b`, as a driver lowers it.
fn over_deck(color: vec3<f32>, deck: vec4<f32>) -> vec3<f32> {
    var result = color;
    if 0.0 < deck.a {
        result = select(mix(color, deck.rgb, deck.a), deck.rgb, deck.a >= 1.0);
    }
    return result;
}

// --- The optics (M6 V11)

// How the moon's face is lit by its phase toward `dir` on its disc: the face's normal there (the disc a
// sphere facing the viewer) against the sunlight in the face's frame, split by a painted terminator a
// pixel or `MOON_TERMINATOR` soft, the dark side keeping a faint earthshine. A light the face's own
// colors multiply.
fn moon_lit(dir: vec3<f32>, footprint: f32) -> vec3<f32> {
    let radius = max(sky.moon.w, 1e-6);
    let offset = (dir - sky.moon.xyz) / radius;
    let across = vec2<f32>(dot(offset, sky.moon_right.xyz), dot(offset, sky.moon_up.xyz));
    let normal = vec3<f32>(across, sqrt(saturate(1.0 - dot(across, across))));
    let width = max(MOON_TERMINATOR, footprint / radius);
    let lit = saturate(dot(normal, sky.moon_phase.xyz) / width + 0.5);
    return mix(MOON_EARTHSHINE, vec3<f32>(1.0), lit);
}

// The angle between unit directions `a` and `b`, to well under a pixel at any angle (an arccosine
// loses it near 0).
fn sky_angle(a: vec3<f32>, b: vec3<f32>) -> f32 {
    return sky_atan2(length(cross(a, b)), dot(a, b));
}

// One painted band of the rainbow at `t` across it (0 at its red edge, 1 at its violet), `pixel` a
// pixel's share of it: the six hues in soft steps, and how much of the band covers the pixel, its edges
// a pixel wide.
fn bow_band(t: f32, pixel: f32) -> vec4<f32> {
    var hue = BOW_HUES[0];
    let soft = max(BOW_STEP_SOFTNESS, pixel) * 6.0;
    for (var k = 1u; k < 6u; k += 1u) {
        let at = saturate((t * 6.0 - f32(k)) / soft + 0.5);
        hue = mix(hue, BOW_HUES[k], at);
    }
    let cover = saturate(t / pixel + 0.5) * saturate((1.0 - t) / pixel + 0.5);
    return vec4<f32>(hue, cover);
}

// The rainbow about the antisolar point (see the constants): the primary bow, red outermost, and the
// fainter secondary, red innermost, laid over the sky in their painted hues; the sky between them darker
// and inside the primary lighter. Cut by the horizon, `above`. One exit, under a per-pixel branch.
fn rainbow_layer(color: vec3<f32>, dir: vec3<f32>, footprint: f32, above: f32) -> vec3<f32> {
    var result = color;
    let toward = dot(dir, sky.rainbow.xyz);
    if toward > BOW_REACH.x && toward < BOW_REACH.y && above > 0.0 {
        let angle = sky_angle(dir, sky.rainbow.xyz);
        let strength = sky.rainbow.w * above;
        let light = BOW_LIGHT * max(dot(frame.sky_horizon.rgb, SKY_LUMINANCE), 0.02);
        // Alexander's band, and the lighter sky inside the primary.
        let between = saturate((angle - BOW_PRIMARY) / BOW_DARK_EDGE + 0.5)
            * saturate((BOW_SECONDARY - angle) / BOW_DARK_EDGE + 0.5);
        result *= 1.0 - BOW_DARK * strength * between;
        let inner_edge = BOW_PRIMARY - BOW_WIDTH.x;
        let inward = inner_edge - angle;
        let inside = saturate(1.0 - inward / BOW_INNER_REACH) * saturate(inward / footprint + 0.5);
        result += vec3<f32>(light * BOW_INNER * strength * inside);
        let primary = bow_band((BOW_PRIMARY - angle) / BOW_WIDTH.x, footprint / BOW_WIDTH.x);
        let secondary = bow_band((angle - BOW_SECONDARY) / BOW_WIDTH.y, footprint / BOW_WIDTH.y);
        result += primary.rgb * (light * strength * primary.a);
        result += secondary.rgb * (light * strength * BOW_SECONDARY_SHARE * secondary.a);
    }
    return result;
}

// The halo about its body (see the constants): a ring whose inner edge is a pixel sharp and warm, fading
// outward to white, in the body's light. Cut by the horizon, `above`. One exit, under a per-pixel branch.
fn halo_layer(color: vec3<f32>, dir: vec3<f32>, footprint: f32, above: f32) -> vec3<f32> {
    var result = color;
    let toward = dot(dir, sky.halo.xyz);
    if toward > HALO_REACH.x && toward < HALO_REACH.y && above > 0.0 {
        let past = (sky_angle(dir, sky.halo.xyz) - HALO_RADIUS) / HALO_WIDTH;
        let fall = 1.0 - saturate(past);
        let ring = saturate(past / (footprint / HALO_WIDTH) + 0.5) * fall * fall;
        let tint = mix(HALO_WARM, vec3<f32>(1.0), saturate(past * 2.0));
        result += sky.halo_color.rgb * tint * (ring * sky.halo.w * above);
    }
    return result;
}

// Value noise along one axis, repeating every `AURORA_PERIOD` cells: hashed values at whole cells,
// smoothly between, 0 to 1.
fn aurora_noise(x: f32, seed: u32) -> f32 {
    let cell = floor(x);
    let t = x - cell;
    let index = bitcast<u32>(i32(cell));
    let period = u32(AURORA_PERIOD) - 1u;
    let a = f32(star_hash(((index & period) | (seed << 8u))) >> 8u) / 16777216.0;
    let b = f32(star_hash((((index + 1u) & period) | (seed << 8u))) >> 8u) / 16777216.0;
    return mix(a, b, t * t * (3.0 - 2.0 * t));
}

// The aurora's light toward `dir` (above the horizon; see the constants): its bands of curtains on the
// high plane, each wandering along itself on the presentation clock, a pixel-sharp lower edge rising
// in a curtain of rays, green to violet. It lights nothing else.
fn aurora_light(dir: vec3<f32>, footprint: f32) -> vec3<f32> {
    let lift = dir.y + AURORA_LIFT;
    // Across, and away toward +Z, in the plane's heights.
    let place = vec2<f32>(dir.x, dir.z) / lift;
    // A pixel's size there: d(place) grows with 1 / lift.
    let pixel = footprint / (lift * lift);
    var light = vec3<f32>(0.0);
    let bands = min(SKY_AURORA_BANDS, 3u);
    for (var band = 0u; band < bands; band += 1u) {
        let along = place.x * AURORA_CELLS + f32(band) * 17.3;
        let wander = sky.aurora.y * AURORA_PERIOD;
        let line = AURORA_BASE + f32(band) * AURORA_SPACING
            + AURORA_WAVE.x * (aurora_noise(along + wander, band) - 0.5)
            + AURORA_WAVE.y * (aurora_noise(along * 3.1 - wander, band + 4u) - 0.5);
        let away = place.y - line;
        if away < max(AURORA_EDGE, pixel) && away > -AURORA_DEPTH {
            // The lower edge (furthest, lowest in the sky), then the curtain fading up toward the viewer.
            let edge = saturate(-away / max(AURORA_EDGE, pixel) + 0.5);
            let up = saturate(-away / AURORA_DEPTH);
            let rays = 0.45 + 0.55 * aurora_noise(along * AURORA_RAYS + sky.aurora.z * AURORA_PERIOD, band + 8u);
            let curtain = edge * (1.0 - up) * (1.0 - up) * rays;
            light += mix(AURORA_GREEN, AURORA_VIOLET, up) * (curtain * (1.0 - 0.25 * f32(band)));
        }
    }
    return light * (AURORA_LIGHT * sky.aurora.x * smoothstep(0.02, 0.22, dir.y));
}
