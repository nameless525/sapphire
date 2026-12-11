// Terrain's vertex stage (M6 W13a; `sapphire_render::terrain`'s module docs have the design): where a patch's
// vertex stands, slid by the morph toward the next level's grid, and its height decoded from a tile's 16 bits.
// What reads a page or the coarse map, and the pipelines, call these with the samples' heights they fetch.
//
// `Quadtree::vertex` is the CPU's model of these, and the GPU tests hold the two together: a vertex's samples
// and slide are the model's, its height within the decode's precision of `sapphire_zone::terrain::metres`,
// and every edge two patches share the same bits on both sides, so no crack opens at a level's border.

// A view's terrain, as `GpuTerrain` packs it (176 bytes).
struct TerrainUniforms {
    // The terrain's −X −Z corner, in metres, `(x, z)`.
    corner: vec2<f32>,
    // The view's eye, `(x, z)`: levels and the morph go by horizontal distance.
    eye: vec2<f32>,
    // The terrain's last sample along X and Z, from its corner.
    last: vec2<u32>,
    // Metres between samples: 1 on the desktops, 2 on the phones.
    spacing: f32,
    // The top level, which never morphs.
    top: u32,
    // What a height of 0 and of 65,535 are, in metres.
    heights: vec2<f32>,
    // The main view's quarters' light lists on the per-object path (M6 W13d): the first's index in the list
    // buffer and how many, a quarter each in draw order.
    lists: vec2<u32>,
    // Each level's morph: x where it starts and y where it ends (the level's range), in metres.
    ranges: array<vec4<f32>, 8>,
}

// A vertex's two samples and how far it has slid from the first toward the second, 0 to 1.
struct TerrainMorph {
    near: vec2<u32>,
    far: vec2<u32>,
    k: f32,
}

// Vertex `grid` (0 to the patch's squares along X and Z) of the patch at level `level` whose −X −Z sample is
// `base`: its sample, and, if it's odd on its level's grid, its −X or −Z neighbour on that grid, which it
// reaches at its range's end. Past the terrain's far edge a vertex stands on the edge.
fn terrain_morph(terrain: TerrainUniforms, grid: vec2<u32>, base: vec2<u32>, level: u32) -> TerrainMorph {
    let step = 1u << level;
    let sample = base + grid * step;
    let at = terrain.corner + vec2<f32>(sample) * terrain.spacing;
    let range = terrain.ranges[level];
    let slide = clamp((distance(at, terrain.eye) - range.x) / (range.y - range.x), 0.0, 1.0);
    let k = select(0.0, slide, level < terrain.top);
    let odd = (grid & vec2<u32>(1u)) == vec2<u32>(1u);
    let near = min(sample, terrain.last);
    // An even axis's `sample - step` wraps at the patch's first vertex, and isn't the one chosen.
    let far = select(near, min(sample - vec2<u32>(step), terrain.last), odd);
    return TerrainMorph(near, far, k);
}

// `a` at 0 and `b` at 1, exactly, fused or not: never `a + (b − a) × k`, which needn't land on `b`, so a
// morphed border meets its coarser neighbour bit for bit.
fn terrain_lerp(a: f32, b: f32, k: f32) -> f32 {
    return a * (1.0 - k) + b * k;
}

// A height's metres.
fn terrain_metres(terrain: TerrainUniforms, value: u32) -> f32 {
    return terrain.heights.x + f32(value) * ((terrain.heights.y - terrain.heights.x) / 65535.0);
}

// Where a vertex stands, given its two samples' heights in metres: slid along the edge or the diagonal
// between them, on the finer level's own surface.
fn terrain_position(terrain: TerrainUniforms, morph: TerrainMorph, near: f32, far: f32) -> vec3<f32> {
    let slid = vec2<f32>(
        terrain_lerp(f32(morph.near.x), f32(morph.far.x), morph.k),
        terrain_lerp(f32(morph.near.y), f32(morph.far.y), morph.k),
    );
    let xz = terrain.corner + slid * terrain.spacing;
    return vec3<f32>(xz.x, terrain_lerp(near, far, morph.k), xz.y);
}

// The ground's normal from its heights `step` metres either side of a vertex, toward −X and +X, −Z and +Z.
fn terrain_normal(low_x: f32, high_x: f32, low_z: f32, high_z: f32, step: f32) -> vec3<f32> {
    return normalize(vec3<f32>(low_x - high_x, 2.0 * step, low_z - high_z));
}
