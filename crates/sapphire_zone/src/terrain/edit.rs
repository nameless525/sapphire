//! Terrain edits (M6 W14): raise, lower, smooth, flatten, paint a layer, cut or fill a hole, keep ground out of
//! the navmesh or let it back, tint, and paint grass's cover, each over a disc of the ground, as writes of bytes at
//! offsets into the tiles it touches ([`tile`](super::tile)'s format). The editor's binary documents
//! (`sapphire_document::binary`) hold the writes as steps of undo; T13b's brushes and the editor's scripts call
//! [`stroke`] with what they hold of each tile.
//!
//! **A brush** ([`Brush`]) is a disc in X and Z: a centre, a radius in metres, a strength (0 to 1) and a falloff, the
//! share of the radius, from its rim inward, over which the brush's weight eases from full to none (a smoothstep,
//! `3t² − 2t³`). A sample's weight is its strength times that ease at its distance from the centre.
//!
//! **What each edit does** ([`Edit`]), at each sample of weight `w` above 0:
//!
//! - **Raise** and **lower** move the height by their metres times `w`; **flatten** moves it `w` of the way to its
//!   height; **smooth** moves it `w` of the way to the mean of the samples around it (itself and its eight
//!   neighbours that the tiles hold, read before the stroke). Heights are clamped to the terrain's range, and
//!   flatten refuses a height outside it.
//! - **Paint** raises a layer's share at the sample by `w` of what it lacks. A sample holds two layers, a base and
//!   an overlay with the overlay's weight (the blend), so a layer that is neither takes the place of the weaker of
//!   the two once its share rounds to at least one byte step. A layer covering the sample whole is both base
//!   and overlay, at a blend of 0.
//! - **Tint** moves each of the tint's three colour bytes `w` of the way to its colour; the spare fourth byte stays.
//! - **Cover** paints grass's cover layer at a density. Where the sample's cover is that layer already, or bare
//!   (density 0), or `w` is at least half, the layer is set and the density moves `w` of the way to the brush's;
//!   elsewhere, under the falloff or a light brush, another layer's grass only thins, its density moving `w` of the
//!   way to 0 rounded down, so a painted patch is never ringed by more of the grass it replaced, and light strokes
//!   again and again thin it to bare, where the brush's layer then takes.
//! - **Hole** and **navigation** are each square's ([`Control::HOLE`], [`Control::NO_NAVIGATION`]): they set or
//!   clear the bit of every square whose centre has a weight of at least half. A square's bit is in the tile that
//!   owns its −X −Z sample, never on a tile's last row or column.
//!
//! **A foliage stroke's cover** ([`stroke_cover`], M6 G8): a stroke of a foliage document's on a kind its grass
//! places is of the ground that grass reads, so it writes the cover of each sample within its capsule, with no
//! falloff, as what it's called with says of the sample.
//!
//! **Seams hold.** A sample on a cell's edge is in two tiles, or four at a corner (`check_seams`): an edit works out
//! each sample once, from the tile that owns it, and writes it into every tile that holds it, so neighbours stay
//! equal after any edit. The header is never written.
//!
//! **Writes.** Each tile's are one run a row a channel it changed, only the samples whose bytes differ, by
//! ascending offset ([`Write`], the same a foliage stroke makes). A stroke is a pure function of the tiles' samples
//! and the brush: plain `f64` and `f32` `+ − × ÷`, `sqrt` and `floor`, each IEEE-exact, so the same stroke writes
//! the same bytes on every machine.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::tile::{MAX_SIDE, MIN_SIDE, SAMPLE_BYTES, TileError, channel_offsets, check_body_write};
use super::{Control, HeightRange, MAX_LAYERS, SPACING, TileFile, tile_side};
use crate::document::ZoneError;
use crate::grid::{CellCoord, Grid, MAX_COORDINATE};

pub use crate::foliage::edit::{Write, apply};

use crate::foliage::edit::Stroke;

/// The widest a brush may be, in metres.
pub const MAX_RADIUS: f32 = 256.0;

/// The most a raise or a lower may move a height in one stroke, in metres.
pub const MAX_STEP: f32 = 1024.0;

// A brush's reach floors metres as sample indices, and a square's centre is its sample's metre and a half:
// both hold only while samples are a metre apart, as `TerrainDocument::check` asks today.
const _: () = assert!(SPACING == 1.0, "the brushes take a sample a metre");

/// What a stroke does at each sample it weighs (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Edit {
    /// Up by these metres at full weight.
    Raise(f32),
    /// Down by these metres at full weight.
    Lower(f32),
    /// Toward the mean of the samples around.
    Smooth,
    /// Toward this height, in metres, within the terrain's range.
    Flatten(f32),
    /// A layer's share up, by its index in the layer table.
    Paint(u8),
    /// Cuts holes (`true`) or fills them (`false`).
    Hole(bool),
    /// Lets ground into the navmesh (`true`) or keeps it out (`false`).
    Navigation(bool),
    /// Toward this sRGB colour.
    Tint([u8; 3]),
    /// Grass's density toward `density` (0 none, 255 full), and its cover layer: an index into the zone's
    /// foliage document's `layers` (M6 W15a, the tile's module docs).
    Cover { density: u8, layer: u8 },
}

impl Edit {
    /// What a person calls it, in a history.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Raise(_) => "raise terrain",
            Self::Lower(_) => "lower terrain",
            Self::Smooth => "smooth terrain",
            Self::Flatten(_) => "flatten terrain",
            Self::Paint(_) => "paint terrain",
            Self::Hole(true) => "cut a hole in terrain",
            Self::Hole(false) => "fill a hole in terrain",
            Self::Navigation(true) => "let terrain into the navmesh",
            Self::Navigation(false) => "keep terrain out of the navmesh",
            Self::Tint(_) => "tint terrain",
            Self::Cover { .. } => "paint terrain's cover",
        }
    }

    /// Whether its numbers are ones an edit of a terrain over `heights` may have, naming the field if not.
    pub fn check(self, heights: HeightRange) -> Result<(), ZoneError> {
        heights.check()?;
        match self {
            Self::Raise(metres) | Self::Lower(metres)
                if !(metres.is_finite() && (0.0..=MAX_STEP).contains(&metres)) =>
            {
                Err(ZoneError::invalid("edit", format!("{metres} m isn't from 0 to {MAX_STEP} m")))
            }
            Self::Flatten(height)
                if !(height.is_finite() && (heights.min..=heights.max).contains(&height)) =>
            {
                Err(ZoneError::invalid(
                    "edit",
                    format!(
                        "{height} m is outside the terrain's heights, {} to {} m",
                        heights.min, heights.max
                    ),
                ))
            }
            Self::Paint(layer) if usize::from(layer) >= MAX_LAYERS => Err(ZoneError::invalid(
                "edit",
                format!("layer {layer} is past the {MAX_LAYERS} a table may hold"),
            )),
            _ => Ok(()),
        }
    }
}

/// A disc of the ground a stroke weighs (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Brush {
    /// Its centre's X and Z, in metres.
    pub centre: [f32; 2],
    /// In metres, above 0 and at most [`MAX_RADIUS`].
    pub radius: f32,
    /// Its weight at full, from 0 to 1.
    pub strength: f32,
    /// The share of its radius, from the rim inward, its weight eases over, from 0 (a hard edge) to 1.
    pub falloff: f32,
}

impl Brush {
    /// Whether its numbers are ones a brush may have, naming the field if not.
    pub fn check(&self) -> Result<(), ZoneError> {
        if !self.centre.iter().all(|value| value.is_finite() && value.abs() <= MAX_COORDINATE) {
            let problem = format!("{:?} isn't finite and within {MAX_COORDINATE} m", self.centre);
            return Err(ZoneError::invalid("brush.centre", problem));
        }
        if !(self.radius.is_finite() && self.radius > 0.0 && self.radius <= MAX_RADIUS) {
            let problem = format!("{} m isn't above 0 and at most {MAX_RADIUS} m", self.radius);
            return Err(ZoneError::invalid("brush.radius", problem));
        }
        for (field, value) in [("brush.strength", self.strength), ("brush.falloff", self.falloff)] {
            if !(value.is_finite() && (0.0..=1.0).contains(&value)) {
                return Err(ZoneError::invalid(field, format!("{value} isn't from 0 to 1")));
            }
        }
        Ok(())
    }

    /// Its weight at world `(x, z)`: its strength times the ease of its falloff at that distance.
    #[must_use]
    pub fn weight(&self, x: f32, z: f32) -> f32 {
        let (dx, dz) = (x - self.centre[0], z - self.centre[1]);
        let distance = (dx * dx + dz * dz).sqrt();
        if distance >= self.radius {
            return 0.0;
        }
        let inner = self.radius * (1.0 - self.falloff);
        if distance <= inner {
            return self.strength;
        }
        let t = (self.radius - distance) / (self.radius - inner);
        self.strength * t * t * (3.0 - 2.0 * t)
    }

    /// The samples, in world steps of [`SPACING`], it may weigh in X and Z, both ends included: those nearer its
    /// centre than its radius, and the squares whose centres are (each by its −X −Z sample). Smoothing reads a
    /// sample's neighbours too, which the tiles holding it hold.
    fn reach(&self) -> [[i64; 2]; 2] {
        let low = |at: f32| (f64::from(at) - f64::from(self.radius) - 0.5).floor() as i64 + 1;
        let high = |at: f32| (f64::from(at) + f64::from(self.radius)).floor() as i64;
        [[low(self.centre[0]), high(self.centre[0])], [low(self.centre[1]), high(self.centre[1])]]
    }

    /// The cells whose tiles of `side` samples a side hold a sample it may weigh, by ascending `[x, z]`: the tiles
    /// a caller hands [`stroke`], which also hold every neighbour smoothing reads.
    #[must_use]
    pub fn cells(&self, side: u32) -> Vec<CellCoord> {
        cells_holding(self.reach(), side)
    }
}

/// The cells whose tiles of `side` samples a side hold a sample of `reach`, samples in X and Z with both ends
/// included, by ascending `[x, z]`.
fn cells_holding([[x0, x1], [z0, z1]]: [[i64; 2]; 2], side: u32) -> Vec<CellCoord> {
    let n = i64::from(side.max(2) - 1);
    // Cell c holds samples c·n to c·n + n.
    let first = |low: i64| (low - n).div_euclid(n) + i64::from((low - n).rem_euclid(n) != 0);
    let range = |low: i64, high: i64| first(low)..=high.div_euclid(n);
    let mut cells = Vec::new();
    for x in range(x0, x1) {
        for z in range(z0, z1) {
            if let (Ok(x), Ok(z)) = (i32::try_from(x), i32::try_from(z)) {
                cells.push(CellCoord { x, z });
            }
        }
    }
    cells.sort_unstable();
    cells
}

/// The bytes of a new tile for a cell on `grid` of a terrain over `heights`: flat at `height` metres (to the
/// nearest step), every sample `layer` alone, untinted (white), no grass, no hole and in the navmesh. Refused, by
/// its field, for a grid a terrain can't have, a height outside the range or a layer past [`MAX_LAYERS`].
pub fn new_tile(grid: Grid, heights: HeightRange, height: f32, layer: u8) -> Result<Vec<u8>, ZoneError> {
    heights.check()?;
    let side = tile_side(grid).map_err(|problem| ZoneError::invalid("grid.cell_size", problem))?;
    if !(height.is_finite() && (heights.min..=heights.max).contains(&height)) {
        let problem =
            format!("{height} m is outside the terrain's heights, {} to {} m", heights.min, heights.max);
        return Err(ZoneError::invalid("height", problem));
    }
    if usize::from(layer) >= MAX_LAYERS {
        let problem = format!("layer {layer} is past the {MAX_LAYERS} a table may hold");
        return Err(ZoneError::invalid("layer", problem));
    }
    let control = Control { base: layer, overlay: layer, ..Control::default() };
    let tile = TileFile::filled(side, control, [255; 4], steps_of(height, heights), [0, 0]);
    Ok(tile.to_bytes())
}

/// `tile`, cell `cell`'s new tile, made to meet `tiles`, the terrain's tiles about it (M6 W14): each sample on its
/// edge or corner that a tile of `tiles` also holds takes that tile's heights, layers, tint and cover, so the seams
/// hold however the neighbours were shaped. Its own squares' bits stay its own, and none lands on its last row or
/// column. A tile of `tiles` at `cell` itself is no part of it. Refused, with `tile` unchanged, for a neighbour of
/// another side (field `"tiles"`).
pub fn meet_neighbours(
    tile: &mut TileFile,
    cell: CellCoord,
    tiles: &BTreeMap<CellCoord, TileFile>,
) -> Result<(), ZoneError> {
    let side = tile.side;
    if let Some((other, found)) = tiles.iter().find(|(other, found)| **other != cell && found.side != side) {
        let problem = format!(
            "cell ({}, {})'s is {} samples a side, and the new tile's {side}",
            other.x, other.z, found.side
        );
        return Err(ZoneError::invalid("tiles", problem));
    }
    let n = i64::from(side) - 1;
    let field = Field { tiles, n };
    let square = Control::HOLE | Control::NO_NAVIGATION;
    for j in 0..side {
        for i in 0..side {
            let last = side - 1;
            if i != 0 && j != 0 && i != last && j != last {
                continue;
            }
            let (gx, gz) = (i64::from(cell.x) * n + i64::from(i), i64::from(cell.z) * n + i64::from(j));
            let held = field.holders(gx, gz).into_iter().flatten().find(|(holder, _)| *holder != cell);
            let Some((holder, from)) = held else { continue };
            let source = &tiles[&holder];
            let at = tile.index_of(i, j);
            tile.heights[at] = source.heights[from];
            tile.tint[at] = source.tint[from];
            tile.cover[at] = source.cover[from];
            tile.control[at] = (source.control[from] & !square) | (tile.control[at] & square);
        }
    }
    Ok(())
}

/// A height in metres as the nearest of a tile's steps over `heights`, clamped to them.
fn steps_of(height: f32, heights: HeightRange) -> u16 {
    let (min, max) = (f64::from(heights.min), f64::from(heights.max));
    to_steps((f64::from(height) - min) * f64::from(u16::MAX) / (max - min))
}

/// A height in steps, rounded to the nearest and clamped to a `u16`'s.
fn to_steps(steps: f64) -> u16 {
    (steps + 0.5).floor().clamp(0.0, f64::from(u16::MAX)) as u16
}

/// A byte moved `weight` of the way from `from` to `to`, to the nearest.
fn toward(from: u8, to: u8, weight: f32) -> u8 {
    let (from, to) = (f32::from(from), f32::from(to));
    (from + (to - from) * weight + 0.5).floor().clamp(0.0, 255.0) as u8
}

/// The writes `edit` with `brush` makes to `tiles`, a terrain's over `heights`, each `side` samples a side and keyed
/// by its cell: one entry a tile it changed, by ascending cell, each its writes by ascending offset (see the
/// [module docs](self)). A tile the brush reaches that `tiles` hasn't is no part of it: the terrain's edge, or a
/// cell outside it. Refused, naming the field, for a brush or an edit whose numbers aren't ones they may have, or
/// tiles of another side.
pub fn stroke(
    tiles: &BTreeMap<CellCoord, TileFile>,
    heights: HeightRange,
    edit: Edit,
    brush: &Brush,
) -> Result<Vec<(CellCoord, Vec<Write>)>, ZoneError> {
    brush.check()?;
    edit.check(heights)?;
    let Some(field) = Field::of(tiles)? else { return Ok(Vec::new()) };
    let mut edited: BTreeMap<CellCoord, TileFile> = BTreeMap::new();
    let [[x0, x1], [z0, z1]] = brush.reach();
    for gz in z0..=z1 {
        for gx in x0..=x1 {
            let Some((owner, at)) = field.owner(gx, gz) else { continue };
            let tile = &tiles[&owner];
            match edit {
                Edit::Hole(_) | Edit::Navigation(_) => {
                    // A square's own bit, in the tile that owns its −X −Z sample, by the weight at its centre.
                    let (i, j) = field.local(owner, gx, gz);
                    let n = field.n as u32;
                    if i >= n || j >= n || brush.weight(metre(gx) + 0.5, metre(gz) + 0.5) < 0.5 {
                        continue;
                    }
                    let (bit, set) = match edit {
                        Edit::Hole(cut) => (Control::HOLE, cut),
                        Edit::Navigation(allow) => (Control::NO_NAVIGATION, !allow),
                        _ => unreachable!("a square's edit"),
                    };
                    let old = tile.control[at];
                    let new = if set { old | bit } else { old & !bit };
                    if new != old {
                        let copy = edited.entry(owner).or_insert_with(|| tile.clone());
                        copy.control[at] = new;
                    }
                }
                _ => {
                    let weight = brush.weight(metre(gx), metre(gz));
                    if weight <= 0.0 {
                        continue;
                    }
                    let Some(sample) = sample_edit(&field, edit, weight, heights, gx, gz) else { continue };
                    for (cell, index) in field.holders(gx, gz).into_iter().flatten() {
                        let copy = edited.entry(cell).or_insert_with(|| tiles[&cell].clone());
                        sample.put(copy, index);
                    }
                }
            }
        }
    }
    Ok(all_writes(tiles, edited))
}

/// World sample `at`'s metre along its axis.
fn metre(at: i64) -> f32 {
    (at as f64 * f64::from(SPACING)) as f32
}

/// The writes that take each of `edited` from what `tiles` holds of it, by ascending cell: none for one left as it
/// was.
fn all_writes(
    tiles: &BTreeMap<CellCoord, TileFile>,
    edited: BTreeMap<CellCoord, TileFile>,
) -> Vec<(CellCoord, Vec<Write>)> {
    edited
        .into_iter()
        .map(|(cell, new)| (cell, writes(&tiles[&cell], &new)))
        .filter(|(_, writes)| !writes.is_empty())
        .collect()
}

/// The samples, in world steps of [`SPACING`], the foliage stroke `stroke` may hold in X and Z, both ends included.
fn stroke_reach(stroke: &Stroke) -> [[i64; 2]; 2] {
    let radius = f64::from(stroke.radius);
    [0, 1].map(|axis| {
        let (from, to) = (f64::from(stroke.from[axis]), f64::from(stroke.to[axis]));
        [(from.min(to) - radius).ceil() as i64, (from.max(to) + radius).floor() as i64]
    })
}

/// The cells whose tiles of `side` samples a side hold a sample the foliage stroke `stroke` may hold, by ascending
/// `[x, z]`: the tiles a caller hands [`stroke_cover`] (M6 G8).
#[must_use]
pub fn cells_under(stroke: &Stroke, side: u32) -> Vec<CellCoord> {
    cells_holding(stroke_reach(stroke), side)
}

/// Whether the foliage stroke `stroke` holds a sample of a terrain that reached everywhere: one thinner than the
/// samples are apart may pass between them (M6 G8).
#[must_use]
pub fn holds_a_sample(stroke: &Stroke) -> bool {
    let [[x0, x1], [z0, z1]] = stroke_reach(stroke);
    (z0..=z1).any(|gz| (x0..=x1).any(|gx| under(stroke, [metre(gx), metre(gz)])))
}

/// The writes the foliage stroke `stroked` makes to the cover of `tiles`, a terrain's keyed by cell (M6 G8): each
/// sample within its radius of the line between its ends takes what `cover` makes of the cover it has at its
/// `[x, z]`, `[density, layer]` both; its own density is `cover`'s to read. One entry a tile it changed, as
/// [`stroke`]'s are, a sample on a seam in every tile holding it. Refused for a stroke whose numbers aren't ones one
/// may have (field `"stroke"`), or tiles of another side.
pub fn stroke_cover(
    tiles: &BTreeMap<CellCoord, TileFile>,
    stroked: &Stroke,
    cover: impl Fn([f32; 2], [u8; 2]) -> [u8; 2],
) -> Result<Vec<(CellCoord, Vec<Write>)>, ZoneError> {
    stroked.check().map_err(|problem| ZoneError::invalid("stroke", problem))?;
    let Some(field) = Field::of(tiles)? else { return Ok(Vec::new()) };
    let mut edited: BTreeMap<CellCoord, TileFile> = BTreeMap::new();
    let [[x0, x1], [z0, z1]] = stroke_reach(stroked);
    for gz in z0..=z1 {
        for gx in x0..=x1 {
            let at = [metre(gx), metre(gz)];
            let Some((owner, index)) = field.owner(gx, gz).filter(|_| under(stroked, at)) else { continue };
            let old = tiles[&owner].cover[index];
            let new = cover(at, old);
            if new == old {
                continue;
            }
            for (cell, index) in field.holders(gx, gz).into_iter().flatten() {
                let copy = edited.entry(cell).or_insert_with(|| tiles[&cell].clone());
                Sample::Cover(new).put(copy, index);
            }
        }
    }
    Ok(all_writes(tiles, edited))
}

/// Whether `at` is within `stroke`'s radius of the line between its ends.
fn under(stroke: &Stroke, at: [f32; 2]) -> bool {
    let along = [stroke.to[0] - stroke.from[0], stroke.to[1] - stroke.from[1]];
    let to = [at[0] - stroke.from[0], at[1] - stroke.from[1]];
    let length = along[0] * along[0] + along[1] * along[1];
    let t = if length > 0.0 { ((to[0] * along[0] + to[1] * along[1]) / length).clamp(0.0, 1.0) } else { 0.0 };
    let off = [to[0] - along[0] * t, to[1] - along[1] * t];
    off[0] * off[0] + off[1] * off[1] <= stroke.radius * stroke.radius
}

/// What an edit makes of one sample, for every tile holding it.
enum Sample {
    Height(u16),
    /// The control map's square-free bits: its layers and blend.
    Layers(Control),
    Tint([u8; 3]),
    Cover([u8; 2]),
}

impl Sample {
    fn put(&self, tile: &mut TileFile, index: usize) {
        match *self {
            Self::Height(height) => tile.heights[index] = height,
            Self::Layers(control) => {
                let square = Control::HOLE | Control::NO_NAVIGATION;
                let layers = Control { hole: false, no_navigation: false, ..control }.pack();
                tile.control[index] = tile.control[index] & square | layers;
            }
            Self::Tint(rgb) => tile.tint[index][..3].copy_from_slice(&rgb),
            Self::Cover(cover) => tile.cover[index] = cover,
        }
    }
}

/// A sample's new value under `edit` at `weight`, from the tiles as the stroke found them; `None` where it stays.
fn sample_edit(
    field: &Field<'_>,
    edit: Edit,
    weight: f32,
    heights: HeightRange,
    gx: i64,
    gz: i64,
) -> Option<Sample> {
    let (owner, at) = field.owner(gx, gz)?;
    let tile = &field.tiles[&owner];
    let old = tile.heights[at];
    let range = f64::from(heights.max) - f64::from(heights.min);
    let steps_per_metre = f64::from(u16::MAX) / range;
    let weight64 = f64::from(weight);
    let height =
        |target: f64| Sample::Height(to_steps(f64::from(old) + (target - f64::from(old)) * weight64));
    let sample = match edit {
        Edit::Raise(metres) => {
            Sample::Height(to_steps(f64::from(old) + f64::from(metres) * steps_per_metre * weight64))
        }
        Edit::Lower(metres) => {
            Sample::Height(to_steps(f64::from(old) - f64::from(metres) * steps_per_metre * weight64))
        }
        Edit::Flatten(target) => height(f64::from(steps_of(target, heights))),
        Edit::Smooth => {
            let (mut sum, mut count) = (0.0_f64, 0.0_f64);
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some((cell, index)) = field.owner(gx + dx, gz + dz) {
                        sum += f64::from(field.tiles[&cell].heights[index]);
                        count += 1.0;
                    }
                }
            }
            height(sum / count)
        }
        Edit::Paint(layer) => Sample::Layers(paint(Control::unpack(tile.control[at]), layer, weight)),
        Edit::Tint(rgb) => {
            let now = tile.tint[at];
            Sample::Tint([0, 1, 2].map(|channel| toward(now[channel], rgb[channel], weight)))
        }
        Edit::Cover { density, layer } => {
            let [now, now_layer] = tile.cover[at];
            if now_layer == layer || now == 0 || weight >= 0.5 {
                Sample::Cover([toward(now, density, weight), layer])
            } else {
                // Rounded down, so light strokes thin it to bare, where the brush's layer takes.
                let thinned = (f32::from(now) * (1.0 - weight)).floor().clamp(0.0, 255.0) as u8;
                Sample::Cover([thinned, now_layer])
            }
        }
        Edit::Hole(_) | Edit::Navigation(_) => return None,
    };
    Some(sample)
}

/// `control`'s layers with `layer`'s share raised by `weight` of what it lacks (see the [module docs](self)).
fn paint(control: Control, layer: u8, weight: f32) -> Control {
    let blend = f32::from(control.blend) / 255.0;
    let share = f32::from(u8::from(control.base == layer)) * (1.0 - blend)
        + f32::from(u8::from(control.overlay == layer)) * blend;
    let raised = share + (1.0 - share) * weight;
    let byte = |share: f32| (share * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
    if byte(raised) == 255 {
        return Control { base: layer, overlay: layer, blend: 0, ..control };
    }
    if control.overlay == layer {
        Control { blend: byte(raised), ..control }
    } else if control.base == layer {
        Control { blend: byte(1.0 - raised), ..control }
    } else if control.blend <= 127 {
        // The overlay weighs less: the layer takes its place, with the base keeping the rest.
        let blend = byte(raised);
        if blend == 0 { control } else { Control { overlay: layer, blend, ..control } }
    } else {
        // The base weighs less: the layer takes its place under the overlay.
        let blend = byte(1.0 - raised);
        if blend == 255 { control } else { Control { base: layer, blend, ..control } }
    }
}

/// The tiles a stroke reads, keyed by cell, `n` squares a side.
struct Field<'a> {
    tiles: &'a BTreeMap<CellCoord, TileFile>,
    n: i64,
}

impl<'a> Field<'a> {
    /// The field of `tiles`, `None` with none of them: refused for tiles of more than one side.
    fn of(tiles: &'a BTreeMap<CellCoord, TileFile>) -> Result<Option<Self>, ZoneError> {
        let Some(side) = tiles.values().next().map(|tile| tile.side) else { return Ok(None) };
        if let Some((cell, tile)) = tiles.iter().find(|(_, tile)| tile.side != side) {
            let problem = format!(
                "cell ({}, {})'s is {} samples a side among others' {side}",
                cell.x, cell.z, tile.side
            );
            return Err(ZoneError::invalid("tiles", problem));
        }
        Ok(Some(Self { tiles, n: i64::from(side) - 1 }))
    }

    /// World sample `(gx, gz)`'s place in cell `cell`, which holds it.
    fn local(&self, cell: CellCoord, gx: i64, gz: i64) -> (u32, u32) {
        ((gx - i64::from(cell.x) * self.n) as u32, (gz - i64::from(cell.z) * self.n) as u32)
    }

    /// Each tile holding world sample `(gx, gz)`, and its index there: one, two on an edge or four at a corner,
    /// in order (the cell above it on each axis first), the rest `None`. No allocation: a stroke asks it for every
    /// sample it reaches, smoothing nine times a sample.
    fn holders(&self, gx: i64, gz: i64) -> [Option<(CellCoord, usize)>; 4] {
        let along = |at: i64| {
            let cell = at.div_euclid(self.n);
            if at.rem_euclid(self.n) == 0 { [Some(cell), Some(cell - 1)] } else { [Some(cell), None] }
        };
        let mut holders = [None; 4];
        let mut count = 0;
        for x in along(gx).into_iter().flatten() {
            for z in along(gz).into_iter().flatten() {
                let (Ok(x), Ok(z)) = (i32::try_from(x), i32::try_from(z)) else { continue };
                let cell = CellCoord { x, z };
                if let Some(tile) = self.tiles.get(&cell) {
                    let (i, j) = self.local(cell, gx, gz);
                    holders[count] = Some((cell, tile.index_of(i, j)));
                    count += 1;
                }
            }
        }
        holders
    }

    /// The tile that owns world sample `(gx, gz)` among those holding it, and its index: the cell whose −X −Z
    /// corner is nearest below it, or on an edge the first holder the tiles have.
    fn owner(&self, gx: i64, gz: i64) -> Option<(CellCoord, usize)> {
        self.holders(gx, gz)[0]
    }
}

/// The writes that take `old` to `new`, two of one tile: a run a row a channel, of the samples whose bytes differ.
fn writes(old: &TileFile, new: &TileFile) -> Vec<Write> {
    let side = old.side as usize;
    let offsets = channel_offsets(old.side);
    // A sample's bytes in a channel, padded to four.
    let bytes = |tile: &TileFile, channel: usize, index: usize| -> [u8; 4] {
        match channel {
            0 => tile.control[index].to_le_bytes(),
            1 => tile.tint[index],
            2 => {
                let [low, high] = tile.heights[index].to_le_bytes();
                [low, high, 0, 0]
            }
            _ => [tile.cover[index][0], tile.cover[index][1], 0, 0],
        }
    };
    let mut writes = Vec::new();
    for (channel, (offset, each)) in offsets.into_iter().zip(SAMPLE_BYTES).enumerate() {
        let each = each as usize;
        for j in 0..side {
            let mut run: Option<(usize, Vec<u8>)> = None;
            for i in 0..side {
                let index = j * side + i;
                let new_bytes = bytes(new, channel, index);
                if new_bytes != bytes(old, channel, index) {
                    let (_, run) = run.get_or_insert_with(|| (offset + index * each, Vec::new()));
                    run.extend_from_slice(&new_bytes[..each]);
                } else if let Some((at, bytes)) = run.take() {
                    writes.push(Write { at, bytes });
                }
            }
            if let Some((at, bytes)) = run.take() {
                writes.push(Write { at, bytes });
            }
        }
    }
    writes.sort_unstable_by_key(|write| write.at);
    writes
}

/// Lays `writes` on `tile` in order, each a tile file's offset and bytes as [`stroke`] returns them, and each held to
/// the file's write rule ([`super::tile::check_write`]): what a running game takes of a stroke pushed to it (M6 W14b), which holds
/// a tile's channels and no file. Refused, with `tile` as it was, for a write outside the file's body (the header is
/// never written) or one the format can't hold, naming the sample. Later writes land over earlier ones, so a frame's
/// dabs may be sent one after another.
pub fn apply_writes(tile: &mut TileFile, writes: &[Write]) -> Result<(), TileError> {
    let side = tile.side;
    if !(MIN_SIDE..=MAX_SIDE).contains(&side) {
        return Err(TileError::Header(format!("invalid tile side {side}")));
    }
    let samples = side as usize * side as usize;
    if [tile.control.len(), tile.tint.len(), tile.heights.len(), tile.cover.len()]
        .iter()
        .any(|&n| n != samples)
    {
        return Err(TileError::Header("channel lengths don't match the tile side".to_owned()));
    }
    let [control, tint, heights, cover] = channel_offsets(side);
    // All write constraints are per byte (unused control bits, edge bits, tint
    // alpha). Every overlap of valid writes is valid too. Check all of them
    // against the original channels before changing the first byte.
    for write in writes {
        check_body_write(side, write.at, &write.bytes, |place| {
            if place < tint {
                let offset = place - control;
                tile.control[offset / 4].to_le_bytes()[offset % 4]
            } else {
                let offset = place - tint;
                tile.tint[offset / 4][offset % 4]
            }
        })?;
    }
    for write in writes {
        for (at, &value) in (write.at..).zip(&write.bytes) {
            if at < tint {
                let offset = at - control;
                let word = &mut tile.control[offset / 4];
                let mut bytes = word.to_le_bytes();
                bytes[offset % 4] = value;
                *word = u32::from_le_bytes(bytes);
            } else if at < heights {
                let offset = at - tint;
                tile.tint[offset / 4][offset % 4] = value;
            } else if at < cover {
                let offset = at - heights;
                let word = &mut tile.heights[offset / 2];
                let mut bytes = word.to_le_bytes();
                bytes[offset % 2] = value;
                *word = u16::from_le_bytes(bytes);
            } else {
                let offset = at - cover;
                tile.cover[offset / 2][offset % 2] = value;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
