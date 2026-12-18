//! The nature zone's far ring (M6 W22): the land past its edge, so no view over it ends in a flat line. Two
//! ranges round the zone's north, west and south, and the sea open to the east with three islands in it, each a
//! heightfield of the generator's own, cut into sectors, drawn in the backdrop (in no cell) with one environment
//! material over a palette of its own, from `lookdev::mountains`' shapes and palette painter.
//!
//! | Range | Past the zone's edge | Heights | What |
//! |---|---|---|---|
//! | `near` | its foot under the edge's hills, ridges from about 250 m to 1 km | ridges 60 to 150 m | Forested ridges, rock on their steeper faces |
//! | `far` | 1.9 to 3.2 km | massifs 280 to 520 m | Pale massifs in the haze, mostly rock |
//! | `isle` | 0.6 to 1.9 km off the coast's edge, in the sea | 20 to 70 m | Three islands, forested and rocky |
//!
//! - **Where:** a range runs round the zone's edge from the north edge's [`EAST_END`] west, down the west edge and
//!   back east along the south edge, a column every so many metres along that edge and each row a distance out
//!   along the line from the zone's middle through the column's point on the edge. Toward the coast both ranges
//!   sink under the sea, so the east stays open to the horizon.
//! - **Its foot meets the edge:** the near range's first rows lie inside the zone under its ground, and at the
//!   edge it stands a metre over the terrain's own height there, so from inside the zone it rises out of the
//!   rim's hills (`land::RIM_RISE`) with no gap under it.
//! - **Sectors:** each range is cut along the edge into sectors of a few columns (the near range also across, into
//!   its foot and its ridges), each a file, a mesh and an instance of its own, so the shadows' cascades and the view
//!   cull it by sector. Neighbours share their seams' vertices bit for bit.
//! - **Phones:** each sector has one coarser level (meshoptimizer, borders locked, so neighbours still meet), which
//!   the mobile cook takes as its top: Mobile-Low draws it, the coarsest there is.
//!
//! Plain `f32` arithmetic, `sqrt` and [`sapphire_math::det`]: the same bytes on every machine.

use glam::{Vec2, Vec3};
use sapphire_math::det;
use sapphire_synthetic_zone::nature as simulation;
use sapphire_synthetic_zone::nature::land;
use serde_json::json;

use crate::gltf_writer::{Geometry, GltfWriter};
use crate::lookdev::mountains::{self, Band, smooth_max};
use crate::samples::noise::{NO_PERIOD, fbm, smoothstep};

/// The ring's folder, in the part's output.
pub const RING_DIR: &str = "ring";
/// Its palette and its material, in the part's output.
pub const PALETTE: &str = "ring/ring.palette.png";
pub const MATERIAL: &str = "ring/ring.material.ron";
/// The glTF material every sector draws with.
pub const SLOT: &str = "Ring";

/// How far east along the north and south edges a range runs, in metres: past it, the coast's sea.
pub const EAST_END: f32 = 900.0;
/// Where along those edges a range starts and ends its sinking into the sea, in metres east.
const SINK_FROM: f32 = 520.0;
/// How far under the sea a sunk range's ground lies, in metres.
const SUNK: f32 = simulation::SEA_HEIGHT - 30.0;
/// Under the plain at a far range's feet, in metres.
const FOOT: f32 = -24.0;

/// A range round the zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub name: &'static str,
    /// From its first row to its last, in metres past the zone's edge (negative inside it).
    pub from: f32,
    pub to: f32,
    /// Columns along the edge, metres apart on it, and how many to a sector.
    pub spacing: f32,
    pub per_sector: u32,
    /// Rows across, and where the near range's rows split into a front sector and a back one (none: one).
    pub rows: u32,
    pub split: Option<u32>,
    /// Its crests' heights, low and high, in metres, and the top of its band in the palette.
    pub crest: (f32, f32),
    pub top: f32,
    pub seed: u32,
}

/// The ranges, nearest first.
pub const RANGES: [Range; 2] = [
    Range {
        name: "near",
        from: -40.0,
        to: 1100.0,
        spacing: 16.0,
        per_sector: 24,
        rows: 30,
        split: Some(12),
        crest: (60.0, 150.0),
        top: 190.0,
        seed: 0x7201,
    },
    Range {
        name: "far",
        from: 1900.0,
        to: 3200.0,
        spacing: 12.0,
        per_sector: 32,
        rows: 22,
        split: None,
        crest: (280.0, 520.0),
        top: 620.0,
        seed: 0x7202,
    },
];

/// An island off the coast: its middle `(x, z)`, its radius and height in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Isle {
    pub at: [f32; 2],
    pub radius: f32,
    pub height: f32,
    pub seed: u32,
}

/// The islands, east of the coast in the open sea.
pub const ISLES: [Isle; 3] = [
    Isle { at: [1820.0, -260.0], radius: 140.0, height: 26.0, seed: 0x7211 },
    Isle { at: [2050.0, 380.0], radius: 230.0, height: 48.0, seed: 0x7212 },
    Isle { at: [2900.0, -620.0], radius: 380.0, height: 72.0, seed: 0x7213 },
];
/// An island's rings and the steps round it.
const ISLE_RINGS: u32 = 10;
const ISLE_AROUND: u32 = 40;

/// The ring's colours, near band first: the near range's forest a deep teal green under the nature day's haze, its
/// rock a warm grey; the far range and its crests a pale sky blue, the nature day's far fog's (blue 1, red about
/// 0.8), as the haze paints them.
fn bands() -> [Band; 2] {
    use mountains::rgb;
    [
        Band {
            forest: rgb(44, 82, 66),
            meadow: rgb(92, 134, 82),
            rock: rgb(124, 126, 122),
            stratum: rgb(98, 102, 106),
            crest: rgb(150, 156, 150),
        },
        Band {
            forest: rgb(96, 124, 146),
            meadow: rgb(118, 144, 160),
            rock: rgb(152, 164, 186),
            stratum: rgb(134, 146, 170),
            crest: rgb(198, 208, 226),
        },
    ]
}

/// The ring's palette: `lookdev::mountains::palette_of` over its two bands.
pub fn palette_png() -> std::io::Result<Vec<u8>> {
    mountains::palette_of(&bands(), 0x7210)
}

/// The edge's length a range runs along, in metres: the north edge from [`EAST_END`] west, the west edge, the
/// south edge back east to it.
fn edge_length() -> f32 {
    let [half_x, half_z] = simulation::HALF_EXTENT;
    2.0 * (EAST_END + half_x) + 2.0 * half_z
}

/// The point on the edge `along` metres from its start, and the way out from the zone's middle through it.
fn on_edge(along: f32) -> (Vec2, Vec2) {
    let [half_x, half_z] = simulation::HALF_EXTENT;
    let north = EAST_END + half_x;
    let point = if along <= north {
        Vec2::new(EAST_END - along, -half_z)
    } else if along <= north + 2.0 * half_z {
        Vec2::new(-half_x, -half_z + (along - north))
    } else {
        Vec2::new(-half_x + (along - north - 2.0 * half_z), half_z)
    };
    (point, point.normalize())
}

impl Range {
    /// Its columns along the edge, a whole number of sectors.
    fn columns(&self) -> u32 {
        let sectors = (edge_length() / self.spacing / self.per_sector as f32).ceil() as u32;
        sectors * self.per_sector
    }

    fn sectors(&self) -> u32 {
        self.columns() / self.per_sector
    }

    /// How far out row `row` lies: closer together near the zone, where the eye is.
    fn out(&self, row: u32) -> f32 {
        let t = row as f32 / self.rows as f32;
        self.from + (self.to - self.from) * t * (0.5 + 0.5 * t)
    }

    /// Column `column`'s point on the edge and its way out: from the integer alone, so neighbouring sectors' shared
    /// columns agree bit for bit.
    fn edge(&self, column: u32) -> (Vec2, Vec2) {
        on_edge(edge_length() * column as f32 / self.columns() as f32)
    }

    /// Its band's index in the palette.
    fn band(&self) -> usize {
        RANGES.iter().position(|range| range.name == self.name).expect("one of RANGES")
    }

    /// The height at `out` metres past the edge point `edge`, whose way out is `way`, in metres.
    fn height(&self, edge: Vec2, way: Vec2, out: f32) -> f32 {
        let p = edge + way * out;
        let (low, high) = self.crest;
        let seed = self.seed;
        // Toward the coast, under the sea.
        let sink = 1.0 - smoothstep(SINK_FROM, EAST_END, edge.x);
        if self.band() == 0 {
            if out <= 0.0 {
                // Inside the zone: under its ground.
                return land::height([p.x, p.y]) - 6.0;
            }
            // Foothills from the edge's height, then a ridge whose crest wanders across the band, by the edge
            // point's noise, so a column's crest is its own.
            let ground = land::height([edge.x, edge.y]);
            let foothills = ground + 1.0 + 26.0 * smoothstep(0.0, 240.0, out);
            let wander = fbm(edge / 700.0, (NO_PERIOD, NO_PERIOD), 2, seed ^ 0x51);
            let crest_at = 360.0 + 220.0 * wander;
            let rise = fbm(edge / 420.0 + Vec2::splat(7.0), (NO_PERIOD, NO_PERIOD), 3, seed ^ 0x52);
            let crest = low + (high - low) * smoothstep(0.2, 0.8, rise);
            let ridge = crest * mountains::bell((out - crest_at) / 300.0);
            let mut height = smooth_max(foothills, ridge, 14.0);
            // Spurs and gullies down its flanks, and its back falling away out of sight.
            let carved = mountains::ridged(p / 180.0, 4, seed ^ 0x55);
            height += 0.3 * crest * smoothstep(40.0, 120.0, height) * (carved - 0.45);
            height = FOOT + (height - FOOT) * (1.0 - smoothstep(850.0, self.to, out));
            // It meets the edge a metre over the terrain there whatever it does past it.
            let foot = ground + 1.0;
            let sunk = SUNK + (height - SUNK) * sink;
            return foot + (sunk - foot) * smoothstep(0.0, 80.0, out);
        }
        // A spine of massifs, peaks along it by the noise, stepped ledges on their upper slopes.
        let depth = self.to - self.from;
        let middle = self.from + depth * (0.45 + 0.15 * fbm(edge / 900.0, (NO_PERIOD, NO_PERIOD), 2, seed));
        let rise = fbm(edge / 520.0, (NO_PERIOD, NO_PERIOD), 3, seed ^ 0x52);
        let crest = low + (high - low) * smoothstep(0.25, 0.75, rise);
        let mut height = crest * mountains::bell((out - middle) / (0.5 * depth));
        let carved = mountains::ridged(p / 320.0, 5, seed ^ 0x55);
        height += 0.25 * crest * smoothstep(0.05, 0.5, height / crest) * (carved - 0.45) * 2.0;
        let ledge = 60.0;
        let steps = height / ledge;
        let stepped = (steps.floor() + smoothstep(0.35, 1.0, steps - steps.floor())) * ledge;
        height += (stepped - height) * 0.5 * smoothstep(0.3, 0.7, height / crest);
        let front = smoothstep(self.from, self.from + 0.2 * depth, out);
        let back = 1.0 - smoothstep(self.to - 0.15 * depth, self.to, out);
        let raised = FOOT + (height - FOOT) * front * back;
        SUNK + (raised - SUNK) * sink
    }

    /// Sector `sector`'s geometries: its foot and its ridges for the near range, one for the far.
    fn sector(&self, sector: u32) -> Vec<Geometry> {
        let first = sector * self.per_sector;
        let bands: Vec<(u32, u32)> = match self.split {
            Some(split) => vec![(0, split), (split, self.rows)],
            None => vec![(0, self.rows)],
        };
        bands.into_iter().map(|(from, to)| self.grid(first, from, to)).collect()
    }

    /// The grid of columns `first` to `first + per_sector` and rows `from` to `to`.
    fn grid(&self, first: u32, from: u32, to: u32) -> Geometry {
        let point = |column: u32, row: u32| {
            let (edge, way) = self.edge(column);
            let out = self.out(row);
            let p = edge + way * out;
            Vec3::new(p.x, self.height(edge, way, out), p.y)
        };
        let mut geometry = Geometry::default();
        for row in from..=to {
            for column in first..=first + self.per_sector {
                let at = point(column, row);
                // The normal from the grid's neighbours, computed past the sector's edge as its neighbour does.
                let left = point(column.saturating_sub(1), row);
                let right = point((column + 1).min(self.columns()), row);
                let (near, far) =
                    (point(column, row.saturating_sub(1)), point(column, (row + 1).min(self.rows)));
                let normal = (far - near).cross(right - left).normalize();
                let normal = if normal.y < 0.0 { -normal } else { normal };
                geometry.positions.push(at.to_array());
                geometry.normals.push(normal.to_array());
                geometry.uvs.push(palette_uv(self.band(), self.top, at, normal, self.seed));
                geometry.colors.push([255; 4]);
            }
        }
        let stride = self.per_sector + 1;
        for row in 0..to - from {
            for column in 0..self.per_sector {
                let corner = |dc: u32, dr: u32| (row + dr) * stride + column + dc;
                let [a, b, c, d] = [corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1)];
                push_quad(&mut geometry, [a, b, c, d]);
            }
        }
        geometry
    }
}

/// A grid's quad `a b / c d` as two triangles, each wound counter-clockwise seen from above.
fn push_quad(geometry: &mut Geometry, [a, b, c, d]: [u32; 4]) {
    for triangle in [[a, b, d], [a, d, c]] {
        let [p, q, r] = triangle.map(|index| Vec3::from(geometry.positions[index as usize]));
        // At an island's centre, the first two corners coincide.
        if p == q {
            continue;
        }
        let turn = (q.x - p.x) * (r.z - p.z) - (q.z - p.z) * (r.x - p.x);
        let [i, j, k] = triangle;
        geometry.indices.extend(if turn < 0.0 { [i, j, k] } else { [i, k, j] });
    }
}

/// Where a vertex reads the palette: U its rockiness (steepness and patches), V its band and its height in it.
fn palette_uv(band: usize, top: f32, at: Vec3, normal: Vec3, seed: u32) -> [f32; 2] {
    let p = Vec2::new(at.x, at.z);
    let steep = 1.0 - normal.y;
    let patches = fbm(p / 160.0, (NO_PERIOD, NO_PERIOD), 3, seed ^ 0x57) - 0.5;
    let rock = 0.9 * smoothstep(0.1, 0.45, steep) + 0.25 * smoothstep(0.75, 1.0, at.y / top) + 0.4 * patches;
    let u = rock.clamp(0.0, 1.0);
    let elevation = (at.y / top).clamp(0.0, 1.0);
    let margin = mountains::BAND_MARGIN;
    let within = margin + (1.0 - 2.0 * margin) * (1.0 - elevation);
    let width = mountains::PALETTE_WIDTH as f32;
    [(u * (width - 1.0) + 0.5) / width, (band as f32 + within) / bands().len() as f32]
}

/// An island's geometry: rings round its middle, its shore under the sea.
fn isle(isle: &Isle) -> Geometry {
    let middle = Vec2::from(isle.at);
    let height = |p: Vec2| {
        let offset = p - middle;
        let lobes = fbm(p / (0.6 * isle.radius), (NO_PERIOD, NO_PERIOD), 2, isle.seed) - 0.5;
        let t = offset.length() / isle.radius * (1.0 + 0.5 * lobes);
        let carved = mountains::ridged(p / 90.0, 3, isle.seed ^ 0x55);
        let shape = mountains::bell(t * 0.9);
        SUNK + (isle.height * (1.0 + 0.3 * (carved - 0.45)) - SUNK) * shape
    };
    let point = |ring: u32, step: u32| {
        let (sin, cos) = det::sin_cos(std::f32::consts::TAU * step as f32 / ISLE_AROUND as f32);
        let p = middle + Vec2::new(cos, sin) * isle.radius * 1.15 * ring as f32 / ISLE_RINGS as f32;
        Vec3::new(p.x, height(p), p.y)
    };
    let mut geometry = Geometry::default();
    for ring in 0..=ISLE_RINGS {
        for step in 0..=ISLE_AROUND {
            let at = point(ring, step % ISLE_AROUND);
            let reach = 8.0;
            let p = Vec2::new(at.x, at.z);
            let dx = height(p + Vec2::new(reach, 0.0)) - height(p - Vec2::new(reach, 0.0));
            let dz = height(p + Vec2::new(0.0, reach)) - height(p - Vec2::new(0.0, reach));
            let normal = Vec3::new(-dx, 2.0 * reach, -dz).normalize();
            geometry.positions.push(at.to_array());
            geometry.normals.push(normal.to_array());
            geometry.uvs.push(palette_uv(0, RANGES[0].top, at, normal, isle.seed));
            geometry.colors.push([255; 4]);
        }
    }
    let stride = ISLE_AROUND + 1;
    for ring in 0..ISLE_RINGS {
        for step in 0..ISLE_AROUND {
            let corner = |ds: u32, dr: u32| (ring + dr) * stride + step + ds;
            push_quad(&mut geometry, [corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1)]);
        }
    }
    geometry
}

/// One piece of the ring: its file in the part's output and its geometry, in the zone's space.
pub(crate) struct Piece {
    pub(crate) path: String,
    pub(crate) geometry: Geometry,
}

/// Every piece of the ring: each range's sectors along the edge (the near range's foot, then its ridges), then the
/// islands.
pub(crate) fn pieces() -> Vec<Piece> {
    let mut pieces = Vec::new();
    for range in &RANGES {
        for sector in 0..range.sectors() {
            for (part, geometry) in range.sector(sector).into_iter().enumerate() {
                let path = format!("{RING_DIR}/{}_{sector:02}_{part}.glb", range.name);
                pieces.push(Piece { path, geometry });
            }
        }
    }
    for (index, island) in ISLES.iter().enumerate() {
        pieces.push(Piece { path: format!("{RING_DIR}/isle_{index}.glb"), geometry: isle(island) });
    }
    pieces
}

/// A piece as a binary glTF, its positions about its bounds' middle, and that middle: where it is placed.
pub(crate) fn glb(geometry: &Geometry) -> (Vec<u8>, [f32; 3]) {
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for &p in &geometry.positions {
        min = min.min(Vec3::from(p));
        max = max.max(Vec3::from(p));
    }
    // A whole metre, so the placed positions are the generated ones to the bit.
    let middle = ((min + max) * 0.5).round();
    let local = Geometry {
        positions: geometry.positions.iter().map(|&p| (Vec3::from(p) - middle).to_array()).collect(),
        ..geometry.clone()
    };
    let mut gltf = GltfWriter::default();
    let material = gltf.add_material(json!({
        "name": SLOT,
        "pbrMetallicRoughness": { "baseColorFactor": [1.0, 1.0, 1.0, 1.0], "metallicFactor": 0.0 },
    }));
    let mesh = gltf.add_mesh(SLOT, &[(&local, Some(material))]);
    let root = gltf.add_node(json!({ "name": SLOT, "mesh": mesh }));
    gltf.add_root(root);
    (gltf.to_glb(), middle.to_array())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lookdev::mountains::{CASTER_REACH, Cascades, FAR_CASCADE, NEAR_CASCADES};

    #[test]
    fn each_island_has_a_single_fan_at_its_centre() {
        for island in &ISLES {
            let geometry = isle(island);
            let triangles = geometry.indices.as_chunks::<3>().0;
            assert_eq!(triangles.len(), ((2 * ISLE_RINGS - 1) * ISLE_AROUND) as usize);
            for triangle in triangles {
                let [a, b, c] = triangle.map(|i| Vec3::from(geometry.positions[i as usize]));
                assert!((b - a).cross(c - a).y > 0.0, "{triangle:?}");
            }
        }
    }

    /// A piece's bounding sphere, as the renderer's caster culling sees it.
    fn sphere(geometry: &Geometry) -> (Vec3, f32) {
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &p in &geometry.positions {
            min = min.min(Vec3::from(p));
            max = max.max(Vec3::from(p));
        }
        ((min + max) * 0.5, (max - min).length() * 0.5)
    }

    /// How far into the zone, from its edge, an eye must stand for `cascades` to hold a caster's sphere: the
    /// cascade's reach from the eye ([`Cascades::may_hold`]) less how far the sphere stands outside the zone's box
    /// (its land up to 40 m). Negative: from nowhere in the zone.
    fn reach_into_zone(cascades: Cascades, (center, radius): (Vec3, f32)) -> f32 {
        let [half_x, half_z] = simulation::HALF_EXTENT;
        let nearest = Vec3::new(
            center.x.clamp(-half_x, half_x),
            center.y.clamp(-20.0, 40.0),
            center.z.clamp(-half_z, half_z),
        );
        let reach = cascades.radius + radius;
        let corner = (2.0 * reach * reach + (reach + CASTER_REACH) * (reach + CASTER_REACH)).sqrt();
        cascades.center + corner - (center - nearest).length()
    }

    /// Each kind of piece reaches the cascades only as far into the zone as its bound says, by this test's
    /// conservative measure (each cascade's box about its sphere, out to the casters' reach), so a sector can't grow
    /// unnoticed; the `nature-land` probe's `--far-land` arms measure what they cost. The near range is the land past
    /// the edge, its foot meeting it, so it can't keep out of the near cascades: up to [`NEAR_REACH`] metres in, past
    /// the zone's middle. The far range would keep out of every cascade but for its corner sectors, which fan through
    /// the corner and grow wide ([`FAR_NEAR_REACH`], [`FAR_REACH`]); the islands all but keep out ([`ISLE_REACH`]).
    /// The cascades' own culling (a sphere against each cascade's, not this box) drops a piece well short of these.
    #[test]
    fn the_rings_sectors_stay_out_of_the_cascades_from_the_zone() {
        // The worst reach into the zone of each kind of piece: the near range's, the far range's and the islands'
        // into the near cascades, and the far range's into the far one.
        let mut worst = [f32::MIN; 4];
        for piece in pieces() {
            let bounds = sphere(&piece.geometry);
            let into = reach_into_zone(NEAR_CASCADES, bounds);
            if piece.path.starts_with(&format!("{RING_DIR}/near_")) {
                worst[0] = worst[0].max(into);
            } else if piece.path.starts_with(&format!("{RING_DIR}/far_")) {
                worst[1] = worst[1].max(into);
                worst[3] = worst[3].max(reach_into_zone(FAR_CASCADE, bounds));
            } else {
                worst[2] = worst[2].max(into);
            }
        }
        let bounds = [NEAR_REACH, FAR_NEAR_REACH, ISLE_REACH, FAR_REACH];
        assert!(
            worst.iter().zip(bounds).all(|(&worst, bound)| worst < bound),
            "the near range, the far range and the islands reach the near cascades {:?} m in, and the far range the \
             far one {} m in, against {bounds:?}",
            &worst[..3],
            worst[3]
        );
    }

    /// How far into the zone from its edge the near range's sectors may reach the near cascades, in metres, by
    /// this test's bound (each cascade's box about its sphere, out to the casters' reach): the worst, a corner's
    /// back sector, measured 933 m.
    const NEAR_REACH: f32 = 960.0;

    /// How far into the zone the far range's sectors may reach the near cascades and the far one, and the islands
    /// the near ones, by the same bound, in metres: the worst measured 250, 499 and 3 m, each a far corner sector's
    /// or the nearest island's.
    const FAR_NEAR_REACH: f32 = 260.0;
    const FAR_REACH: f32 = 520.0;
    const ISLE_REACH: f32 = 10.0;

    /// Neighbouring sectors, and a sector's foot and ridges, share their seams' vertices bit for bit.
    #[test]
    fn neighbouring_sectors_meet_without_a_crack() {
        for range in &RANGES {
            let stride = range.per_sector as usize + 1;
            let sectors: Vec<Vec<Geometry>> =
                (0..range.sectors()).map(|sector| range.sector(sector)).collect();
            for pair in sectors.windows(2) {
                for (left, right) in pair[0].iter().zip(&pair[1]) {
                    let rows = left.positions.len() / stride;
                    for row in 0..rows {
                        let (a, b) = (row * stride + stride - 1, row * stride);
                        assert_eq!(left.positions[a], right.positions[b], "{} row {row}", range.name);
                        assert_eq!(left.normals[a], right.normals[b], "{} row {row}", range.name);
                    }
                }
            }
            if range.split.is_some() {
                for parts in &sectors {
                    let (foot, ridges) = (&parts[0], &parts[1]);
                    let last = foot.positions.len() - stride;
                    assert_eq!(foot.positions[last..], ridges.positions[..stride], "{}", range.name);
                }
            }
        }
    }

    /// Nothing of the ring stands inside the zone over its ground: the near range's foot lies under the terrain
    /// wherever it is inside the zone's edge, and at the edge it stands at most a couple of metres over the
    /// terrain's own height there, so no gap opens between them.
    #[test]
    fn the_ring_stands_outside_the_zone_and_meets_its_edge() {
        let [half_x, half_z] = simulation::HALF_EXTENT;
        for piece in pieces() {
            for &[x, y, z] in &piece.geometry.positions {
                if x.abs() < half_x && z.abs() < half_z {
                    assert!(
                        y < land::height([x, z]),
                        "{} stands at {y} m inside the zone at ({x}, {z})",
                        piece.path
                    );
                }
            }
        }
        let near = &RANGES[0];
        let edge_row = (0..=near.rows).find(|&row| near.out(row) >= 0.0).unwrap();
        for column in 0..near.columns() {
            let (edge, way) = near.edge(column);
            let out = near.out(edge_row);
            let ground = land::height([edge.x, edge.y]);
            let first = near.height(edge, way, out);
            let p = edge + way * out;
            assert!(out < 20.0, "the edge's row is {out} m out");
            assert!(first > ground - 0.5 && first < ground + 6.0, "({}, {}) {first} over {ground}", p.x, p.y);
        }
    }

    /// The ranges rise from near to far, the far's crests at 2 to 3 km, and the whole ring stays well inside the
    /// town's mountains' triangles.
    #[test]
    fn the_ring_rises_from_near_to_far_within_its_budget() {
        let mut tops = [f32::MIN; 2];
        let mut triangles = 0;
        for piece in pieces() {
            triangles += piece.geometry.indices.len() / 3;
            for (index, range) in RANGES.iter().enumerate() {
                if piece.path.starts_with(&format!("{RING_DIR}/{}_", range.name)) {
                    for p in &piece.geometry.positions {
                        tops[index] = tops[index].max(p[1]);
                    }
                }
            }
        }
        assert!(tops[0] > 50.0 && tops[0] < RANGES[0].top, "{tops:?}");
        assert!(tops[1] > 250.0 && tops[1] < RANGES[1].top, "{tops:?}");
        assert!((20_000..80_000).contains(&triangles), "{triangles} triangles");
    }
}
