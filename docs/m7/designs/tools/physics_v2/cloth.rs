//! R13 prototype on two triangulated 15x10 patches. Each arm includes
//! prediction, sweeps, contact discovery and response, and velocity update.
//! The trial batches independent rows and tests prefix masks for contact.
//! No arbitrary garment cooker, skinning, continuous edge/face
//! collision or body collision is modelled here.
use super::{
    bench_paired_us, black_box, cook_two_ring, det_atan2_f32, det_exp_neg_f64, pct_saved_f64,
    pct_saved_u64, v3_add, v3_cross, v3_dot, v3_len, v3_len_sq, v3_scale, v3_sub,
    verify_p10_oracles_and_neg_controls, Digest, KernelResult, SelfCollision, CLOTH_COLS as W,
    CLOTH_LAYER_V as LAYER, CLOTH_ROWS as H, CLOTH_THICKNESS as THICK, SELF_PAIRS,
};
#[path = "cloth_packets.rs"]
mod packets;
use std::mem::{size_of, size_of_val};
type V = [f32; 3];
const N: usize = 2 * LAYER;
const WORDS: usize = N.div_ceil(64);
const EDGE: f32 = 0.04;
const STEP: f32 = 1.0 / 480.0;
const SUBSTEPS: usize = 8;
const EDGES: usize = 2 * ((W - 1) * H + (H - 1) * W + (W - 1) * (H - 1));
const HINGES: usize = 2 * ((W - 1) * (H - 2) + (W - 2) * (H - 1) + (W - 1) * (H - 1));
const TETHERS: usize = 2 * (H - 1) * W;
const ROWS: usize = EDGES + HINGES + TETHERS;

#[derive(Clone, Debug, PartialEq)]
struct State {
    x: [V; N],
    v: [V; N],
}

struct Scratch {
    predicted: [V; N],
    lambda: [f32; ROWS],
}

impl Scratch {
    fn new() -> Self {
        Self {
            predicted: [[0.0; 3]; N],
            lambda: [0.0; ROWS],
        }
    }
}

fn initial() -> State {
    // Inner and outer patches, initially at rest except for a closing
    // velocity on the outer layer. Top rows are pinned. Lower ends can
    // touch directly below the region with a rail barrier.
    let x = std::array::from_fn(|i| {
        [
            (i % W) as f32 * EDGE,
            (H - 1 - (i % LAYER) / W) as f32 * EDGE,
            if i < LAYER { 0.0 } else { THICK + 0.0004 },
        ]
    });
    let v = std::array::from_fn(|i| [0.0, 0.0, if i >= LAYER + W { -0.04 } else { 0.0 }]);
    State { x, v }
}

/// Unit inverse masses, 0 for pins. The frozen geometry can be read by
/// multiple batches. Each vertex sees its partners in ascending order.
#[inline]
pub(super) fn pair(pos: &[V], movable: &[bool], i: usize, j: usize, push: &mut [V]) {
    let d = v3_sub(pos[i], pos[j]);
    let d2 = v3_len_sq(d);
    if d2 >= THICK * THICK {
        return;
    }
    let (n, dist) = if d2 > 1e-12 {
        let len = d2.sqrt();
        (v3_scale(d, 1.0 / len), len)
    } else {
        ([1.0, 0.0, 0.0], 0.0)
    };
    let share = if movable[i] && movable[j] { 0.5 } else { 1.0 };
    let step = v3_scale(n, share * (THICK - dist));
    if movable[i] {
        push[i] = v3_add(push[i], step);
    }
    if movable[j] {
        push[j] = v3_sub(push[j], step);
    }
}

/// On the regular triangular lattice the graph distance is
/// max(|dx|, |dy|, |dx+dy|). Every edge changes those quantities by
/// at most one. With opposite signs take the shared diagonal until an
/// offset vanishes, then finish axially. With like signs move axially.
/// This monotone path stays in the sheet, including at the corners.
#[inline]
fn near(i: usize, j: usize) -> bool {
    if i / LAYER != j / LAYER {
        return false;
    }
    let dx = (i % W) as i32 - (j % W) as i32;
    let dy = (i / W) as i32 - (j / W) as i32;
    dx.abs().max(dy.abs()).max((dx + dy).abs()) <= 2
}

/// Cast truncates towards zero. Subtract one only for a negative
/// fractional cell. Saturation retains floor's cast at either limit.
#[inline]
fn bin(x: f32) -> usize {
    let scaled = x * 64.0;
    let i = scaled as i32;
    (i.saturating_sub(i32::from(scaled < i as f32)) & 31) as usize
}

/// A transposed uniform grid. At thickness 12 mm the indices floor(x*64)
/// differ by <=1 on *each* axis for every overlapping pair. With binary
/// cell width the multiply is exact on the finite local fixture. Folding
/// the integer cell modulo 32 only adds candidates. No pair cap or heap.
struct AxisGrid {
    bits: [[[u64; WORDS]; 32]; 3],
}

impl AxisGrid {
    fn new() -> Self {
        Self {
            bits: [[[0; WORDS]; 32]; 3],
        }
    }

    fn project(
        &mut self,
        pos: &mut [V; N],
        movable: &[bool; N],
        push: &mut [V; N],
        work: &mut u64,
    ) {
        self.bits.fill([[0; WORDS]; 32]);
        push.fill([0.0; 3]);
        // Query the prefix before stamping j. This transposes the global
        // pair traversal, preserving the exact per-vertex addition order:
        // v first gets (0,v)..(v-1,v) in increasing bit order at j=v,
        // then (v,v+1)..(v,N-1) in increasing j. The positions are frozen.
        for (j, p) in pos.iter().enumerate() {
            let cells = p.map(bin);
            let [x, y, z] = cells;
            for w in 0..=j / 64 {
                let mut mask = self.bits[0][x][w] & self.bits[1][y][w] & self.bits[2][z][w];
                while mask != 0 {
                    let i = w * 64 + mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    if (movable[i] || movable[j]) && !near(i, j) {
                        *work += 1;
                        pair(pos, movable, i, j, push);
                    }
                }
            }
            let bit = 1u64 << (j % 64);
            for (axis, cell) in self.bits.iter_mut().zip(cells) {
                axis[(cell + 31) & 31][j / 64] |= bit;
                axis[cell][j / 64] |= bit;
                axis[(cell + 1) & 31][j / 64] |= bit;
            }
        }
        for (p, &correction) in pos.iter_mut().zip(push.iter()) {
            *p = v3_add(*p, v3_scale(correction, 0.5));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Link(usize, usize, f32),
    Hinge([usize; 4]),
    Tether(usize, usize, f32),
}

/// Implicit regular topology. Split each quad on the lower-left to
/// upper-right diagonal. Colour each stencil by its bounding box strides
/// to keep mutable vertices disjoint within one pass. Tethers read the
/// top anchor without writing it. The second argument is a colour index.
#[inline]
fn visit(mut f: impl FnMut(Row, usize)) {
    let (mut color, mut index) = (0, 0);
    for kind in 0..7 {
        let (sx, sy) = match kind {
            0 => (2, 1),
            1 => (1, 2),
            2 | 3 => (2, 2),
            4 => (2, 3),
            5 => (3, 2),
            _ => (1, 1),
        };
        for cy in 0..sy {
            for cx in 0..sx {
                for base in [0, LAYER] {
                    for y in (cy..H).step_by(sy) {
                        for x in (cx..W).step_by(sx) {
                            let a = base + y * W + x;
                            let (b, c) = (a + 1, a + W);
                            let row = match kind {
                                0 if x + 1 < W => Row::Link(a, b, EDGE),
                                1 if y + 1 < H => Row::Link(a, c, EDGE),
                                2 if x + 1 < W && y + 1 < H => {
                                    Row::Link(b, c, EDGE * std::f32::consts::SQRT_2)
                                }
                                3 if x + 1 < W && y + 1 < H => Row::Hinge([b, c, a, c + 1]),
                                4 if x + 1 < W && y > 0 && y + 1 < H => {
                                    Row::Hinge([a, b, c, b - W])
                                }
                                5 if y + 1 < H && x > 0 && x + 1 < W => {
                                    Row::Hinge([a, c, b, c - 1])
                                }
                                6 if y > 0 => Row::Tether(a, base + x, y as f32 * EDGE * 1.002),
                                _ => continue,
                            };
                            f(row, color);
                            index += 1;
                        }
                    }
                }
                color += 1;
            }
        }
    }
    debug_assert_eq!(index, ROWS);
}

/// Signed angle between the two consistently oriented faces, multiplied
/// by a cooked lever so C is in metres. At the two opposite vertices its
/// gradients point along the respective face normals. The edge endpoint
/// gradients follow from translation and infinitesimal rotation invariance.
#[inline(always)]
fn bend([a, b, c, d]: [V; 4]) -> Option<(f32, [V; 4])> {
    const LEVER: f32 = EDGE * 0.5;
    let (edge, u, v) = (v3_sub(b, a), v3_sub(c, a), v3_sub(d, a));
    let (nc, nd) = (v3_cross(edge, u), v3_cross(v, edge));
    let (e2, c2, d2) = (v3_len_sq(edge), v3_len_sq(nc), v3_len_sq(nd));
    if !(e2 > 1e-12 && c2 > 1e-18 && d2 > 1e-18) {
        return None;
    }
    let len = e2.sqrt();
    let angle = det_atan2_f32(v3_dot(edge, v3_cross(nc, nd)) / len, v3_dot(nc, nd));
    let gc = v3_scale(nc, -LEVER * len / c2);
    let gd = v3_scale(nd, -LEVER * len / d2);
    let gb = v3_add(
        v3_scale(gc, -v3_dot(edge, u) / e2),
        v3_scale(gd, -v3_dot(edge, v) / e2),
    );
    let ga = v3_scale(v3_add(gb, v3_add(gc, gd)), -1.0);
    Some((angle * LEVER, [ga, gb, gc, gd]))
}

#[inline]
fn delta(c: f32, lambda: f32, inv: f32, compliance: f32) -> f32 {
    let alpha = compliance / (STEP * STEP);
    (-c - alpha * lambda) / (inv + alpha)
}

struct Sweep<'a> {
    x: &'a mut [V; N],
    moving: &'a [bool; N],
    lambda: &'a mut [f32; ROWS],
    sums: [f32; 8],
    slot: usize,
    second: bool,
}

impl Sweep<'_> {
    #[inline(always)]
    fn scalar(&mut self, row: Row) {
        let slot = self.slot;
        self.slot += 1;
        // The second pass consumes exactly the first pass's multiplier.
        // The first pass never reads the previous substep's value.
        let old = if self.second { self.lambda[slot] } else { 0.0 };
        self.lambda[slot] = 0.0;
        let (residual, change) = match row {
            Row::Link(i, j, rest) | Row::Tether(i, j, rest) => {
                let tether = matches!(row, Row::Tether(..));
                let inv = f32::from(self.moving[i]) + f32::from(self.moving[j]);
                if inv == 0.0 {
                    return;
                }
                let d = v3_sub(self.x[i], self.x[j]);
                let len = v3_len(d);
                assert!(len > 1e-8, "collapsed structural edge");
                let c = len - rest;
                let mut dl = delta(c, old, inv, if tether { 0.0 } else { 2e-8 });
                if tether {
                    dl = dl.min(-old);
                }
                let step = v3_scale(d, dl / len);
                if self.moving[i] {
                    self.x[i] = v3_add(self.x[i], step);
                }
                if self.moving[j] {
                    self.x[j] = v3_sub(self.x[j], step);
                }
                (if tether { 0.0 } else { c }, dl)
            }
            Row::Hinge(ids) => {
                let (c, grad) = bend(ids.map(|i| self.x[i])).expect("degenerate cloth hinge");
                let mut inv = 0.0;
                for k in 0..4 {
                    if self.moving[ids[k]] {
                        inv += v3_len_sq(grad[k]);
                    }
                }
                if inv == 0.0 {
                    return;
                }
                let dl = delta(c, old, inv, 2e-5) * if self.second { 0.5 } else { 1.0 };
                for k in 0..4 {
                    let i = ids[k];
                    if self.moving[i] {
                        self.x[i] = v3_add(self.x[i], v3_scale(grad[k], dl));
                    }
                }
                (c, dl)
            }
        };
        self.sums[slot & 7] += residual * residual;
        if !self.second {
            self.lambda[slot] = old + change;
        }
    }
}

#[inline]
fn sweep<const PACKED: bool>(
    state: &mut State,
    moving: &[bool; N],
    scratch: &mut Scratch,
    second: bool,
) -> f32 {
    let mut s = Sweep {
        x: &mut state.x,
        moving,
        lambda: &mut scratch.lambda,
        sums: [0.0; 8],
        slot: 0,
        second,
    };
    if PACKED {
        packets::sweep(&mut s);
    } else {
        visit(|row, _| s.scalar(row));
    }
    debug_assert_eq!(s.slot, ROWS);
    let [a, b, c, d, e, f, g, h] = s.sums;
    ((a + b) + (c + d)) + ((e + f) + (g + h))
}

#[inline]
fn accelerated(e0: f32, e1: f32) -> bool {
    e1 <= e0
}

fn tick<const PACKED: bool>(
    state: &mut State,
    moving: &[bool; N],
    scratch: &mut Scratch,
    work: &mut u64,
    mut contacts: impl FnMut(&mut [V; N], &mut [V; N], &mut u64),
) -> u64 {
    let packed = PACKED
        && moving
            .iter()
            .enumerate()
            .all(|(i, &m)| m == (i % LAYER >= W));
    let damping = det_exp_neg_f64(-0.9 * f64::from(STEP)) as f32;
    let deadband = |v: f32| {
        if v.abs() < f32::from_bits(0x2f800000) {
            0.0
        } else {
            v
        }
    };
    let mut dig = Digest::new();
    *work = 0;
    for _ in 0..SUBSTEPS {
        for i in 0..N {
            if !moving[i] {
                continue;
            }
            let v = v3_add(
                v3_scale(state.v[i], damping),
                v3_scale([0.7, -9.81, 0.4], STEP),
            );
            // During the solve, the velocity slot holds x_n.
            state.v[i] = state.x[i];
            state.x[i] = v3_add(state.x[i], v3_scale(v, STEP));
        }
        scratch.predicted.copy_from_slice(&state.x);
        let (e0, e1) = if packed {
            (
                sweep::<true>(state, moving, scratch, false),
                sweep::<true>(state, moving, scratch, true),
            )
        } else {
            (
                sweep::<false>(state, moving, scratch, false),
                sweep::<false>(state, moving, scratch, true),
            )
        };
        *work += (2 * ROWS) as u64;
        let ok = accelerated(e0, e1);
        if ok {
            let omega = (2.0f32 / (2.0 - 0.75 * 0.75)).min(1.2);
            for i in 0..N {
                if moving[i] {
                    let p = scratch.predicted[i];
                    state.x[i] = v3_add(p, v3_scale(v3_sub(state.x[i], p), omega));
                }
            }
        }
        dig.push_u32(u32::from(ok));
        // Rest-matched one-hot rail anchors, frozen inner pose. Only the
        // first six free rows are bound. The lower hems can touch directly.
        for i in W..7 * W {
            *work += 1;
            if moving[i + LAYER] {
                state.x[i + LAYER][2] = state.x[i + LAYER][2].max(state.x[i][2] + THICK);
            }
        }
        // The acceleration guard has finished reading predicted positions.
        // The prefix grid can now use the same storage for Jacobi pushes.
        contacts(&mut state.x, &mut scratch.predicted, work);
        for i in 0..N {
            if moving[i] {
                state.v[i] = v3_scale(v3_sub(state.x[i], state.v[i]), 1.0 / STEP).map(deadband);
            }
        }
    }
    for p in state.x.iter().chain(&state.v) {
        for &x in p {
            dig.push_f32(x);
        }
    }
    dig.finish()
}

fn worst_stretch(s: &State) -> f32 {
    let mut worst = 0.0f32;
    visit(|row, _| {
        if let Row::Link(i, j, rest) = row {
            worst = worst.max(v3_len(v3_sub(s.x[i], s.x[j])) / rest - 1.0);
        }
    });
    worst
}

pub(super) fn benchmark() -> KernelResult {
    let initial = initial();
    let moving = std::array::from_fn(|i| (i % LAYER) >= W);
    let rings = cook_two_ring();
    let mut hash = SelfCollision::new(N);
    let mut grid = AxisGrid::new();
    let (mut baseline, mut candidate) = (initial.clone(), initial.clone());
    let (mut scratch_a, mut scratch_b) = (Scratch::new(), Scratch::new());
    let mut base = |out: &mut State, work: &mut u64| {
        out.clone_from(black_box(&initial));
        tick::<false>(out, &moving, &mut scratch_a, work, |pos, _, w| {
            hash.project(pos, &moving, &rings, w, 0.5)
        })
    };
    let mut opt = |out: &mut State, work: &mut u64| {
        out.clone_from(black_box(&initial));
        tick::<true>(out, &moving, &mut scratch_b, work, |pos, push, w| {
            grid.project(pos, &moving, push, w)
        })
    };
    let (mut bw, mut ow) = (0, 0);
    let d = base(&mut baseline, &mut bw);
    assert_eq!(d, opt(&mut candidate, &mut ow));
    assert_eq!(baseline, candidate);
    let stretch = worst_stretch(&candidate);
    let (_, neg) = verify_p10_oracles_and_neg_controls();
    assert!(
        neg && stretch < 0.009,
        "P10 stretch={stretch}, controls={neg}"
    );
    let (a, b) = bench_paired_us(
        2,
        || base(black_box(&mut baseline), &mut bw),
        || opt(black_box(&mut candidate), &mut ow),
    );
    let shared = 2 * size_of::<State>() + size_of::<Scratch>() + size_of_val(&moving);
    let ma = (shared
        + size_of_val(&rings[..])
        + size_of_val(&hash.cell_head)
        + size_of_val(&hash.cell_next[..])
        + size_of_val(&hash.near[..])
        + size_of_val(&hash.push[..])
        + SELF_PAIRS * size_of::<(u16, u16)>()) as u64;
    let mb = (shared + size_of::<AxisGrid>() + packets::PLAN_BYTES) as u64;
    KernelResult {
        id: "P10", name: "cloth_chebyshev_xpbd_v2",
        baseline_us: a, optimized_us: b, cpu_saved_pct: pct_saved_f64(a,b),
        work_metric: "constraint visits + rail tests + self pair distance tests",
        baseline_work: bw, optimized_work: ow, work_saved_pct: pct_saved_u64(bw,ow),
        mem_baseline_bytes: ma, mem_optimized_bytes: mb, mem_saved_pct: pct_saved_u64(ma,mb),
        oracle_max_err: 0.0, neg_control_passed: neg,
        parity_note: format!("identical 300-particle x/v, 8x2 sweeps, {HINGES} dihedrals, max tensile stretch {:.4}%",stretch*100.0),
        digest: d, invariant_ok: neg && stretch < 0.009,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{in_two_ring, SplitMix64};
    use super::*;

    #[test]
    fn p10_disjoint_stencils_and_exact_triangular_two_ring() {
        let mut seen = [usize::MAX; N];
        let mut adjacent = [[false; LAYER]; LAYER];
        let mut counts = [0; 3];
        visit(|row, color| {
            let mut mark = |id: usize| {
                assert_ne!(seen[id], color);
                seen[id] = color;
            };
            match row {
                Row::Link(i, j, _) => {
                    counts[0] += 1;
                    mark(i);
                    mark(j);
                    assert_eq!(i / LAYER, j / LAYER);
                    if i < LAYER {
                        adjacent[i][j] = true;
                        adjacent[j][i] = true;
                    }
                }
                Row::Hinge(ids) => {
                    counts[1] += 1;
                    for i in ids {
                        mark(i);
                    }
                }
                Row::Tether(i, j, _) => {
                    counts[2] += 1;
                    mark(i);
                    assert!(j % LAYER < W);
                }
            }
        });
        assert_eq!(counts, [EDGES, HINGES, TETHERS]);
        let rings = cook_two_ring();
        for i in 0..LAYER {
            for j in 0..LAYER {
                let within = i != j
                    && (adjacent[i][j] || (0..LAYER).any(|k| adjacent[i][k] && adjacent[k][j]));
                assert_eq!(in_two_ring(&rings, i, j), within);
                if i != j {
                    assert_eq!(near(i, j), within);
                    assert_eq!(near(i + LAYER, j + LAYER), within);
                }
                assert!(!near(i, j + LAYER));
                assert!(!in_two_ring(&rings, i, j + LAYER));
            }
        }
    }

    #[test]
    fn p10_hinge_gradients_match_signed_angle_differences() {
        let angle = |[a, b, c, d]: [[f64; 3]; 4]| {
            let sub = |x: [f64; 3]| [0, 1, 2].map(|k| x[k] - a[k]);
            let dot = |x: [f64; 3], y: [f64; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
            let cross = |x: [f64; 3], y: [f64; 3]| {
                [
                    x[1] * y[2] - x[2] * y[1],
                    x[2] * y[0] - x[0] * y[2],
                    x[0] * y[1] - x[1] * y[0],
                ]
            };
            let e = sub(b);
            let n = cross(e, sub(c));
            let m = cross(sub(d), e);
            let cos = dot(n, m) / (dot(n, n) * dot(m, m)).sqrt();
            let sign = dot(e, cross(n, m));
            0.5 * f64::from(EDGE) * cos.clamp(-1.0, 1.0).acos().copysign(sign)
        };
        let mut rng = SplitMix64::new(544738);
        for _ in 0..200 {
            let x = [
                [0.0; 3],
                [0.04, 0.0, 0.0],
                [0.0, 0.04, 0.0],
                [0.04, -0.04, 0.0],
            ]
            .map(|p| p.map(|v| v + rng.f32_range(-0.01, 0.01)));
            let (c, g) = bend(x).unwrap();
            let x = x.map(|p| p.map(f64::from));
            assert!((angle(x) - f64::from(c)).abs() < 2e-8);
            for i in 0..4 {
                for k in 0..3 {
                    let mut p = x;
                    p[i][k] += 1e-7;
                    let plus = angle(p);
                    p[i][k] -= 2e-7;
                    let minus = angle(p);
                    assert!(((plus - minus) / 2e-7 - f64::from(g[i][k])).abs() < 3e-6);
                }
            }
        }
        assert!(bend([[0.0; 3]; 4]).is_none());
    }

    #[test]
    fn p10_one_link_preserves_compliance_on_repeat_and_resets_per_substep() {
        let c = 0.1;
        let alpha = 0.5 * STEP * STEP;
        let lambda = delta(c, 0.0, 1.0, alpha);
        assert!((lambda + c / 1.5).abs() < 1e-7);
        assert!(delta(c + lambda, lambda, 1.0, alpha).abs() < 1e-7);
        assert!(delta(c + lambda, 0.0, 1.0, alpha).abs() > 0.02);
        assert!(accelerated(0.5, 0.4));
        assert!(!accelerated(0.5, 0.6));
        assert!(!accelerated(0.5, f32::NAN));
    }

    #[test]
    fn p10_axis_masks_match_exhaustive_pairs_at_seams_and_aliases() {
        use super::super::DetRound;
        let check = |x: f32| assert_eq!(bin(x), ((x * 64.0).det_floor() as i32 & 31) as usize);
        for i in -128..=128 {
            let edge = i as f32 / 64.0;
            for x in [edge.next_down(), edge, edge.next_up()] {
                check(x);
            }
        }
        for exponent in 0..255 {
            for mantissa in [0, 1, 0x00400000, 0x007fffff] {
                let v = f32::from_bits(exponent << 23 | mantissa);
                check(v);
                check(-v);
            }
        }
        let mut rng = SplitMix64::new(284682);
        let rings = cook_two_ring();
        let mut grid = AxisGrid::new();
        for scene in 0..32 {
            let mut pos: [V; N] = std::array::from_fn(|i| {
                [0; 3].map(|_| match scene {
                    0 => 0.0,
                    1 => ((i % 2) as f32 - 0.5) * THICK,
                    2 => (i % 5) as f32 * 0.5 - 1.0,
                    _ => rng.f32_range(-0.025, 0.025) + (i % 3) as f32 * 0.5,
                })
            });
            let movable = std::array::from_fn(|i| i % 5 != 1);
            let mut push = [[0.0; 3]; N];
            let mut count = 0;
            for i in 0..N {
                for j in i + 1..N {
                    if (movable[i] || movable[j]) && !in_two_ring(&rings, i, j) {
                        pair(&pos, &movable, i, j, &mut push);
                        count += 1;
                    }
                }
            }
            let expected: [V; N] = std::array::from_fn(|i| v3_add(pos[i], v3_scale(push[i], 0.5)));
            let mut work = 0;
            let mut trial_push = [[f32::NAN; 3]; N];
            grid.project(&mut pos, &movable, &mut trial_push, &mut work);
            assert_bits(&trial_push, &push);
            assert_eq!(pos, expected);
            assert!(work <= count);
            if scene == 0 {
                assert_eq!(work, count);
            }
        }
    }

    #[test]
    fn p10_two_seconds_of_positions_and_velocities_match_after_restore() {
        let mut rng = SplitMix64::new(439813);
        let moving = std::array::from_fn(|i| i % LAYER >= W);
        let rings = cook_two_ring();
        // Compare each complete trajectory to the scalar 27-cell solver,
        // including fresh per-axis position and velocity perturbations.
        for (jitter, expected) in [(0.0, 1358), (0.0001, 1348), (0.001, 1388)] {
            let mut s = initial();
            if jitter > 0.0 {
                for i in 0..N {
                    if moving[i] {
                        s.v[i] = s.v[i].map(|v| v + rng.f32_range(-0.03, 0.03));
                        s.x[i] = s.x[i].map(|v| v + rng.f32_range(-jitter, jitter));
                    }
                }
            }
            let rest = s.clone();
            let mut other = s.clone();
            let mut hash = SelfCollision::new(N);
            let mut grid = AxisGrid::new();
            let (mut a, mut b) = (Scratch::new(), Scratch::new());
            let mut worst = 0.0_f32;
            let mut touched = 0;
            for t in 0..120 {
                if t == 60 {
                    other = s.clone();
                    b.lambda.fill(f32::NAN);
                    b.predicted.fill([f32::NAN; 3]);
                    grid = AxisGrid::new();
                }
                let digest = tick::<false>(&mut s, &moving, &mut a, &mut 0, |p, _, w| {
                    hash.project(p, &moving, &rings, w, 0.5)
                });
                let other_digest =
                    tick::<true>(&mut other, &moving, &mut b, &mut 0, |p, push, w| {
                        grid.project(p, &moving, push, w);
                        touched += push.iter().filter(|&&p| p != [0.0; 3]).count();
                    });
                assert_eq!(digest, other_digest);
                assert_bits(&s.x, &other.x);
                assert_bits(&s.v, &other.v);
                worst = worst.max(worst_stretch(&s));
                for i in 0..N {
                    if !moving[i] {
                        assert_eq!(s.x[i], rest.x[i]);
                    }
                }
            }
            assert_eq!(touched, expected, "changed contact trajectory");
            eprintln!("120 ticks jitter={jitter}, maximum tensile strain {worst:.6}, {touched} vertices pushed");
            assert!(worst < 0.1);
        }
    }

    fn assert_bits(a: &[V; N], b: &[V; N]) {
        for (i, (p, q)) in a.iter().zip(b).enumerate() {
            assert_eq!(p.map(f32::to_bits), q.map(f32::to_bits), "particle {i}");
        }
    }

    #[test]
    fn p10_packet_dual_and_guard_bits_match_flat_perturbed_and_folded_sheets() {
        let moving = std::array::from_fn(|i| i % LAYER >= W);
        let mut rng = SplitMix64::new(7000003);
        let (mut a, mut b) = (Scratch::new(), Scratch::new());
        for trial in 0..192 {
            let mut scalar = initial();
            for p in &mut scalar.x {
                *p = match trial {
                    0 => [p[0], p[1], -0.0],
                    1 => [p[0], p[2], p[1]],
                    2..=64 => p.map(|v| v + rng.f32_range(-0.00002, 0.00002)),
                    65..=128 => p.map(|v| v + rng.f32_range(-0.02, 0.02)),
                    _ => p.map(|_| rng.f32_range(-0.5, 0.5)),
                };
            }
            let mut other = scalar.clone();
            a.lambda.fill(f32::INFINITY);
            b.lambda.fill(f32::NAN);
            for second in [false, true] {
                let e = sweep::<false>(&mut scalar, &moving, &mut a, second);
                let f = sweep::<true>(&mut other, &moving, &mut b, second);
                assert_eq!(
                    e.to_bits(),
                    f.to_bits(),
                    "trial {trial}, sweep two={second}"
                );
                assert_bits(&scalar.x, &other.x);
                for (slot, (m, n)) in a.lambda.iter().zip(&b.lambda).enumerate() {
                    assert_eq!(m.to_bits(), n.to_bits(), "multiplier {slot}");
                }
            }
        }
        // A changed pin mask declines specialization. Exercise this through
        // tick, including a pinned vertex that normally accepts a tether.
        let mut moving = moving;
        moving[W + 1] = false;
        let mut x = initial();
        let mut y = x.clone();
        let d = tick::<false>(&mut x, &moving, &mut a, &mut 0, |_, _, _| {});
        let e = tick::<true>(&mut y, &moving, &mut b, &mut 0, |_, _, _| {});
        assert_eq!(d, e);
        assert_bits(&x.x, &y.x);
        assert_bits(&x.v, &y.v);
    }
}
