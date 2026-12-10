// Post's steps across frames, appended to post.wgsl, whose code is unchanged: no other entry point reads these, so
// a post pass builds a pipeline from neither unless it can run (the code is in every tier's post module). Each
// keeps a buffer across frames and writes into post's own constants, which every later pass of the frame reads as
// it always did.
//
// Eye adaptation (M6 V4; `sapphire_render::post`'s `adaptation` module), on the tiers that have it: one compute
// pass, before the bloom chain: a fixed grid of the frame post reads, before exposure, reduced to one log-mean
// luminance; the offset from the authored exposure steps toward what that asks for, within the band, at the rates
// the module gives; and the exposure multiplier is written into post's constants.
//
// The lens flare's step (M6 V10b; the `flare` module), on every tier, on frames with a flare, after eye
// adaptation: how much of the sun's and the moon's discs the frame shows, eased over frames, written where the
// fused pass reads it (below).

// Mirrors `post::adaptation::AdaptationUniforms`.
struct AdaptationUniforms {
    // x: the authored exposure in EV; y: its multiplier, 2^x, as the CPU wrote it; z: the seconds this frame steps;
    // w: 0 steps, 1 starts over at the authored exposure, 2 settles at once at what the frame wants (a cut, a still
    // preview).
    exposure: vec4<f32>,
    // x: the band, EV either side of the authored exposure; y: how fast the offset falls as the scene brightens and
    // z: how fast it rises as the scene darkens, EV a second.
    rates: vec4<f32>,
    // x: the key, the exposed log-mean luminance the eye holds a frame at, in EV; y: the dead band about it.
    key: vec4<f32>,
    // x: the word of post's constants holding the exposure multiplier.
    words: vec4<u32>,
}

// Mirrors `post::adaptation::AdaptationState`: what lives across frames.
struct AdaptationState {
    // The offset from the authored exposure, in EV.
    offset: f32,
    // The last frame's exposed log-mean luminance, in EV.
    exposed: f32,
    // The offset that frame stepped toward.
    wanted: f32,
    // Frames stepped since the last start.
    steps: u32,
    // The grid's points the last frame dropped as not finite.
    dropped: u32,
    // How often a state that wasn't finite or had left the band started over, since the renderer's first frame.
    resets: u32,
    // 1 while a settle is owed: one was asked on a frame with nothing to read, so the next frame that reads settles.
    owed: u32,
    pad1: u32,
}

@group(0) @binding(5) var<uniform> adaptation: AdaptationUniforms;
@group(0) @binding(6) var<storage, read_write> adapted: AdaptationState;
// Post's own constants (`PostUniforms`), as words.
@group(0) @binding(7) var<storage, read_write> post_words: array<f32>;

// The grid's points along each axis. A workgroup of 16 × 8 invocations, the 128 every backend allows (the downlevel
// limit), each reading 4 × 8 of them.
const ADAPTATION_GRID: u32 = 64u;
// Luminance read within half float's range: the floor keeps the logarithm finite on black.
const ADAPTATION_FLOOR: f32 = 1.0 / 65536.0;

var<workgroup> log_sums: array<f32, 128>;
var<workgroup> log_counts: array<u32, 128>;

// Whether `value` is finite, by its bits: WGSL lets an implementation assume no NaN or infinity, so a float compare
// or a clamp can't be trusted to catch one.
fn adaptation_finite(value: f32) -> bool {
    return (bitcast<u32>(value) & 0x7f800000u) != 0x7f800000u;
}

@compute @workgroup_size(16, 8, 1)
fn cs_eye_adaptation(@builtin(local_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    let size = textureDimensions(texture0);
    var sum = 0.0;
    var count = 0u;
    for (var row = 0u; row < 8u; row++) {
        for (var column = 0u; column < 4u; column++) {
            // The texel at the center of the grid's cell.
            let cell = id.xy + vec2<u32>(column * 16u, row * 8u);
            let texel = min((2u * cell + 1u) * size / (2u * ADAPTATION_GRID), size - 1u);
            let luminance = dot(textureLoad(texture0, texel, 0).rgb, LUMA);
            // A texel that isn't finite is dropped before it reaches the sum, so it can't poison the eye.
            if adaptation_finite(luminance) {
                sum += log2(clamp(luminance, ADAPTATION_FLOOR, COLOR_MAX));
                count += 1u;
            }
        }
    }
    log_sums[index] = sum;
    log_counts[index] = count;
    workgroupBarrier();
    // A fixed tree, so the same frame always sums to the same bits.
    for (var stride = 64u; stride > 0u; stride >>= 1u) {
        if index < stride {
            log_sums[index] += log_sums[index + stride];
            log_counts[index] += log_counts[index + stride];
        }
        workgroupBarrier();
    }
    if index != 0u {
        return;
    }
    // A frame with nothing finite to read holds the eye where it was: it neither steps nor settles, a settle asked
    // of it is owed to the next frame that reads, and the state keeps the last reading.
    let read = log_counts[0];
    let readable = read > 0u;
    let exposed = log_sums[0] / f32(max(read, 1u)) + adaptation.exposure.x;
    let away = adaptation.key.x - exposed;
    let band = adaptation.rates.x;
    let wanted = clamp(sign(away) * max(abs(away) - adaptation.key.y, 0.0), -band, band);
    let mode = adaptation.exposure.w;
    let start = mode > 0.5 && mode < 1.5;
    // A state that isn't finite or has left the band starts over at the authored exposure, and says so.
    let kept = adapted.offset;
    let sound = adaptation_finite(kept) && abs(kept) <= band;
    let carried = sound && !start;
    let settle = mode > 1.5 || (!start && adapted.owed != 0u);
    let before = select(0.0, kept, carried);
    let seconds = adaptation.exposure.z;
    let rated = clamp(wanted - before, -adaptation.rates.y * seconds, adaptation.rates.z * seconds);
    let moved = select(0.0, rated, readable);
    let offset = select(clamp(before + moved, -band, band), wanted, settle && readable);
    let steps = select(adapted.steps, 0u, start) + 1u;
    let resets = adapted.resets + select(1u, 0u, sound || start);
    let dropped = ADAPTATION_GRID * ADAPTATION_GRID - read;
    let owed = select(0u, 1u, settle && !readable);
    // What a frame with nothing to read leaves: the last reading, or the key and no offset on a fresh state. A
    // brand-new state asked to settle on its first frame counts as carried, so with nothing to read it leaves the
    // zeroed buffer's 0 (stats alone).
    let last_exposed = select(adaptation.key.x, adapted.exposed, carried);
    let last_wanted = select(0.0, adapted.wanted, carried);
    adapted = AdaptationState(
        offset,
        select(last_exposed, exposed, readable),
        select(last_wanted, wanted, readable),
        steps,
        dropped,
        resets,
        owed,
        0u,
    );
    // Exactly the authored constants at no offset.
    let scale = select(exp2(offset), 1.0, offset == 0.0);
    post_words[adaptation.words.x] = adaptation.exposure.y * scale;
}

// Mirrors `post::flare::FlareUniforms`.
struct FlareUniforms {
    // x: the share of the way from the eased visibility to the frame's measured one this frame moves (1: at once,
    // a start or a cut; 0: held, a still clock).
    step: vec4<f32>,
    // Words of post's constants it reads: x the frame's aspect, y the sun's disc (`flare_sun`, four words), z the
    // moon's (`flare_moon`).
    reads: vec4<u32>,
    // Words it writes: x the sun's eased visibility (`flare`'s w), y the moon's (`flare_moon_light`'s w).
    writes: vec4<u32>,
}

// Mirrors `post::flare::FlareState`: what lives across frames.
struct FlareState {
    // The eased visibilities, sun then moon.
    sun: f32,
    moon: f32,
    // What the last frame measured, sun then moon.
    sun_measured: f32,
    moon_measured: f32,
}

@group(0) @binding(8) var<uniform> flare_step: FlareUniforms;
@group(0) @binding(9) var<storage, read_write> flare_state: FlareState;

// Four words of post's constants from `at`.
fn post_vec4(at: u32) -> vec4<f32> {
    return vec4<f32>(post_words[at], post_words[at + 1u], post_words[at + 2u], post_words[at + 3u]);
}

// How visible a point of a body's disc is: the frame's brightness there over what a fully visible disc shows
// (`full`), 0 off screen. Both before exposure, which the ratio doesn't depend on, so eye adaptation leaves it be.
fn flare_tap(uv: vec2<f32>, full: f32) -> f32 {
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
        return 0.0;
    }
    let light = dot(textureSampleLevel(texture0, linear_clamp, uv, 0.0).rgb, LUMA);
    return saturate(light / full);
}

// How much of `disc` (as `flare_sun`: its center, its radius in frame heights, and the luminance at which a point
// of it counts as fully visible) the frame shows: five taps within half its radius, so whatever stands in
// front of it (a character, the world, a cloud) dims its flare by how much of the disc it covers, and a disc off
// screen shows none.
fn flare_measured(disc: vec4<f32>, aspect: f32) -> f32 {
    if disc.z <= 0.0 || disc.w <= 0.0 {
        return 0.0;
    }
    let reach = vec2<f32>(disc.z * 0.5 / aspect, disc.z * 0.5);
    let taps = flare_tap(disc.xy, disc.w) + flare_tap(disc.xy + vec2<f32>(reach.x, 0.0), disc.w)
        + flare_tap(disc.xy - vec2<f32>(reach.x, 0.0), disc.w) + flare_tap(disc.xy + vec2<f32>(0.0, reach.y), disc.w)
        + flare_tap(disc.xy - vec2<f32>(0.0, reach.y), disc.w);
    return taps / 5.0;
}

// The eased visibility after this frame, from `eased` toward `measured` by the step's share: at once on a start or
// where the kept value isn't finite, and none for a body the frame has no disc of.
fn flare_eased(eased: f32, measured: f32, disc: vec4<f32>) -> f32 {
    let share = flare_step.step.x;
    let start = select(measured, eased, adaptation_finite(eased) && share < 1.0);
    return select(0.0, start + (measured - start) * share, disc.z > 0.0 && disc.w > 0.0);
}

@compute @workgroup_size(1, 1, 1)
fn cs_lens_flare() {
    let aspect = post_words[flare_step.reads.x];
    let sun = post_vec4(flare_step.reads.y);
    let moon = post_vec4(flare_step.reads.z);
    let measured = vec2<f32>(flare_measured(sun, aspect), flare_measured(moon, aspect));
    let eased = vec2<f32>(flare_eased(flare_state.sun, measured.x, sun), flare_eased(flare_state.moon, measured.y, moon));
    flare_state = FlareState(eased.x, eased.y, measured.x, measured.y);
    post_words[flare_step.writes.x] = eased.x;
    post_words[flare_step.writes.y] = eased.y;
}
