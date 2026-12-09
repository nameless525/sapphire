// Shadow passes (M1 R4, `sapphire_render::shadows`): the casters into the cascades and the
// character atlas, and the face pass. The receivers' functions are frame.wgsl's.
//
// - Casters (`vs_shadow_caster`, no fragment stage): positions only, through the shadow view
//   bound at the map's dynamic offset (group 1) and the instances (group 2). Group 0 is left out:
//   it holds the maps being drawn. Every pass decodes positions through `object_position`, so a
//   caster's shape is the one the main pass draws.
// - The face pass (`cs_face_shadow`): one thread per character entry samples the cascades over a
//   sphere around the head (the entry's `shadow.probe`) and writes the key light's visibility
//   there into the entry (`shadow.visibility`), which the face and eye permutations take as
//   occlusion (anime_character.wgsl's `face_shadow`): an environment shadow reaches a head whole.
//   It runs in frames where a face or an eye draws. Its group 0 holds the shadow uniforms, the
//   cascades and the comparison sampler at frame.wgsl's bindings; group 1 the character buffer,
//   read-write, at binding 1 (binding 0 is the view's, which the face pass doesn't bind).
// - The spot tiles' clear (`vs_clear_tile`, M5 L16): a tile the spot pass draws again in a layer
//   it loads is cleared first, the others left as earlier frames drew them.
// - The cascades' bounds (M6 S3, `fs_cascade_squares` and `fs_cascade_bounds`, where the tier
//   classifies): after the cascades a frame draws, each one's nearest and farthest caster over
//   squares of 8 × 8 texels into a scratch target, then over each square and its neighbours across,
//   down and both into the cascade array's bounds layer, which `cascade_bounds` in frame.wgsl reads.
//   Both draw `vs_clear_tile`'s triangle over a viewport: the cascade's column of the target. Group 1
//   holds the cascade's layer at binding 2 and the scratch at binding 3, one or the other.

// Threads per workgroup of the face pass (`shadows::FACE_WORKGROUP`).
const FACE_SHADOW_WORKGROUP: u32 = 64u;

@group(1) @binding(1) var<storage, read_write> character_entries: array<CharacterData>;

@vertex
fn vs_shadow_caster(@location(0) position: vec4<f32>, draw: DrawRecord) -> @builtin(position) vec4<f32> {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    return view.clip_from_world * world_position;
}

// The spot tiles' clear (M5 L16, `shadows::Shadows::record_spots`): one triangle over the
// viewport (the tile, under its scissor) at reverse-Z's farthest depth, written whatever the tile
// held. No bindings, no fragment stage.
@vertex
fn vs_clear_tile(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

// The cascades' bounds (M6 S3): the cascade the squares are taken over, and the squares' extremes,
// each cascade's column of them across (`shadows::ShadowTextures::squares`).
@group(1) @binding(2) var bounds_cascade: texture_depth_2d;
@group(1) @binding(3) var bounds_squares: texture_2d<f32>;

// A square's extremes, at the pixel the viewport (the cascade's column, a square a pixel) puts it:
// x its nearest caster's depth (reverse-Z: the greatest), y its farthest's (the least; 0 where
// nothing casts).
@fragment
fn fs_cascade_squares(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let squares = textureDimensions(bounds_cascade).x / SHADOW_BOUND_SQUARE;
    let corner = vec2<u32>(u32(at.x) % squares, u32(at.y)) * SHADOW_BOUND_SQUARE;
    var nearest = 0.0;
    var farthest = 1.0;
    for (var y = 0u; y < SHADOW_BOUND_SQUARE; y++) {
        for (var x = 0u; x < SHADOW_BOUND_SQUARE; x++) {
            let depth = textureLoad(bounds_cascade, corner + vec2<u32>(x, y), 0);
            nearest = max(nearest, depth);
            farthest = min(farthest, depth);
        }
    }
    return vec4<f32>(nearest, farthest, 0.0, 0.0);
}

// A cascade's bounds, at the pixel the viewport (the cascade's column of the bounds layer, its
// nearest above its farthest) puts them: the extremes over a square and its neighbours across, down
// and both (the last square's its own), written as depth.
@fragment
fn fs_cascade_bounds(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
    let squares = textureDimensions(bounds_squares).y;
    let pixel = vec2<u32>(at.xy);
    let square = vec2<u32>(pixel.x % squares, pixel.y % squares);
    let column = pixel.x - square.x;
    let next = min(square + 1u, vec2<u32>(squares - 1u));
    let a = textureLoad(bounds_squares, vec2<u32>(column + square.x, square.y), 0).xy;
    let b = textureLoad(bounds_squares, vec2<u32>(column + next.x, square.y), 0).xy;
    let c = textureLoad(bounds_squares, vec2<u32>(column + square.x, next.y), 0).xy;
    let d = textureLoad(bounds_squares, vec2<u32>(column + next.x, next.y), 0).xy;
    let nearest = max(max(a.x, b.x), max(c.x, d.x));
    let farthest = min(min(a.y, b.y), min(c.y, d.y));
    return select(nearest, farthest, pixel.y >= squares);
}

@compute @workgroup_size(FACE_SHADOW_WORKGROUP)
fn cs_face_shadow(@builtin(global_invocation_id) id: vec3<u32>) {
    let entry = id.x;
    if entry >= min(shadows.counts.w, arrayLength(&character_entries)) {
        return;
    }
    let probe = character_entries[entry].shadow.probe;
    var visibility = 1.0;
    if probe.w > 0.0 {
        // The head's center and six points around it, across and along the light: a head half in
        // a shadow's edge takes part of it, and a face moves into shadow smoothly as it walks in.
        // The normal points at the light, so the lookups move toward it, off any surface.
        let l = shadows.light_z.xyz;
        let x = shadows.light_x.xyz * probe.w;
        let y = shadows.light_y.xyz * probe.w;
        let z = l * probe.w;
        let center = probe.xyz;
        var sum = cascades_cast(center, l);
        sum += cascades_cast(center + x, l) + cascades_cast(center - x, l);
        sum += cascades_cast(center + y, l) + cascades_cast(center - y, l);
        sum += cascades_cast(center + z, l) + cascades_cast(center - z, l);
        // The storm deck's shadow (M6 V12) once, at the head's center: its shapes are hundreds of
        // meters across.
        visibility = sum / 7.0 * cloud_shadow(center);
    }
    character_entries[entry].shadow.visibility = vec4<f32>(visibility, 0.0, 0.0, 0.0);
}
