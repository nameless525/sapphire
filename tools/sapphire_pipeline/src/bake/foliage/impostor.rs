//! A tree's impostor atlas (M6 W16): the far layer's picture of a tree kind, baked from its LOD0 by the
//! cooker's ray caster (`probes::bvh`), not a rasterizer.
//!
//! - **Views:** [`VIEWS`] × [`VIEWS`] directions over the upper hemisphere, laid out hemi-octahedrally
//!   (Cigolle et al., "A Survey of Efficient Representations for Independent Unit Vectors", 2014, with +Y
//!   up): view `(i, j)` is the direction [`view_direction`] decodes at its cell's centre, and the atlas's
//!   cell `(i, j)` (column, row) holds the tree seen from there, orthographically, along `-direction`.
//! - **The frame:** every view looks at the sphere around the mesh's bounds ([`Frame`], the renderer's
//!   `Sphere::around` of the same box), its cell spanning the sphere's diameter, so the field's card is
//!   that sphere's square, whatever the view. Its screen axes are [`view_basis`]'s: right is level, up
//!   follows.
//! - **Two maps a view:** the albedo with coverage (the leaves' base colour × their map × the colour
//!   gradient at the hit, alpha 1 where a ray hit and 0 where it passed), and the surface: the hit's
//!   volume normal in object space, octahedrally packed into red and green, its occlusion (vertex AO ×
//!   the canopy's) in blue, and its depth in alpha, 0.5 on the frame's centre plane, 1 at the sphere's
//!   near side. A ray passes where a card is cut out, as the renderer's alpha test cuts it.
//! - **Edges:** a texel no ray hit takes its hit neighbours' colour and surface over [`DILATE`] steps
//!   (its coverage stays 0), so the maps' filtering and mips don't darken a crown's rim.
//! - **Levels (M6 W16d, [`levels`]):** each view's cell is filtered alone (`texture::mips::chain_within`), so no
//!   level mixes a view with its neighbours, though a cell's side (170 texels at 2048) halves to no whole number
//!   from the second level on; and the albedo's coverage is kept, a cell's alpha at each level scaled so as many
//!   of its texels pass [`COVERAGE_CUTOFF`] as at its base, so a far crown doesn't thin as its levels average its
//!   leaves with the gaps between them. The renderer holds its sampler to the last level whose cell is at least 8
//!   texels (`foliage_field::FieldImpostor::held_level`), past which a cell no longer holds a tree.
//!
//! One ray a texel, through its centre. Every step is `+ − × ÷ sqrt` in a fixed order on `f32`, and the
//! ray caster's hits are the same on every target, so an atlas is the same bytes on every machine.
//! Workers cast and dilate one view at a time, sharing only the completed maps.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use glam::{Vec2, Vec3, Vec4};

use crate::probes::bake::BakeError;
use crate::probes::bvh::{Bvh, Hit};
use crate::texture::mips::{self, Level, MipFilter};

/// Views a side: 12 × 12 over the hemisphere.
pub const VIEWS: u32 = 12;

/// Steps of dilation into the texels no ray hit.
pub const DILATE: u32 = 4;

/// Coverage under this is cut out: `foliage.wgsl`'s `IMPOSTOR_CUTOFF`.
pub const COVERAGE_CUTOFF: f32 = 0.5;

/// Halvings of a coverage scale's search: within 2⁻²⁰ of its range.
const COVERAGE_STEPS: u32 = 20;

/// One triangle of the mesh in object space, counter-clockwise from the side it faces, with its corners'
/// volume normals, texture coordinates, vertex AO and gradient coordinate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorTriangle {
    pub positions: [Vec3; 3],
    pub normals: [Vec3; 3],
    pub uvs: [Vec2; 3],
    /// x: vertex AO (its colour's red); y: the gradient coordinate (`FoliageVertex::gradient`).
    pub shape: [Vec2; 3],
    /// Index into [`ImpostorScene::materials`].
    pub material: u32,
}

/// A foliage material as the atlas sees it: what `foliage.wgsl`'s albedo and occlusion read.
#[derive(Clone, Debug, PartialEq)]
pub struct ImpostorMaterial {
    /// Linear RGBA, as authored.
    pub base_color: Vec4,
    /// The colour gradient's root (rgb) and canopy occlusion (a), and its tip.
    pub gradient_root: Vec4,
    pub gradient_tip: Vec3,
    /// Its base colour map, if any: linear RGB and alpha, read at the nearest texel, repeating.
    pub map: Option<ImpostorMap>,
    /// Coverage under this is cut out; 0 is opaque.
    pub alpha_cutoff: f32,
}

/// A base colour map's texels: linear RGB and alpha, row by row from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct ImpostorMap {
    pub width: u32,
    pub height: u32,
    /// Slots that sample the same map share one allocation throughout the cast.
    pub texels: Arc<[[f32; 4]]>,
}

impl ImpostorMap {
    /// The texel nearest `uv`, repeating.
    fn at(&self, uv: Vec2) -> Vec4 {
        let texel = |coordinate: f32, size: u32| {
            (((coordinate - coordinate.floor()) * size as f32) as u32).min(size.saturating_sub(1))
        };
        let (x, y) = (texel(uv.x, self.width), texel(uv.y, self.height));
        self.texels.get((y * self.width + x) as usize).map_or(Vec4::ONE, |&texel| Vec4::from(texel))
    }
}

/// What an atlas is baked from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImpostorScene {
    pub triangles: Vec<ImpostorTriangle>,
    pub materials: Vec<ImpostorMaterial>,
}

/// The sphere every view frames: around the mesh's bounds, as the renderer's `Sphere::around` makes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub center: Vec3,
    pub radius: f32,
}

impl Frame {
    /// The sphere around the box `min`..`max`.
    pub fn around(min: Vec3, max: Vec3) -> Self {
        let half = (max - min) * 0.5;
        Self { center: (min + max) * 0.5, radius: half.dot(half).sqrt() }
    }
}

/// A baked atlas: `size` × `size` texels of each map, row by row from the top, linear.
#[derive(Clone, Debug, PartialEq)]
pub struct Atlas {
    pub size: u32,
    pub albedo: Vec<[f32; 4]>,
    pub surface: Vec<[f32; 4]>,
}

/// Texels a view's cell spans in an atlas of `size`: the largest whole share, the atlas's last few
/// texels unused.
pub fn cell_size(size: u32) -> u32 {
    size / VIEWS
}

/// The direction (toward the viewer) the hemi-octahedral point `p` in `[-1, 1]²` decodes to.
pub fn hemi_octahedral(p: Vec2) -> Vec3 {
    let (x, z) = ((p.x + p.y) * 0.5, (p.x - p.y) * 0.5);
    let direction = Vec3::new(x, 1.0 - x.abs() - z.abs(), z);
    direction / direction.dot(direction).sqrt()
}

/// View `(i, j)`'s direction: its cell's centre, decoded.
pub fn view_direction(i: u32, j: u32) -> Vec3 {
    let at = |index: u32| (index as f32 + 0.5) / VIEWS as f32 * 2.0 - 1.0;
    hemi_octahedral(Vec2::new(at(i), at(j)))
}

/// A view along `-direction`'s screen axes: right, level (`+Y × direction`), and up.
pub fn view_basis(direction: Vec3) -> (Vec3, Vec3) {
    let level = (direction.x * direction.x + direction.z * direction.z).sqrt();
    let right =
        if level < 1e-4 { Vec3::X } else { Vec3::new(direction.z / level, 0.0, -direction.x / level) };
    (right, direction.cross(right))
}

/// `n` (unit) packed octahedrally into `[0, 1]²`, folded over its −Z half.
pub fn octahedral(n: Vec3) -> Vec2 {
    let p = Vec2::new(n.x, n.y) / (n.x.abs() + n.y.abs() + n.z.abs());
    let p =
        if n.z < 0.0 { Vec2::new((1.0 - p.y.abs()) * sign(p.x), (1.0 - p.x.abs()) * sign(p.y)) } else { p };
    p * 0.5 + Vec2::splat(0.5)
}

/// Unfold the packed normal as `foliage.wgsl` does. The four corners all represent −Z,
/// so averaging coordinates across the fold could give its opposite.
fn surface_normal([r, g, _, _]: [f32; 4]) -> Vec3 {
    let (x, y) = (r * 2.0 - 1.0, g * 2.0 - 1.0);
    let z = 1.0 - x.abs() - y.abs();
    let n = if z < 0.0 {
        Vec3::new((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y), z)
    } else {
        Vec3::new(x, y, z)
    };
    n / n.dot(n).sqrt()
}

fn sign(value: f32) -> f32 {
    if value < 0.0 { -1.0 } else { 1.0 }
}

/// What a ray from `origin` toward the tree meets, or `None` where it passes every covered point.
fn cast(bvh: &Bvh, scene: &ImpostorScene, origin: Vec3, direction: Vec3, r: f32) -> Option<Texel> {
    let accept = |hit: &Hit| {
        let triangle = &scene.triangles[hit.triangle as usize];
        let material = &scene.materials[triangle.material as usize];
        material.alpha_cutoff <= 0.0 || coverage(triangle, material, hit) >= material.alpha_cutoff
    };
    let hit = bvh.closest(origin, -direction, 4.0 * r, &accept)?;
    let triangle = &scene.triangles[hit.triangle as usize];
    let material = &scene.materials[triangle.material as usize];
    let w = [1.0 - hit.u - hit.v, hit.u, hit.v];
    let blend3 = |corners: [Vec3; 3]| corners[0] * w[0] + corners[1] * w[1] + corners[2] * w[2];
    let blend2 = |corners: [Vec2; 3]| corners[0] * w[0] + corners[1] * w[1] + corners[2] * w[2];
    let uv = blend2(triangle.uvs);
    let shape = blend2(triangle.shape);
    let map = material.map.as_ref().map_or(Vec4::ONE, |map| map.at(uv));
    let gradient = shape.y.clamp(0.0, 1.0);
    let root = material.gradient_root;
    let tint = root.truncate() + (material.gradient_tip - root.truncate()) * gradient;
    let albedo = material.base_color.truncate() * map.truncate() * tint;
    let normal = blend3(triangle.normals);
    let length = normal.dot(normal).sqrt();
    let normal = if length > 0.0 { normal / length } else { direction };
    // The canopy's occlusion as `foliage.wgsl` takes it: `mix(1 - root.a, 1, gradient)`, times vertex AO.
    let occlusion = shape.x.clamp(0.0, 1.0) * (1.0 - root.w + root.w * gradient);
    let depth = (0.5 + (2.0 * r - hit.t) / (2.0 * r)).clamp(0.0, 1.0);
    let packed = octahedral(normal);
    Some(Texel {
        albedo: [albedo.x, albedo.y, albedo.z, 1.0],
        surface: [packed.x, packed.y, occlusion, depth],
    })
}

/// A cut-out material's coverage at `hit`.
fn coverage(triangle: &ImpostorTriangle, material: &ImpostorMaterial, hit: &Hit) -> f32 {
    let w0 = 1.0 - hit.u - hit.v;
    let uv = triangle.uvs[0] * w0 + triangle.uvs[1] * hit.u + triangle.uvs[2] * hit.v;
    let map = material.map.as_ref().map_or(1.0, |map| map.at(uv).w);
    material.base_color.w * map
}

/// One texel of both maps.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Texel {
    albedo: [f32; 4],
    surface: [f32; 4],
}

/// What a texel no ray hit holds before dilation: no colour, no coverage, the normal toward +Z and the
/// centre plane's depth.
const MISS: Texel = Texel { albedo: [0.0; 4], surface: [0.5, 0.5, 1.0, 0.5] };

/// Bakes `scene`'s atlas of `size` texels a side, framing `frame` (see the [module docs](self)).
/// Refuses an atlas too small to hold every view or too large for the source texture budget.
pub fn bake(scene: &ImpostorScene, frame: Frame, size: u32) -> Result<Atlas, BakeError> {
    if size < VIEWS {
        return Err(BakeError::Settings("an impostor atlas needs at least one texel per view"));
    }
    if !crate::import::image::SOURCE_BUDGET.fits(size, size) {
        return Err(BakeError::Settings("impostor atlas exceeds the source texture budget"));
    }
    if scene.triangles.iter().any(|triangle| triangle.material as usize >= scene.materials.len()) {
        return Err(BakeError::Settings("an impostor triangle names a missing material"));
    }
    if scene.materials.iter().filter_map(|material| material.map.as_ref()).any(|map| {
        map.width == 0
            || map.height == 0
            || map.width.checked_mul(map.height).map(|n| n as usize) != Some(map.texels.len())
    }) {
        return Err(BakeError::Settings("impostor material map dimensions do not match its texels"));
    }
    let corners = scene.triangles.iter().map(|triangle| triangle.positions).collect();
    let bvh = Bvh::new(corners);
    let cell = cell_size(size) as usize;
    let texels = (size * size) as usize;
    // Only view cells are written. Any remainder at the right and bottom stays clear.
    let atlas =
        Mutex::new(Atlas { size, albedo: vec![MISS.albedo; texels], surface: vec![MISS.surface; texels] });
    let next = AtomicU32::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(16);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut hits = vec![None; cell * cell];
                loop {
                    let view = next.fetch_add(1, Ordering::Relaxed);
                    if view >= VIEWS * VIEWS {
                        break;
                    }
                    let (i, j) = (view % VIEWS, view / VIEWS);
                    cast_view(&bvh, scene, frame, view_direction(i, j), cell, &mut hits);
                    dilate(&mut hits, cell);

                    // Lock only for the copy. Each cell has exactly one writer.
                    let mut atlas = atlas.lock().expect("copying a view");
                    for (y, row) in hits.chunks_exact(cell).enumerate() {
                        let start = (j as usize * cell + y) * size as usize + i as usize * cell;
                        for (x, hit) in row.iter().enumerate() {
                            let texel = hit.unwrap_or(MISS);
                            atlas.albedo[start + x] = texel.albedo;
                            atlas.surface[start + x] = texel.surface;
                        }
                    }
                }
            });
        }
    });
    Ok(atlas.into_inner().expect("copying a view"))
}

/// Cast through a view's texel centres in `[-1, 1]²` (right, up) of `frame`.
fn cast_view(
    bvh: &Bvh,
    scene: &ImpostorScene,
    frame: Frame,
    direction: Vec3,
    cell: usize,
    hits: &mut [Option<Texel>],
) {
    let (right, up) = view_basis(direction);
    let r = frame.radius;
    let center = frame.center + direction * (2.0 * r);
    for (y, row) in hits.chunks_exact_mut(cell).enumerate() {
        let t = 1.0 - (y as f32 + 0.5) / cell as f32 * 2.0;
        for (x, texel) in row.iter_mut().enumerate() {
            let s = (x as f32 + 0.5) / cell as f32 * 2.0 - 1.0;
            let origin = center + right * (s * r) + up * (t * r);
            *texel = cast(bvh, scene, origin, direction, r);
        }
    }
}

/// Renormalize after averaging, using +Z for exact or near cancellation as in other normal maps.
fn pack_surface(normal: Vec3, occlusion: f32, depth: f32) -> [f32; 4] {
    let packed = octahedral(Vec3::from(mips::normalize(normal.to_array())));
    [packed.x, packed.y, occlusion, depth]
}

/// One cell's misses take their neighbours' mean colour and surface, with coverage zero.
/// Defer writes to the end of the step so every neighbour is from the previous step.
fn dilate(hits: &mut [Option<Texel>], cell: usize) {
    let mut pending = Vec::new();
    for _ in 0..DILATE {
        for y in 0..cell {
            for x in 0..cell {
                let index = y * cell + x;
                if hits[index].is_some() {
                    continue;
                }
                let (mut albedo, mut normal) = (Vec3::ZERO, Vec3::ZERO);
                let (mut occlusion, mut depth, mut count) = (0.0, 0.0, 0u32);
                // Same row-major order at the edges. The centre itself is a miss.
                for ny in y.saturating_sub(1)..(y + 2).min(cell) {
                    let row = &hits[ny * cell + x.saturating_sub(1)..ny * cell + (x + 2).min(cell)];
                    for texel in row.iter().flatten() {
                        albedo += Vec3::from_slice(&texel.albedo);
                        normal += surface_normal(texel.surface);
                        occlusion += texel.surface[2];
                        depth += texel.surface[3];
                        count += 1;
                    }
                }
                if count > 0 {
                    let n = count as f32;
                    pending.push((
                        index,
                        Texel {
                            albedo: (albedo / n).extend(0.0).to_array(),
                            surface: pack_surface(normal / n, occlusion / n, depth / n),
                        },
                    ));
                }
            }
        }
        if pending.is_empty() {
            break;
        }
        for (index, texel) in pending.drain(..) {
            hits[index] = Some(texel);
        }
    }
}

/// A map's `count` levels from its base `level0` (see the [module docs](self)), each view's cell alone.
/// The albedo keeps each cell's coverage. The surface (`Data`) filters its normals as vectors
/// and its occlusion and depth as independent channels. The same bits on
/// every machine: `f64` sums in a fixed order, and `f32` products and halvings.
pub fn levels(level0: Level, filter: MipFilter, count: u32, coverage: bool) -> Vec<Level> {
    let size = level0.width;
    let edges = cell_edges(size);
    if !coverage && filter == MipFilter::Data && count > 1 {
        let expanded: Vec<_> = level0
            .pixels
            .iter()
            .map(|&pixel| {
                let normal = surface_normal(pixel);
                [normal.x, normal.y, normal.z, pixel[2], pixel[3]]
            })
            .collect();
        let mut levels = mips::smaller_within(&level0, count, &edges, &expanded, |pixels| {
            pixels
                .into_iter()
                .map(|[x, y, z, ao, depth]| pack_surface(Vec3::new(x, y, z), ao, depth))
                .collect()
        });
        levels.insert(0, level0);
        return levels;
    }
    let mut levels = mips::chain_within(level0, filter, count, &edges);
    if coverage && levels.len() > 1 {
        let (base, smaller) = levels.split_first_mut().expect("level 0");
        let base_tiles = tiles(size, size, &edges);
        let mut passed = vec![0u64; (VIEWS * VIEWS) as usize];
        for (index, texel) in base.pixels.iter().enumerate() {
            let (x, y) = (index % size as usize, index / size as usize);
            if let Some(cell) = cell_of(&base_tiles, x, y)
                && texel[3] >= COVERAGE_CUTOFF
            {
                passed[cell] += 1;
            }
        }
        let cell = u64::from(cell_size(size));
        let shares: Vec<f64> = passed.iter().map(|&count| count as f64 / (cell * cell) as f64).collect();
        for level in smaller {
            keep_coverage(level, size, &edges, &shares);
        }
    }
    levels
}

/// The cells' borders along a side of an atlas of `size`: a cell's side apart from 0, then the unused texels
/// past the last cell, if any, as a tile of their own.
fn cell_edges(size: u32) -> Vec<u32> {
    let cell = cell_size(size);
    let mut edges: Vec<u32> = (0..=VIEWS).map(|index| index * cell).collect();
    if *edges.last().expect("cells") < size {
        edges.push(size);
    }
    edges
}

/// Each texel of a side of a level `width` wide, of an atlas of `size`: its tile of `edges`.
fn tiles(size: u32, width: u32, edges: &[u32]) -> Vec<usize> {
    (0..width as usize).map(|k| mips::tile_of(k, size as usize, width as usize, edges)).collect()
}

/// The view's cell a texel `(x, y)` of a level whose sides' tiles are `tiles` is in, by index (row by row), or
/// `None` past the cells.
fn cell_of(tiles: &[usize], x: usize, y: usize) -> Option<usize> {
    let views = VIEWS as usize;
    (tiles[x] < views && tiles[y] < views).then(|| tiles[y] * views + tiles[x])
}

/// Scales each cell's alpha in `level` of an atlas of `size`, so the share of its texels at or over
/// [`COVERAGE_CUTOFF`] is as near its base's as a scale makes it, `shares` by cell: of the least scale that
/// reaches it and the greatest that falls short, found by halving their range, the nearer (texels of one alpha
/// pass together), or the most where none reaches it (a level with too few texels in the cell).
fn keep_coverage(level: &mut Level, size: u32, edges: &[u32], shares: &[f64]) {
    let side = tiles(size, level.width, edges);
    let width = level.width as usize;
    let mut cells: Vec<Vec<usize>> = vec![Vec::new(); shares.len()];
    for index in 0..level.pixels.len() {
        if let Some(cell) = cell_of(&side, index % width, index / width) {
            cells[cell].push(index);
        }
    }
    for (texels, &share) in cells.iter().zip(shares) {
        if texels.is_empty() {
            continue;
        }
        let alphas: Vec<f32> = texels.iter().map(|&index| level.pixels[index][3]).collect();
        let wanted = (share * texels.len() as f64).round() as usize;
        let passing =
            |scale: f32| alphas.iter().filter(|&&alpha| (alpha * scale).min(1.0) >= COVERAGE_CUTOFF).count();
        // Past this every alpha over 0 passes.
        let least = alphas.iter().copied().filter(|&alpha| alpha > 0.0).fold(f32::INFINITY, f32::min);
        let most = if least.is_finite() { COVERAGE_CUTOFF / least } else { 1.0 };
        let scale = if passing(most) <= wanted {
            most
        } else {
            let (mut low, mut high) = (0.0f32, most);
            for _ in 0..COVERAGE_STEPS {
                let middle = (low + high) * 0.5;
                if passing(middle) >= wanted { high = middle } else { low = middle }
            }
            if passing(high) - wanted <= wanted - passing(low) { high } else { low }
        };
        for &index in texels {
            let alpha = &mut level.pixels[index][3];
            *alpha = (*alpha * scale).min(1.0);
        }
    }
}

#[cfg(test)]
mod tests;
