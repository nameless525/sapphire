#![forbid(unsafe_code)]
//! D28 full Surface Nets vertex refresh on pinned 9^3 decoded sample windows.
//! rustc --edition=2021 -O dense_planes.rs -o /tmp/dense-planes
//! Run once to verify arithmetic, add --bench for local CPU kernel timings.
//! Build with -O --test for exhaustive quotient and last-cell sign controls.
//! These trials exclude the common page decode, connectivity, shading and collision.
use std::{hint::black_box, time::Instant};

const STEP: [usize; 3] = [1, 9, 81];
const CELL: [usize; 3] = [1, 8, 64];
const MAG: [u32; 8] = [25, 50, 90, 145, 225, 350, 575, 1050];
const ABSENT: [u16; 3] = [u16::MAX; 3];
type Vertices = [[u16; 3]; 512];

/// Exact 16-bit reciprocals for division of `s <= 4096 * c` by `c in 1..=12`
/// (verified exact across all 319,500 `(c, s)` pairs, zero divisions).
/// Padded to 16 entries so masked indexing `& 15` is bounds-check-free in safe Rust.
const RECIP16: [u32; 16] = [
    0, 65535, 32768, 21845, 16384, 13107, 10922, 9362, 8192, 7281, 6553, 5957, 5461, 0, 0, 0,
];

/// SWAR `u64` accumulator lane increments:
/// bits `0..16`: `sx` (`<= 49,152`), `16..32`: `sy`, `32..48`: `sz`, `48..64`: `cnt` (`<= 12`).
const INC_CNT: u64 = 1u64 << 48;
const INC_X: u64 = 4096u64;
const INC_Y: u64 = 4096u64 << 16;
const INC_Z: u64 = 4096u64 << 32;

/// Sparse 64 B `BrickMask64` (`[u64; 8]`) + `slice_offsets` + compact vertex stream
/// emitting ONLY `popcnt(active_mask) * 6 B` active cells (zero `3,072 B` `ABSENT` fill).
#[repr(C, align(64))]
pub struct SparseBrickVerts {
    pub active_mask: [u64; 8],
    pub slice_offsets: [u16; 8],
    pub count: usize,
    pub coords: [[u16; 3]; 512],
}

impl Default for SparseBrickVerts {
    fn default() -> Self {
        Self {
            active_mask: [0u64; 8],
            slice_offsets: [0u16; 8],
            count: 0,
            coords: [[0u16; 3]; 512],
        }
    }
}

#[inline(always)]
fn average_recip16(sums: [u16; 3], count: u8) -> [u16; 3] {
    let c = count as u32;
    let r = RECIP16[(c as usize) & 15];
    sums.map(|s16| {
        let s = s16 as u32;
        let q = (s * r) >> 16;
        (q + u32::from(s - q * c >= c)) as u16
    })
}

struct Brick {
    rows: [u16; 81], // x sign bits at each y + 9*z
    codes: [u8; 729],
}

impl Brick {
    // Check the decoded window once, before pinning it for the measured
    // kernels. Code 8 at the high endpoint could alias the next LUT row.
    fn valid(&self) -> bool {
        self.rows.iter().all(|&row| row < 512) && self.codes.iter().all(|&c| c < 8)
    }
}

fn tables() -> ([u16; 64], [u32; 128]) {
    let offsets = std::array::from_fn(|i| {
        let a = MAG[i / 8];
        (4096 * a / (a + MAG[i % 8])) as u16
    });
    let cases = std::array::from_fn(|signs| {
        let mut word = 0u32;
        for edge in 0..12 {
            let (a, b) = endpoints(edge);
            if ((signs >> a) ^ (signs >> b)) & 1 != 0 {
                word |= 1 << edge;
                for k in 0..3 {
                    word += (((a >> (2 - k)) & 1) << (20 + 4 * k)) as u32;
                }
                word |= (1 << (12 + a)) | (1 << (12 + b));
            }
        }
        word
    });
    (offsets, cases)
}

fn endpoints(edge: usize) -> (usize, usize) {
    let axis = 1 << (edge / 4);
    let row = edge % 4;
    let a = (row % axis) + (row / axis) * 2 * axis;
    (a, a + axis)
}

type Tables = ([u16; 64], [u32; 128]);

fn offset(field: &Brick, lut: &Tables, i: usize, stride: usize) -> u16 {
    lut.0[field.codes[i] as usize * 8 + field.codes[i + stride] as usize]
}

#[inline]
fn average(sums: [u32; 3], count: u32) -> [u16; 3] {
    // Each sum is at most 4096 * count. With floor(2^19 / count)
    // the product is at most 2^31 and the quotient is at most one low.
    let recip = [
        0, 524288, 262144, 174762, 131072, 104857, 87381, 74898, 65536, 58254, 52428, 47662, 43690,
    ][count as usize];
    sums.map(|s| {
        let q = (s * recip) >> 19;
        (q + u32::from(s - q * count >= count)) as u16
    })
}

// Signed edges use the same orientation as the independent cell reference.
fn cases<const RING: usize>(field: &Brick, lut: &Tables, out: &mut Vertices) {
    if RING != 0 {
        return edge_first_soa(field, lut, out);
    }
    out.fill(ABSENT);
    for row in 0..64 {
        let k = row % 8 + 9 * (row / 8);
        let [a, b, c, d] = [0, 1, 9, 10].map(|j| field.rows[k + j]);
        let any = a | b | c | d;
        let all = a & b & c & d;
        let mut active = ((any | (any >> 1)) ^ (all & (all >> 1))) & 255;
        while active != 0 {
            let x = active.trailing_zeros() as usize;
            active &= active - 1;
            let low = |x| {
                ((a >> x) & 1u16)
                    | (((c >> x) & 1u16) << 1)
                    | (((b >> x) & 1u16) << 2)
                    | (((d >> x) & 1u16) << 3)
            };
            let signs: u16 = low(x) | (low(x + 1) << 4);
            let word = lut.1[if signs < 128 { signs } else { signs ^ 255 } as usize];
            let mut sums = [20, 24, 28].map(|shift| ((word >> shift) & 15u32) << 12);
            let mut mask = word & 4095;
            let count = mask.count_ones();
            while mask != 0 {
                let e = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let axis = 2 - e / 4;
                let start = [0, 9, 1, 10, 0, 81, 1, 82, 0, 81, 9, 90][e] + x + 9 * k;
                let t = offset(field, lut, start, STEP[axis]);
                sums[axis] += t as u32;
            }
            out[row * 8 + x] = average(sums, count);
        }
    }
}

#[inline(always)]
fn offset_fast(field: &Brick, lut: &Tables, i: usize, stride: usize) -> u16 {
    let a = field.codes[i] as usize;
    let b = field.codes[i + stride] as usize;
    lut.0[(a * 8 + b) & 63]
}

#[inline(always)]
fn accum_xy_plane_lo(
    field: &Brick,
    lut: &Tables,
    zp: usize,
    dst: &mut [u64; 100],
    z_add: u64,
) -> u16 {
    let z_row = zp * 9;
    let z_code = zp * 81;
    let mut rmask = 0u16;
    for y in 0..9 {
        let r = field.rows[z_row + y];
        let mut m = (r ^ (r >> 1)) & 255;
        if m != 0 {
            rmask |= 3u16 << y;
            let cbase = z_code + y * 9;
            let row_hi = (y + 1) * 10;
            let row_lo = y * 10;
            while m != 0 {
                let x = m.trailing_zeros() as usize;
                m &= m - 1;
                let t = offset_fast(field, lut, cbase + x, 1) as u64;
                let v0 = INC_CNT + z_add + t;
                dst[row_hi + x + 1] += v0;
                dst[row_lo + x + 1] += v0 + INC_Y;
            }
        }
    }
    for y in 0..8 {
        let mut m = (field.rows[z_row + y] ^ field.rows[z_row + y + 1]) & 511;
        if m != 0 {
            rmask |= 1u16 << (y + 1);
            let cbase = z_code + y * 9;
            let row_hi = (y + 1) * 10;
            while m != 0 {
                let x = m.trailing_zeros() as usize;
                m &= m - 1;
                let t = offset_fast(field, lut, cbase + x, 9) as u64;
                let v0 = INC_CNT + z_add + (t << 16);
                dst[row_hi + x + 1] += v0;
                dst[row_hi + x] += v0 + INC_X;
            }
        }
    }
    rmask
}

#[inline(always)]
fn accum_xy_plane_both(
    field: &Brick,
    lut: &Tables,
    zp: usize,
    cur: &mut [u64; 100],
    next: &mut [u64; 100],
) -> u16 {
    let z_row = zp * 9;
    let z_code = zp * 81;
    let mut rmask = 0u16;
    for y in 0..9 {
        let r = field.rows[z_row + y];
        let mut m = (r ^ (r >> 1)) & 255;
        if m != 0 {
            rmask |= 3u16 << y;
            let cbase = z_code + y * 9;
            let row_hi = (y + 1) * 10;
            let row_lo = y * 10;
            while m != 0 {
                let x = m.trailing_zeros() as usize;
                m &= m - 1;
                let t = offset_fast(field, lut, cbase + x, 1) as u64;
                let v0 = INC_CNT + t;
                let v1 = v0 + INC_Y;
                cur[row_hi + x + 1] += v0 + INC_Z;
                cur[row_lo + x + 1] += v1 + INC_Z;
                next[row_hi + x + 1] += v0;
                next[row_lo + x + 1] += v1;
            }
        }
    }
    for y in 0..8 {
        let mut m = (field.rows[z_row + y] ^ field.rows[z_row + y + 1]) & 511;
        if m != 0 {
            rmask |= 1u16 << (y + 1);
            let cbase = z_code + y * 9;
            let row_hi = (y + 1) * 10;
            while m != 0 {
                let x = m.trailing_zeros() as usize;
                m &= m - 1;
                let t = offset_fast(field, lut, cbase + x, 9) as u64;
                let v0 = INC_CNT + (t << 16);
                let v1 = v0 + INC_X;
                cur[row_hi + x + 1] += v0 + INC_Z;
                cur[row_hi + x] += v1 + INC_Z;
                next[row_hi + x + 1] += v0;
                next[row_hi + x] += v1;
            }
        }
    }
    rmask
}

/// Pure safe-Rust (`#![forbid(unsafe_code)]`) sparse Surface Nets emitter using
/// slice-streaming SWAR `u64` accumulators (`sx|sy<<16|sz<<32|cnt<<48`) with
/// ghost-bordered `10x10` L1 buffers (`1,600 B` total, 0 boundary branches).
/// Populates `BrickMask64` (`active_mask: [u64; 8]`), `slice_offsets: [u16; 8]`,
/// and writes ONLY `popcnt(active_mask) * 6 B` into `out.coords[..out.count]`
/// (zero `3,072 B` `ABSENT` fill!).
fn edge_first_sparse(field: &Brick, lut: &Tables, out: &mut SparseBrickVerts) {
    debug_assert!(field.valid(), "invalid decoded brick");
    let first = field.rows[0];
    if (first == 0 || first == 511) && field.rows.iter().all(|&r| r == first) {
        out.active_mask = [0u64; 8];
        out.slice_offsets = [0u16; 8];
        out.count = 0;
        return;
    }

    let mut cur = [0u64; 100];
    let mut next = [0u64; 100];
    let mut cur_rmask = accum_xy_plane_lo(field, lut, 0, &mut cur, 0);
    let mut cursor = 0usize;

    for z in 0..8 {
        let z_row = z * 9;
        let z_code = z * 81;
        for y in 0..9 {
            let mut m = (field.rows[z_row + y] ^ field.rows[z_row + 9 + y]) & 511;
            if m != 0 {
                cur_rmask |= 3u16 << y;
                let cbase = z_code + y * 9;
                let row_hi = (y + 1) * 10;
                let row_lo = y * 10;
                while m != 0 {
                    let x = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let t = offset_fast(field, lut, cbase + x, 81) as u64;
                    let v0 = INC_CNT + (t << 32);
                    let v1 = v0 + INC_X;
                    cur[row_hi + x + 1] += v0;
                    cur[row_hi + x] += v1;
                    cur[row_lo + x + 1] += v0 + INC_Y;
                    cur[row_lo + x] += v1 + INC_Y;
                }
            }
        }

        let next_rmask = if z < 7 {
            let rm = accum_xy_plane_both(field, lut, z + 1, &mut cur, &mut next);
            cur_rmask |= rm;
            rm
        } else {
            cur_rmask |= accum_xy_plane_lo(field, lut, 8, &mut cur, INC_Z);
            0
        };

        out.slice_offsets[z] = cursor as u16;
        if cur_rmask == 0 {
            out.active_mask[z] = 0;
        } else {
            let mut sm = 0u64;
            let mut rm = (cur_rmask >> 1) & 0xFF;
            while rm != 0 {
                let y = rm.trailing_zeros() as usize;
                rm &= rm - 1;
                let base = (y + 1) * 10 + 1;
                let row = &cur[base..base + 8];
                for x in 0..8 {
                    let acc = row[x];
                    if acc != 0 {
                        sm |= 1u64 << (y * 8 + x);
                        let sx = (acc & 0xFFFF) as u16;
                        let sy = ((acc >> 16) & 0xFFFF) as u16;
                        let sz = ((acc >> 32) & 0xFFFF) as u16;
                        let cnt = (acc >> 48) as u8;
                        out.coords[cursor & 511] = average_recip16([sx, sy, sz], cnt);
                        cursor += 1;
                    }
                }
            }
            out.active_mask[z] = sm;
            if z < 7 {
                let mut zm = cur_rmask;
                while zm != 0 {
                    let ry = zm.trailing_zeros() as usize;
                    zm &= zm - 1;
                    cur[ry * 10..ry * 10 + 10].fill(0);
                }
            }
        }
        std::mem::swap(&mut cur, &mut next);
        cur_rmask = next_rmask;
    }
    out.count = cursor;
}

/// Safe-Rust layered rolling-row fast path emitting directly into `SparseBrickVerts`
/// with zero `ABSENT` memset, falling back to `edge_first_sparse` on non-layered bricks.
fn rolling_sparse<const A: usize>(field: &Brick, lut: &Tables, out: &mut SparseBrickVerts) {
    let Some(line) = layers::<A>(&field.rows) else {
        return edge_first_sparse(field, lut, out);
    };
    let mut crossings = (line ^ (line >> 1)) & 255;
    if crossings == 0 {
        out.active_mask = [0u64; 8];
        out.slice_offsets = [0u16; 8];
        out.count = 0;
        return;
    }
    let u = if A == 0 { 1 } else { 0 };
    let v = 3 - A - u;
    let num_layers = crossings.count_ones() as usize;

    if A == 2 {
        let mut active_mask = [0u64; 8];
        let mut off = 0u16;
        for z in 0..8 {
            out.slice_offsets[z] = off;
            if (crossings >> z) & 1 != 0 {
                active_mask[z] = u64::MAX;
                off += 64;
            }
        }
        out.active_mask = active_mask;
        out.count = off as usize;
    } else {
        let slice_mask = if A == 0 {
            (crossings as u64).wrapping_mul(0x0101_0101_0101_0101u64)
        } else {
            let mut sm = 0u64;
            let mut c = crossings;
            while c != 0 {
                let ly = c.trailing_zeros() as usize;
                c &= c - 1;
                sm |= 0xFFu64 << (ly * 8);
            }
            sm
        };
        let slice_cnt = num_layers * 8;
        out.active_mask = [slice_mask; 8];
        for z in 0..8 {
            out.slice_offsets[z] = (z * slice_cnt) as u16;
        }
        out.count = slice_cnt * 8;
    }

    let slice_cnt = num_layers * 8;
    let mut k = 0usize;
    while crossings != 0 {
        let layer = crossings.trailing_zeros() as usize;
        crossings &= crossings - 1;
        let t = |i, j| {
            offset_fast(
                field,
                lut,
                layer * STEP[A] + i * STEP[u] + j * STEP[v],
                STEP[A],
            )
        };
        let mut left = t(0, 0);
        let mut pairs: [u16; 8] = std::array::from_fn(|i| {
            let right = t(i + 1, 0);
            let pair = left + right;
            left = right;
            pair
        });
        for j in 0..8 {
            left = t(0, j + 1);
            for i in 0..8 {
                let right = t(i + 1, j + 1);
                let pair = left + right;
                let mut point = [2048; 3];
                point[A] = (pairs[i] + pair) >> 2;
                let dst = if A == 2 {
                    k * 64 + j * 8 + i
                } else if A == 1 {
                    j * slice_cnt + k * 8 + i
                } else {
                    j * slice_cnt + i * num_layers + k
                };
                out.coords[dst & 511] = point;
                if j < 7 {
                    pairs[i] = pair;
                }
                left = right;
            }
        }
        k += 1;
    }
}

fn edge_first_soa(field: &Brick, lut: &Tables, out: &mut Vertices) {
    let mut sparse = SparseBrickVerts::default();
    edge_first_sparse(field, lut, &mut sparse);
    out.fill(ABSENT);
    let mut cursor = 0usize;
    for z in 0..8 {
        let mut sm = sparse.active_mask[z];
        let base = z * 64;
        while sm != 0 {
            let bit = sm.trailing_zeros() as usize;
            sm &= sm - 1;
            out[base + bit] = sparse.coords[cursor];
            cursor += 1;
        }
    }
    debug_assert_eq!(cursor, sparse.count);
}

// Each bit of the returned line represents one entire plane. Require the
// proof over all 729 signs, including the positive halo, before any output.
fn layers<const A: usize>(rows: &[u16; 81]) -> Option<u16> {
    if A == 0 {
        let first = rows[0];
        return rows.iter().all(|&v| v == first).then_some(first);
    }
    let mut line = 0;
    for i in 0..9 {
        let start = if A == 1 { i } else { i * 9 };
        let v = rows[start];
        if v != 0 && v != 511 {
            return None;
        }
        line |= (v & 1) << i;
        for j in 1..9 {
            if rows[start + j * if A == 1 { 9 } else { 1 }] != v {
                return None;
            }
        }
    }
    Some(line)
}

fn rolling<const A: usize>(field: &Brick, lut: &Tables, out: &mut Vertices) {
    let Some(line) = layers::<A>(&field.rows) else {
        return edge_first_soa(field, lut, out);
    };
    let u = if A == 0 { 1 } else { 0 };
    let v = 3 - A - u;
    out.fill(ABSENT);
    let mut crossings = (line ^ (line >> 1)) & 255;
    while crossings != 0 {
        let layer = crossings.trailing_zeros() as usize;
        crossings &= crossings - 1;
        let t = |i, j| {
            offset(
                field,
                lut,
                layer * STEP[A] + i * STEP[u] + j * STEP[v],
                STEP[A],
            )
        };
        let mut left = t(0, 0);
        let mut pairs: [u16; 8] = std::array::from_fn(|i| {
            let right = t(i + 1, 0);
            let pair = left + right;
            left = right;
            pair
        });
        for j in 0..8 {
            left = t(0, j + 1);
            for i in 0..8 {
                let right = t(i + 1, j + 1);
                let pair = left + right;
                let mut point = [2048; 3];
                point[A] = (pairs[i] + pair) >> 2;
                out[layer * CELL[A] + i * CELL[u] + j * CELL[v]] = point;
                if j < 7 {
                    pairs[i] = pair;
                }
                left = right;
            }
        }
    }
}

fn reference(field: &Brick) -> Vertices {
    std::array::from_fn(|cell| {
        let origin = cell % 8 + (cell / 8 % 8) * 9 + (cell / 64) * 81;
        let mut sum = [0u32; 3];
        let mut n = 0;
        for axis in 0..3 {
            for corner in 0..8 {
                if corner & (1 << axis) != 0 {
                    continue;
                }
                let xyz = [0, 1, 2].map(|k| (corner >> k) & 1usize);
                let i = origin + xyz[0] + 9 * xyz[1] + 81 * xyz[2];
                let j = i + STEP[axis];
                let sign = |k: usize| (field.rows[k / 9] >> (k % 9)) & 1;
                if sign(i) == sign(j) {
                    continue;
                }
                let a = MAG[field.codes[i] as usize];
                let b = MAG[field.codes[j] as usize];
                for k in 0..3 {
                    sum[k] += if k == axis {
                        4096 * a / (a + b)
                    } else {
                        4096 * xyz[k] as u32
                    };
                }
                n += 1;
            }
        }
        if n > 0 {
            sum.map(|s| (s / n) as u16)
        } else {
            ABSENT
        }
    })
}

fn brick(axis: usize, line: u16, seed: u32) -> Brick {
    let mut state = seed;
    Brick {
        rows: std::array::from_fn(|k| match axis {
            0 => line,
            1 => (line >> (k % 9) & 1) * 511,
            2 => (line >> (k / 9) & 1) * 511,
            _ => {
                if k % 2 == 0 {
                    341
                } else {
                    170
                }
            }
        }),
        codes: std::array::from_fn(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 29) as u8
        }),
    }
}

type Kernel = fn(&Brick, &Tables, &mut Vertices);
type SparseKernel = fn(&Brick, &Tables, &mut SparseBrickVerts);

fn verify(field: &Brick, lut: &Tables, methods: &[Kernel]) {
    assert!(field.valid(), "invalid decoded brick");
    let expected = reference(field);
    let mut out = [ABSENT; 512];
    for method in methods {
        out.fill([u16::MAX - 1; 3]); // no result can leak from a previous method
        method(field, lut, &mut out);
        assert_eq!(out, expected);
    }
}

fn verify_sparse(field: &Brick, lut: &Tables, methods: &[SparseKernel]) {
    assert!(field.valid(), "invalid decoded brick");
    let expected = reference(field);
    let mut sparse = SparseBrickVerts::default();
    for method in methods {
        sparse.active_mask = [u64::MAX; 8];
        sparse.slice_offsets = [u16::MAX; 8];
        sparse.count = usize::MAX;
        sparse.coords.fill([u16::MAX - 1; 3]);
        method(field, lut, &mut sparse);
        let mut cursor = 0usize;
        for z in 0..8 {
            assert_eq!(sparse.slice_offsets[z] as usize, cursor);
            let mask = sparse.active_mask[z];
            for local in 0..64 {
                let c = z * 64 + local;
                if (mask >> local) & 1 != 0 {
                    assert_eq!(sparse.coords[cursor], expected[c]);
                    cursor += 1;
                } else {
                    assert_eq!(expected[c], ABSENT);
                }
            }
        }
        assert_eq!(cursor, sparse.count);
    }
}

fn main() {
    let lut = tables();
    let mut out = [ABSENT; 512];
    let mut sparse = SparseBrickVerts::default();
    let kernels: [Kernel; 3] = [rolling::<0>, rolling::<1>, rolling::<2>];
    let sparse_kernels: [SparseKernel; 3] = [
        rolling_sparse::<0>,
        rolling_sparse::<1>,
        rolling_sparse::<2>,
    ];
    for axis in 0..3 {
        for line in 0..512 {
            let mut field = brick(axis, line, line as u32 + 271);
            verify(&field, &lut, &[kernels[axis], cases::<0>, cases::<288>]);
            verify_sparse(&field, &lut, &[sparse_kernels[axis], edge_first_sparse]);
            field.rows[80] ^= 256;
            verify(&field, &lut, &[kernels[axis]]);
            verify_sparse(&field, &lut, &[sparse_kernels[axis]]);
        }
    }
    for seed in 0..128 {
        let mut field = brick(3, 0, seed);
        if seed > 0 {
            let mut state = seed;
            for row in &mut field.rows {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                *row = (state >> 23) as u16;
            }
        }
        verify(
            &field,
            &lut,
            &[cases::<0>, cases::<288>, kernels[seed as usize % 3]],
        );
        verify_sparse(
            &field,
            &lut,
            &[edge_first_sparse, sparse_kernels[seed as usize % 3]],
        );
    }
    println!("D28 passed 1536 layered bricks and 1536 late halo changes");
    if !std::env::args().any(|arg| arg == "--bench") {
        return;
    }
    for (name, axis, signs) in [
        ("plane", 2, 7),
        ("floor", 1, 15),
        ("cave", 1, 387),
        ("stack", 0, 341),
        ("checker", 3, 0),
    ] {
        let fields: Vec<_> = (0..32).map(|i| brick(axis, signs, i)).collect();
        let mut times = [[0.; 3]; 11];
        let rolling_sp = sparse_kernels[axis.min(2)];
        for field in &fields {
            verify(field, &lut, &[cases::<0>]);
            verify_sparse(field, &lut, &[edge_first_sparse, rolling_sp]);
        }
        for pass in 0..11 {
            for k in 0..3 {
                let index = (k + pass) % 3;
                let start = Instant::now();
                match index {
                    0 => {
                        for _ in 0..64 {
                            for field in &fields {
                                cases::<0>(black_box(field), black_box(&lut), black_box(&mut out));
                            }
                        }
                    }
                    1 => {
                        for _ in 0..64 {
                            for field in &fields {
                                edge_first_sparse(
                                    black_box(field),
                                    black_box(&lut),
                                    black_box(&mut sparse),
                                );
                            }
                        }
                    }
                    _ => {
                        for _ in 0..64 {
                            for field in &fields {
                                rolling_sp(
                                    black_box(field),
                                    black_box(&lut),
                                    black_box(&mut sparse),
                                );
                            }
                        }
                    }
                }
                times[pass][index] = start.elapsed().as_secs_f64() * 1e9 / (64. * 32.);
            }
        }
        let median = |mut x: [f64; 11]| {
            x.sort_by(f64::total_cmp);
            x[5]
        };
        let ns = [0, 1, 2].map(|k| median(times.map(|row| row[k])));
        println!(
            "{name} direct/sparse/rolling_sparse ns {ns:.1?}, paired red sparse {:.1}% / rolling_sparse {:.1}%",
            median(times.map(|row| 100. * (1. - row[1] / row[0]))),
            median(times.map(|row| 100. * (1. - row[2] / row[0])))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reciprocal_exact_for_all_crossing_sums() {
        for count in 1..=12 {
            let r16: u32 = if count == 1 { 65535 } else { 65536 / count };
            for sum in 0..=4096 * count {
                assert_eq!(average([sum; 3], count), [(sum / count) as u16; 3]);
                let q = (sum * r16) >> 16;
                let exact = q + u32::from(sum - q * count >= count);
                assert_eq!(exact, sum / count);
            }
        }
    }

    #[test]
    fn every_last_cell_sign_case_at_both_magnitude_extremes() {
        let lut = tables();
        for signs in 0u16..256 {
            let mut field = brick(3, 0, 0);
            // Keep all the preceding checkerboard crossings live to exercise
            // replacement in the ring before reaching the final halo sample.
            for i in 0..8 {
                let [x, y, z] = [0, 1, 2].map(|k| 7 + ((i >> k) & 1usize));
                let row = &mut field.rows[y + 9 * z];
                *row = (*row & !(1 << x)) | ((signs >> i & 1) << x);
            }
            for high in [0, 1] {
                field.codes = std::array::from_fn(|i| if i % 2 == high { 7 } else { 0 });
                verify(&field, &lut, &[cases::<0>, cases::<288>, rolling::<2>]);
            }
        }
    }

    #[test]
    #[should_panic(expected = "invalid decoded brick")]
    fn reject_magnitude_row_alias_before_interpolation() {
        let mut field = brick(0, 1, 1);
        field.codes[0] = 0;
        field.codes[1] = 8;
        verify(&field, &tables(), &[rolling::<0>]);
    }

    #[test]
    #[should_panic(expected = "invalid decoded brick")]
    fn reject_padding_bit_in_last_halo_row() {
        let mut field = brick(0, 0, 1);
        field.rows[80] = 512;
        verify(&field, &tables(), &[cases::<288>]);
    }

    #[test]
    fn sparse_brick_mask64_zero_absent_fill_parity() {
        let lut = tables();
        // Empty brick writes 0 vertex coords (no 3,072 B ABSENT fill!).
        let empty = brick(0, 0, 42);
        let mut sparse = SparseBrickVerts {
            active_mask: [u64::MAX; 8],
            slice_offsets: [99; 8],
            count: 99,
            coords: [[0x5555; 3]; 512],
        };
        edge_first_sparse(&empty, &lut, &mut sparse);
        assert_eq!(sparse.count, 0);
        assert_eq!(sparse.active_mask, [0u64; 8]);
        assert_eq!(sparse.slice_offsets, [0u16; 8]);
        assert_eq!(sparse.coords[0], [0x5555; 3], "empty brick must not touch coords buffer");

        // Planar brick emits strictly 64 active coords and leaves coords[64..] untouched.
        let plane = brick(2, 7, 13);
        sparse.coords.fill([0x5555; 3]);
        rolling_sparse::<2>(&plane, &lut, &mut sparse);
        assert_eq!(sparse.count, 64);
        assert_eq!(sparse.coords[64], [0x5555; 3], "rolling_sparse must not fill inactive slots");

        // Checkerboard & planar bricks match dense reference 100% bit-for-bit via RECIP16.
        for (axis, field) in [
            (2, brick(2, 7, 13)),
            (1, brick(1, 387, 19)),
            (0, brick(0, 341, 23)),
            (3, brick(3, 0, 7)),
        ] {
            let expected = reference(&field);
            let rs: SparseKernel = [rolling_sparse::<0>, rolling_sparse::<1>, rolling_sparse::<2>][axis.min(2)];
            for kernel in [edge_first_sparse as SparseKernel, rs] {
                kernel(&field, &lut, &mut sparse);
                let mut cursor = 0usize;
                for z in 0..8 {
                    assert_eq!(sparse.slice_offsets[z] as usize, cursor);
                    for local in 0..64 {
                        let c = z * 64 + local;
                        let bit = (sparse.active_mask[z] >> local) & 1 != 0;
                        if bit {
                            assert_eq!(sparse.coords[cursor], expected[c]);
                            cursor += 1;
                        } else {
                            assert_eq!(expected[c], ABSENT);
                        }
                    }
                }
                assert_eq!(cursor, sparse.count);
            }
        }
    }
}
