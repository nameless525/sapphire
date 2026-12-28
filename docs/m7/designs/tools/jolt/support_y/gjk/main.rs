//! Replay the segment–segment calls at narrow::measure's GJK boundary.
mod cold;
mod timing;
use glam::{Quat, Vec3};
use parry3d::{
    math::Pose,
    query::gjk::{self, CsoPoint, GJKResult, VoronoiSimplex},
    shape::{Capsule, Segment, SupportMap},
};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap, hint::black_box, time::Instant};

#[derive(Clone)]
struct Case {
    target: Segment,
    mover: Segment,
    pose: Pose,
    reach: f32,
    start: Vec3,
}

fn load(path: &str) -> Vec<Case> {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len(), 56_169 * 52);
    assert_eq!(
        Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        "8bc78e4a4f8439f782c321c591180c9577011f2056e58aa0cfa7688854a8f504",
        "unexpected replay inputs"
    );
    data.as_chunks::<52>()
        .0
        .iter()
        .map(|row| {
            let words: &[[u8; 4]; 13] = row.as_chunks::<4>().0.try_into().unwrap();
            let values = words.map(f32::from_le_bytes);
            assert!(values.iter().all(|v| v.is_finite()));
            let [a, b, x, y, z, qx, qy, qz, qw, reach, dx, dy, dz] = values;
            assert!(a > 0. && b > 0.);
            Case {
                target: Capsule::new_y(a, 0.).segment,
                mover: Capsule::new_y(b, 0.).segment,
                pose: Pose::from_parts(Vec3::new(x, y, z), Quat::from_xyzw(qx, qy, qz, qw)),
                reach,
                start: Vec3::new(dx, dy, dz),
            }
        })
        .collect()
}

#[inline]
fn dot(a: Vec3, b: Vec3) -> f32 {
    (a.x * b.x + a.y * b.y) + a.z * b.z
}

// Both arms pay for the same cache once per measure. The conjugate shares
// the forward scale and twice_w. Only the vector part changes sign.
struct Mover<'a, const Y: bool> {
    segment: &'a Segment,
    v: Vec3,
    scale: f32,
    twice_w: f32,
}

impl<'a, const Y: bool> Mover<'a, Y> {
    fn new(c: &'a Case) -> Self {
        let q = c.pose.rotation.inverse();
        let v = Vec3::new(q.x, q.y, q.z);
        Self {
            segment: &c.mover,
            v,
            scale: q.w * q.w - dot(v, v),
            twice_w: q.w * 2.,
        }
    }

    #[inline]
    fn rotate(&self, v: Vec3, d: Vec3) -> Vec3 {
        (d * self.scale + v * (dot(d, v) * 2.)) + v.cross(d) * self.twice_w
    }

    #[inline]
    fn local_y(&self, d: Vec3) -> f32 {
        let v = self.v;
        (d.y * self.scale + v.y * (dot(d, v) * 2.)) + (v.z * d.x - v.x * d.z) * self.twice_w
    }

    #[inline]
    fn select_a(&self, d: Vec3) -> bool {
        self.segment.b.y * self.local_y(d) < 0.
    }

    #[inline]
    fn endpoint(&self, d: Vec3) -> Vec3 {
        if Y {
            // Compare the rounded product, keeping the original signed zeros.
            if self.select_a(d) {
                self.segment.a
            } else {
                self.segment.b
            }
        } else {
            self.segment.local_support_point(self.rotate(self.v, d))
        }
    }
}

impl<const Y: bool> SupportMap for Mover<'_, Y> {
    fn local_support_point(&self, d: Vec3) -> Vec3 {
        self.segment.local_support_point(d)
    }
    fn support_point(&self, pose: &Pose, d: Vec3) -> Vec3 {
        pose.translation + self.rotate(-self.v, self.endpoint(d))
    }
}

type Bits = [u32; 3];
fn bits(v: Vec3) -> Bits {
    v.to_array().map(f32::to_bits)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResultBits {
    Inside,
    Far(Bits),
    Proximity(Bits),
    Closest(Bits, Bits, Bits, u32),
}

// Keep the dynamic boundary and single GJK implementation for both arms.
#[inline(never)]
fn measure(c: &Case, target: &dyn SupportMap, mover: &dyn SupportMap) -> ResultBits {
    let mut simplex = VoronoiSimplex::new();
    simplex.reset(CsoPoint::from_shapes(&c.pose, target, mover, c.start));
    match gjk::closest_points(&c.pose, target, mover, c.reach, true, &mut simplex) {
        GJKResult::Intersection => ResultBits::Inside,
        GJKResult::NoIntersection(d) => ResultBits::Far(bits(d)),
        GJKResult::Proximity(d) => ResultBits::Proximity(bits(d)),
        GJKResult::ClosestPoints(a, b, n) => {
            ResultBits::Closest(bits(a), bits(b), bits(n), (b - a).dot(n).to_bits())
        }
    }
}

// Untimed only. Record every mover direction, chosen endpoint and transformed
// support, even if GJK discards that point before returning its witnesses.
#[derive(Debug, PartialEq, Eq)]
struct Step {
    direction: Bits,
    endpoint: Bits,
    point: Bits,
    tie: bool,
}

// Independent uncached transform from glam/support.rs, used only for validation.
fn split(q: Quat, d: Vec3) -> Vec3 {
    let v = Vec3::new(q.x, q.y, q.z);
    d * (q.w * q.w - v.length_squared()) + v * (d.dot(v) * 2.) + v.cross(d) * (q.w * 2.)
}

struct Audit<'a, const Y: bool> {
    inner: Mover<'a, Y>,
    steps: &'a RefCell<Vec<Step>>,
}

impl<const Y: bool> SupportMap for Audit<'_, Y> {
    fn local_support_point(&self, d: Vec3) -> Vec3 {
        self.inner.local_support_point(d)
    }
    fn support_point(&self, pose: &Pose, d: Vec3) -> Vec3 {
        let m = &self.inner;
        let local = split(pose.rotation.inverse(), d);
        assert!(local.is_finite());
        assert_eq!(local.y.to_bits(), m.local_y(d).to_bits());
        let chosen = m.segment.local_support_point(local);
        assert_eq!(bits(chosen), bits(m.endpoint(d)));
        let world = m.support_point(pose, d);
        assert!(world.is_finite());
        assert_eq!(
            bits(world),
            bits(pose.translation + split(pose.rotation, chosen))
        );
        self.steps.borrow_mut().push(Step {
            direction: bits(d),
            endpoint: bits(chosen),
            point: bits(world),
            tie: m.segment.b.y * local.y == 0.,
        });
        world
    }
}

fn check(input: &[Case]) -> Vec<ResultBits> {
    let mut full = RefCell::new(Vec::new());
    let mut axis = RefCell::new(Vec::new());
    let mut lengths = BTreeMap::new();
    let mut ties = 0;
    let mut counts = [0; 4];
    let mut native_diffs = 0;
    let mut changed = [0usize; 4];
    let mut expected = Vec::with_capacity(input.len());
    for (i, c) in input.iter().enumerate() {
        full.get_mut().clear();
        axis.get_mut().clear();
        let a = measure(
            c,
            &c.target,
            &Audit {
                inner: Mover::<false>::new(c),
                steps: &full,
            },
        );
        let b = measure(
            c,
            &c.target,
            &Audit {
                inner: Mover::<true>::new(c),
                steps: &axis,
            },
        );
        assert_eq!(a, b, "GJK row {i}");
        assert_eq!(full.get_mut(), axis.get_mut(), "support trace row {i}");
        ties += full.get_mut().iter().filter(|step| step.tie).count();
        let native = measure(c, &c.target, &c.mover);
        if native != a {
            native_diffs += 1;
            if let (ResultBits::Closest(t, m, n, d), ResultBits::Closest(t2, m2, n2, d2)) =
                (native, a)
            {
                for (count, diff) in changed.iter_mut().zip([t != t2, m != m2, n != n2, d != d2]) {
                    *count += usize::from(diff);
                }
            }
        }
        *lengths.entry(full.get_mut().len()).or_insert(0usize) += 1;
        counts[match a {
            ResultBits::Inside => 0,
            ResultBits::Far(_) => 1,
            ResultBits::Proximity(_) => 2,
            ResultBits::Closest(..) => 3,
        }] += 1;
        expected.push(a);
    }
    let calls: usize = lengths.iter().map(|(k, v)| k * v).sum();
    assert_eq!(calls, 165_471);
    assert_eq!(counts, [9, 21_941, 0, 34_219]);
    println!(
        "rows={} inside={} far={} proximity={} closest={} mover_supports={calls} ties={ties} lengths={lengths:?} native_diffs={native_diffs} closest_diffs={changed:?}",
        input.len(),
        counts[0],
        counts[1],
        counts[2],
        counts[3]
    );
    expected
}

#[inline(never)]
fn scan<const Y: bool>(input: &[Case], out: &mut [ResultBits]) {
    for (c, slot) in input.iter().zip(out) {
        *slot = measure(c, &c.target, &Mover::<Y>::new(c));
    }
}

fn verify(output: &[ResultBits], expected: &[ResultBits]) {
    assert_eq!(output.len(), expected.len());
    for (i, (actual, want)) in output.iter().zip(expected).enumerate() {
        assert_eq!(actual, want, "GJK row {i}");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let input = load(
        &args
            .next()
            .expect("usage: gjk-support-y gjk.bin [--bench|--cold|--bench-cold]"),
    );
    let bench = args.next();
    assert!(
        matches!(
            bench.as_deref(),
            None | Some("--bench" | "--cold" | "--bench-cold")
        ) && args.next().is_none()
    );
    let expected = check(&input);
    if bench.as_deref() == Some("--cold") {
        return cold::prove(&input, &expected);
    }
    if bench.as_deref() == Some("--bench-cold") {
        return timing::run(&input, &expected);
    }
    let mut output = vec![ResultBits::Inside; input.len()];
    for scan in [scan::<false>, scan::<true>] {
        scan(black_box(&input), &mut output);
        verify(&output, &expected);
    }
    if bench.is_none() {
        return;
    }
    const REPS: usize = 8;
    let mut run = |y: bool| {
        let start = Instant::now();
        for _ in 0..REPS {
            if y {
                scan::<true>(black_box(&input), &mut output)
            } else {
                scan::<false>(black_box(&input), &mut output)
            }
            black_box(&output);
        }
        let elapsed = start.elapsed().as_nanos();
        verify(&output, &expected);
        elapsed
    };
    run(false);
    run(true);
    println!("pair,measures,full_ns,axis_ns");
    for i in 0..16 {
        let a = run(i % 2 == 1);
        let b = run(i % 2 == 0);
        let (full, axis) = if i % 2 == 0 { (a, b) } else { (b, a) };
        println!("{i},{},{full},{axis}", input.len() * REPS);
    }
}
