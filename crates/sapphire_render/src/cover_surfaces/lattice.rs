//! The snow and sand patches' lattice read from a window about the camera (M6 V5e; spec §5.12 "As built (M6 V5e)").
//!
//! The patches' level (`cover.wgsl`'s `cover_level`) is value noise over [`PATCH_CELL`] cells: each covered pixel
//! that faces up far enough hashed the four lattice corners about its cell, four 32-bit integer hashes. A value is
//! `(hash >> 8) / 2^24`, exact in `f32` and the same on the CPU as on any GPU, so a window of the cells about the
//! camera, each holding its four corners' values, gives the shader the same four values with four loads in place of
//! the hashes, into the same interpolation (`cover_mix`): the same level to the bit. Past the window's edge the
//! shader hashes, so nothing depends on where the window lies.
//!
//! # The window
//!
//! [`WINDOW_CELLS`]² cells, about the camera's, held in toroidal slots: cell `(x, z)` in slot
//! `(x mod WINDOW_CELLS, z mod WINDOW_CELLS)`, its four values in four words. As the camera crosses a cell's line
//! the window steps, and only the cells it brings in are hashed and written (`LatticeWindow::follow`): every slot
//! at its first fill, a row or a column of [`WINDOW_CELLS`] at a step. It lives in deep snow's buffer (group 0's
//! binding 26 of the world's frame group, [`trenches`](crate::trenches)), after the press's texels, with its
//! first cell, side and first word in the buffer's header (`TrenchHeader::lattice`), since no family's fragment
//! stage has a binding left for a buffer of its own. It is made wherever the zone on stage may lay a cover and the
//! tier reads the window ([`CoverLattice::Window`]): Mobile-High's since the window's kill line took the other three
//! back to the hash (line 78), and any tier's under the arm `--cover-lattice window`, with the press or alone
//! (Mobile-Low has no press).
//!
//! # Lost frames and zones
//!
//! The window's cells and header are written by the queue (`write_buffer`), which lands them before the next work
//! submitted whether or not the frame that wrote them ran, so a lost frame leaves the buffer holding what the window
//! says. A buffer made again (a zone that may not cover, a tier's change) starts with no window, which its header
//! (side 0) reads as one the shader hashes past: the next frame fills it whole. A zone's change keeps it, since the
//! lattice is the world's, not the zone's.

use bevy_reflect::Reflect;
use glam::{IVec2, Vec3};
use serde::{Deserialize, Serialize};

/// The patch mask's cells, metres (`cover.wgsl`'s `COVER_PATCH_CELL`).
pub const PATCH_CELL: f32 = 1.7;
/// Cells a side of the window: 128, 217.6 m, so the ground within 107 m of the camera either way reads it.
pub const WINDOW_CELLS: u32 = 128;
/// Words a cell takes: its four corners' values.
const CELL_WORDS: usize = 4;
/// The words of a whole window.
pub(crate) const WINDOW_WORDS: usize = (WINDOW_CELLS * WINDOW_CELLS) as usize * CELL_WORDS;
/// The shaders' constant (`trench.wgsl`'s `COVER_WINDOW`): on in the cover pipelines of a tier that reads the window.
pub(crate) const CONSTANT: &str = "COVER_WINDOW";

/// How the cover's surfaces take their patches' lattice values (M6 V5e, `tiers.ron`'s `cover_surfaces.lattice`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum CoverLattice {
    /// Each pixel hashes its four corners: the shader as it was before M6 V5e. Desktop-High's, Desktop-Low's and
    /// Mobile-Low's since the window's kill line (line 78).
    #[default]
    Hash,
    /// From the window about the camera, hashed past it: the same values, so the same pixels to the bit.
    /// Mobile-High's, where it saved beyond the spread (line 78).
    Window,
}

impl CoverLattice {
    /// The cover pipelines' constant, where the tier reads the window.
    #[must_use]
    pub(crate) fn constant(self) -> Option<(&'static str, f64)> {
        (self == Self::Window).then_some((CONSTANT, 1.0))
    }
}

/// A lattice point's value, 0 to 1, by its cell and a salt: `cover.wgsl`'s `cover_hash`, to the bit.
#[must_use]
pub fn hash(cell: [i32; 3], salt: u32) -> f32 {
    let lane = |value: i32| value.cast_unsigned();
    let mut h = lane(cell[0]).wrapping_mul(0x8da6_b343)
        ^ lane(cell[1]).wrapping_mul(0xd816_3841)
        ^ lane(cell[2]).wrapping_mul(0xcb1a_b31f)
        ^ salt.wrapping_mul(0x1656_67b1);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// The patch mask's four values about the cell whose first corner is `corner` (x, z): corners (x, z), (x + 1, z),
/// (x, z + 1) and (x + 1, z + 1), `cover.wgsl`'s `cover_corners`.
#[must_use]
pub fn corners(corner: IVec2) -> [f32; 4] {
    let at = |dx: i32, dz: i32| hash([corner.x.wrapping_add(dx), 0, corner.y.wrapping_add(dz)], 1);
    [at(0, 0), at(1, 0), at(0, 1), at(1, 1)]
}

/// The slot rows a step of the window wrote, each `start..end`: none, every row (a first fill, or a step that brings
/// in a column, which holds a slot in every row), or a band of rows, in two runs where it crosses the slots' wrap. A
/// fixed size, so a step allocates nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Runs(pub(crate) [Option<std::ops::Range<u32>>; 2]);

impl IntoIterator for Runs {
    type Item = std::ops::Range<u32>;
    type IntoIter = std::iter::Flatten<std::array::IntoIter<Option<std::ops::Range<u32>>, 2>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter().flatten()
    }
}

/// The window about the camera (the [module docs](self)): which cells its slots hold and their words, as the buffer
/// holds them once the queue's writes land.
#[derive(Debug)]
pub(crate) struct LatticeWindow {
    /// The window's first cell (x, z): none until it is filled.
    first: Option<IVec2>,
    /// The slots' words, slot `(x, z)` at `(z × WINDOW_CELLS + x) × 4`, each corner's value as its `f32` bits.
    words: Vec<u32>,
}

impl LatticeWindow {
    pub(crate) fn new() -> Self {
        Self { first: None, words: vec![0; WINDOW_WORDS] }
    }

    /// Its bytes in the buffer.
    pub(crate) const fn bytes() -> u64 {
        (WINDOW_WORDS * size_of::<u32>()) as u64
    }

    /// The first cell of the window about an eye at `eye`: the eye's cell half a window in from either edge.
    #[must_use]
    pub(crate) fn first_about(eye: Vec3) -> IVec2 {
        // Held well inside i32, so a window's cells never overflow (an eye that far has no ground to cover).
        let cell = |metres: f32| ((metres / PATCH_CELL).floor() as i32).clamp(i32::MIN / 2, i32::MAX / 2);
        let half = (WINDOW_CELLS / 2) as i32;
        IVec2::new(cell(eye.x) - half, cell(eye.z) - half)
    }

    /// Takes the window to `first`, hashing the cells it brings in into their slots: every one at its first fill or
    /// a move of a window or more, else only the rows and columns it steps into. Returns the slot rows whose words
    /// changed and the cells hashed.
    pub(crate) fn follow(&mut self, first: IVec2) -> (Runs, u32) {
        let side = WINDOW_CELLS as i32;
        let old = self.first.filter(|old| {
            let apart = (i64::from(first.x) - i64::from(old.x))
                .abs()
                .max((i64::from(first.y) - i64::from(old.y)).abs());
            apart < i64::from(side)
        });
        self.first = Some(first);
        let Some(old) = old else {
            let hashed = self.fill(first.x..first.x + side, first.y..first.y + side);
            return (Runs([Some(0..WINDOW_CELLS), None]), hashed);
        };
        // What it steps into either way, less than a window apart: the rows it brings in, across the whole window,
        // then the columns it brings in, along the rows it keeps (never none).
        let brought = |new: i32, old: i32| if new < old { new..old } else { old + side..new + side };
        let (rows, columns) = (brought(first.y, old.y), brought(first.x, old.x));
        let kept = first.y.max(old.y)..first.y.min(old.y) + side;
        let hashed = self.fill(first.x..first.x + side, rows.clone()) + self.fill(columns.clone(), kept);
        // A column holds a slot in every row; a band of rows may cross the slots' wrap.
        let (start, len) = ((rows.start & (side - 1)) as u32, rows.len() as u32);
        let runs = if !columns.is_empty() {
            [Some(0..WINDOW_CELLS), None]
        } else if len == 0 {
            [None, None]
        } else if start + len > WINDOW_CELLS {
            [Some(start..WINDOW_CELLS), Some(0..start + len - WINDOW_CELLS)]
        } else {
            [Some(start..start + len), None]
        };
        (Runs(runs), hashed)
    }

    /// Hashes the cells `x` by `z` into their slots: the cells hashed.
    fn fill(&mut self, x: std::ops::Range<i32>, z: std::ops::Range<i32>) -> u32 {
        let mask = WINDOW_CELLS as i32 - 1;
        let mut hashed = 0;
        for z in z {
            for x in x.clone() {
                let at = ((z & mask) * (mask + 1) + (x & mask)) as usize * CELL_WORDS;
                for (word, value) in self.words[at..at + CELL_WORDS].iter_mut().zip(corners(IVec2::new(x, z)))
                {
                    *word = value.to_bits();
                }
                hashed += 1;
            }
        }
        hashed
    }

    /// The slots' words (see [`Self::follow`]).
    pub(crate) fn words(&self) -> &[u32] {
        &self.words
    }

    /// The buffer header's `lattice` for a window whose words start at word `first_word` of the buffer's words: its
    /// first cell (x, z), its side and that word; all 0 (no window, read as one the shader hashes past) until filled.
    pub(crate) fn header(&self, first_word: u32) -> [i32; 4] {
        self.first.map_or([0; 4], |first| [first.x, first.y, WINDOW_CELLS as i32, first_word as i32])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words a window at `first` holds, slot by slot, from the cells themselves.
    fn expected(first: IVec2) -> Vec<u32> {
        let side = WINDOW_CELLS as i32;
        let mut words = vec![0; WINDOW_WORDS];
        for z in first.y..first.y + side {
            for x in first.x..first.x + side {
                let at = (((z & (side - 1)) * side + (x & (side - 1))) as usize) * CELL_WORDS;
                for (word, value) in words[at..at + CELL_WORDS].iter_mut().zip(corners(IVec2::new(x, z))) {
                    *word = value.to_bits();
                }
            }
        }
        words
    }

    #[test]
    fn the_hash_keeps_the_include_s_words() {
        // `cover.wgsl`'s hash, its patch cell and its corners' order, as the twin states them.
        let include = crate::shaders::ShaderFile::Cover.compiled_in();
        for line in [
            "var h = (bitcast<u32>(cell.x) * 0x8da6b343u) ^ (bitcast<u32>(cell.y) * 0xd8163841u)",
            "^ (bitcast<u32>(cell.z) * 0xcb1ab31fu) ^ (salt * 0x165667b1u);",
            "h = (h ^ (h >> 16u)) * 0x7feb352du;",
            "h = (h ^ (h >> 15u)) * 0x846ca68bu;",
            "h = h ^ (h >> 16u);",
            "return f32(h >> 8u) * (1.0 / 16777216.0);",
            &format!("const COVER_PATCH_CELL: f32 = {PATCH_CELL:?};"),
        ] {
            assert!(include.contains(line), "cover.wgsl has {line}");
        }
        // Each value is a whole number of 2^-24 under 1, so exact in f32.
        for cell in [[0, 0, 0], [-1, 0, 7], [1_000_000, 0, -3], [i32::MIN, 0, i32::MAX]] {
            let value = hash(cell, 1);
            assert!((0.0..1.0).contains(&value), "{cell:?}: {value}");
            assert_eq!((value * 16_777_216.0).fract(), 0.0, "{cell:?}: {value}");
        }
        assert_eq!(corners(IVec2::new(3, -4))[3], hash([4, 0, -3], 1), "the far corner is (x + 1, z + 1)");
    }

    #[test]
    fn a_window_hashes_only_what_it_brings_in() {
        let side = WINDOW_CELLS;
        let mut window = LatticeWindow::new();
        assert_eq!(window.header(9), [0; 4], "no window until it's filled");
        let start = IVec2::new(-70, 300);
        let (runs, hashed) = window.follow(start);
        assert_eq!(hashed, side * side, "a first fill hashes every cell");
        assert_eq!(runs, Runs([Some(0..side), None]), "every slot row, in one run");
        assert_eq!(window.words(), expected(start));
        assert_eq!(window.header(9), [-70, 300, side as i32, 9]);
        assert_eq!(window.follow(start), (Runs::default(), 0), "a window that holds hashes nothing");
        // A column: a slot in every row; a row: one slot row; a diagonal both, less the corner they share twice.
        let mut first = start;
        for (step, hashes, rows) in [
            (IVec2::new(1, 0), side, side),
            (IVec2::new(-1, 0), side, side),
            (IVec2::new(0, 1), side, 1),
            (IVec2::new(0, -3), 3 * side, 3),
            (IVec2::new(2, 2), 2 * side + 2 * (side - 2), side),
            (IVec2::new(-127, 0), 127 * side, side),
        ] {
            first += step;
            let (runs, hashed) = window.follow(first);
            assert_eq!(hashed, hashes, "by {step} to {first}");
            assert_eq!(
                runs.into_iter().map(|run| run.end - run.start).sum::<u32>(),
                rows,
                "by {step} to {first}"
            );
            assert_eq!(window.words(), expected(first), "by {step} to {first}");
        }
        // Rows across the slots' wrap: the window's first row moves from z = -2 (slot 126) to z = 1, bringing in
        // z = 126, 127 and 128, slots 126, 127 and 0: two runs.
        let mut wrap = LatticeWindow::new();
        let low = IVec2::new(5, -2);
        wrap.follow(low);
        let (runs, hashed) = wrap.follow(low + IVec2::new(0, 3));
        assert_eq!(hashed, 3 * side);
        assert_eq!(runs, Runs([Some(126..128), Some(0..1)]));
        assert_eq!(wrap.words(), expected(low + IVec2::new(0, 3)));
        // A move of a window or more hashes it all again.
        let far = first + IVec2::new(0, side as i32);
        assert_eq!(window.follow(far).1, side * side);
        assert_eq!(window.words(), expected(far));
    }

    /// The include's window read (`trench.wgsl`'s `cover_window_level`, its window on) as the library's GPU evaluator
    /// runs it, over the trenches' buffer bound whole at the evaluator's binding 0, and that buffer's bytes: the header
    /// with `lattice`, then `ahead` words standing for a press's texels, then the window's `words`.
    fn program(lattice: [i32; 4], ahead: usize, words: &[u32]) -> (String, Vec<u8>) {
        use crate::shaders::ShaderFile;
        let bound = "@group(0) @binding(26) var<storage, read> snow_trench: SnowTrench;";
        let switch = "override COVER_WINDOW: bool = false;";
        let trench = ShaderFile::Trench.compiled_in();
        assert!(trench.contains(bound) && trench.contains(switch));
        let trench = trench
            .replace(bound, "@group(0) @binding(0) var<storage, read> snow_trench: SnowTrench;")
            .replace(switch, "const COVER_WINDOW: bool = true;");
        let wgsl = format!(
            "fn shelter_open(map: texture_2d<u32>, shelter: vec4<f32>, probe: vec3<f32>) -> f32 {{ return 1.0; }}\n\
             {}\n{trench}\n\
             // Whether the cell about `ground` is in the window: what the read takes from it.\n\
             fn held(ground: vec2<f32>) -> f32 {{\n\
                 let corner = vec2<i32>(floor(ground / COVER_PATCH_CELL));\n\
                 let inside = bitcast<vec2<u32>>(corner) - bitcast<vec2<u32>>(snow_trench.lattice.xy);\n\
                 return select(0.0, 1.0, all(inside < vec2<u32>(bitcast<u32>(snow_trench.lattice.z))));\n\
             }}",
            ShaderFile::Cover.compiled_in(),
        );
        let header = crate::trenches::TrenchHeader::of(
            &crate::snow_press::PressUniforms::default(),
            crate::trenches::NOWHERE,
            lattice,
        );
        let mut bytes = bytemuck::bytes_of(&header).to_vec();
        bytes.extend(std::iter::repeat_n(0xdead_beef_u32, ahead).flat_map(u32::to_le_bytes));
        bytes.extend(words.iter().flat_map(|word| word.to_le_bytes()));
        (wgsl, bytes)
    }

    /// The window's read and the hash, bit for bit, on a GPU (M6 V5e): a window walked through steps that wrap its
    /// slots both ways, read after 2,048 words standing for a press, at points across it, past each of its edges and on
    /// its cells' lines; the same with no window (the hash everywhere); and, with every slot's values poisoned, a read
    /// that differs inside the window and nowhere past it, so the comparison reaches the window's slots. The window's
    /// read reads the same bits with the window as without it, and as past it, on every device: what it loads is what
    /// it would hash. Against the hash's own read it is bit for bit on Metal and WARP; lavapipe may compile the two
    /// functions' arithmetic a unit in the last place apart, as it does Y4c's deck, so there within 1e-6, and the test
    /// says how many parted.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_include_s_window_reads_the_hash_bit_for_bit() {
        let side = WINDOW_CELLS as i32;
        let mut window = LatticeWindow::new();
        let mut first = IVec2::new(-70, 300);
        window.follow(first);
        for step in
            [IVec2::new(1, 0), IVec2::new(37, -5), IVec2::new(-90, 61), IVec2::new(3, 3), IVec2::new(0, 77)]
        {
            first += step;
            window.follow(first);
        }
        assert_eq!(window.words(), expected(first));
        let ahead = 2_048;
        // Points over the window and 12 cells past each edge, and on the lines between cells.
        let mut random = 0x9e37_79b9_u32;
        let mut next = || {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as f32 / u32::MAX as f32
        };
        let span = (side + 24) as f32 * PATCH_CELL;
        let corner = (first - IVec2::splat(12)).as_vec2() * PATCH_CELL;
        let mut inputs: Vec<[f32; 4]> =
            (0..6_000).map(|_| [corner.x + next() * span, corner.y + next() * span, 0.0, 0.0]).collect();
        for k in 0..(side + 24) {
            let line = corner + glam::Vec2::splat(k as f32 * PATCH_CELL);
            inputs.push([line.x, corner.y + next() * span, 0.0, 0.0]);
            inputs.push([corner.x + next() * span, line.y, 0.0, 0.0]);
        }
        let expression =
            "vec4<f32>(cover_window_level(input.xy), cover_level(input.xy), held(input.xy), 0.0)";
        let (wgsl, bytes) = program([0; 4], ahead, window.words());
        let evaluator = crate::shaders::GpuEvaluator::new(&wgsl, Some(bytes.len()), expression, inputs.len());
        let evaluate = |lattice: [i32; 4], words: &[u32]| {
            let (again, bytes) = program(lattice, ahead, words);
            assert_eq!(again, wgsl, "one program, whatever its buffer holds");
            evaluator.evaluate(Some(&bytes), &inputs)
        };
        let lavapipe = evaluator.is_lavapipe();
        let alike =
            |a: f32, b: f32| if lavapipe { (a - b).abs() <= 1e-6 } else { a.to_bits() == b.to_bits() };
        let mut parted = 0;
        let mut apart = |result: &[f32; 4], input: &[f32; 4], what: &str| {
            assert!(alike(result[0], result[1]), "{what}, at {input:?}: {result:?}");
            parted += usize::from(result[0] != result[1]);
        };
        let header = window.header(ahead as u32);
        let results = evaluate(header, window.words());
        let mut held = 0;
        for (input, result) in inputs.iter().zip(&results) {
            apart(result, input, "the window against the hash");
            held += u32::from(result[2] > 0.0);
        }
        assert!(
            held > 4_000 && held < inputs.len() as u32 - 1_000,
            "{held} of {} in the window",
            inputs.len()
        );
        // No window: the header's side 0 reads every cell as past it.
        for ((input, result), windowed) in inputs.iter().zip(&evaluate([0; 4], window.words())).zip(&results)
        {
            assert_eq!(
                result[0].to_bits(),
                windowed[0].to_bits(),
                "no window, at {input:?}: as the window reads"
            );
            apart(result, input, "no window");
            assert_eq!(result[2], 0.0);
        }
        // Every slot's values a half: inside the window the read is what the slots hold, past it the hash.
        let poisoned = vec![0.5f32.to_bits(); WINDOW_WORDS];
        let mut differ = 0;
        for ((input, result), windowed) in inputs.iter().zip(&evaluate(header, &poisoned)).zip(&results) {
            if result[2] > 0.0 {
                assert!((result[0] - 0.5).abs() < 1e-6, "at {input:?}: {}", result[0]);
                differ += u32::from(result[0] != result[1]);
            } else {
                assert_eq!(result[0].to_bits(), windowed[0].to_bits(), "past the window, at {input:?}");
                apart(result, input, "past a poisoned window");
            }
        }
        assert!(differ > held * 9 / 10, "{differ} of {held} read from the slots");
        if lavapipe {
            // Straight to stderr, which the test harness doesn't capture: CI's lavapipe job shows the count.
            let report =
                format!("{parted} reads of the window part from the hash's on lavapipe, each within 1e-6\n");
            std::io::Write::write_all(&mut std::io::stderr(), report.as_bytes()).expect("stderr");
        }
    }

    #[test]
    fn the_window_is_about_the_eye() {
        let first = LatticeWindow::first_about(Vec3::new(0.85, 9.0, -0.85));
        assert_eq!(first, IVec2::new(-64, -65), "the eye's cell (0, -1), 64 cells in from either edge");
        let far = LatticeWindow::first_about(Vec3::new(1.0e12, 0.0, f32::NAN));
        assert_eq!(far, IVec2::new(i32::MAX / 2 - 64, -64), "held, never wrapped");
    }
}
