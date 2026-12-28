// Standalone fragment interface probe. Replace only the indirect diffuse input.
// The host proves binding generation, authorization and immutable material IDs.
struct View {
    prefix: array<vec4<u32>, 7>,
    header: vec4<u32>,
    rows: array<vec4<u32>, 8>,
}

struct Material128 {
    lanes: array<vec4<u32>, 8>,
}

@group(2) @binding(16) var<uniform> view: View;
@group(2) @binding(3) var<storage, read> materials: array<Material128>;

fn indirect(raw: u32, ordinary: vec3<f32>) -> vec3<f32> {
    let slot = raw & 7u;
    if view.header.x == 0x31594151u && all(view.header.zw == vec2<u32>(0u))
            && (view.header.y & (1u << slot)) != 0u && raw < arrayLength(&materials) {
        let row = view.rows[slot];
        if row.x == raw {
            return bitcast<vec3<f32>>(row.yzw);
        }
    }
    return ordinary;
}

@fragment
fn fs_quay_probe(@location(3) @interpolate(flat) mat_id: u32) -> @location(0) vec4<f32> {
    // A distinctive fallback for the isolated probe, supplied by GI1 in a full shader.
    return vec4<f32>(indirect(mat_id, vec3<f32>(0.25)), 1.0);
}

// Conversion diagnostic only. Keep these operations out of the GI1 path.
@fragment
fn fs_quay_packed(@location(3) @interpolate(flat) mat_id: u32) -> @location(0) vec4<f32> {
    let v = vec4<f32>(indirect(mat_id, vec3<f32>(0.25)), 1.0);
    return vec4<f32>(unpack2x16float(pack2x16float(v.xy)), unpack2x16float(pack2x16float(v.zw)));
}
