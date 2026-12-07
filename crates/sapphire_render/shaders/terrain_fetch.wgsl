// Terrain's fetch (M6 W13a; `sapphire_render::terrain`'s module docs have the design): what every terrain
// pipeline binds in group 2, and a drawn patch's vertex from it, after terrain.wgsl's vertex stage. It reads no
// frame, so the GPU tests draw through it with a view of their own.
//
// A draw is one quarter of a patch, instanced: `@location(0)` holds its node's −X −Z sample (xy), its level (z)
// and which quarter (w, `(x, z)` as `x + 2 z`). The quarter's vertices are numbered row after row along +Z,
// `sizes.x + 1` a row, and its vertex `(i, j)` is the patch's grid vertex `(i, j)` offset by the quarter, so its
// parity on its level's grid, which the morph reads, is the patch's (`terrain_morph`). Heights come from a page
// where its level reads pages (below `sizes.y`), else from the coarse map, which holds every `2^sizes.y`th
// sample and the last: a vertex at those levels lies on them, and so do the neighbours its normal reads.

// A page's or the coarse map's texel: R the height's 16 bits, G the control map's low 16.
const TERRAIN_LAYER_MASK: u32 = 7u;

// What group 2 holds for every terrain pipeline (`terrain::draw::GpuTerrainDraw`, 336 bytes).
struct TerrainDraw {
    terrain: TerrainUniforms,
    // x: squares a quarter has a side; y: the first level the coarse map serves; z: a tile's samples a side;
    // w: cells along X.
    sizes: vec4<u32>,
    // x: cells along Z; y: how many layers the colours hold.
    cells: vec4<u32>,
    // Each layer's plain colour, linear RGB.
    layers: array<vec4<f32>, 8>,
}

@group(2) @binding(2) var<uniform> terrain_draw: TerrainDraw;
@group(2) @binding(3) var terrain_pages: texture_2d_array<u32>;
@group(2) @binding(4) var terrain_coarse: texture_2d<u32>;
// Each cell's page slot, or `TERRAIN_NO_PAGE`: a texel a cell, `(x, z)` from the first.
@group(2) @binding(5) var terrain_table: texture_2d<u32>;

// A page slot no tile holds (`terrain::NO_PAGE`).
const TERRAIN_NO_PAGE: u32 = 0xffffffffu;

// The texel of `sample` (from the terrain's corner, within its last) read the way a level-`level` vertex reads
// it: from its tile's page below the coarse levels, from the coarse map at them.
fn terrain_texel(sample: vec2<u32>, level: u32) -> vec2<u32> {
    let last = terrain_draw.terrain.last;
    let at = min(sample, last);
    let coarse = terrain_draw.sizes.y;
    if level >= coarse {
        // The map's texel `k` holds sample `k × 2^coarse`, its last the terrain's last sample wherever that falls.
        let round_up = (at + vec2<u32>((1u << coarse) - 1u)) >> vec2<u32>(coarse);
        return textureLoad(terrain_coarse, select(at >> vec2<u32>(coarse), round_up, at == last), 0).xy;
    }
    let squares = terrain_draw.sizes.z - 1u;
    let cells = vec2<u32>(terrain_draw.sizes.w, terrain_draw.cells.x);
    // A sample on an edge two tiles share is read from the −X or −Z one (`TerrainShape::locate`).
    let cell = min((max(at, vec2<u32>(1u)) - 1u) / squares, cells - 1u);
    let local = at - cell * squares;
    let slot = textureLoad(terrain_table, cell, 0).x;
    return textureLoad(terrain_pages, local, slot, 0).xy;
}

fn terrain_height(sample: vec2<u32>, level: u32) -> f32 {
    return terrain_metres(terrain_draw.terrain, terrain_texel(sample, level).x);
}

// One quarter's instance (see the top of this file).
struct TerrainPatch {
    @location(0) record: vec4<u32>,
}

// A vertex of a drawn patch: where it stands and its normal.
struct TerrainVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
}

// The ground's normal at `sample` from the heights `step` samples either side, read as a level-`level` vertex
// reads them, the terrain's edge clamped: past it the step is shorter, read as the same step.
fn terrain_vertex_normal(sample: vec2<u32>, step: u32, level: u32) -> vec3<f32> {
    let low = vec2<u32>(max(sample, vec2<u32>(step)) - vec2<u32>(step));
    let high = sample + vec2<u32>(step);
    return terrain_normal(
        terrain_height(vec2<u32>(low.x, sample.y), level),
        terrain_height(vec2<u32>(high.x, sample.y), level),
        terrain_height(vec2<u32>(sample.x, low.y), level),
        terrain_height(vec2<u32>(sample.x, high.y), level),
        f32(step) * terrain_draw.terrain.spacing,
    );
}

fn terrain_vertex(index: u32, instance: TerrainPatch) -> TerrainVertex {
    let squares = terrain_draw.sizes.x;
    let quarter = vec2<u32>(instance.record.w & 1u, instance.record.w >> 1u) * squares;
    let grid = quarter + vec2<u32>(index % (squares + 1u), index / (squares + 1u));
    let level = instance.record.z;
    let morph = terrain_morph(terrain_draw.terrain, grid, instance.record.xy, level);
    var out: TerrainVertex;
    out.position = terrain_position(
        terrain_draw.terrain,
        morph,
        terrain_height(morph.near, level),
        terrain_height(morph.far, level),
    );
    // The normal morphs as the position does: at `k = 0` the level's own, from the heights a step either side of
    // the vertex's sample; at `k = 1` its parent's at the sample it slides to, two steps either side, read as the
    // parent level reads them (the coarse map from the coarse level on, whose samples those all are). So a split
    // or a merge changes no vertex's shade, and a border's two sides light their shared edge alike.
    let step = 1u << level;
    let fine = terrain_vertex_normal(morph.near, step, level);
    let coarse = terrain_vertex_normal(morph.far, 2u * step, level + 1u);
    out.normal = normalize(mix(fine, coarse, morph.k));
    return out;
}



// The dominant layer at world `position`: its nearest sample's, from its page where the tile is resident, else
// from the coarse map's nearest.
fn terrain_layer(position: vec3<f32>) -> u32 {
    let terrain = terrain_draw.terrain;
    let local = max((position.xz - terrain.corner) / terrain.spacing + 0.5, vec2<f32>(0.0));
    let sample = min(vec2<u32>(local), terrain.last);
    let squares = terrain_draw.sizes.z - 1u;
    let cells = vec2<u32>(terrain_draw.sizes.w, terrain_draw.cells.x);
    let cell = min((max(sample, vec2<u32>(1u)) - 1u) / squares, cells - 1u);
    var texel: vec2<u32>;
    if textureLoad(terrain_table, cell, 0).x != TERRAIN_NO_PAGE {
        texel = terrain_texel(sample, 0u);
    } else {
        let coarse = terrain_draw.sizes.y;
        let step = 1u << coarse;
        let nearest = min((sample + vec2<u32>(step / 2u)) / step * step, terrain.last);
        texel = terrain_texel(nearest, coarse);
    }
    return min(texel.y & TERRAIN_LAYER_MASK, max(terrain_draw.cells.y, 1u) - 1u);
}
