// Normal packing shared by scene vertices and compute skinning.

// The unit vector an octahedral encoding holds (Cigolle et al., JCGT 2014); mirrors
// `sapphire_assets::mesh::oct_decode`.
fn oct_decode(e: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - abs(e.x) - abs(e.y);
    // Unfolds the lower hemisphere.
    let t = max(-z, 0.0);
    let xy = e + select(vec2<f32>(t), vec2<f32>(-t), e >= vec2<f32>(0.0));
    return normalize(vec3<f32>(xy, z));
}

// The octahedral encoding of a unit vector (Cigolle et al., JCGT 2014), the inverse of
// `oct_decode`; a zero vector encodes +Z.
fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    let l1 = abs(n.x) + abs(n.y) + abs(n.z);
    var e = select(vec2<f32>(0.0), n.xy / l1, l1 > 0.0);
    if n.z < 0.0 {
        e = (1.0 - abs(e.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), e >= vec2<f32>(0.0));
    }
    return e;
}

// The tangent frame outline normals are stored in (M1 C4; `sapphire_assets::mesh::outline_frame`,
// whose constants these mirror): the normal, and a tangent derived from it alone by crossing
// with a fixed axis no modeled surface is likely to face, or a fallback axis within about 0.6°
// of it. Meshes carry no tangents; deformations carry outline normals between frames themselves
// (skinning.wgsl).
const OUTLINE_FRAME_AXIS: vec3<f32> = vec3<f32>(0.4, 0.55, 0.73);
const OUTLINE_FRAME_FALLBACK: vec3<f32> = vec3<f32>(0.83, -0.31, 0.46);
const OUTLINE_FRAME_MIN_CROSS: f32 = 1e-4;

// The outline frame's unit tangent for the unit normal `n`; the bitangent is `cross(n, tangent)`.
fn outline_frame_tangent(n: vec3<f32>) -> vec3<f32> {
    let tangent = cross(OUTLINE_FRAME_AXIS, n);
    let fallback = cross(OUTLINE_FRAME_FALLBACK, n);
    return normalize(select(fallback, tangent, dot(tangent, tangent) > OUTLINE_FRAME_MIN_CROSS));
}

// The unit outline normal stored as `tangent_space` in the outline frame of the unit normal `n`,
// in `n`'s space.
fn outline_from_tangent_space(n: vec3<f32>, tangent_space: vec3<f32>) -> vec3<f32> {
    let tangent = outline_frame_tangent(n);
    let bitangent = cross(n, tangent);
    return normalize(tangent * tangent_space.x + bitangent * tangent_space.y + n * tangent_space.z);
}
