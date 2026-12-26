//! A terrain tile: the source file a cell's ground is authored in, its control map's bits, and the tile a cook
//! makes of it ([`TerrainTile`], `.sterrain`).
//!
//! # The file
//!
//! Flat, little-endian and uncompressed, so a region of a tile is a set of byte ranges an editor can save and
//! undo by (T13a's binary documents, W14's edits). Version 1:
//!
//! | Bytes | Field |
//! |---|---|
//! | 0..4 | magic, `STIL` |
//! | 4..8 | version, a `u32`: 1 |
//! | 8..12 | `side`, a `u32`: samples a side, the zone's `cell_size / 1 m + 1` |
//! | 12..16 | channel count, a `u32`: 4 |
//! | 16..48 | four channel records, each a byte offset from the file's start and its bytes a sample (two `u32`s), in the channels' order below |
//! | 48..52 | the body's length, a `u32`: every byte after the header, `side² × 12` |
//! | 52..64 | reserved, zero |
//! | 64.. | the channels, one after another, each `side × side` samples |
//!
//! Each channel is planar and row-major: sample `(i, j)` (`i` along +X, `j` along +Z, from the cell's −X, −Z
//! corner, a metre apart) is at `offset + (j × side + i) × bytes`. In the file's order, the four-byte channels
//! first so every channel starts on its own alignment:
//!
//! 1. **control**, a `u32` a sample: the control map ([`Control`]).
//! 2. **tint**, four bytes: an sRGB colour the layers' albedo is multiplied by, white for none; the fourth byte
//!    is spare (written 255).
//! 3. **heights**, a `u16`: 0 is the terrain document's `heights.min` and 65,535 its `max`.
//! 4. **cover**, two bytes: a grass density (0 none, 255 full) and the cover layer it's of, which grass and
//!    scatter read (G1, W15); a cook carries both and checks neither. The layer is an index into the zone's
//!    foliage document's `layers` (M6 W15a), so reordering those layers remaps every painted sample's grass.
//!
//! A 65-sample tile (a 64 m cell) is 64 + 65² × 12 = 50,764 bytes. Any other length, magic, version, count or
//! channel record or body length is refused, as is a reserved byte set. So a binary document (T13a) can check a
//! tile from its first 64 bytes, and keep every write past them: the magic at 0, the version at 4, the side at
//! 8 and the body's length at 48.
//!
//! # The control map
//!
//! A `u32` a sample, this engine's own packing:
//!
//! | Bits | Field |
//! |---|---|
//! | 0..3 | base layer, an index into the layer table |
//! | 3 | spare |
//! | 4..7 | overlay layer, likewise |
//! | 7 | spare |
//! | 8..16 | blend: the overlay's weight over the base, 0 the base alone and 255 the overlay alone |
//! | 16 | hole: the square whose −X, −Z corner this sample is has no ground (drawn or collided) |
//! | 17 | no navigation: that square stays out of the navmesh (W12c) |
//! | 18..32 | spare |
//!
//! Spare bits are clear, and a cook refuses one set, so a later meaning can take one. A tile's last column and
//! last row are corners of no square of its own (the neighbour's squares start there), so their hole and
//! no-navigation bits are clear too. A layer index is held below the table's length on every cook.
//!
//! # Halving
//!
//! The mobile cook keeps every second sample ([`halve`]): sample `(i, j)` of a halved tile is `(2i, 2j)` of the
//! source, heights, layers, blend, tint and cover alike, so a phone's ground passes through the simulation's
//! own heights at every sample it keeps, and two neighbours' shared edge stays shared. A halved square, four of
//! the source's, is a hole if any of them is (a phone never draws ground where the simulation has none), and
//! keeps no navigation likewise.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;

use super::{HeightRange, SPACING, metres};
use crate::document::ZoneError;
use crate::grid::CellCoord;

/// Conventional file extension for a cooked tile.
pub const TERRAIN_TILE_EXTENSION: &str = "sterrain";

/// What a tile's source's file name ends with.
pub const TILE_SUFFIX: &str = ".tile";

/// The file's first four bytes.
pub const MAGIC: [u8; 4] = *b"STIL";

/// The file's version.
pub const FILE_VERSION: u32 = 1;

/// The header's length in bytes: where the first channel starts.
pub const HEADER_LEN: usize = 64;

/// Where the header holds the body's length.
pub const BODY_AT: usize = 48;

/// How many channels a file holds.
pub const CHANNELS: u32 = 4;

/// Each channel's bytes a sample, in the file's order: control, tint, heights, cover.
pub const SAMPLE_BYTES: [u32; 4] = [4, 4, 2, 2];

/// The bytes a sample takes across every channel.
pub const BYTES_PER_SAMPLE: usize = 12;

/// What the mobile cook keeps of a source's samples: one in this many along each axis.
pub const MOBILE_STEP: u32 = 2;

/// The fewest and most samples a tile's side may have: a 2 m cell's and a 1,024 m cell's.
pub const MIN_SIDE: u32 = 3;
pub const MAX_SIDE: u32 = 1025;

/// One sample's control map, unpacked (see the [module docs](self#the-control-map)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Control {
    pub base: u8,
    pub overlay: u8,
    pub blend: u8,
    pub hole: bool,
    pub no_navigation: bool,
}

impl Control {
    const LAYER_MASK: u32 = 0b111;
    const OVERLAY_SHIFT: u32 = 4;
    const BLEND_SHIFT: u32 = 8;
    /// Set where the square this sample starts has no ground.
    pub const HOLE: u32 = 1 << 16;
    /// Set where that square keeps out of the navmesh.
    pub const NO_NAVIGATION: u32 = 1 << 17;
    /// Every bit with a meaning.
    pub const USED: u32 = Self::LAYER_MASK
        | Self::LAYER_MASK << Self::OVERLAY_SHIFT
        | 0xff << Self::BLEND_SHIFT
        | Self::HOLE
        | Self::NO_NAVIGATION;

    /// Its bits. Layers past 7 are cut to their low three bits: the table holds at most eight.
    #[must_use]
    pub fn pack(self) -> u32 {
        (u32::from(self.base) & Self::LAYER_MASK)
            | (u32::from(self.overlay) & Self::LAYER_MASK) << Self::OVERLAY_SHIFT
            | u32::from(self.blend) << Self::BLEND_SHIFT
            | if self.hole { Self::HOLE } else { 0 }
            | if self.no_navigation { Self::NO_NAVIGATION } else { 0 }
    }

    /// Its fields, whatever its spare bits hold.
    #[must_use]
    pub fn unpack(bits: u32) -> Self {
        Self {
            base: (bits & Self::LAYER_MASK) as u8,
            overlay: (bits >> Self::OVERLAY_SHIFT & Self::LAYER_MASK) as u8,
            blend: (bits >> Self::BLEND_SHIFT) as u8,
            hole: bits & Self::HOLE != 0,
            no_navigation: bits & Self::NO_NAVIGATION != 0,
        }
    }
}

/// What's wrong with a tile, by where in it.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum TileError {
    #[error("its header {0}")]
    Header(String),
    #[error("it's {found} samples a side, and a {cell_size} m cell's tile is {expected}")]
    Side { found: u32, expected: u32, cell_size: f32 },
    #[error("sample ({i}, {j}) {problem}")]
    Sample { i: u32, j: u32, problem: String },
    /// A write that would reach past its body, or into its header (M6 W14b: a push's write comes from a peer).
    #[error("a write of {len} bytes at byte {at} lies outside its body, bytes {HEADER_LEN} to {file}")]
    Outside { at: usize, len: usize, file: usize },
}

/// A source tile, read (see the [module docs](self#the-file)): each channel `side × side`, row after row along
/// +Z.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileFile {
    pub side: u32,
    pub control: Vec<u32>,
    pub tint: Vec<[u8; 4]>,
    pub heights: Vec<u16>,
    pub cover: Vec<[u8; 2]>,
}

/// Each channel's byte offset in a file of `side` samples a side, in the file's order.
#[must_use]
pub fn channel_offsets(side: u32) -> [usize; 4] {
    let samples = side as usize * side as usize;
    let mut offsets = [0; 4];
    let mut at = HEADER_LEN;
    for (offset, bytes) in offsets.iter_mut().zip(SAMPLE_BYTES) {
        *offset = at;
        at += samples * bytes as usize;
    }
    offsets
}

/// A file's whole length at `side` samples a side.
#[must_use]
pub fn file_len(side: u32) -> usize {
    HEADER_LEN + side as usize * side as usize * BYTES_PER_SAMPLE
}

impl TileFile {
    /// A flat tile of `side` samples a side, every sample `control`, `tint`, `height` and `cover`.
    #[must_use]
    pub fn filled(side: u32, control: Control, tint: [u8; 4], height: u16, cover: [u8; 2]) -> Self {
        let samples = side as usize * side as usize;
        Self {
            side,
            control: vec![control.pack(); samples],
            tint: vec![tint; samples],
            heights: vec![height; samples],
            cover: vec![cover; samples],
        }
    }

    /// Reads a file, checking its header and its length, not its samples ([`Self::check`]).
    pub fn read(bytes: &[u8]) -> Result<Self, TileError> {
        let header = |problem: String| TileError::Header(problem);
        if bytes.len() < HEADER_LEN {
            return Err(header(format!("needs {HEADER_LEN} bytes, and the file has {}", bytes.len())));
        }
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
        if bytes[..4] != MAGIC {
            return Err(header(format!("starts {:?}, not a tile's {:?}", &bytes[..4], MAGIC)));
        }
        if word(4) != FILE_VERSION {
            return Err(header(format!("is version {}, and this reads {FILE_VERSION}", word(4))));
        }
        let side = word(8);
        if !(MIN_SIDE..=MAX_SIDE).contains(&side) {
            return Err(header(format!("says {side} samples a side, not {MIN_SIDE} to {MAX_SIDE}")));
        }
        if word(12) != CHANNELS {
            return Err(header(format!("says {} channels, not {CHANNELS}", word(12))));
        }
        let offsets = channel_offsets(side);
        for (channel, (offset, bytes_each)) in offsets.into_iter().zip(SAMPLE_BYTES).enumerate() {
            let at = 16 + channel * 8;
            if word(at) as usize != offset || word(at + 4) != bytes_each {
                return Err(header(format!(
                    "puts channel {channel} at byte {} with {} bytes a sample, not {offset} with {bytes_each}",
                    word(at),
                    word(at + 4)
                )));
            }
        }
        let body = file_len(side) - HEADER_LEN;
        if word(BODY_AT) as usize != body {
            return Err(header(format!(
                "says its body is {} bytes, and {side} samples a side is {body}",
                word(BODY_AT)
            )));
        }
        if bytes[BODY_AT + 4..HEADER_LEN].iter().any(|&byte| byte != 0) {
            return Err(header("sets a reserved byte".to_owned()));
        }
        if bytes.len() != file_len(side) {
            let problem = format!(
                "says {side} samples a side, {} bytes, and the file has {}",
                file_len(side),
                bytes.len()
            );
            return Err(header(problem));
        }
        let channel = |index: usize, each: usize| {
            let start = offsets[index];
            bytes[start..start + side as usize * side as usize * each].chunks_exact(each)
        };
        Ok(Self {
            side,
            control: channel(0, 4).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes"))).collect(),
            tint: channel(1, 4).map(|b| b.try_into().expect("four bytes")).collect(),
            heights: channel(2, 2).map(|b| u16::from_le_bytes(b.try_into().expect("two bytes"))).collect(),
            cover: channel(3, 2).map(|b| b.try_into().expect("two bytes")).collect(),
        })
    }

    /// The file's bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(file_len(self.side));
        bytes.extend_from_slice(&MAGIC);
        bytes.extend_from_slice(&FILE_VERSION.to_le_bytes());
        bytes.extend_from_slice(&self.side.to_le_bytes());
        bytes.extend_from_slice(&CHANNELS.to_le_bytes());
        for (offset, each) in channel_offsets(self.side).into_iter().zip(SAMPLE_BYTES) {
            bytes.extend_from_slice(&(offset as u32).to_le_bytes());
            bytes.extend_from_slice(&each.to_le_bytes());
        }
        bytes.extend_from_slice(&((file_len(self.side) - HEADER_LEN) as u32).to_le_bytes());
        bytes.resize(HEADER_LEN, 0);
        bytes.extend(self.control.iter().flat_map(|value| value.to_le_bytes()));
        bytes.extend(self.tint.iter().flatten());
        bytes.extend(self.heights.iter().flat_map(|value| value.to_le_bytes()));
        bytes.extend(self.cover.iter().flatten());
        bytes
    }

    fn index(&self, i: u32, j: u32) -> usize {
        (j * self.side + i) as usize
    }

    /// Where `(i, j)` is in each channel: `j × side + i`.
    #[must_use]
    pub fn index_of(&self, i: u32, j: u32) -> usize {
        self.index(i, j)
    }

    /// The height at `(i, j)`, in steps of the document's range.
    #[must_use]
    pub fn height(&self, i: u32, j: u32) -> u16 {
        self.heights[self.index(i, j)]
    }

    /// The control map at `(i, j)`.
    #[must_use]
    pub fn control(&self, i: u32, j: u32) -> Control {
        Control::unpack(self.control[self.index(i, j)])
    }

    /// Checks its samples for a cook: `side` samples a side on a `cell_size` m grid, no spare bit of a control map
    /// set, each tint's spare byte 255, its layers below `layers`, and no hole or no-navigation bit on its last column or row.
    pub fn check(&self, expected: u32, cell_size: f32, layers: usize) -> Result<(), TileError> {
        if self.side != expected {
            return Err(TileError::Side { found: self.side, expected, cell_size });
        }
        let side = self.side;
        for j in 0..side {
            for i in 0..side {
                let bits = self.control[self.index(i, j)];
                let problem = |problem: String| TileError::Sample { i, j, problem };
                if bits & !Control::USED != 0 {
                    return Err(problem(format!(
                        "sets spare bits {:#010x} of its control map",
                        bits & !Control::USED
                    )));
                }
                let spare = self.tint[self.index(i, j)][3];
                if spare != 255 {
                    return Err(problem(format!("sets its tint's spare fourth byte to {spare}, not 255")));
                }
                let control = Control::unpack(bits);
                for (what, layer) in [("base", control.base), ("overlay", control.overlay)] {
                    if usize::from(layer) >= layers {
                        return Err(problem(format!(
                            "names {what} layer {layer}, past the table's {layers}"
                        )));
                    }
                }
                if marks_missing_square(side, i, j, bits) {
                    let problem =
                        "marks a hole or no navigation on its last column or row, which start no square";
                    return Err(TileError::Sample { i, j, problem: problem.to_owned() });
                }
            }
        }
        Ok(())
    }
}

fn marks_missing_square(side: u32, i: u32, j: u32, bits: u32) -> bool {
    (i == side - 1 || j == side - 1) && bits & (Control::HOLE | Control::NO_NAVIGATION) != 0
}

/// Whether `new` may go at `at` of `bytes`, a whole file [`TileFile::read`] passes, past its header (M6 W14, the
/// editor's binary documents): each control word it writes, whole or in part, keeps its spare bits clear and, on
/// the last column or row, its square's bits too; each tint it writes keeps its spare fourth byte at 255. Heights
/// and cover take any bytes, and a layer index any of its three bits (a cook holds it below the table's length).
/// Names the sample it refuses.
pub fn check_write(bytes: &[u8], at: usize, new: &[u8]) -> Result<(), TileError> {
    let Some(side) = bytes.get(8..12).map(|word| u32::from_le_bytes(word.try_into().expect("four bytes")))
    else {
        return Err(TileError::Header("is too short to read".to_owned()));
    };
    if !(MIN_SIDE..=MAX_SIDE).contains(&side) || file_len(side) != bytes.len() {
        return Err(TileError::Header("the file length doesn't match its side".to_owned()));
    }
    check_body_write(side, at, new, |place| bytes[place])
}

pub(super) fn check_body_write(
    side: u32,
    at: usize,
    new: &[u8],
    read: impl Fn(usize) -> u8,
) -> Result<(), TileError> {
    let file = file_len(side);
    let len = new.len();
    let Some(end) = at.checked_add(len).filter(|&end| at >= HEADER_LEN && end <= file) else {
        return Err(TileError::Outside { at, len, file });
    };
    let samples = side as usize * side as usize;
    let [control, tint, ..] = channel_offsets(side);
    // The bytes at `from..from + 4` once the write lands.
    let landed = |from: usize| -> [u8; 4] {
        std::array::from_fn(|k| {
            let place = from + k;
            if (at..end).contains(&place) { new[place - at] } else { read(place) }
        })
    };
    // The samples of a channel at `offset` the write meets.
    let met = |offset: usize| {
        let first = at.max(offset).saturating_sub(offset) / 4;
        let last = end.min(offset + samples * 4).saturating_sub(offset).div_ceil(4);
        first..last.max(first)
    };
    for index in met(control) {
        let (i, j) = (index as u32 % side, index as u32 / side);
        let bits = u32::from_le_bytes(landed(control + index * 4));
        let problem = |problem: String| Err(TileError::Sample { i, j, problem });
        if bits & !Control::USED != 0 {
            return problem(format!(
                "would set spare bits {:#010x} of its control map",
                bits & !Control::USED
            ));
        }
        if marks_missing_square(side, i, j, bits) {
            return problem(
                "would mark a hole or no navigation on its last column or row, which start no square"
                    .to_owned(),
            );
        }
    }
    for index in met(tint) {
        let spare = landed(tint + index * 4)[3];
        if spare != 255 {
            let (i, j) = (index as u32 % side, index as u32 / side);
            let problem = format!("would set its tint's spare fourth byte to {spare}, not 255");
            return Err(TileError::Sample { i, j, problem });
        }
    }
    Ok(())
}

/// `tile` at the mobile cook's spacing (see the [module docs](self#halving)): `(side − 1) / 2 + 1` samples a side,
/// its source's `side − 1` even.
#[must_use]
pub fn halve(tile: &TileFile) -> TileFile {
    let side = tile.side;
    let half = (side - 1) / MOBILE_STEP + 1;
    let samples = half as usize * half as usize;
    let mut halved = TileFile {
        side: half,
        control: Vec::with_capacity(samples),
        tint: Vec::with_capacity(samples),
        heights: Vec::with_capacity(samples),
        cover: Vec::with_capacity(samples),
    };
    for j in 0..half {
        for i in 0..half {
            let (si, sj) = (i * MOBILE_STEP, j * MOBILE_STEP);
            let at = tile.index(si, sj);
            let mut control = Control::unpack(tile.control[at]);
            let (mut hole, mut no_navigation) = (false, false);
            if i < half - 1 && j < half - 1 {
                for dj in 0..MOBILE_STEP {
                    for di in 0..MOBILE_STEP {
                        let square = tile.control(si + di, sj + dj);
                        hole |= square.hole;
                        no_navigation |= square.no_navigation;
                    }
                }
            }
            control.hole = hole;
            control.no_navigation = no_navigation;
            halved.control.push(control.pack());
            halved.tint.push(tile.tint[at]);
            halved.heights.push(tile.heights[at]);
            halved.cover.push(tile.cover[at]);
        }
    }
    halved
}

/// A cell's tile, cooked (`.sterrain`): a sub-asset of its zone, at the cook's spacing, every channel as its
/// source's (see the [module docs](self#the-file)) and the same order. An rkyv archive read in place; each
/// channel uploads as it lies.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::zone"]
pub struct TerrainTile {
    /// Its cell, `[x, z]`.
    pub coord: [i32; 2],
    /// Samples a side.
    pub side: u32,
    /// Between samples, in metres: 1 on the desktop cook, 2 on the mobile.
    pub spacing: f32,
    /// What a height of 0 and of 65,535 are, in metres, as its zone's.
    pub height_min: f32,
    pub height_max: f32,
    pub control: Vec<u32>,
    pub tint: Vec<[u8; 4]>,
    pub heights: Vec<u16>,
    pub cover: Vec<[u8; 2]>,
    /// The mesh that draws its cell's ground where the terrain doesn't, if the document names one
    /// ([`TerrainTileEntry::stand_in`](super::TerrainTileEntry::stand_in)).
    pub stand_in: Option<AssetId>,
}

impl Versioned for TerrainTile {
    /// 1: M6 W12a. 2: its stand-in (M6 W13a).
    const VERSION: u32 = 2;
}

impl TerrainTile {
    /// `file` for the cell at `coord`, its spacing one source sample in `step`, over `min` to `max` metres, with
    /// the mesh that stands in for it, if any.
    #[must_use]
    pub fn of(
        coord: CellCoord,
        file: TileFile,
        step: u32,
        [min, max]: [f32; 2],
        stand_in: Option<AssetId>,
    ) -> Self {
        let TileFile { side, control, tint, heights, cover } = file;
        Self {
            coord: [coord.x, coord.z],
            side,
            spacing: SPACING * step as f32,
            height_min: min,
            height_max: max,
            control,
            tint,
            heights,
            cover,
            stand_in,
        }
    }

    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value a reader leans on.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedTerrainTile, ZoneError> {
        let tile = sapphire_serialize::access::<Self>(bytes)?;
        tile.validate()?;
        Ok(tile)
    }
}

impl ArchivedTerrainTile {
    /// Checks what a reader leans on: a cook's spacing, a side within the file's limits, every channel holding
    /// its samples, a real range, and no spare bit of a control map set. Its layers are its zone's table's to
    /// bound, which a cook did.
    pub fn validate(&self) -> Result<(), ZoneError> {
        let invalid = |problem: String| ZoneError::invalid("terrain tile", problem);
        let spacing = self.spacing.to_native();
        if spacing != SPACING && spacing != SPACING * MOBILE_STEP as f32 {
            return Err(invalid(format!("its spacing is {spacing} m")));
        }
        let side = self.side.to_native();
        if !(2..=MAX_SIDE).contains(&side) {
            return Err(invalid(format!("{side} samples a side")));
        }
        let samples = side as usize * side as usize;
        let lengths = [self.control.len(), self.tint.len(), self.heights.len(), self.cover.len()];
        if lengths.iter().any(|&length| length != samples) {
            return Err(invalid(format!("its channels hold {lengths:?} samples for {side} a side")));
        }
        let (min, max) = (self.height_min.to_native(), self.height_max.to_native());
        if (HeightRange { min, max }).check().is_err() {
            return Err(invalid(format!("its heights span {min} to {max} m")));
        }
        for (index, bits) in self.control.iter().enumerate() {
            let bits = bits.to_native();
            if bits & !Control::USED != 0 {
                return Err(invalid("a control map sets a spare bit".to_owned()));
            }
            if marks_missing_square(side, index as u32 % side, index as u32 / side, bits) {
                return Err(invalid("the last column or row marks a hole or no navigation".to_owned()));
            }
        }
        Ok(())
    }

    /// The height at `(i, j)` in metres.
    #[must_use]
    pub fn metres(&self, i: u32, j: u32) -> f32 {
        let value = self.heights[(j * self.side.to_native() + i) as usize].to_native();
        metres(value, self.height_min.to_native(), self.height_max.to_native())
    }
}
