//! Reproduces stock ARM64 M6 (pin a73ae4f; check.py builds the pin). Do not change the arithmetic.
//!
//! Single-leaf compatibility experiment for an upright or rotated capsule and a sharp box.
//!
//! Adapted and reorganized for this experiment from the support, Voronoi projection
//! and GJK routines of parry3d 0.31.1 (Apache-2.0, https://github.com/dimforge/parry)
//! and Sapphire a73ae4f (MIT, Copyright (c) 2026 nameless525) query and mover rules.
//! This version uses fixed arrays, a table of oriented faces, one pair type and the
//! same support routine for full-shape membership and core-distance queries.
//! It only depends on glam. The test driver separately links the original M6 oracle.
//!
//! This is a numerical compatibility reference for validated inputs. The iteration
//! limits, tolerances, operation order, signed zeros and witness choices matter.
//! Do not use it to certify physical accuracy or as a production collision library.
use glam::{Quat as Q, Vec3 as V};
const EPS: f32 = 10. * f32::EPSILON;

// Stock glam calls. The oracle links the same glam, so these reproduce the shipped
// ARM64 arithmetic, fused ASIMD operations included. An unfused M7 variant belongs in a
// separate file with its own reference and is not M6-compatible.
#[inline(always)]
fn det_min_f32(a: f32, b: f32) -> f32 { a.min(b) }
#[inline(always)]
fn det_max_f32(a: f32, b: f32) -> f32 { a.max(b) }
#[inline(always)]
fn det_clamp_f32(x: f32, lo: f32, hi: f32) -> f32 { x.clamp(lo, hi) }
#[inline(always)]
fn det_min_v(a: V, b: V) -> V { a.min(b) }
#[inline(always)]
fn det_max_v(a: V, b: V) -> V { a.max(b) }
#[inline(always)]
fn det_quat_mul_quat(a: Q, b: Q) -> Q { a * b }
#[inline(always)]
fn det_quat_mul_vec3(q: Q, v: V) -> V { q * v }
#[inline(always)]
fn det_dot(a: V, b: V) -> f32 { a.dot(b) }
#[inline(always)]
fn det_cross(a: V, b: V) -> V { a.cross(b) }
#[inline(always)]
fn det_len_sq(v: V) -> f32 { v.length_squared() }
#[inline(always)]
fn det_len(v: V) -> f32 { v.length() }
#[inline(always)]
fn det_try_normalize(v: V) -> Option<V> { v.try_normalize() }
#[inline(always)]
fn det_normalize(v: V) -> V { v.normalize() }
#[inline(always)]
fn det_normalize_or(v: V, fallback: V) -> V { v.normalize_or(fallback) }
#[inline(always)]
fn det_normalize_or_zero(v: V) -> V { v.normalize_or_zero() }
#[inline(always)]
fn det_normalize_and_length(v: V) -> (V, f32) { v.normalize_and_length() }
#[inline(always)]
fn det_quat_abs_rot_extents(q: Q, h: V) -> V {
    let c0 = det_quat_mul_vec3(q, V::X).abs();
    let c1 = det_quat_mul_vec3(q, V::Y).abs();
    let c2 = det_quat_mul_vec3(q, V::Z).abs();
    V::new(
        (c0.x * h.x + c1.x * h.y) + c2.x * h.z,
        (c0.y * h.x + c1.y * h.y) + c2.y * h.z,
        (c0.z * h.x + c1.z * h.y) + c2.z * h.z,
    )
}
#[derive(Debug, Clone, Copy)]
struct Pair {
    pub half: V,
    pub h: f32,
    pub r: f32,
    pub t: V,
    pub rot: Q,
}
#[derive(Debug, Clone, Copy)]
enum Out {
    Far,
    Inside,
    Witness { axis: V, p: V, dist: f32 },
}
#[derive(Clone, Copy)]
// Store both witnesses. Their weighted difference can round differently
// from the projected point in the Minkowski difference.
struct Sample {
    a: V,
    b: V,
    c: V,
}
#[derive(Clone, Copy)]
struct Hull {
    v: [Sample; 4],
    w: [f32; 3],
    count: usize,
}
impl Hull {
    fn witness(&self, axis: V) -> Out {
        let mut a = V::ZERO;
        let mut b = V::ZERO;
        for i in 0..self.count {
            a += self.v[i].a * self.w[i];
            b += self.v[i].b * self.w[i];
        }
        Out::Witness {
            axis,
            p: a,
            dist: det_dot(b - a, axis),
        }
    }
    // Three different quantities share the historical threshold. Comparing
    // all three as lengths changes decisions on small or thin features.
    fn independent(&self, v: Sample) -> bool {
        let [a, b, c, _] = self.v.map(|v| v.c);
        let q = v.c - a;
        match self.count {
            1 => det_len_sq(q) >= EPS,
            2 => det_len_sq(det_cross(b - a, q)) >= EPS,
            3 => det_dot(det_normalize(det_cross(b - a, c - a)), q).abs() >= EPS,
            _ => unreachable!(),
        }
    }
    fn vertex(&mut self, i: usize) -> V {
        self.w[0] = 1.;
        self.v.swap(0, i);
        self.count = 1;
        self.v[0].c
    }
    fn edge(&mut self, i: usize, j: usize, u: f32) -> V {
        let a = self.v[i];
        let b = self.v[j];
        // Preserve the inherited simplex order on BC and BD reductions.
        let reversed = i == 1;
        let ix = reversed as usize;
        self.v[ix] = a;
        self.v[1 - ix] = b;
        self.w[ix] = 1. - u;
        self.w[1 - ix] = u;
        self.count = 2;
        a.c + (b.c - a.c) * u
    }
    fn add(&mut self, x: Sample) -> V {
        self.v[self.count] = x;
        self.count += 1;
        let p = self.v.map(|v| v.c);
        let toward = p.map(|x| V::ZERO - x);
        let delta = |i: usize, j: usize| p[j] - p[i];
        let ab = delta(0, 1);
        let u = det_dot(ab, toward[0]);
        if self.count == 2 {
            let l = det_len_sq(ab);
            if u <= 0. {
                return self.vertex(0);
            }
            if u >= l {
                return self.vertex(1);
            }
            return self.edge(0, 1, u / l);
        }
        let ac = delta(0, 2);
        let bc = delta(1, 2);
        let n = det_cross(ab, ac);
        if self.count == 3 {
            let f = |i| det_dot(ac, toward[i]);
            let g = |i| det_dot(ab, toward[i]);
            if u <= 0. && f(0) <= 0. {
                return self.vertex(0);
            }
            if g(1) >= 0. && f(1) <= g(1) {
                return self.vertex(1);
            }
            if f(2) >= 0. && g(2) <= f(2) {
                return self.vertex(2);
            }
            let a = det_dot(n, det_cross(bc, toward[1]));
            let b = -det_dot(n, det_cross(ac, toward[2]));
            let c = det_dot(n, det_cross(ab, toward[0]));
            if c < 0. && u >= 0. && g(1) <= 0. {
                return self.edge(0, 1, u / det_len_sq(ab));
            }
            if b < 0. && f(0) >= 0. && f(2) <= 0. {
                return self.edge(0, 2, f(0) / det_len_sq(ac));
            }
            if a < 0. && f(1) >= g(1) && g(2) >= f(2) {
                return self.edge(1, 2, det_dot(bc, toward[1]) / det_len_sq(bc));
            }
            let den = a + b + c;
            if den == 0. {
                let edge_len = |i, j| det_len_sq(delta(i, j));
                let (i, j) = if edge_len(0, 1) >= edge_len(0, 2) && edge_len(0, 1) >= edge_len(1, 2)
                {
                    (0, 1)
                } else if edge_len(0, 2) >= edge_len(1, 2) {
                    (0, 2)
                } else {
                    (1, 2)
                };
                let f = det_dot(delta(i, j), toward[i]);
                if f <= 0. {
                    return self.vertex(i);
                }
                if f >= edge_len(i, j) {
                    return self.vertex(j);
                }
                return self.edge(i, j, f / edge_len(i, j));
            }
            let (s, t) = (b / den, c / den);
            self.w = [1. - s - t, s, t];
            return p[0] + ab * s + ac * t;
        }
        for i in 0..4 {
            if (0..4).all(|j| det_dot(delta(i, j), toward[i]) <= 0.) {
                return self.vertex(i);
            }
        }
        // Tetrahedron faces in ABC, ABD, ACD, BCD order. For each edge test
        // its two incident faces with their orientation signs. Project on
        // the first qualifying feature, retaining vertex indices where possible.
        let ad = delta(0, 3);
        let ns = [n, det_cross(ab, ad), det_cross(ac, ad), det_cross(bc, delta(1, 3))];
        let mut boundary = [true; 4];
        for (i, j, l, r, sl, sr) in [
            (0, 1, 0, 1, 1., 1.),
            (0, 2, 0, 2, -1., 1.),
            (0, 3, 1, 2, -1., -1.),
            (1, 2, 0, 3, 1., 1.),
            (1, 3, 1, 3, 1., -1.),
            (2, 3, 2, 3, 1., 1.),
        ] {
            let e = delta(i, j);
            let s = det_dot(e, toward[i]);
            let len = s - det_dot(e, toward[j]);
            let side = det_cross(toward[i], e);
            let l_out = det_dot(side, ns[l]) * sl >= 0.;
            let r_out = det_dot(side, ns[r]) * sr >= 0.;
            if l_out && r_out && s >= 0. && s <= len && len != 0. {
                return self.edge(i, j, s / len);
            }
            boundary[l] &= !l_out;
            boundary[r] &= !r_out;
        }
        for (face, [i, j, k, f]) in [[0, 1, 2, 3], [0, 1, 3, 2], [0, 2, 3, 1], [1, 2, 3, 0]]
            .into_iter()
            .enumerate()
        {
            let normal = ns[face];
            if !boundary[face] || det_dot(normal, toward[i]) * det_dot(normal, delta(i, f)) >= 0. {
                continue;
            }
            let Some(unit) = det_try_normalize(normal) else {
                continue;
            };
            let area = |i: usize, j: usize| det_dot(unit, det_cross(toward[i], toward[j]));
            let a = area(j, k);
            let b = area(k, i);
            let c = area(i, j);
            let total = a + b + c;
            assert!(
                total.is_finite() && total != 0.,
                "degenerate tetrahedron face"
            );
            let inv = 1. / total;
            let weights = [a * inv, b * inv, c * inv];
            let q = p[i] * weights[0] + p[j] * weights[1] + p[k] * weights[2];
            self.w = weights;
            if f < 3 {
                self.v[f] = self.v[3];
            }
            if f == 1 {
                self.w.swap(1, 2);
            }
            if f == 0 {
                self.w.rotate_right(1);
            }
            self.count = 3;
            return q;
        }
        V::ZERO
    }
}
impl Pair {
    fn sample(self, d: V, full: bool) -> Sample {
        // The sign bit of a zero direction chooses the box vertex. Capsule
        // endpoints instead choose the positive end when the supports tie.
        let vertex = |d: V| self.half.copysign(d);
        let endpoint = |d: V| {
            if det_dot(d, -V::Y * self.h) > det_dot(d, V::Y * self.h) {
                -V::Y * self.h
            } else {
                V::Y * self.h
            }
        };
        let e = det_quat_mul_vec3(self.rot.inverse(), -d);
        let (a, b) = if full {
            let dir = det_normalize_or(d, V::Y);
            (endpoint(dir) + dir * self.r, vertex(e))
        } else {
            (vertex(d), endpoint(e))
        };
        let b = det_quat_mul_vec3(self.rot, b) + self.t;
        Sample { a, b, c: a - b }
    }
    // Full overlap uses shape supports in capsule space with zero reach.
    // Distance uses the segment in box space with radius added to reach.
    // The two modes also classify stalled projections differently.
    fn measure(self, full: bool, reach: f32, seed: V) -> Out {
        let s = self.sample(seed, full);
        let mut shape = Hull {
            v: [s; 4],
            count: 1,
            w: [1., 0., 0.],
        };
        let mut old = shape;
        let mut proj = s.c;
        let mut last = -det_normalize_or_zero(proj);
        let mut upper = f32::MAX;
        let mut lower = -f32::MAX;
        let mut scale = 0f32;
        let mut nudges = 0;
        let mut added = 0;
        let rel = EPS.sqrt();
        loop {
            let (mut d, rho) = det_normalize_and_length(-proj);
            // A nonfinite projection would bypass the stagnation test and
            // could loop indefinitely on duplicate support points.
            assert!(rho.is_finite(), "nonfinite simplex projection");
            if rho <= EPS {
                return Out::Inside;
            }
            if rho >= upper {
                if lower > 0. || (!full && lower >= -rel * scale) {
                    return old.witness(last);
                }
                if nudges == 6 {
                    return Out::Inside;
                }
                let mut raw = d;
                raw[nudges % 3] += if nudges < 3 { 0.01 } else { -0.01 };
                d = det_normalize_or(raw, d);
                nudges += 1;
            }
            upper = rho;
            let x = self.sample(d, full);
            let l = -det_dot(d, x.c);
            assert!(l.is_finite(), "nonfinite support bound");
            lower = det_max_f32(lower, l);
            scale = det_max_f32(scale, det_len(x.c));
            if l > reach {
                return Out::Far;
            }
            if rho - l <= rel * rho {
                return shape.witness(d);
            }
            old = shape;
            if !shape.independent(x) {
                if lower > 0. || (!full && lower >= -rel * scale) {
                    return shape.witness(d);
                }
                if nudges == 6 {
                    return Out::Inside;
                }
                continue;
            }
            last = d;
            let was_face = old.count == 3;
            proj = shape.add(x);
            // The reference retains prior weights after tetrahedron reduction.
            // For face replacement it reads the newly selected vertex in the old slot.
            if was_face && shape.count == 3 {
                old.v = shape.v;
            }
            if shape.count == 4 {
                return if l >= EPS {
                    old.witness(d)
                } else {
                    Out::Inside
                };
            }
            added += 1;
            if added == 100 {
                return Out::Far;
            }
        }
    }
    fn overlap(self) -> bool {
        matches!(
            self.measure(true, 0., det_normalize_or(self.t, V::X)),
            Out::Inside
        )
    }
    fn contact(self) -> Option<(V, V, f32)> {
        match self.measure(false, self.r, det_normalize_or(self.t, V::X)) {
            Out::Far => None,
            Out::Inside => Some(self.interior()).filter(|x| x.2 > 0.),
            Out::Witness { axis, p, dist } => {
                if dist < self.r {
                    Some((axis, p + axis * 0., self.r - dist))
                } else {
                    None
                }
            }
        }
    }
    // Interior contacts use the least push clearing both ends along a face
    // normal. Strict comparison keeps +X, -X, +Y, -Y, +Z, -Z tie order.
    // The reported point is the capsule centre projected on the face plane.
    fn interior(self) -> (V, V, f32) {
        let a = det_quat_mul_vec3(self.rot, -V::Y * self.h) + self.t;
        let b = det_quat_mul_vec3(self.rot, V::Y * self.h) + self.t;
        let mut best = f32::MAX;
        let mut axis = V::Y;
        for i in 0..3 {
            for sign in [1., -1.] {
                let depth = self.half[i] - det_min_f32(sign * a[i], sign * b[i]);
                if depth < best {
                    best = depth;
                    axis = if sign < 0. { -V::AXES[i] } else { V::AXES[i] };
                }
            }
        }
        let p = self.t + axis * (det_dot(self.half, axis.abs()) - det_dot(self.t, axis));
        (axis, p, best + self.r)
    }
}

/// World normal, target witness, distance in metres and started-overlapping flag.
pub type Hit = (V, V, f32, bool);
impl Pair {
    // Public and mover casts share the core-distance control. Only the mover applies graze.
    fn sweep(mut self, box_center: V, box_rot: Q, dir: V, limit: f32, mover: bool) -> Option<Hit> {
        let mut distance = 0f32;
        let mut seed = det_normalize_or(self.t, V::X);
        let local = det_quat_mul_vec3(box_rot.inverse(), dir);
        let mut prev = None;
        let graze = 1e-3;
        let finish = |axis: V, p: V, t: f32, started: bool| {
            (
                det_quat_mul_vec3(box_rot, axis),
                det_quat_mul_vec3(box_rot, p) + box_center,
                t,
                started,
            )
        };
        for i in 0..32 {
            let max_gap = self.r + det_max_f32(limit - distance, 0.);
            let (axis, p, dist) = match self.measure(false, max_gap, seed) {
                Out::Far => return None,
                Out::Inside if i > 0 => break,
                Out::Inside => {
                    let (axis, p, _) = self.interior();
                    if mover && -det_dot(det_quat_mul_vec3(box_rot, axis), dir) < graze {
                        return None;
                    }
                    return Some(finish(axis, p, 0., true));
                }
                Out::Witness { axis, p, dist } => (axis, p + axis * 0., dist),
            };
            let gap = dist - self.r;
            prev = Some((axis, p));
            seed = axis;
            let approach = -det_dot(axis, local);
            let closing = approach > 0. && (!mover || approach >= graze);
            if gap < 1e-4 {
                let inside = i == 0 && gap < 0.;
                if !closing && (mover || gap > 0.) {
                    return None;
                }
                if !inside && approach > 0.05 {
                    distance = det_max_f32(distance + gap / approach, 0.);
                }
                return (distance <= limit).then(|| finish(axis, p, distance, inside));
            }
            if !closing {
                return None;
            }
            let slack = dist * 1.1e-3;
            let advance = if slack > self.r { gap - slack } else { gap } / approach;
            distance += advance;
            if distance > limit {
                return None;
            }
            self.t += local * advance;
        }
        prev.map(|(axis, p)| finish(axis, p, distance, false))
    }
}

/// A stationary sharp box and a moving capsule, in the M6 f32 world frame.
/// Dimensions are half-extents in metres and rotations are unit quaternions.
/// This single-leaf control assumes already validated descriptors, filters
/// and finite inputs. It has no native calls, tree, peer state, or caches.
#[derive(Clone, Copy, Debug)]
pub struct One {
    /// Box centre in world space.
    pub center: V,
    /// World rotation of the box.
    pub rotation: Q,
    /// Box half-extents in box space.
    pub half: V,
    /// Capsule centre in world space.
    pub pos: V,
    /// World rotation of the capsule's local +Y axis.
    pub orientation: Q,
    /// Capsule half-segment length, excluding caps.
    pub h: f32,
    /// Capsule radius.
    pub r: f32,
}

/// One move's position, overlap push, remaining motion, started and unresolved flags, and hit.
/// The hit reports fraction travelled in the third slot in place of metres.
pub type Move = (V, V, V, bool, bool, Option<Hit>);

impl One {
    fn pair(self, full: bool) -> Pair {
        let (base, rot, t) = if full {
            (self.orientation, self.rotation, self.center - self.pos)
        } else {
            (self.rotation, self.orientation, self.pos - self.center)
        };
        Pair {
            half: self.half,
            h: self.h,
            r: self.r,
            t: det_quat_mul_vec3(base.inverse(), t),
            rot: det_quat_mul_quat(base.inverse(), rot),
        }
    }
    // The M6 closed f32 bounds are a visible eligibility check. The bridge
    // must first gather conservatively, then apply this local predicate.
    fn bounds(self) -> (V, V, V, V) {
        let top = det_quat_mul_vec3(self.orientation, V::Y * self.h) + self.pos;
        let bottom = det_quat_mul_vec3(self.orientation, -V::Y * self.h) + self.pos;
        let boxext = det_quat_abs_rot_extents(self.rotation, self.half);
        (
            self.center - boxext,
            self.center + boxext,
            det_min_v(top, bottom) - V::splat(self.r),
            det_max_v(top, bottom) + V::splat(self.r),
        )
    }
    fn broad(self) -> bool {
        let (min, max, p, q) = self.bounds();
        (p.cmple(max) & q.cmpge(min)).all()
    }
    /// Public capsule-over-box membership uses both complete support shapes in capsule space.
    pub fn overlap(self) -> bool {
        self.broad() && self.pair(true).overlap()
    }
    /// Strict positive penetration returns (world normal, target witness, depth in metres).
    pub fn contact(self) -> Option<(V, V, f32)> {
        if !self.broad() {
            return None;
        }
        self.pair(false).contact().map(|(axis, p, d)| {
            (
                det_quat_mul_vec3(self.rotation, axis),
                det_quat_mul_vec3(self.rotation, p) + self.center,
                d,
            )
        })
    }
    // This slab check reproduces the single-leaf M6 cast predicate only.
    // Far-world M7 gathers need a conservatively widened swept envelope.
    fn first(self, d: V, r: f32, mover: bool) -> Option<Hit> {
        let (min, max, p, q) = self.bounds();
        let (center, h) = (p.midpoint(q), (q - p) * 0.5);
        let mut lo = 0f32;
        let mut hi = r.next_up();
        for i in 0..3 {
            let l = (min - center - h)[i];
            let u = (max - center + h)[i];
            if d[i] == 0. {
                if l > 0. || u < 0. {
                    return None;
                }
            } else {
                let s = d[i].recip();
                let a = s * l;
                let b = s * u;
                lo = det_max_f32(lo, det_min_f32(a, b));
                hi = det_min_f32(hi, det_max_f32(a, b));
            }
        }
        if lo > hi || lo >= r.next_up() {
            return None;
        }
        self.pair(false)
            .sweep(self.center, self.rotation, d, r.next_up(), mover)
            .filter(|x| x.2 < r.next_up())
    }
    /// First-hit sweep of a capsule over this box. Normalize direction once.
    /// Set mover for cast_body, clear for cast_shape. Range is inclusive, in metres.
    pub fn cast(self, direction: V, range: f32, mover: bool) -> Option<Hit> {
        self.first(det_try_normalize(direction)?, range, mover)
    }
    /// One call to move_and_collide with max_sweeps = 1, including overlap resolution.
    /// The final remainder is unprojected. Skin is applied after unpadded queries.
    pub fn single_move(mut self, mut motion: V, skin: f32) -> Move {
        let origin = self.pos;
        let mut pushes = 0;
        let skin = det_max_f32(skin, 0.);
        let mut wedged = false;
        for i in 0..5 {
            let Some((axis, _, z)) = self.contact() else {
                break;
            };
            if z < 1e-5 {
                break;
            }
            if i == 4 {
                wedged = true;
                break;
            }
            self.pos += axis * (z + skin);
            pushes += 1;
        }
        let push = self.pos - origin;
        let n = det_len(motion);
        let mut hit = None;
        if n < 1e-5 {
            motion = V::ZERO;
        } else {
            let d = motion / n;
            if let Some((axis, p, t, inside)) = self.first(d, n + skin * 4., true) {
                let travel = det_clamp_f32(t - skin / det_max_f32(-det_dot(d, axis), 1e-3), 0., n);
                if travel < n {
                    hit = Some((axis, p, det_min_f32(travel / n, 1.), inside));
                    self.pos += d * travel;
                    motion -= d * travel;
                }
            }
            if hit.is_none() {
                self.pos += motion;
                motion = V::ZERO;
            }
        }
        (self.pos, push, motion, pushes > 0, wedged, hit)
    }
}
