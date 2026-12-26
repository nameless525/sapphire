//! Foliage strokes (M6 G7): a level designer's hand over what the rules place, thinning a kind where it's
//! painted down and filling it back where it's painted up, never past what the rules place there.
//!
//! **The tile.** Strokes are kept in a binary tile a cell (`<name>.<x>.<z>.foliagetile`), which a foliage
//! document names by its sidecar's ID in its `strokes` ([`StrokeTileEntry`]). A tile holds a byte a kind for each
//! square of a 2 m lattice over world space ([`SQUARE`]) that its cell's square meets: 255 is "as the rules place",
//! 0 "none", and a byte between keeps that share of them. Its kinds are slots named by the hash of a kind's name
//! ([`kind_key`]), [`SLOTS`] of them, claimed by the first stroke of a kind in the cell and free again once that
//! kind's plane is back to 255 everywhere, so a tile is the same size whatever the document's kinds and a kind
//! renamed or taken out leaves its strokes unread rather than on another kind; with every slot taken, a stroke
//! claims one of a kind the document no longer has, its plane cleared ([`paint_for`]). A 64 m cell's tile is
//! `24 + 8 · 8 + 8 · 32 · 32` bytes, 8,280. A cell whose side isn't a whole number of squares shares its edge
//! squares with its neighbours' tiles, and holds one more a side.
//!
//! **Applied after the rules.** [`StrokeTile::keeps`] is asked of each plant a cell's rules and grass placed, after
//! every rule (so a stroke moves no plant it keeps, and never lets one rule's plants in where it took another
//! rule's out): a plant stays if its kind's byte at its square passes a draw from its stable ID, a hash of its
//! rule and its lattice square. A stroke down to a byte keeps a subset of what a stroke to a higher byte keeps,
//! so painting thins and fills without moving a survivor or changing an ID, and 255 keeps every one.
//!
//! **A stroke** ([`paint`]) is a capsule across the ground, `from` to `to` at `radius`: it sets one kind's byte
//! at every square whose centre is within it, in every tile that holds the square (a square on a seam between
//! two cells is in both their tiles, and both get it). It comes to writes of bytes at offsets, one run a row a
//! tile, which the editor's binary documents (`sapphire_document::binary`) hold as one step of undo.
//!
//! Everything here is integer arithmetic and correctly rounded `f32`, so a cook reads a tile the same everywhere.

use bevy_reflect::Reflect;
use sapphire_core::Name;
use sapphire_serialize::AssetId;
use serde::{Deserialize, Serialize};

use super::Placed;
use crate::grid::{CellCoord, Grid, MAX_COORDINATE};

/// A stroke square's side, in metres: a tile holds a byte a kind for each square of this lattice over world space.
pub const SQUARE: f32 = 2.0;
/// How many kinds a tile can hold strokes of. A slot whose kind is back to as the rules place is free again, and
/// one whose kind the document no longer has can be claimed again ([`paint_for`]).
pub const SLOTS: usize = 8;
/// What a tile's name ends with.
pub const TILE_SUFFIX: &str = ".foliagetile";
/// A byte meaning "as the rules place".
pub const AS_PLACED: u8 = u8::MAX;
/// A tile's first bytes.
const MAGIC: &[u8; 4] = b"SFST";
/// The tile format's version.
const VERSION: u16 = 1;
/// A tile's header: magic, version, side, cell X and Z, slots and the grid's cell size (an `f32`'s bits), since a
/// side in squares is the same for several cell sizes (29 m's and 32 m's are both 16).
pub const HEADER: usize = 24;
/// The widest a stroke may be, in metres.
pub const MAX_RADIUS: f32 = 256.0;
/// The longest a stroke may be, in metres: with [`MAX_RADIUS`], its box is at most 1,536 m a side, so the cells it
/// may reach are bounded before a tile is written (384² on a 4 m grid, 2,304 on a 32 m one).
pub const MAX_LENGTH: f32 = 1024.0;

/// One of a foliage document's tiles of strokes: the cell it holds and the tile's sidecar ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct StrokeTileEntry {
    /// Its cell's `[x, z]` on the zone's grid.
    pub cell: [i32; 2],
    /// The tile's sidecar ID.
    pub tile: AssetId,
}

/// The key a tile names a kind by: its name's hash, never 0, which is a free slot.
#[must_use]
pub fn kind_key(name: &str) -> u64 {
    Name::new(name).as_u64().max(1)
}

/// The squares a side a tile holds on `grid`: those its cell's square meets, whichever cell.
#[must_use]
pub fn side(grid: Grid) -> u32 {
    let squares = grid.cell_size / SQUARE;
    // An even side meets `size / 2` squares; any other may meet one more, as its edges fall inside squares.
    squares.ceil() as u32 + u32::from(squares.fract() != 0.0)
}

/// The world-space square `(x, z)` a point is in.
#[must_use]
pub fn square_of(x: f32, z: f32) -> [i32; 2] {
    [(x / SQUARE).floor() as i32, (z / SQUARE).floor() as i32]
}

/// The first square, in X and Z, a cell's tile holds.
fn first_square(grid: Grid, cell: CellCoord) -> [i32; 2] {
    square_of(cell.x as f32 * grid.cell_size, cell.z as f32 * grid.cell_size)
}

/// The bytes of a new tile for `cell` on `grid`: every kind as the rules place, every slot free.
#[must_use]
pub fn new_tile(grid: Grid, cell: CellCoord) -> Vec<u8> {
    let side = side(grid);
    let plane = (side * side) as usize;
    let mut bytes = Vec::with_capacity(HEADER + SLOTS * 8 + SLOTS * plane);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&(side as u16).to_le_bytes());
    bytes.extend_from_slice(&cell.x.to_le_bytes());
    bytes.extend_from_slice(&cell.z.to_le_bytes());
    bytes.extend_from_slice(&(SLOTS as u32).to_le_bytes());
    bytes.extend_from_slice(&grid.cell_size.to_bits().to_le_bytes());
    bytes.resize(HEADER + SLOTS * 8, 0);
    bytes.resize(HEADER + SLOTS * 8 + SLOTS * plane, AS_PLACED);
    bytes
}

/// A tile's bytes, checked and read in place.
#[derive(Clone, Copy, Debug)]
pub struct StrokeTile<'a> {
    bytes: &'a [u8],
    side: u32,
    cell: CellCoord,
    /// Its grid's cell size, in metres.
    cell_size: f32,
}

impl<'a> StrokeTile<'a> {
    /// Reads and checks a tile: its header, its size, its slots' keys unique, and a free slot's plane as the rules
    /// place. Whether its side is its zone's grid's is [`Self::check_on`]'s.
    pub fn read(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() < HEADER || &bytes[..4] != MAGIC {
            return Err("it isn't a foliage tile: its header doesn't read".to_owned());
        }
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != VERSION {
            return Err(format!("it's a foliage tile of version {version}, and this reads {VERSION}"));
        }
        let side = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let cell = CellCoord { x: word(8) as i32, z: word(12) as i32 };
        let cell_size = f32::from_bits(word(20));
        if word(16) as usize != SLOTS || side == 0 || !(cell_size.is_finite() && cell_size > 0.0) {
            return Err(format!(
                "its header names {} slots, a side of {side} or a cell of {cell_size} m",
                word(16)
            ));
        }
        let tile = Self { bytes, side, cell, cell_size };
        let size = HEADER + SLOTS * 8 + SLOTS * tile.plane();
        if bytes.len() != size {
            return Err(format!("it's {} bytes, and its header gives {size}", bytes.len()));
        }
        for slot in 0..SLOTS {
            let key = tile.key(slot);
            if key == 0 && tile.plane_of(slot).iter().any(|&byte| byte != AS_PLACED) {
                return Err(format!("slot {slot} is free but holds strokes"));
            }
            if key != 0 && (0..slot).any(|earlier| tile.key(earlier) == key) {
                return Err(format!("slot {slot} names a kind an earlier slot does"));
            }
        }
        Ok(tile)
    }

    /// Checks it's the tile of `cell` on `grid`.
    pub fn check_on(&self, grid: Grid, cell: CellCoord) -> Result<(), String> {
        if self.cell != cell {
            return Err(format!(
                "it holds cell ({}, {}), not ({}, {})",
                self.cell.x, self.cell.z, cell.x, cell.z
            ));
        }
        if self.cell_size.to_bits() != grid.cell_size.to_bits() {
            return Err(format!(
                "it's a tile of a grid of {} m cells, and this zone's are {} m",
                self.cell_size, grid.cell_size
            ));
        }
        if self.side != side(grid) {
            return Err(format!(
                "it's {} squares a side, and a {} m cell's is {}",
                self.side,
                grid.cell_size,
                side(grid)
            ));
        }
        Ok(())
    }

    /// The cell it holds.
    #[must_use]
    pub const fn cell(&self) -> CellCoord {
        self.cell
    }

    /// Squares a side.
    #[must_use]
    pub const fn side(&self) -> u32 {
        self.side
    }

    fn plane(&self) -> usize {
        (self.side * self.side) as usize
    }

    /// The key of the kind slot `slot` holds strokes of: 0 if it's free.
    #[must_use]
    pub fn key(&self, slot: usize) -> u64 {
        let at = HEADER + slot * 8;
        u64::from_le_bytes(self.bytes[at..at + 8].try_into().expect("eight bytes"))
    }

    /// The slot holding the strokes of the kind of key `key`.
    #[must_use]
    pub fn slot_of(&self, key: u64) -> Option<usize> {
        (0..SLOTS).find(|&slot| self.key(slot) == key)
    }

    fn plane_at(&self, slot: usize) -> usize {
        HEADER + SLOTS * 8 + slot * self.plane()
    }

    /// Slot `slot`'s bytes, row by row from the cell's −Z edge, each row from its −X edge.
    #[must_use]
    pub fn plane_of(&self, slot: usize) -> &'a [u8] {
        let at = self.plane_at(slot);
        &self.bytes[at..at + self.plane()]
    }

    /// The byte of slot `slot` at world square `square`, which must be one it holds, on `grid`.
    fn byte(&self, grid: Grid, slot: usize, square: [i32; 2]) -> u8 {
        let [fx, fz] = first_square(grid, self.cell);
        let limit = self.side as i32 - 1;
        let (x, z) = ((square[0] - fx).clamp(0, limit), (square[1] - fz).clamp(0, limit));
        self.plane_of(slot)[(z * self.side as i32 + x) as usize]
    }

    /// Whether the plant `plant` of a set of this cell on `grid` stays: `keys` are its document's kinds' keys,
    /// by index (see the [module docs](self)).
    #[must_use]
    pub fn keeps(&self, grid: Grid, keys: &[u64], plant: &Placed) -> bool {
        let Some(slot) = keys.get(plant.kind as usize).and_then(|&key| self.slot_of(key)) else {
            return true;
        };
        let [x, _, z] = plant.instance.position;
        keeps(plant.id, self.byte(grid, slot, square_of(x, z)))
    }
}

/// Whether a plant of stable ID `id` stays where its kind's byte is `density`: its draw, the low 24 bits of a hash
/// of its ID, under `density / 255` of the way, so 255 keeps every one and 0 none.
#[must_use]
pub fn keeps(id: u64, density: u8) -> bool {
    let draw = super::place::mix(id ^ 0x57f0_ce5d_a7a1_b0e5) & 0x00ff_ffff;
    draw * u64::from(AS_PLACED) < u64::from(density) << 24
}

/// One write a stroke makes to a tile: `bytes` at `at`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub at: usize,
    pub bytes: Vec<u8>,
}

/// A stroke across the ground: a capsule from `from` to `to` of `radius` metres, in X and Z, setting one kind's
/// byte to `density`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub radius: f32,
    pub density: u8,
}

impl Stroke {
    /// Whether its numbers are ones a stroke may have, or what's wrong.
    pub fn check(&self) -> Result<(), String> {
        let inside = |value: f32| value.is_finite() && value.abs() <= MAX_COORDINATE;
        if !self.from.iter().chain(&self.to).all(|&value| inside(value)) {
            return Err(format!("its ends must be finite and within {MAX_COORDINATE} m"));
        }
        if !(self.radius.is_finite() && self.radius > 0.0 && self.radius <= MAX_RADIUS) {
            return Err(format!("its radius, {}, must be above 0 and at most {MAX_RADIUS} m", self.radius));
        }
        let [dx, dz] = [self.to[0] - self.from[0], self.to[1] - self.from[1]];
        let length = (dx * dx + dz * dz).sqrt();
        if length > MAX_LENGTH {
            return Err(format!("it's {length} m long, and a stroke may be at most {MAX_LENGTH} m"));
        }
        Ok(())
    }

    /// The cells on `grid` whose tiles hold a square it may reach, by ascending `[x, z]`.
    #[must_use]
    pub fn cells(&self, grid: Grid) -> Vec<CellCoord> {
        let [low, high] = self.squares();
        // Each square's own cells: those its corners are in, a square on a seam being in both.
        let corner = |square: i32| square as f32 * SQUARE;
        let min = grid.cell_of([corner(low[0]), 0.0, corner(low[1])]);
        let max = grid.cell_of([corner(high[0] + 1), 0.0, corner(high[1] + 1)]);
        let mut cells = Vec::new();
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                let cell = CellCoord { x, z };
                let [fx, fz] = first_square(grid, cell);
                let side = side(grid) as i32;
                let meets = fx <= high[0] && low[0] < fx + side && fz <= high[1] && low[1] < fz + side;
                if meets {
                    cells.push(cell);
                }
            }
        }
        cells.sort_unstable();
        cells
    }

    /// The squares whose bounds hold every square it may reach: its capsule's bounds.
    fn squares(&self) -> [[i32; 2]; 2] {
        let low = [self.from[0].min(self.to[0]) - self.radius, self.from[1].min(self.to[1]) - self.radius];
        let high = [self.from[0].max(self.to[0]) + self.radius, self.from[1].max(self.to[1]) + self.radius];
        [square_of(low[0], low[1]), square_of(high[0], high[1])]
    }

    /// Whether the square `(x, z)`'s centre is within it.
    fn holds(&self, x: i32, z: i32) -> bool {
        let centre = [(x as f32 + 0.5) * SQUARE, (z as f32 + 0.5) * SQUARE];
        let along = [self.to[0] - self.from[0], self.to[1] - self.from[1]];
        let to_centre = [centre[0] - self.from[0], centre[1] - self.from[1]];
        let length = along[0] * along[0] + along[1] * along[1];
        let t = if length > 0.0 {
            ((to_centre[0] * along[0] + to_centre[1] * along[1]) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let off = [to_centre[0] - along[0] * t, to_centre[1] - along[1] * t];
        off[0] * off[0] + off[1] * off[1] <= self.radius * self.radius
    }
}

/// The writes that paint `stroke` of the kind named `kind` onto `tile`, the tile of its cell on `grid`: its slot's
/// key first if the kind has none here yet (taking the first free slot, or the first whose plane is back to as the
/// rules place), then one run a row it reaches. Refused if every slot holds strokes of another kind.
pub fn paint(tile: &StrokeTile<'_>, grid: Grid, kind: &str, stroke: &Stroke) -> Result<Vec<Write>, String> {
    let held: Vec<u64> = (0..SLOTS).map(|slot| tile.key(slot)).collect();
    paint_for(tile, grid, kind, stroke, &held)
}

/// [`paint`], for a document whose kinds' keys are `kinds`: a slot whose kind is none of them (renamed or taken
/// out, so no stroke can paint it back) is free too, its plane set back to as the rules place as it's claimed.
pub fn paint_for(
    tile: &StrokeTile<'_>,
    grid: Grid,
    kind: &str,
    stroke: &Stroke,
    kinds: &[u64],
) -> Result<Vec<Write>, String> {
    stroke.check()?;
    let key = kind_key(kind);
    let mut writes = Vec::new();
    let mut cleared = false;
    let slot = match tile.slot_of(key) {
        Some(slot) => slot,
        None => {
            let free = (0..SLOTS).find(|&slot| tile.key(slot) == 0).or_else(|| {
                (0..SLOTS).find(|&slot| tile.plane_of(slot).iter().all(|&byte| byte == AS_PLACED))
            });
            let gone = || (0..SLOTS).find(|&slot| !kinds.contains(&tile.key(slot)));
            let (slot, clear) = match free {
                Some(slot) => (slot, false),
                None => match gone() {
                    Some(slot) => (slot, true),
                    None => {
                        return Err(format!(
                            "cell ({}, {}) holds strokes of {SLOTS} other kinds already: paint one back to as placed",
                            tile.cell.x, tile.cell.z
                        ));
                    }
                },
            };
            writes.push(Write { at: HEADER + slot * 8, bytes: key.to_le_bytes().to_vec() });
            if clear {
                writes.push(Write { at: tile.plane_at(slot), bytes: vec![AS_PLACED; tile.plane()] });
                cleared = true;
            }
            slot
        }
    };
    let [fx, fz] = first_square(grid, tile.cell);
    let side = tile.side as i32;
    let [low, high] = stroke.squares();
    let plane = tile.plane_of(slot);
    for z in low[1].max(fz)..=high[1].min(fz + side - 1) {
        let row = (z - fz) * side;
        let mut run: Option<(i32, Vec<u8>)> = None;
        for x in low[0].max(fx)..=high[0].min(fx + side - 1) {
            let index = (row + x - fx) as usize;
            let previous = if cleared { AS_PLACED } else { plane[index] };
            if stroke.holds(x, z) && previous != stroke.density {
                let (_, bytes) = run.get_or_insert_with(|| (x, Vec::new()));
                // A run's squares follow each other: a gap closes it.
                bytes.push(stroke.density);
                continue;
            }
            if let Some((start, bytes)) = run.take() {
                writes.push(Write { at: tile.plane_at(slot) + (row + start - fx) as usize, bytes });
            }
        }
        if let Some((start, bytes)) = run.take() {
            writes.push(Write { at: tile.plane_at(slot) + (row + start - fx) as usize, bytes });
        }
    }
    // A stroke that changes no byte claims no slot.
    let claim = if cleared { 2 } else { 1 };
    if writes.len() == claim && tile.slot_of(key).is_none() {
        writes.clear();
    }
    Ok(writes)
}

/// Applies `writes` to `bytes`, as a binary document would: for tests and tools that hold a tile's bytes alone.
pub fn apply(bytes: &mut [u8], writes: &[Write]) {
    for write in writes {
        bytes[write.at..write.at + write.bytes.len()].copy_from_slice(&write.bytes);
    }
}
