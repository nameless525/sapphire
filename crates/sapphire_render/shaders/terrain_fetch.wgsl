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

// A page's or the coarse map's texel (`terrain::draw::TEXEL_FORMAT`): R the height's 16 bits, G the control map's
// low 16 (base layer, overlay layer, blend), B the tint's red and green bytes, A its blue byte and, above it, the
// control map's bits 16 to 23 (the hole, bit 8 of A).
const TERRAIN_LAYER_MASK: u32 = 7u;
const TERRAIN_OVERLAY_SHIFT: u32 = 4u;
const TERRAIN_BLEND_SHIFT: u32 = 8u;
const TERRAIN_HOLE: u32 = 0x100u;

// The terrain family's block (`sapphire_assets::material::TerrainParams`, 224 bytes): the terrain's material.
struct TerrainParams {
    // Each layer's linear RGB colour, its height bias in A.
    layers: array<vec4<f32>, 8>,
    // x: the blend's sharpness; y: its noise; z: one over the noise's lattice in metres; w: the normal maps'
    // strength.
    blend: vec4<f32>,
    // x, y: the slope rule's start and end, as the ground normal's Y.
    slope: vec4<f32>,
    // x: the key light's wrap; y, z: the terminator's width and growth a metre.
    light: vec4<f32>,
    // The distance stylization: start, end, desaturation.
    distance: vec4<f32>,
    // y: the material's layers; z: the slope rule's layer plus one, 0 for none.
    modes: vec4<u32>,
    swizzles: vec4<u32>,
}

// What group 2 holds for every terrain pipeline (`terrain::draw::GpuTerrainDraw`, 624 bytes).
struct TerrainDraw {
    terrain: TerrainUniforms,
    // x: squares a quarter has a side; y: the first level the coarse map serves; z: a tile's samples a side;
    // w: cells along X.
    sizes: vec4<u32>,
    // x: cells along Z; y: the table's layers; z: the layers the arrays hold; w: the arrays' swizzles, as a
    // material's `swizzles.x` packs two slots (the albedo's in its low 12 bits, the normal map's above).
    cells: vec4<u32>,
    // Each layer's slot in the arrays, four a vector: its own, or on a tier holding fewer, Mobile-Low's stand-in.
    slots: array<vec4<u32>, 2>,
    // One over each layer's tiling in metres, four a vector.
    tiling: array<vec4<f32>, 2>,
    look: TerrainParams,
    // What each layer's slot's colour is multiplied by where the tier draws it through its stand-in, in RGB (line
    // 47's review): its mean albedo over the stand-in's; white for a layer the arrays hold.
    stand_in: array<vec4<f32>, 8>,
}

@group(2) @binding(2) var<uniform> terrain_draw: TerrainDraw;
@group(2) @binding(3) var terrain_pages: texture_2d_array<u32>;
@group(2) @binding(4) var terrain_coarse: texture_2d<u32>;
// Each cell's page slot, or `TERRAIN_NO_PAGE`: a texel a cell, `(x, z)` from the first.
@group(2) @binding(5) var terrain_table: texture_2d<u32>;
// The layers' albedos and normal maps, a layer a slice by its slot, and how they're sampled (repeating).
@group(2) @binding(6) var terrain_albedo_maps: texture_2d_array<f32>;
@group(2) @binding(7) var terrain_normal_maps: texture_2d_array<f32>;
@group(2) @binding(8) var terrain_sampler: sampler;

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

// A vertex of a drawn patch: where it stands and its normal, and what the slope rule's broad slope takes from the
// heights they came from (M6 W21, `terrain_slope_y`), so none is read for it again.
struct TerrainVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
    morph: TerrainMorph,
    // The heights in metres at the morph's two samples: the vertex's own (x) and the one it slides to (y).
    heights: vec2<f32>,
    // The Y of the steepest side's normal (`terrain_side_y`) at each of the two, from the heights the normal there
    // is from: a step either side of the first, two of the second.
    sides_y: vec2<f32>,
}

// The heights `step` samples either side of `sample` (−X, +X, −Z, +Z), read as a level-`level` vertex reads them, the
// terrain's edge clamped: past it the step is shorter, read as the same step.
fn terrain_sides(sample: vec2<u32>, step: u32, level: u32) -> vec4<f32> {
    let low = vec2<u32>(max(sample, vec2<u32>(step)) - vec2<u32>(step));
    let high = sample + vec2<u32>(step);
    return vec4<f32>(
        terrain_height(vec2<u32>(low.x, sample.y), level),
        terrain_height(vec2<u32>(high.x, sample.y), level),
        terrain_height(vec2<u32>(sample.x, low.y), level),
        terrain_height(vec2<u32>(sample.x, high.y), level),
    );
}

// The ground's normal at a sample from the heights `step` samples either side of it (`terrain_sides`).
fn terrain_sides_normal(sides: vec4<f32>, step: u32) -> vec3<f32> {
    return terrain_normal(sides.x, sides.y, sides.z, sides.w, f32(step) * terrain_draw.terrain.spacing);
}

// The Y of the normal of the ground's steepest side at a sample `middle` m high, from the heights `step` samples
// either side of it (M6 W21): along X and Z each, the steeper of the rise from one side and to the other. On a ramp
// it's the ramp's; beside a ledge, whose drop a difference across the sample would spread over both sides, it's the
// drop over one.
fn terrain_side_y(middle: f32, sides: vec4<f32>, step: u32) -> f32 {
    let rise = max(abs(sides.xz - middle), abs(sides.yw - middle)) / (f32(step) * terrain_draw.terrain.spacing);
    return inverseSqrt(1.0 + dot(rise, rise));
}

fn terrain_vertex(index: u32, instance: TerrainPatch) -> TerrainVertex {
    let squares = terrain_draw.sizes.x;
    let quarter = vec2<u32>(instance.record.w & 1u, instance.record.w >> 1u) * squares;
    let grid = quarter + vec2<u32>(index % (squares + 1u), index / (squares + 1u));
    let level = instance.record.z;
    let morph = terrain_morph(terrain_draw.terrain, grid, instance.record.xy, level);
    var out: TerrainVertex;
    out.morph = morph;
    let near = terrain_height(morph.near, level);
    let far = terrain_height(morph.far, level);
    out.heights = vec2<f32>(near, far);
    out.position = terrain_position(terrain_draw.terrain, morph, near, far);
    // The normal morphs as the position does: at `k = 0` the level's own, from the heights a step either side of
    // the vertex's sample; at `k = 1` its parent's at the sample it slides to, two steps either side, read as the
    // parent level reads them (the coarse map from the coarse level on, whose samples those all are). So a split
    // or a merge changes no vertex's shade, and a border's two sides light their shared edge alike.
    let step = 1u << level;
    let fine = terrain_sides(morph.near, step, level);
    let coarse = terrain_sides(morph.far, 2u * step, level + 1u);
    let fine_normal = terrain_sides_normal(fine, step);
    let coarse_normal = terrain_sides_normal(coarse, 2u * step);
    out.normal = normalize(mix(fine_normal, coarse_normal, morph.k));
    out.sides_y = vec2<f32>(terrain_side_y(near, fine, step), terrain_side_y(far, coarse, 2u * step));
    return out;
}

// How far either side of a vertex's sample the slope rule reads the ground's broad slope, in metres (M6 W21): the
// land's own measure, so a cook whose samples stand 2 m apart (the phones') lays the rule over the same cliffs as one
// at 1 m.
const TERRAIN_SLOPE_REACH: f32 = 4.0;

// TERRAIN_SLOPE_REACH in samples: the power of two at or under it, at least one, so a level whose step is as wide
// reads its own sides, and the coarse map holds every sample a finer level reads there.
fn terrain_slope_samples() -> u32 {
    return 1u << firstLeadingBit(max(u32(TERRAIN_SLOPE_REACH / terrain_draw.terrain.spacing), 1u));
}

// The Y of the ground's broad slope at a drawn patch's vertex, which the slope rule reads (M6 W21): its steepest
// side's (`terrain_side_y`) from the heights TERRAIN_SLOPE_REACH metres either side, or the level's own step where
// that's wider, morphing as the vertex's normal does, so a split or a merge moves no rule. A cliff's facets a sample
// apart turn its geometric normal every metre, and a rule read from that follows each triangle (a sawtooth along its
// edge); this one takes in the whole cliff, down to a ledge one sample wide, and the level ground within the reach of
// it, which the pixel's own face leaves out again (`terrain_face_share`). What the vertex already read serves
// wherever its step is the reach (`TerrainVertex::sides_y`), so it reads four heights a vertex at the levels finer
// than the reach, and four more where the vertex morphs to a level that's finer too: at samples 1 m apart, four or
// eight at level 0 and four at level 1; at 2 m, four at level 0 alone (a height is two loads from a page, the cell's
// slot and the texel, and one from the coarse map). Only the main pass's vertex stage reads it; the prepass and the
// casters don't.
fn terrain_slope_y(instance: TerrainPatch, vertex: TerrainVertex) -> f32 {
    let level = instance.record.z;
    let step = 1u << level;
    let reach = terrain_slope_samples();
    let morph = vertex.morph;
    var sides_y = vertex.sides_y;
    if 2u * step < reach && morph.k > 0.0 {
        sides_y.y = terrain_side_y(vertex.heights.y, terrain_sides(morph.far, reach, level + 1u), reach);
    }
    if step < reach {
        // A vertex on its parent's grid slides nowhere: both its samples are the one, read at the reach already
        // where that's the parent's step.
        if 2u * step == reach && all(morph.near == morph.far) {
            return sides_y.y;
        }
        sides_y.x = terrain_side_y(vertex.heights.x, terrain_sides(morph.near, reach, level), reach);
    }
    return mix(sides_y.x, sides_y.y, morph.k);
}

// The ground's square under world `xz` (W13b's look): its four corners' texels, `−X −Z`, `+X −Z`, `−X +Z`,
// `+X +Z`, and where in it `xz` lies, 0 to 1 along X and Z. From its tile's page where the tile is resident, its
// corners all read from it (a tile holds its squares' every corner), else from the coarse map's square, whose
// corners are `2^coarse` samples apart.
struct TerrainSquare {
    corners: array<vec4<u32>, 4>,
    at: vec2<f32>,
    // Its side, in metres.
    side: f32,
}

// The normal of the face of `square` the pixel lies on, from its corners' heights (M6 W21): the square's triangle on
// that side of its −X −Z to +X +Z diagonal, as the mesh cuts it (`TerrainFrame::quarter_indices`). Exact to the pixel
// at a fold, where a screen derivative is taken across two faces; at level 0 with no morph it's the drawn triangle's.
fn terrain_square_face(square: TerrainSquare) -> vec3<f32> {
    var heights: array<f32, 4>;
    for (var k = 0u; k < 4u; k++) {
        heights[k] = terrain_metres(terrain_draw.terrain, square.corners[k].x);
    }
    let upper = square.at.y > square.at.x;
    let rise_x = select(heights[1] - heights[0], heights[3] - heights[2], upper);
    let rise_z = select(heights[3] - heights[1], heights[2] - heights[0], upper);
    return normalize(vec3<f32>(-rise_x, square.side, -rise_z));
}

fn terrain_square(xz: vec2<f32>) -> TerrainSquare {
    let terrain = terrain_draw.terrain;
    let local = clamp((xz - terrain.corner) / terrain.spacing, vec2<f32>(0.0), vec2<f32>(terrain.last));
    let squares = terrain_draw.sizes.z - 1u;
    let cells = vec2<u32>(terrain_draw.sizes.w, terrain_draw.cells.x);
    // The square's −X −Z sample, held below the last so its +X +Z corner is a sample.
    let first = min(vec2<u32>(local), max(terrain.last, vec2<u32>(1u)) - 1u);
    let cell = min(first / squares, cells - 1u);
    let slot = textureLoad(terrain_table, cell, 0).x;
    var out: TerrainSquare;
    if slot != TERRAIN_NO_PAGE {
        let corner = first - cell * squares;
        out.at = local - vec2<f32>(first);
        out.side = terrain.spacing;
        for (var k = 0u; k < 4u; k++) {
            out.corners[k] = textureLoad(terrain_pages, corner + vec2<u32>(k & 1u, k >> 1u), slot, 0);
        }
    } else {
        let coarse = terrain_draw.sizes.y;
        let size = textureDimensions(terrain_coarse);
        let scaled = local / f32(1u << coarse);
        out.side = terrain.spacing * f32(1u << coarse);
        let low = min(vec2<u32>(scaled), max(size, vec2<u32>(2u)) - 2u);
        out.at = clamp(scaled - vec2<f32>(low), vec2<f32>(0.0), vec2<f32>(1.0));
        for (var k = 0u; k < 4u; k++) {
            out.corners[k] = textureLoad(terrain_coarse, min(low + vec2<u32>(k & 1u, k >> 1u), size - 1u), 0);
        }
    }
    return out;
}

// Whether the ground under world `xz` is a hole: its square's hole bit, which is its −X −Z corner's, as the
// field keys it (`CookedTerrainField::holes`). Exact where the tile's page is resident, as it is wherever the
// finest levels draw; elsewhere the coarse map's square's, set only where every square under it is a hole
// (`TerrainFrame::coarse_texels`), so far ground may miss a small hole but never cuts more than the field.
fn terrain_hole(xz: vec2<f32>) -> bool {
    return (terrain_square(xz).corners[0].w & TERRAIN_HOLE) != 0u;
}

// Layer `layer`'s slot in the arrays (`TerrainDraw::slots`).
fn terrain_slot(layer: u32) -> u32 {
    let four = terrain_draw.slots[layer / 4u];
    return four[layer % 4u];
}

// One over layer `layer`'s tiling, in metres.
fn terrain_tiling(layer: u32) -> f32 {
    let four = terrain_draw.tiling[layer / 4u];
    return four[layer % 4u];
}

// A texel's tint, linear RGB.
fn terrain_tint(texel: vec4<u32>) -> vec3<f32> {
    let srgb = vec3<f32>(vec3<u32>(texel.z & 0xffu, texel.z >> 8u, texel.w & 0xffu)) / 255.0;
    return select(pow((srgb + 0.055) / 1.055, vec3<f32>(2.4)), srgb / 12.92, srgb <= vec3<f32>(0.04045));
}
