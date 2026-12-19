//! A species' leaf atlas, painted in brush strokes: see the [tree module's docs](super).
//!
//! The atlas is a grid of cells ([`cells`]), each a variant of the species' sprig. A stroke is a brush's
//! mark along a line: a width that follows its brush's profile from its start to its end, an edge that
//! wobbles a little as a loaded brush's does, and an edge a texel and a half soft. Strokes paint flat
//! colours over one another, in order, in linear light; the leaves' strokes lay down coverage, and the
//! lighter strokes on their lit sides paint only inside them. Every texel is the same on every machine:
//! integer hashes, the four operations, `sqrt` and `sapphire_math::det`.

use std::f32::consts::{PI, TAU};
use std::io;

use glam::{Vec2, Vec3};
use sapphire_math::det;

use super::mesh::STRAND_ASPECT;
use super::{Brush, TreeSpecies, color};
use crate::color::{linear_to_srgb, unorm8};
use crate::samples::noise::{NO_PERIOD, Rng, smoothstep, value_noise};

/// The light falls on the sprig from the top left: the lighter stroke on each leaf sits on this side.
pub(super) const LIGHT: Vec2 = Vec2::new(-0.6, -0.8);

/// The atlas's columns and rows for `brush`: a willow's strands are cells [`STRAND_ASPECT`] times as tall as
/// they are wide, side by side, so every atlas is square.
pub fn cells(brush: Brush) -> (u32, u32) {
    match brush {
        Brush::Strand => (4, 1),
        Brush::Broad | Brush::Petal | Brush::Needle => (2, 2),
    }
}

/// How a stroke's half width runs from its start (0) to its end (1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Profile {
    /// Widest a third of the way out, pointed at its tip.
    Leaf,
    /// Round at both ends: a petal, a dab.
    Petal,
    /// Blunt at its base, tapering to a point.
    Needle,
    /// Even, thinning a little toward its end: a stem.
    Stem,
}

impl Profile {
    pub(super) fn width(self, t: f32) -> f32 {
        match self {
            Self::Leaf => det::sin(PI * det::pow(t, 0.7)),
            Self::Petal => det::sin(PI * t).max(0.0).sqrt(),
            Self::Needle => det::pow(1.0 - t, 0.6) * (t * 8.0).min(1.0),
            Self::Stem => 1.0 - 0.5 * t,
        }
    }
}

/// One mark of the brush, in a cell's units (its width is 1, Y down).
#[derive(Clone, Copy, Debug)]
pub(super) struct Stroke {
    start: Vec2,
    /// Unit length.
    direction: Vec2,
    length: f32,
    width: f32,
    profile: Profile,
    /// The edge's wobble, a share of the half width, and its noise's seed.
    wobble: f32,
    seed: u32,
}

impl Stroke {
    pub(super) fn new(
        start: Vec2,
        direction: Vec2,
        length: f32,
        width: f32,
        profile: Profile,
        seed: u32,
    ) -> Self {
        Self { start, direction: direction.normalize(), length, width, profile, wobble: 0.18, seed }
    }

    /// A narrower stroke on this one's lit side, over `span` of its length from `from`: its lighter tone.
    pub(super) fn lit_side(&self, from: f32, span: f32, width: f32) -> Self {
        let across = Vec2::new(-self.direction.y, self.direction.x);
        let side = if across.dot(LIGHT) >= 0.0 { across } else { -across };
        Self {
            start: self.start + self.direction * (from * self.length) + side * (self.width * 0.16),
            length: self.length * span,
            width: self.width * width,
            seed: self.seed ^ 0x5a5a,
            ..*self
        }
    }

    /// A thin stroke along this one's lit edge (M6 G11): the light rim that cuts a leaf or a clump out from what
    /// lies behind it.
    pub(super) fn rim(&self) -> Self {
        let across = Vec2::new(-self.direction.y, self.direction.x);
        let side = if across.dot(LIGHT) >= 0.0 { across } else { -across };
        Self {
            start: self.start + self.direction * (0.08 * self.length) + side * (self.width * 0.34),
            length: self.length * 0.8,
            width: self.width * 0.34,
            seed: self.seed ^ 0x5a5a,
            ..*self
        }
    }

    /// How much of the point `p` this stroke covers, 0 to 1, a texel `texel` wide.
    fn coverage(&self, p: Vec2, texel: f32) -> f32 {
        let offset = p - self.start;
        let along = offset.dot(self.direction);
        let t = along / self.length;
        if !(0.0..=1.0).contains(&t) {
            return 0.0;
        }
        let across = offset.perp_dot(self.direction).abs();
        // Every profile peaks at 1. The bounds allow twice the wobble, and a
        // full texel here covers the 0.75-texel fringe before computing noise.
        if across > self.width * (0.5 + self.wobble) + texel {
            return 0.0;
        }
        self.soft_edge(t, across, texel)
    }

    fn soft_edge(&self, t: f32, across: f32, texel: f32) -> f32 {
        let wobble = 1.0
            + self.wobble
                * (value_noise(Vec2::new(t * 5.0, 0.5), (NO_PERIOD, NO_PERIOD), self.seed) - 0.5)
                * 2.0;
        let half = 0.5 * self.width * self.profile.width(t) * wobble;
        smoothstep(-0.75 * texel, 0.75 * texel, half - across)
    }

    /// Its bounds, in the cell's units: `(min, max)`.
    fn bounds(&self) -> (Vec2, Vec2) {
        let end = self.start + self.direction * self.length;
        let pad = Vec2::splat(self.width * (0.5 + self.wobble) + 0.02);
        (self.start.min(end) - pad, self.start.max(end) + pad)
    }
}

/// A cell being painted: linear colour and coverage, a texel a cell's `1 / width` wide.
pub(super) struct Cell {
    width: u32,
    height: u32,
    /// Absent when cutting cards, which only needs the strokes' coverage.
    color: Option<Vec<Vec3>>,
    coverage: Vec<f32>,
}

impl Cell {
    fn new(width: u32, height: u32, ground: Option<Vec3>) -> Self {
        let texels = (width * height) as usize;
        Self { width, height, color: ground.map(|color| vec![color; texels]), coverage: vec![0.0; texels] }
    }

    fn texel(&self) -> f32 {
        1.0 / self.width as f32
    }

    /// Paints `stroke` in `color`, laying down its coverage.
    pub(super) fn paint(&mut self, stroke: &Stroke, color: Vec3) {
        self.paint_within(stroke, None, color);
    }

    /// Paints `stroke` in `color` only where `within` covers, laying down no coverage of its own: a leaf's
    /// lit side stays on the leaf.
    pub(super) fn paint_on(&mut self, stroke: &Stroke, within: &Stroke, color: Vec3) {
        if self.color.is_some() {
            self.paint_within(stroke, Some(within), color);
        }
    }

    fn paint_within(&mut self, stroke: &Stroke, within: Option<&Stroke>, color: Vec3) {
        let texel = self.texel();
        let (low, high) = stroke.bounds();
        let to_texel = |v: f32, size: u32| ((v / texel).floor().max(0.0) as u32).min(size);
        let (x0, x1) = (to_texel(low.x, self.width), to_texel(high.x, self.width) + 1);
        let (y0, y1) = (to_texel(low.y, self.height), to_texel(high.y, self.height) + 1);
        for y in y0..y1.min(self.height) {
            for x in x0..x1.min(self.width) {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * texel;
                let mut amount = stroke.coverage(p, texel);
                if amount > 0.0
                    && let Some(within) = within
                {
                    amount = amount.min(within.coverage(p, texel));
                }
                if amount <= 0.0 {
                    continue;
                }
                let index = (y * self.width + x) as usize;
                if let Some(colors) = &mut self.color {
                    colors[index] = colors[index].lerp(color, amount);
                }
                if within.is_none() {
                    self.coverage[index] = self.coverage[index].max(amount);
                }
            }
        }
    }
}

/// The species' palette, in linear light.
pub(super) struct Palette {
    pub fill: Vec3,
    pub light: Vec3,
    pub shade: Vec3,
    pub accent: Vec3,
}

impl Palette {
    /// The palette of four `"#rrggbb"` colours.
    pub(super) fn read(fill: &str, light: &str, shade: &str, accent: &str) -> io::Result<Self> {
        let rgb =
            |text: &str| color(text).ok_or_else(|| io::Error::other(format!("{text:?} isn't a colour")));
        Ok(Self { fill: rgb(fill)?, light: rgb(light)?, shade: rgb(shade)?, accent: rgb(accent)? })
    }
}

/// The atlas of `species`, `size` texels a side, as a PNG: colour in sRGB, coverage in alpha.
pub fn atlas_png(species: &TreeSpecies, size: u32) -> io::Result<Vec<u8>> {
    let leaves = &species.leaves;
    let palette = Palette::read(&leaves.fill, &leaves.light, &leaves.shade, &leaves.accent)?;
    paint(
        species.seed,
        cells(leaves.brush),
        size,
        |_| palette.shade,
        |_, cell, rng| {
            paint_leaves(leaves.brush, cell, &palette, rng);
        },
    )
}

/// Paints one cell of a `brush`'s atlas.
fn paint_leaves(brush: Brush, cell: &mut Cell, palette: &Palette, rng: &mut Rng) {
    match brush {
        Brush::Broad => sprig(cell, palette, rng),
        Brush::Petal => blossoms(cell, palette, rng),
        Brush::Needle => frond(cell, palette, rng),
        Brush::Strand => strands(cell, palette, rng),
    }
}

/// The atlas sides a cell's outline holds the coverage of ([`outlines`]): the smallest the generator writes
/// (`bench::trees`' presets run 64 to 2048), whose soft edges reach furthest across a cell, and 512, which
/// draws the leaves' shapes finely.
const OUTLINE_SIDES: [u32; 2] = [64, 512];

/// Each cell's outline in `species`' atlas, which its cards are cut to ([`super::mesh::cards`], M6 G2c): a
/// convex polygon of at most eight corners in the cell's own units (0 to 1 across, 0 to 1 down), the octagon
/// of the cell's edges and diagonals about every texel with any alpha at [`OUTLINE_SIDES`], out by a texel of
/// the smallest so its filtered edge stays inside, and clipped to the cell. Its corners run as a card's do,
/// the top left's way first and down the left side, so a card cut to it winds the same. A stroke's coverage
/// doesn't depend on its colour, so these cells hold coverage alone.
pub(crate) fn outlines(species: &TreeSpecies) -> Vec<Vec<Vec2>> {
    let brush = species.leaves.brush;
    let (columns, rows) = cells(brush);
    let black = Palette { fill: Vec3::ZERO, light: Vec3::ZERO, shade: Vec3::ZERO, accent: Vec3::ZERO };
    let mut slabs = vec![Slabs::EMPTY; (columns * rows) as usize];
    for side in OUTLINE_SIDES {
        let (width, height) = (side / columns, side / rows);
        for (index, slabs) in (0..).zip(&mut slabs) {
            let mut painter = |_: u32, cell: &mut Cell, rng: &mut Rng| paint_leaves(brush, cell, &black, rng);
            let cell = painted(species.seed, index, (width, height), None, &mut painter);
            for y in 0..height {
                for x in 0..width {
                    if unorm8(alpha(&cell, x, y)) == 0 {
                        continue;
                    }
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        slabs.take((x + dx) as f32 / width as f32, (y + dy) as f32 / height as f32);
                    }
                }
            }
        }
    }
    let smallest = OUTLINE_SIDES[0] as f32;
    let margin = Vec2::new(columns as f32 / smallest, rows as f32 / smallest);
    slabs.iter().map(|slabs| slabs.outline(margin)).collect()
}

/// The shortest edge an outline keeps, in a cell's units.
const MIN_EDGE: f32 = 0.02;

/// The least and the most of a cell's covered points along its across, down and two diagonals (`s`, `t`,
/// `s + t`, `s - t`).
#[derive(Clone, Copy)]
struct Slabs {
    low: [f32; 4],
    high: [f32; 4],
}

impl Slabs {
    const EMPTY: Self = Self { low: [f32::INFINITY; 4], high: [f32::NEG_INFINITY; 4] };

    fn take(&mut self, s: f32, t: f32) {
        for (axis, value) in [s, t, s + t, s - t].into_iter().enumerate() {
            self.low[axis] = self.low[axis].min(value);
            self.high[axis] = self.high[axis].max(value);
        }
    }

    /// The octagon, out by `margin` across and down (and their sum along the diagonals), clipped to the cell,
    /// or its rectangle if the octagon's diagonals take off under a tenth of it (a willow's strand fills its
    /// cell's length, and two triangles draw it as well as six); the whole cell if nothing is covered.
    fn outline(&self, margin: Vec2) -> Vec<Vec2> {
        if self.low[0] > self.high[0] {
            return vec![Vec2::ZERO, Vec2::Y, Vec2::ONE, Vec2::X];
        }
        let (s0, s1) = ((self.low[0] - margin.x).max(0.0), (self.high[0] + margin.x).min(1.0));
        let (t0, t1) = ((self.low[1] - margin.y).max(0.0), (self.high[1] + margin.y).min(1.0));
        let rectangle = vec![Vec2::new(s0, t0), Vec2::new(s0, t1), Vec2::new(s1, t1), Vec2::new(s1, t0)];
        let mut outline = rectangle.clone();
        let diagonal = margin.x + margin.y;
        for (normal, at_least) in [
            (Vec2::new(1.0, 1.0), self.low[2] - diagonal),
            (Vec2::new(-1.0, -1.0), -(self.high[2] + diagonal)),
            (Vec2::new(1.0, -1.0), self.low[3] - diagonal),
            (Vec2::new(-1.0, 1.0), -(self.high[3] + diagonal)),
        ] {
            // A diagonal that would leave an edge shorter than `MIN_EDGE` (one through a corner, or one
            // taking off a sliver) is left out: the outline stays whole there, and its fan has no sliver
            // triangles, which an exporter's normals split.
            let clipped = clip(&outline, normal, at_least);
            let corner = |index: usize| clipped[index % clipped.len()];
            if (0..clipped.len()).all(|index| corner(index).distance(corner(index + 1)) >= MIN_EDGE) {
                outline = clipped;
            }
        }
        if area(&outline) >= 0.9 * area(&rectangle) { rectangle } else { outline }
    }
}

/// The area of convex `polygon`, wound either way.
fn area(polygon: &[Vec2]) -> f32 {
    let corner = |index: usize| polygon[index % polygon.len()];
    (0..polygon.len()).map(|index| corner(index).perp_dot(corner(index + 1))).sum::<f32>().abs() / 2.0
}

/// The part of convex `polygon` where `normal · p >= at_least`, its corners in the same turn.
fn clip(polygon: &[Vec2], normal: Vec2, at_least: f32) -> Vec<Vec2> {
    let mut clipped = Vec::with_capacity(polygon.len() + 1);
    for (index, &from) in polygon.iter().enumerate() {
        let to = polygon[(index + 1) % polygon.len()];
        let (above_from, above_to) = (normal.dot(from) - at_least, normal.dot(to) - at_least);
        if above_from >= 0.0 {
            clipped.push(from);
        }
        if (above_from >= 0.0) != (above_to >= 0.0) {
            clipped.push(from + (to - from) * (above_from / (above_from - above_to)));
        }
    }
    clipped
}

/// An atlas of `columns` × `rows` cells, `size` texels a side, as a PNG: each cell painted by `painter` (its
/// index, the cell over its `ground` colour, and a roll of its own from `seed`), colour in sRGB, coverage in
/// alpha, every cell clear at its border. A cell's ground is the colour its strokes' soft edges blend from, so
/// it is the shade of what the cell paints: a flower's head over its petals' shade, never its leaves'. A tree's atlas and ground cover's ([`super::cover`]) are painted alike.
pub(super) fn paint(
    seed: u32,
    (columns, rows): (u32, u32),
    size: u32,
    ground: impl Fn(u32) -> Vec3,
    mut painter: impl FnMut(u32, &mut Cell, &mut Rng),
) -> io::Result<Vec<u8>> {
    let (cell_width, cell_height) = (size / columns, size / rows);
    // A texel two places in from each edge can pass the leaves' alpha
    // cutoff. Narrower cells have only the transparent border and its fade.
    if cell_width < 5 || cell_height < 5 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{size} px atlas leaves no interior for a {columns} by {rows} grid with clear borders"),
        ));
    }
    let mut image = image::RgbaImage::new(size, size);
    for index in 0..columns * rows {
        let cell = painted(seed, index, (cell_width, cell_height), Some(ground(index)), &mut painter);
        let colors = cell.color.as_ref().expect("the atlas has a ground colour");
        let (left, top) = ((index % columns) * cell_width, (index / columns) * cell_height);
        // The ground and the interiors of strokes are flat. Encode each run's colour once.
        let mut previous = Vec3::ZERO;
        let mut rgb = [0; 3];
        for y in 0..cell_height {
            for x in 0..cell_width {
                let i = (y * cell_width + x) as usize;
                if colors[i] != previous {
                    previous = colors[i];
                    rgb = previous.to_array().map(|c| unorm8(linear_to_srgb(c)));
                }
                let [r, g, b] = rgb;
                image.put_pixel(left + x, top + y, image::Rgba([r, g, b, unorm8(alpha(&cell, x, y))]));
            }
        }
    }
    let mut bytes = io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).map_err(io::Error::other)?;
    Ok(bytes.into_inner())
}

/// Cell `index` of an atlas painted from `seed`, `width` × `height` texels over `ground`.
fn painted(
    seed: u32,
    index: u32,
    (width, height): (u32, u32),
    ground: Option<Vec3>,
    painter: &mut impl FnMut(u32, &mut Cell, &mut Rng),
) -> Cell {
    let mut cell = Cell::new(width, height, ground);
    let mut rng = Rng(crate::samples::noise::hash(seed ^ 0xa71a5 ^ index.wrapping_mul(0x9e37_79b9)));
    painter(index, &mut cell, &mut rng);
    cell
}

/// A painted cell's alpha at texel `(x, y)`: its coverage, cleared at the cell's border so that neither a
/// sample nor a mip reaches a neighbour's leaves.
fn alpha(cell: &Cell, x: u32, y: u32) -> f32 {
    let edge = x.min(y).min(cell.width - 1 - x).min(cell.height - 1 - y) as f32;
    cell.coverage[(y * cell.width + x) as usize] * smoothstep(0.5, 2.5, edge)
}

/// A tone between `shade` (0) and `fill` (1), a little lighter or darker by `rng`.
pub(super) fn tone(palette: &Palette, out: f32, rng: &mut Rng) -> Vec3 {
    palette.shade.lerp(palette.fill, out.clamp(0.0, 1.0)) * rng.range(0.93, 1.07)
}

/// A broadleaf's sprig (M6 G11): a twig, then rounded clusters of pointed leaves, the ones behind in the shade and
/// the ones before them in the light, the last in the middle. A cluster's leaves lie about its own middle, those
/// toward the light lighter and rimmed along their lit edges, those away from it in the shade, so each reads as a
/// small round mass with a bright edge against the next.
pub(super) fn sprig(cell: &mut Cell, palette: &Palette, rng: &mut Rng) {
    const CLUSTERS: u32 = 7;
    const LEAVES: u32 = 11;
    let middle = Vec2::splat(0.5);
    let light = LIGHT.normalize();
    let twig = Stroke::new(
        Vec2::new(0.5, 0.97),
        Vec2::new(rng.range(-0.15, 0.15), -1.0),
        0.45,
        0.035,
        Profile::Stem,
        rng.0,
    );
    cell.paint(&twig, palette.accent);
    let first = rng.range(0.0, 1.0);
    for cluster in 0..CLUSTERS {
        // How far forward it stands: 0 the farthest behind, 1 the last, in the middle.
        let forward = cluster as f32 / (CLUSTERS - 1) as f32;
        let out = det::vec2_from_angle((first + cluster as f32 * 0.618_034) * TAU);
        let reach = if cluster + 1 == CLUSTERS { 0.04 } else { rng.range(0.19, 0.25) };
        let at = middle + out * reach;
        let turn = rng.range(0.0, 1.0);
        let mut leaves: Vec<(f32, Stroke)> = (0..LEAVES)
            .map(|leaf| {
                let turns = turn + leaf as f32 * 0.618_034;
                let way = det::vec2_from_angle(turns * TAU);
                let direction = det::vec2_from_angle(turns * TAU + rng.range(-0.3, 0.3));
                let from = at + way * rng.range(0.0, 0.05);
                let (length, width) = (rng.range(0.13, 0.18), rng.range(0.08, 0.105));
                // How far it faces the light: 1 toward it, -1 away.
                (way.dot(light), Stroke::new(from, direction, length, width, Profile::Leaf, rng.0))
            })
            .collect();
        leaves.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (lit, leaf) in &leaves {
            cell.paint(leaf, tone(palette, 0.3 + 0.4 * forward + 0.4 * lit, rng));
            if *lit > -0.25 {
                let rim = palette.fill.lerp(palette.light, (0.45 + 0.55 * forward).min(1.0));
                cell.paint_on(&leaf.rim(), leaf, rim);
            }
        }
    }
}

/// A blossom's puff: five-petalled flowers crowded about the middle, the inner ones in the shade, each
/// petal toward the light rimmed along its lit edge (M6 G11) and each flower a dab of the accent at its heart.
fn blossoms(cell: &mut Cell, palette: &Palette, rng: &mut Rng) {
    let middle = Vec2::splat(0.5);
    let mut flowers: Vec<(f32, Vec2, f32, f32)> = (0..11)
        .map(|i| {
            let turns = i as f32 * 0.618_034 + rng.range(-0.05, 0.05);
            let reach = if i == 0 { 0.0 } else { rng.range(0.1, 0.28) };
            let at = middle + det::vec2_from_angle(turns * TAU) * reach;
            (reach, at, rng.range(0.085, 0.115), rng.range(0.0, TAU))
        })
        .collect();
    flowers.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (reach, at, radius, turn) in flowers {
        let base = tone(palette, 0.35 + reach * 3.0, rng);
        for petal in 0..5 {
            let direction = det::vec2_from_angle(turn + petal as f32 * TAU / 5.0);
            let stroke = Stroke::new(at, direction, radius, radius * 0.95, Profile::Petal, rng.0);
            let lit = direction.dot(LIGHT.normalize());
            cell.paint(&stroke, base.lerp(palette.light, 0.25 * (lit + 1.0)));
            if lit > -0.4 {
                cell.paint_on(&stroke.rim(), &stroke, palette.light);
            }
        }
        let heart = Stroke::new(
            at - Vec2::X * (radius * 0.14),
            Vec2::X,
            radius * 0.28,
            radius * 0.28,
            Profile::Petal,
            rng.0,
        );
        cell.paint(&heart, palette.accent);
    }
}

/// A conifer's frond: a stem up the cell (its tip at the top, where the card's twig ends), needles both
/// sides of it pointing up and out, shorter toward the tip, the lower ones in the shade, each on the lit side rimmed
/// along its upper edge (M6 G11).
fn frond(cell: &mut Cell, palette: &Palette, rng: &mut Rng) {
    let lean = rng.range(-0.08, 0.08);
    let (base, tip) = (Vec2::new(0.5 - lean, 0.96), Vec2::new(0.5 + lean, 0.06));
    let up = (tip - base).normalize();
    let length = tip.distance(base);
    cell.paint(&Stroke::new(base, up, length, 0.03, Profile::Stem, rng.0), palette.accent);
    let count = 16;
    for i in 0..count {
        let t = (i as f32 + 0.5) / count as f32 * 0.95;
        let at = base + up * (length * t);
        for side in [-1.0f32, 1.0] {
            let angle = side * rng.range(0.85, 1.1);
            let (sin, cos) = det::sin_cos(angle);
            let direction = Vec2::new(up.x * cos - up.y * sin, up.x * sin + up.y * cos);
            let needle = Stroke::new(
                at,
                direction,
                0.36 * (1.0 - 0.7 * t) + 0.04,
                rng.range(0.04, 0.055),
                Profile::Needle,
                rng.0,
            );
            cell.paint(&needle, tone(palette, 0.25 + 0.75 * t, rng));
            if side * LIGHT.x < 0.0 || rng.next() < 0.35 {
                cell.paint_on(&needle.rim(), &needle, palette.light);
            }
        }
    }
}

/// A willow's strands: two or three stems hanging from the cell's top, narrow leaves along them pointing
/// down and out, the ones nearer the top in the shade, each rimmed along its lit edge (M6 G11).
fn strands(cell: &mut Cell, palette: &Palette, rng: &mut Rng) {
    let bottom = STRAND_ASPECT;
    let count = 2 + (rng.next() * 2.0) as u32;
    for strand in 0..count {
        let x = (strand as f32 + 0.5) / count as f32 + rng.range(-0.08, 0.08);
        let sway = rng.range(-0.12, 0.12);
        let (top, end) = (Vec2::new(x, 0.02), Vec2::new(x + sway, bottom * rng.range(0.88, 0.97)));
        let down = (end - top).normalize();
        let length = end.distance(top);
        cell.paint(&Stroke::new(top, down, length, 0.03, Profile::Stem, rng.0), palette.accent);
        let leaves = (length / 0.11) as u32;
        for i in 0..leaves {
            let t = (i as f32 + 0.5) / leaves as f32;
            let at = top + down * (length * t);
            let side = if (i + strand) % 2 == 0 { 1.0f32 } else { -1.0 };
            let (sin, cos) = det::sin_cos(side * rng.range(0.55, 0.85));
            let direction = Vec2::new(down.x * cos - down.y * sin, down.x * sin + down.y * cos);
            let leaf =
                Stroke::new(at, direction, rng.range(0.26, 0.36), rng.range(0.1, 0.13), Profile::Leaf, rng.0);
            cell.paint(&leaf, tone(palette, 0.2 + 0.8 * t, rng));
            cell.paint_on(&leaf.rim(), &leaf, palette.light);
        }
    }
}

#[test]
fn the_stroke_bounds_keep_the_whole_soft_edge() {
    for profile in [Profile::Leaf, Profile::Needle, Profile::Petal, Profile::Stem] {
        for texel in [1.0 / 16.0, 1.0 / 256.0, 1.0 / 1024.0] {
            let stroke = Stroke::new(Vec2::ZERO, Vec2::X, 1.0, 0.1, profile, 917);
            for i in 0..=64 {
                let t = i as f32 / 64.0;
                for j in 0..=64 {
                    let across = j as f32 / 400.0;
                    assert_eq!(
                        stroke.coverage(Vec2::new(t, across), texel),
                        stroke.soft_edge(t, across, texel),
                        "{profile:?} at {t}, {across}, texel {texel}"
                    );
                }
            }
        }
    }
}
