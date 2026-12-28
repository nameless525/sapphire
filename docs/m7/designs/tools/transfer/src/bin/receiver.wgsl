// q = (x, y, slice, fraction), in texel-center and physical segment units.
// Standalone Naga-valid WGSL (inlines the stable opacity helper from fog.wgsl).
struct Result { ratios: vec4f, delta: vec4f, resolved: vec4f }
@group(0) @binding(0) var<storage, read> queries: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> results: array<Result>;
@group(0) @binding(2) var edges: texture_2d<f32>;
@group(0) @binding(3) var depths: texture_2d<f32>;

const size = vec2i(128, 72);
fn coord(q: vec4f, i: u32) -> vec2i {
    let p = vec2i(floor(q.xy)) + vec2i(vec2u(i & 1u, i >> 1u));
    return clamp(p, vec2i(0), size - vec2i(1));
}

fn edge(p: vec2i, z: i32) -> vec4f {
    return textureLoad(edges, p + size * vec2i(z % 7, z / 7), 0);
}

fn opacity(tau: f32) -> f32 {
    if tau < 0.0625 {
        return tau * (1.0 + tau * (-0.5 + tau * (1.0/6.0 + tau * (-1.0/24.0 + tau/120.0))));
    }
    return 1.0 - exp(-tau);
}

fn ratio(tau: f32, u: f32) -> f32 {
    let uc = clamp(u, 0.0, 1.0);
    if !(tau > 1e-30) || !(uc > 0.0) || uc >= 1.0 { return uc; }
    let denom = opacity(tau);
    return select(uc, opacity(uc * tau) / denom, denom > 0.0);
}

fn resolve(q: vec4f, plane: vec4f, embedded: bool) -> Result {
    let z = clamp(i32(q.z), 0, 47);
    let u = clamp(select(q.w, 1.0, q.z >= 48.0), 0.0, 1.0);
    let f = fract(q.xy);
    let weights = vec4f(1.0-f.x, f.x, 1.0-f.x, f.x) * vec4f(1.0-f.yy, f.yy);
    var ratios = vec4f(0.0);
    var delta = vec3f(0.0);
    var valid = true;
    for (var i = 0u; i < 4u; i++) {
        if weights[i] == 0.0 { continue; }
        let p = coord(q, i);
        let lo = edge(p, z);
        let hi = edge(p, z+1);
        let tau = select(plane[i], hi.a, embedded);
        // Reject BOTH negative markers AND NaN (since !(NaN >= 0.0) is true).
        if !(tau >= 0.0) {
            valid = false;
            continue;
        }
        let r = ratio(tau, u);
        ratios[i] = r;
        delta += weights[i] * mix(lo.rgb, hi.rgb, r);
    }
    // Uniform 2.5 m slices to 120 m. Analytic fog continues past the atlas.
    let t = exp(-0.025 * (q.z + q.w));
    let base = vec3f(1.0-t);
    // Diagnostic codes in delta.w: invalid column 0, negative/NaN scatter -1.
    // !all(... >= 0.0) rejects both negative scatter and NaN in base + delta.
    var status = 1.0;
    if !valid { status = 0.0; }
    else if !all(base + delta >= vec3f(0.0)) { status = -1.0; }
    if status != 1.0 { delta = vec3f(0.0); }
    return Result(ratios, vec4f(delta, status), vec4f(base + delta + 0.5*t, t));
}

@compute @workgroup_size(64)
fn alpha(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&queries) { return; }
    results[id.x] = resolve(queries[id.x], vec4f(0.0), true);
}

@compute @workgroup_size(64)
fn separate(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&queries) { return; }
    let q = queries[id.x];
    let z = clamp(i32(q.z), 0, 47);
    let f = fract(q.xy);
    let weights = vec4f(1.0-f.x, f.x, 1.0-f.x, f.x) * vec4f(1.0-f.yy, f.yy);
    var plane = vec4f(0.0);
    for (var i = 0u; i < 4u; i++) {
        if weights[i] == 0.0 { continue; }
        let p = coord(q, i) + size * vec2i(z % 4, z / 4);
        plane[i] = textureLoad(depths, p, 0).r;
    }
    results[id.x] = resolve(q, plane, false);
}
