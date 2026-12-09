// Eye adaptation (M6 V4; `sapphire_render::post`'s `adaptation` module). Appended to post.wgsl, whose code is
// unchanged: no other entry point reads these, so a tier without adaptation builds no pipeline from it (the code
// is in every tier's post module, unused there).
//
// One compute pass, before the bloom chain: a fixed grid of the frame post reads, before exposure, reduced to one
// log-mean luminance; the offset from the authored exposure steps toward what that asks for, within the band, at
// the rates the module gives; and the exposure multiplier and the flare's threshold are written into post's own
// constants, which every later pass of the frame reads as it always did.

// Mirrors `post::adaptation::AdaptationUniforms`.
struct AdaptationUniforms {
    // x: the authored exposure in EV; y: its multiplier, 2^x, as the CPU wrote it; z: the seconds this frame steps;
    // w: 0 steps, 1 starts over at the authored exposure, 2 settles at once at what the frame wants (a cut, a still
    // preview).
    exposure: vec4<f32>,
    // x: the band, EV either side of the authored exposure; y: how fast the offset falls as the scene brightens and
    // z: how fast it rises as the scene darkens, EV a second; w: the flare's threshold at the authored exposure.
    rates: vec4<f32>,
    // x: the key, the exposed log-mean luminance the eye holds a frame at, in EV; y: the dead band about it.
    key: vec4<f32>,
    // x: the word of post's constants holding the exposure multiplier; y: the flare threshold's.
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
    post_words[adaptation.words.y] = adaptation.rates.w * scale;
}
