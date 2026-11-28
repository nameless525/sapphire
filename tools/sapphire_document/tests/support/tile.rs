//! A binary kind of the tests' own (M6 T13a), shaped as terrain's tiles are briefed: a fixed little-endian header,
//! then planar row-major channels, so a brush's disc is one run of bytes a row a channel. No kind ships yet.

use std::ops::Range;

use sapphire_document::{BinaryKind, Layout};

use super::Random;

/// The header: a magic, a version, the samples a side, the body's length, and four bytes that must be zero.
pub const HEADER: usize = 16;
const MAGIC: &[u8; 4] = b"TSTT";
const VERSION: u16 = 1;
/// Each channel's bytes a sample: a 16-bit height, then a 32-bit control word.
pub const CHANNELS: [usize; 2] = [2, 4];

pub struct TestTile;

impl TestTile {
    fn side(bytes: &[u8]) -> usize {
        usize::from(u16::from_le_bytes([bytes[6], bytes[7]]))
    }
}

impl Layout for TestTile {
    fn check(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() < HEADER || &bytes[..4] != MAGIC {
            return Err("not a test tile".to_owned());
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != VERSION {
            return Err(format!("a test tile of version {version}"));
        }
        let side = Self::side(bytes);
        if !(2..=257).contains(&side) {
            return Err(format!("{side} samples a side"));
        }
        let body = u32::from_le_bytes(bytes[8..12].try_into().expect("four")) as usize;
        if body != side * side * CHANNELS.iter().sum::<usize>() || bytes.len() != HEADER + body {
            return Err("its size isn't what its header says".to_owned());
        }
        if bytes[12..16] != [0; 4] {
            return Err("its reserved bytes aren't zero".to_owned());
        }
        Ok(())
    }

    fn writable(&self, bytes: &[u8]) -> Range<usize> {
        HEADER..bytes.len()
    }

    /// A write stays inside one channel.
    fn check_write(&self, bytes: &[u8], at: usize, new: &[u8]) -> Result<(), String> {
        let heights = channel(Self::side(bytes), 0);
        if at < heights.end && at + new.len() > heights.end {
            return Err("a write runs from the heights into the control map".to_owned());
        }
        Ok(())
    }
}

pub static TILE: BinaryKind =
    BinaryKind { name: "test tile", suffix: ".testtile", layout: &TestTile, importer: None };

/// The bytes of channel `channel` of a tile `side` samples a side.
#[must_use]
pub fn channel(side: usize, channel: usize) -> Range<usize> {
    let start = HEADER + CHANNELS[..channel].iter().map(|size| side * side * size).sum::<usize>();
    start..start + side * side * CHANNELS[channel]
}

/// A tile `side` samples a side, its channels filled from `seed`.
#[must_use]
pub fn tile(side: u16, seed: u64) -> Vec<u8> {
    let samples = usize::from(side) * usize::from(side);
    let body = samples * CHANNELS.iter().sum::<usize>();
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&side.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(body).expect("small").to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    let mut random = Random(seed);
    bytes.extend((0..body).map(|_| random.next() as u8));
    bytes
}

/// The run of bytes of `count` samples of channel `channel`'s row `y` from column `x`: a brush's row there.
#[must_use]
pub fn row_run(side: usize, channel_at: usize, x: usize, y: usize, count: usize) -> Range<usize> {
    let size = CHANNELS[channel_at];
    let start = channel(side, channel_at).start + (y * side + x) * size;
    start..start + count * size
}
