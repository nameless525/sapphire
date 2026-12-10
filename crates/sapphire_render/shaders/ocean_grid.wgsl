// The sea's ring grid (M6 H1b; `sapphire_render::water`'s grid, whose docs have the design): where a vertex of a
// ring stands and how far the waves move it, from its index in the ring alone, with no vertex buffer. It follows
// waves.wgsl in the water program and reads only what it's handed, so a compute pass can run it as the vertex
// stage (`vs_ocean`, water.wgsl) does.
//
// - **A ring** is `cells` × `cells` squares of its side (`ring.z`) from its −X −Z corner (`ring.xy`): vertex `index`
//   is the lattice point (index mod (cells + 1), index div (cells + 1)). The corner is a whole number of twice the
//   side, so every vertex stands on the ring's own lattice in the world and a moving camera moves no crest across
//   the grid. Past those, `4 cells` more are the horizon skirt's far points, one for each vertex round the ring's
//   border clockwise from its −X −Z corner, pushed out from its middle to `OCEAN_HORIZON` metres, at rest.
// - **No crack and no pinhole:** where a ring's outer edge meets the next ring's, whose squares are twice the side
//   (`ring.w` 1), each of the edge's in-between vertices stands on its neighbour before it, rest point and move, so
//   the edge has the coarser ring's vertices alone: the two rings share every edge's ends, bit for bit (both sides
//   sum the same waves at the same rest points, which are exact), and the rasterizer leaves no pixel between them,
//   as it can at a T-junction. A triangle on a collapsed vertex folds to a line of repeated points or stretches
//   over the square before it; the +X +Z corner's square, whose two odd vertices both stand away from the corner,
//   is cut on its other diagonal (`water::grid`), so no triangle is left a sliver of three points on a line.
// - **Each wave fades out with distance** from the eye, in its own wavelengths: whole up to `cells / 16` of them,
//   where the rings' squares are a quarter of it at most, and gone at twice that, where they reach half of it, so
//   no ring aliases a wave it can't hold. Inside the fade the grid sums the twin's waves as they are.
// - **At the coast** (M6 H2): the water program adds the breakers and the swash (`waves.wgsl`'s `shore_moved`) at
//   each vertex's rest point, each breaker's own wave fading with distance in its own wavelength, shallow water's
//   (`ocean_shore_keep`), as the sea's waves do; the sea's waves give way to it whole at any distance, so the open
//   swell stops at the waterline however far off it lies.

// How far the skirt runs from the rings' middle, metres: the sea's horizon, under a pixel below the sky's from any
// height a camera stands at over it.
const OCEAN_HORIZON: f32 = 50000.0;

// A grid vertex: where it lies at rest (world X and Z) and how far the waves move it.
struct OceanPoint {
    rest: vec2<f32>,
    moved: vec3<f32>,
}

// `waves` with each wave's shape scaled by how much of it the grid holds `reach` metres from the eye: all of it to
// `fade` wavelengths, none past twice that.
fn ocean_faded(waves: Waves, reach: f32, fade: f32) -> Waves {
    var faded = waves;
    for (var i = 0u; i < WAVES_MAX; i++) {
        let lengths = reach * faded.travel[i].z;
        faded.shape[i] *= 1.0 - smoothstep(fade, 2.0 * fade, lengths);
    }
    return faded;
}

// How far the waves move the grid's point at rest at `rest`: the first `count` of `waves`, faded by its distance
// from `eye`.
fn ocean_moved(waves: Waves, count: u32, rest: vec2<f32>, eye: vec2<f32>, fade: f32, time: f32) -> vec3<f32> {
    let faded = ocean_faded(waves, length(rest - eye), fade);
    return waves_displacement(faded, count, rest, time);
}

// Vertex `index` of the ring `ring` (xy its −X −Z corner, z its squares' side, w 1 where its outer edge meets a
// coarser ring) of `cells` squares a side, summing the first `count` of `waves` seen from `eye` at `time`.
fn ocean_point(
    index: u32,
    ring: vec4<f32>,
    cells: u32,
    waves: Waves,
    count: u32,
    eye: vec2<f32>,
    time: f32,
) -> OceanPoint {
    let side = cells + 1u;
    let step = ring.z;
    let half = 0.5 * f32(cells);
    var point: OceanPoint;
    if index >= side * side {
        // A skirt's far point: its border vertex pushed out from the middle, the square's corners to its corners.
        let t = index - side * side;
        let along = t % cells;
        var at: vec2<u32>;
        switch t / cells {
            case 0u: {
                at = vec2<u32>(along, 0u);
            }
            case 1u: {
                at = vec2<u32>(cells, along);
            }
            case 2u: {
                at = vec2<u32>(cells - along, cells);
            }
            default: {
                at = vec2<u32>(0u, cells - along);
            }
        }
        let middle = ring.xy + vec2<f32>(half * step);
        point.rest = middle + (vec2<f32>(at) - half) * (OCEAN_HORIZON / half);
        point.moved = vec3<f32>(0.0);
        return point;
    }
    let at = vec2<u32>(index % side, index / side);
    point.rest = ring.xy + vec2<f32>(at) * step;
    let fade = f32(cells) / 16.0;
    // An odd vertex of an edge a coarser ring meets: on its neighbour before it along that edge.
    var across = vec2<f32>(0.0);
    if ring.w > 0.5 {
        if (at.x == 0u || at.x == cells) && (at.y & 1u) == 1u {
            across = vec2<f32>(0.0, step);
        } else if (at.y == 0u || at.y == cells) && (at.x & 1u) == 1u {
            across = vec2<f32>(step, 0.0);
        }
    }
    point.rest -= across;
    point.moved = ocean_moved(waves, count, point.rest, eye, fade, time);
    return point;
}

// How much of a breaker the grid holds `reach` metres from the eye (M6 H2), where the coast's map reads `info`: all
// of it to `fade` of its own wavelengths there (shallow water's, `√(g d)` a period), none past twice that, as the
// sea's waves fade.
fn ocean_shore_keep(info: ShoreInfo, train: vec2<f32>, reach: f32, fade: f32) -> f32 {
    let wavelength = sqrt(SHORE_GRAVITY * max(info.depth, SHORE_SHALLOWEST)) * WAVES_PERIOD / max(train.y, 1.0);
    return 1.0 - smoothstep(fade, 2.0 * fade, reach / wavelength);
}
