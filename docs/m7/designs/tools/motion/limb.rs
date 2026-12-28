//! Exact reachable interval for a positive-length, single-axis two-link
//! chain. Inputs are actor-local, in meters. No world coordinates in Q12.

use super::{
    det_round_rne_fast_i32, det_rsqrt_f32, det_sqrt_f64, pack_vec3_q12, solve_two_bone_pole_safe,
    unpack_vec3_q12, v3_add, v3_dot, v3_sub, CompactFootLock16, Quat, Smallest3Quat6,
};

/// Keep the original root and target here. Separately rounding them to
/// Q12 before the solve can move a knee by a centimeter at extension.
pub(super) type Goal = [[f32; 3]; 2];
pub(super) type Rotations = (Smallest3Quat6, u16);

pub(super) struct Triangle {
    pub direction: [f32; 3],
    pub reach: f32,
    pub cos_upper: f32,
    pub sin_upper: f32,
    pub cos_half: f32,
    pub sin_half: f32,
}

/// Joint angle theta goes from 0 (straight) to pi (folded).
/// 4ab sin²(theta/2) = (a+b)² - d²
/// 4ab cos²(theta/2) = d² - (a-b)²
/// Both radicands are distances to *squared* reach boundaries. Widen
/// first to keep the residual at the final few representable distances.
#[inline]
pub(super) fn triangle(offset: [f32; 3], a: f32, b: f32) -> Triangle {
    let (a, b) = (f64::from(a), f64::from(b));
    let (sum, diff) = (a + b, a - b);
    let [x, y, z] = offset.map(f64::from);
    let raw2 = x * x + y * y + z * z;
    let raw = det_sqrt_f64(raw2);
    let direction = if raw > 0.0 {
        [x, y, z].map(|v| (v / raw) as f32)
    } else {
        [0.0, -1.0, 0.0]
    };
    let d2 = raw2.clamp(diff * diff, sum * sum);
    let d = raw.clamp(diff.abs(), sum);
    let inv = 0.25 / (a * b);
    let sin_half = det_sqrt_f64((sum * sum - d2) * inv);
    let cos_half = det_sqrt_f64((d2 - diff * diff) * inv);
    // At an equal-length fold the aim is free. Pick the continuous
    // limit for this direction, pointing the upper link at the pole.
    let (cos_upper, sin_upper) = if d == 0.0 {
        (0.0, 1.0)
    } else {
        (
            (d2 + sum * diff) / (2.0 * a * d),
            (2.0 * b * sin_half * cos_half) / d,
        )
    };
    Triangle {
        direction,
        reach: d as f32,
        cos_upper: cos_upper as f32,
        sin_upper: sin_upper as f32,
        cos_half: cos_half as f32,
        sin_half: sin_half as f32,
    }
}

/// One unsigned code for a known positive local X hinge. Both endpoints
/// are exact. With p=s/(s+c), the half-angle derivative is
/// 1/((1-p)^2+p^2) <= 2. Nearest quantization adds <= 2/65535 radians
/// to the joint turn in real arithmetic. A general joint needs a full quat.
#[inline]
fn pack_hinge(q: Quat) -> u16 {
    det_round_rne_fast_i32(65535.0 * (q.x / (q.x + q.w))) as u16
}

#[inline]
pub(super) fn unpack_hinge(code: u16) -> Quat {
    let x = f32::from(code);
    let w = f32::from(u16::MAX - code);
    let scale = det_rsqrt_f32(x * x + w * w);
    Quat {
        x: x * scale,
        y: 0.0,
        z: 0.0,
        w: w * scale,
    }
}

/// Octahedral encoding of a unit pole ray. (-32768, -32768) means
/// missing hint. Normalization is done at cook, before quantization.
pub(super) fn pack_pole(ray: [f32; 3]) -> [i16; 2] {
    let norm = ray[0].abs() + ray[1].abs() + ray[2].abs();
    if norm == 0.0 {
        return [i16::MIN; 2];
    }
    let x = ray[0] / norm;
    let y = ray[1] / norm;
    let xy = if ray[2] >= 0.0 {
        [x, y]
    } else {
        [(1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y)]
    };
    xy.map(|v| det_round_rne_fast_i32(v * 32767.0) as i16)
}

#[inline]
fn unpack_pole(code: [i16; 2]) -> [f32; 3] {
    if code == [i16::MIN; 2] {
        return [0.0; 3];
    }
    let [x, y] = code.map(|a| f32::from(a) * (1.0 / 32767.0));
    let z = 1.0 - x.abs() - y.abs();
    let t = (-z).max(0.0);
    // No need for a second normalization. pole_bend uses only direction.
    [x - t.copysign(x), y - t.copysign(y), z]
}

pub(super) struct Candidate {
    pub ef: [i16; 3],
    pub q: Rotations,
    pub bend: [i16; 3],
    pub lock: Option<CompactFootLock16>,
}

/// A failed fit cannot overwrite a previous pin or knee. Both the
/// independent packed effector and FK reconstructed from emitted joints
/// must agree on a hard contact before its owner can commit the result.
#[inline]
pub(super) fn fit(
    [root, target]: Goal,
    pole: [i16; 2],
    prev_bend: [i16; 3],
    mut lock: Option<CompactFootLock16>,
    a: f32,
    b: f32,
) -> Option<Candidate> {
    if !(a > 0.0 && b > 0.0 && a.is_finite() && b.is_finite())
        || !root
            .iter()
            .chain(&target)
            .all(|x| x.is_finite() && x.abs() < 8.0)
        || lock.is_some_and(|fl| {
            fl.lock_weight_q15 < 0
                || (fl.flags & 1 != 0 && !fl.anchor.iter().all(|x| x.is_finite() && x.abs() < 8.0))
        })
    {
        return None;
    }
    let mut bend = prev_bend.map(|v| f32::from(v) * (1.0 / 32767.0));
    let (ef, q0, q1) = solve_two_bone_pole_safe(
        root,
        target,
        v3_add(root, unpack_pole(pole)),
        &mut bend,
        lock.as_mut(),
        a,
        b,
    );
    if !(0.99999..=1.00001).contains(&q1.dot(q1))
        || ef
            .iter()
            .any(|x| !x.is_finite() || x.abs() > 32767.0 / 4096.0)
    {
        return None;
    }
    let result = Candidate {
        ef: pack_vec3_q12(ef),
        q: (Smallest3Quat6::pack(q0), pack_hinge(q1)),
        bend: bend.map(|v| det_round_rne_fast_i32(v.clamp(-1.0, 1.0) * 32767.0) as i16),
        lock,
    };
    if let Some(fl) = lock.filter(|fl| fl.flags & 1 != 0) {
        let base = result.q.0.unpack();
        let tip = base.mul(unpack_hinge(result.q.1));
        let knee = v3_add(root, base.rotate_vec3([0.0, -a, 0.0]));
        let fk = v3_add(knee, tip.rotate_vec3([0.0, -b, 0.0]));
        let close = |p, q| {
            let d = v3_sub(p, q);
            v3_dot(d, d) < 0.0005 * 0.0005
        };
        let packed = unpack_vec3_q12(result.ef);
        if !close(fk, fl.anchor) || !close(packed, fl.anchor) || !close(fk, packed) {
            return None;
        }
    }
    Some(result)
}

// The fixture's spine is an unconstrained equal-link chain. Its previous
// initializer places two straight links followed by three straight links
// at an already feasible solution. Both passes of FABRIK fix this chain
// in real arithmetic, so propagate the two nonidentity rotations once.
// This reduction is ineligible for intermediate targets or joint limits.
#[inline]
pub(super) fn spine(target: [f32; 3], length: f32) -> Option<[Smallest3Quat6; 5]> {
    use super::{gram_schmidt_ortho_pole, v3_cross, v3_norm, v3_scale};
    let (a, b) = (2.0 * length, 3.0 * length);
    let d2 = v3_dot(target, target);
    if !(length > 0.0 && (b - a) * (b - a) <= d2 && d2 <= (a + b) * (a + b)) {
        return None;
    }
    let tri = triangle(target, a, b);
    let hint = [0.0, 0.0, 1.0];
    let bend = gram_schmidt_ortho_pole(tri.direction, hint, hint);
    let upper = v3_add(
        v3_scale(tri.direction, tri.cos_upper),
        v3_scale(bend, tri.sin_upper),
    );
    if upper[1] < -0.999_999 {
        return None;
    }
    let q0 = Quat::from_to_unit([0.0, 1.0, 0.0], upper);
    let world_axis = v3_norm(v3_cross(bend, tri.direction));
    let [x, y, z] = v3_scale(q0.conj().rotate_vec3(world_axis), tri.sin_half);
    let q2 = Quat {
        x,
        y,
        z,
        w: tri.cos_half,
    };
    let mut rotations = [Smallest3Quat6::pack(Quat::IDENTITY); 5];
    rotations[0] = Smallest3Quat6::pack(q0);
    rotations[2] = Smallest3Quat6::pack(q2);
    Some(rotations)
}

#[cfg(test)]
fn fabrik_four(tgt: [f32; 3], spine_len: f32) -> [Smallest3Quat6; 5] {
    use super::{det_sqrt_fast_f32, gram_schmidt_ortho_pole, v3_len, v3_norm, v3_scale};
    const SPINE_BONES: usize = 5;
    const V2_SPINE_SWEEPS: usize = 4;
    let mut packed = [Smallest3Quat6::default(); 5];
    let l_a = 2.0 * spine_len;
    let l_b = 3.0 * spine_len;
    let to_t_len = v3_len(tgt).clamp((l_b - l_a).abs() + 0.01, (l_a + l_b) * 0.999);
    let dir = v3_norm(tgt);
    let cos_k =
        ((l_a * l_a + to_t_len * to_t_len - l_b * l_b) / (2.0 * l_a * to_t_len)).clamp(-1.0, 1.0);
    let sin_k = det_sqrt_fast_f32((1.0 - cos_k * cos_k).max(0.0));
    let bend = gram_schmidt_ortho_pole(dir, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
    let mid_pt = v3_add(v3_scale(dir, l_a * cos_k), v3_scale(bend, l_a * sin_k));
    let mut p = [[0.0f32; 3]; SPINE_BONES + 1];
    p[0] = [0.0, 0.0, 0.0];
    let step1 = v3_scale(mid_pt, 0.5);
    p[1] = step1;
    p[2] = mid_pt;
    let step2 = v3_scale(v3_sub(tgt, mid_pt), 1.0 / 3.0);
    p[3] = v3_add(mid_pt, step2);
    p[4] = v3_add(p[3], step2);
    p[5] = tgt;
    for _ in 0..V2_SPINE_SWEEPS {
        p[SPINE_BONES] = tgt;
        for b in (0..SPINE_BONES).rev() {
            let dir = v3_norm(v3_sub(p[b], p[b + 1]));
            p[b] = v3_add(p[b + 1], v3_scale(dir, spine_len));
        }
        p[0] = [0.0, 0.0, 0.0];
        for b in 0..SPINE_BONES {
            let dir = v3_norm(v3_sub(p[b + 1], p[b]));
            p[b + 1] = v3_add(p[b], v3_scale(dir, spine_len));
        }
    }
    let mut wq = Quat::IDENTITY;
    for b in 0..SPINE_BONES {
        let seg_world = v3_norm(v3_sub(p[b + 1], p[b]));
        let seg_local = wq.conj().rotate_vec3(seg_world);
        let dq = Quat::from_to_unit([0.0, 1.0, 0.0], seg_local);
        packed[b] = Smallest3Quat6::pack(dq);
        wq = wq.mul(dq);
    }

    packed
}

#[cfg(test)]
mod tests {
    use super::super::{v3_cross, v3_len, v3_norm, v3_scale, Rng};
    use super::*;

    fn decode(result: &Candidate, root: [f32; 3], a: f32, b: f32) -> ([f32; 3], [f32; 3]) {
        let q = result.q.0.unpack();
        let h = unpack_hinge(result.q.1);
        let mid = v3_add(root, q.rotate_vec3([0.0, -a, 0.0]));
        let tip = v3_add(mid, q.mul(h).rotate_vec3([0.0, -b, 0.0]));
        (mid, tip)
    }

    fn pin(anchor: [f32; 3]) -> CompactFootLock16 {
        CompactFootLock16 {
            anchor,
            flags: 1,
            lock_weight_q15: 32767,
        }
    }

    #[test]
    fn every_hinge_code_round_trips_in_order_and_includes_both_limits() {
        assert_eq!(unpack_hinge(0).w, 1.0);
        assert_eq!(unpack_hinge(65535).x, 1.0);
        let mut prev = -1.0;
        for code in 0..=65535u16 {
            let q = unpack_hinge(code);
            assert_eq!(pack_hinge(q), code);
            assert!((q.dot(q) - 1.0).abs() < 3e-7);
            let t = q.x / (q.x + q.w);
            assert!(t > prev);
            prev = t;
        }
    }

    #[test]
    fn exact_fold_full_extension_and_neighbors_have_consistent_fk() {
        let pole = pack_pole([0.0, 0.0, 1.0]);
        for (a, b) in [
            (0.5f32, 0.5f32),
            (0.42, 0.40),
            (0.40, 0.42),
            (0.625, 0.5),
            (0.3, 0.55),
        ] {
            let (lo, hi) = ((a - b).abs(), a + b);
            for d in [
                0.0,
                1e-9,
                lo,
                lo + 1e-6,
                (hi + lo) * 0.5,
                f32::from_bits(hi.to_bits() - 1),
                hi,
                hi + 1.0,
            ] {
                let target = [0.0, -d, 0.0];
                let got = fit([[0.0; 3], target], pole, [0; 3], None, a, b).unwrap();
                let (mid, tip) = decode(&got, [0.0; 3], a, b);
                let requested = [0.0, -d.clamp(lo, hi), 0.0];
                assert!(
                    v3_len(v3_sub(tip, requested)) < 0.0002,
                    "{a} {b} {d}: {tip:?}"
                );
                assert!((v3_len(mid) - a).abs() < 1e-6);
                assert!((v3_len(v3_sub(tip, mid)) - b).abs() < 1e-6);
                if d >= lo && d <= hi {
                    assert!(
                        fit([[0.0; 3], target], pole, [0; 3], Some(pin(target)), a, b).is_some()
                    );
                }
            }
        }
        // A Q12 tie would round this goal up to a straight leg. Its
        // actual knee is about 7.8 mm in front of the leg axis.
        let d = 1.0 - 1.0 / 8192.0;
        let target = [0.0, -d, 0.0];
        assert_eq!(unpack_vec3_q12(pack_vec3_q12(target))[1], -1.0);
        let q = fit([[0.0; 3], target], pole, [0; 3], None, 0.5, 0.5).unwrap();
        let (mid, _) = decode(&q, [0.0; 3], 0.5, 0.5);
        assert!((0.0077..0.0079).contains(&mid[2]));
    }

    #[test]
    fn failed_contact_returns_no_candidate_even_on_partial_or_clipped_targets() {
        let anchor = [0.0, -0.6, 0.0];
        let target = [0.003, -0.6, 0.0];
        let pole = pack_pole([0.0, 0.0, 1.0]);
        let mut lock = pin(anchor);
        let run = |fl| fit([[0.0; 3], target], pole, [0; 3], Some(fl), 0.5, 0.5);
        assert!(run(lock).is_some());
        lock.lock_weight_q15 = 16384;
        assert!(run(lock).is_none());
        assert_eq!(lock.anchor, anchor);
        lock.lock_weight_q15 = -1;
        assert!(run(lock).is_none());
        for d in [1.001, f32::NAN, f32::INFINITY] {
            assert!(run(pin([0.0, -d, 0.0])).is_none());
        }
        assert!(fit([[50_000.0, 0.0, 0.0], target], pole, [0; 3], None, 0.5, 0.5).is_none());
        for bad in [-1.0, 0.0, f32::NAN, f32::INFINITY] {
            assert!(fit([[0.0; 3], target], pole, [0; 3], None, bad, 0.5).is_none());
        }
    }

    #[test]
    fn a_moving_hip_and_crossing_pole_keep_the_decoded_foot_at_the_first_pin() {
        let anchor = [0.1, 0.0, -0.04];
        let mut bend = [0; 3];
        let mut previous = None;
        for t in 0..640 {
            let d = 1.0 - (t % 64) as f32 * 0.00005;
            let root = [anchor[0], d, anchor[2]];
            let target = [0.12, 0.0, -0.04];
            let pole = pack_pole([0.0, -1.0, if t % 64 < 32 { 0.5 } else { -0.5 }]);
            let result = fit([root, target], pole, bend, Some(pin(anchor)), 0.5, 0.5).unwrap();
            let (_, fk) = decode(&result, root, 0.5, 0.5);
            let axis = result.q.0.unpack().rotate_vec3([1.0, 0.0, 0.0]);
            if let Some(prior) = previous {
                assert!(v3_dot(axis, prior) >= 0.91354546, "exceeds 24 degrees");
            }
            previous = Some(axis);
            assert!(v3_len(v3_sub(fk, anchor)) < 0.0005);
            bend = result.bend;
        }
    }

    #[test]
    fn oblique_and_almost_axial_hints_cannot_inject_parallel_bend() {
        let dir = v3_norm([0.2, 0.4, 0.7]);
        let side = v3_norm(v3_cross(dir, [1.0, 0.0, 0.0]));
        for hint in [side, v3_scale(side, -1.0)] {
            for amp in [0.0, 0.000099, 0.000101, 0.003, 0.5] {
                let pole = v3_add(dir, v3_scale(hint, amp));
                let bend = super::super::pole_bend(dir, pole, dir);
                assert!(v3_dot(bend, dir).abs() < 1e-6);
                assert!((v3_len(bend) - 1.0).abs() < 1e-6);
            }
        }
        let mut rng = Rng::new(101);
        for _ in 0..5000 {
            let ray = std::array::from_fn(|_| rng.f32_range(-1.0, 1.0));
            assert!(v3_len(v3_sub(v3_norm(ray), v3_norm(unpack_pole(pack_pole(ray))))) < 0.0001);
        }
        assert_eq!(unpack_pole(pack_pole([0.0; 3])), [0.0; 3]);
    }

    #[test]
    fn analytic_spine_preserves_all_five_decoded_joints_of_the_four_sweep_control() {
        let fk = |q: [Smallest3Quat6; 5]| {
            let mut pos = [0.0; 3];
            let mut rot = Quat::IDENTITY;
            q.map(|joint| {
                rot = rot.mul(joint.unpack());
                pos = v3_add(pos, rot.rotate_vec3([0.0, 0.14, 0.0]));
                pos
            })
        };
        let mut rng = Rng::new(0xaabbccdd);
        for _ in 0..2048 {
            let target = [
                rng.f32_range(-0.18, 0.18),
                rng.f32_range(0.45, 0.56),
                rng.f32_range(-0.18, 0.18),
            ];
            let target = unpack_vec3_q12(pack_vec3_q12(target));
            let before = fk(fabrik_four(target, 0.14));
            let after = fk(spine(target, 0.14).unwrap());
            for j in 0..5 {
                assert!(v3_len(v3_sub(before[j], after[j])) < 0.00025);
            }
            assert!(v3_len(v3_sub(target, after[4])) < 0.00025);
        }
        for target in [[0.0; 3], [0.0, 1.0, 0.0], [0.0, f32::NAN, 0.0]] {
            assert!(spine(target, 0.14).is_none());
        }
    }
}
