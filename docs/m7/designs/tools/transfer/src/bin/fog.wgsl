// BI5b direct injection only. Host provides fixed per-extinction samples.
// J is the local lamp contribution after allocating its beam share.
struct Sample { B: vec3f, tau: f32, L: vec3f, v: f32, J: vec3f, s: f32, phase: vec4f }
struct Ray { limit: vec4u, cells: array<Sample, 48> }
// First occurrence of each ray, captured before the storage conversion.
struct Trace { raw: vec4f, packed: vec2u }
struct Report { status: array<u32, 9216>, traces: array<Trace> }
@group(0) @binding(0) var<storage, read> rays: array<Ray>;
@group(0) @binding(1) var<storage, read_write> report: Report;
@group(0) @binding(2) var integrated: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var history: texture_storage_2d<r32uint, write>;

const size = vec2u(128, 72);
fn column(group: vec3u, lane: u32) -> vec2u {
    // Morton bits x0 y0 x1 y1 x2 y2 x3, with x0 implied by parity and y0.
    let x = ((lane >> 6u ^ lane) & 1u) | (lane & 2u) |
            ((lane >> 1u) & 4u) | ((lane >> 2u) & 8u);
    let y = (lane & 1u) | ((lane >> 1u) & 2u) | ((lane >> 2u) & 4u);
    return group.xy * vec2u(16, 8) + vec2u(x, y);
}

fn edge(xy: vec2u, z: u32, delta: vec3f, alpha: f32) {
    let value = vec4f(delta, alpha);
    textureStore(integrated, xy + size * vec2u(z % 7u, z / 7u), value);
    if xy.y == 0u && xy.x < arrayLength(&rays) {
        let bits = vec2u(pack2x16float(value.xy), pack2x16float(value.zw));
        report.traces[xy.x * 49u + z] = Trace(value, bits);
    }
}

fn seed(xy: vec2u, z: u32, word: u32) {
    textureStore(history, xy + size * vec2u(z % 4u, z / 4u), vec4u(word));
}

fn opacity(tau: f32) -> f32 {
    if tau < 0.0625 {
        return tau * (1.0 + tau * (-0.5 + tau * (1.0/6.0 + tau * (-1.0/24.0 + tau/120.0))));
    }
    return 1.0 - exp(-tau);
}

// Nonnegative finite inputs are ordered by their unsigned bits. Accept -0.0 as
// zero (matching CPU range 0.0..=496.0) while NaN, infinity, negative values and
// values above 496.0 still fault. Test the words only. Metal fast math folds
// `tau + 0.0` back to tau, so that form still rejected -0.0 on Apple M5.
fn bad_depth(tau: f32) -> bool {
    let magnitude = bitcast<u32>(tau) & 0x7fffffffu;
    let negative = bitcast<i32>(tau) < 0;
    return magnitude > bitcast<u32>(496.0) || (negative && magnitude != 0u);
}

// The same rule for each scatter channel, up to the RGB9E5 maximum.
fn bad_scatter(c: vec3f) -> bool {
    let words = bitcast<vec3u>(c);
    let magnitude = words & vec3u(0x7fffffffu);
    return any(magnitude > vec3u(bitcast<u32>(65408.0)))
        || any((words != magnitude) & (magnitude != vec3u(0u)));
}

fn overflow(delta: vec3f) -> bool {
    return any(bitcast<vec3u>(abs(delta)) > vec3u(bitcast<u32>(65504.0)));
}

fn pow2(e: i32) -> f32 { return bitcast<f32>(u32(e + 127) << 23u); }

// Mask off the sign bit so -0.0 encodes as zero and never overflows the 8-bit lane.
fn encode(tau: f32) -> u32 {
    let bits = bitcast<u32>(tau) & 0x7fffffffu;
    let e = max(1, i32(bits >> 23u) - 120);
    return min(255u, u32(e - 1) * 16u + u32(round(tau * pow2(11 - e))));
}

fn decode(code: u32) -> f32 {
    let e = i32(code >> 4u);
    if e == 0 { return f32(code) / 1024.0; }
    return f32(16u + (code & 15u)) * pow2(e - 11);
}

fn rgb9e5(c_in: vec3f) -> u32 {
    let c = clamp(c_in, vec3f(0.0), vec3f(65408.0));
    let peak = max(c.x, max(c.y, c.z));
    let peak_bits = bitcast<u32>(peak) & 0x7fffffffu;
    var e = clamp(i32(peak_bits >> 23u) - 111, 0, 31);
    if e < 31 && peak * pow2(24 - e) >= 511.5 { e++; }
    let m = min(vec3u(round(c * pow2(24 - e))), vec3u(511u));
    return (min(u32(e), 31u) << 27u) | (m.z << 18u) | (m.y << 9u) | m.x;
}

fn rgb(word: u32) -> vec3f {
    let m = vec3u(word, word >> 9u, word >> 18u) & vec3u(511);
    return vec3f(m) * pow2(i32(word >> 27u) - 24);
}

// A failed column is ineligible. Clear all its words and edges so no
// partial prefix can be mistaken for valid history in the readback.
fn finish(xy: vec2u, lane: u32, fault: u32, store_tau: bool) {
    report.status[xy.y * size.x + xy.x] = ((lane + 1u) << 8u) | fault;
    if fault != 0u {
        for (var z = 0u; z <= 48u; z++) {
            // In the tau layout only, flag every possible high edge.
            let marker = select(0.0, -1.0, z > 0u);
            edge(xy, z, vec3f(0), select(1.0, marker, store_tau));
        }
    }
}

fn packed(xy: vec2u, lane: u32, compact_depth: bool) {
    let r = (xy.y * (size.x + 1u) + xy.x) % arrayLength(&rays);
    var lit = vec3f(0);
    var base = vec3f(0);
    var trans = 1.0;
    var depths = 0u;
    var fault = 0u;
    edge(xy, 0u, lit, trans);
    for (var z = 0u; z < 48u; z++) {
        var word = 0u;
        if z < rays[r].limit.x {
            let a = rays[r].cells[z];
            if bad_depth(a.tau) { fault = 1u; break; }
            var tau = a.tau;
            if compact_depth {
                let code = encode(tau);
                depths |= code << (8u * (z % 4u));
                tau = decode(code);
            }
            let weight = opacity(tau);
            let c = weight * (a.B * (1.0 - a.s + a.s * a.phase.x * a.v) + a.L * a.v + a.J);
            let b = weight * (a.B + a.L);
            if bad_scatter(c) || bad_scatter(b) { fault = 2u; break; }
            word = rgb9e5(c);
            lit += trans * rgb(word);
            base += trans * rgb(rgb9e5(b));
            trans *= exp(-tau);
            if overflow(lit - base) { fault = 3u; break; }
        }
        seed(xy, z, word);
        if compact_depth && z % 4u == 3u {
            seed(xy, 48u + z / 4u, depths);
            depths = 0u;
        }
        edge(xy, z + 1u, lit - base, trans);
    }
    if fault != 0u {
        for (var z = 0u; z < select(48u, 60u, compact_depth); z++) { seed(xy, z, 0u); }
    }
    finish(xy, lane, fault, false);
}

@compute @workgroup_size(128)
fn matched(@builtin(workgroup_id) g: vec3u, @builtin(local_invocation_index) i: u32) {
    packed(column(g, i), i, true);
}

@compute @workgroup_size(128)
fn fresh(@builtin(workgroup_id) g: vec3u, @builtin(local_invocation_index) i: u32) {
    packed(column(g, i), i, false);
}

// No history binding, paired accumulators or unsigned storage on this path.
fn march(xy: vec2u, i: u32, store_tau: bool) {
    let r = (xy.y * (size.x + 1u) + xy.x) % arrayLength(&rays);
    var delta = vec3f(0);
    var trans = 1.0;
    var fault = 0u;
    edge(xy, 0u, delta, select(trans, 0.0, store_tau));
    for (var z = 0u; z < 48u; z++) {
        var tau = 0.0;
        if z < rays[r].limit.x {
            let a = rays[r].cells[z];
            if bad_depth(a.tau) { fault = 1u; break; }
            tau = a.tau;
            let source = a.B * a.s * (a.phase.x * a.v - 1.0) + a.L * (a.v - 1.0) + a.J;
            delta += (trans * opacity(tau)) * source;
            trans *= exp(-tau);
            if overflow(delta) { fault = 3u; break; }
        }
        edge(xy, z + 1u, delta, select(trans, tau, store_tau));
    }
    finish(xy, i, fault, store_tau);
}

@compute @workgroup_size(128)
fn dense(@builtin(workgroup_id) g: vec3u, @builtin(local_invocation_index) i: u32) {
    march(column(g, i), i, false);
}

@compute @workgroup_size(128)
fn dense_tau(@builtin(workgroup_id) g: vec3u, @builtin(local_invocation_index) i: u32) {
    march(column(g, i), i, true);
}
