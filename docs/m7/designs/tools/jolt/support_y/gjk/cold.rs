//! Measure-local cache of separately rounded mover endpoints.
use super::*;
use std::cell::Cell;

#[derive(Default)]
struct Slots {
    points: [Cell<Vec3>; 2],
    valid: Cell<u8>,
}

// The empty observer has no storage. Audit counters and traces stay outside Slots.
trait Observer {
    fn transformed(&self) {}
    fn support(&self, _d: Vec3, _endpoint: Vec3, _point: Vec3) {}
}
impl Observer for () {}

struct Memo<'a, O> {
    inner: Mover<'a, true>,
    slots: Slots,
    observer: O,
}

impl<'a, O> Memo<'a, O> {
    // Only constructed for one immutable, validated Case at a time.
    fn new(c: &'a Case, observer: O) -> Self {
        Self {
            inner: Mover::new(c),
            slots: Slots::default(),
            observer,
        }
    }
}

impl<O: Observer> SupportMap for Memo<'_, O> {
    fn local_support_point(&self, d: Vec3) -> Vec3 {
        self.inner.local_support_point(d)
    }

    fn support_point(&self, pose: &Pose, d: Vec3) -> Vec3 {
        let m = &self.inner;
        let (index, endpoint) = if m.select_a(d) {
            (0, m.segment.a)
        } else {
            (1, m.segment.b)
        };
        let bit = 1 << index;
        let slot = &self.slots.points[index];
        let valid = self.slots.valid.get();
        let point = if valid & bit == 0 {
            let world = pose.translation + m.rotate(-m.v, endpoint);
            self.observer.transformed();
            slot.set(world);
            self.slots.valid.set(valid | bit);
            world
        } else {
            slot.get()
        };
        self.observer.support(d, endpoint, point);
        point
    }
}

#[inline(never)]
pub(super) fn memo_scan(input: &[Case], out: &mut [ResultBits]) {
    for (c, slot) in input.iter().zip(out) {
        *slot = measure(c, &c.target, &Memo::new(c, ()));
    }
}

#[derive(Default)]
struct Trace {
    transforms: Cell<usize>,
    points: RefCell<Vec<(Bits, Bits, Bits)>>,
}
impl Observer for &Trace {
    fn transformed(&self) {
        self.transforms.set(self.transforms.get() + 1);
    }
    fn support(&self, d: Vec3, endpoint: Vec3, point: Vec3) {
        self.points
            .borrow_mut()
            .push((bits(d), bits(endpoint), bits(point)));
    }
}

fn controls() {
    let tiny = Vec3::new(1., -f32::from_bits(1), 0.);
    for (h, dirs, want) in [
        (1., &[][..], ""),
        (1., &[tiny], "a"),
        (1., &[Vec3::Y, Vec3::Y, Vec3::X], "bbb"),
        (1., &[Vec3::Y, tiny], "ba"),
        (1., &[tiny, Vec3::Y, tiny, Vec3::X], "abab"),
        (0.001, &[tiny, -Vec3::Y, tiny], "bab"),
    ] {
        let c = Case {
            target: Capsule::new_y(1., 0.).segment,
            mover: Capsule::new_y(h, 0.).segment,
            pose: Pose::IDENTITY,
            reach: 1.,
            start: Vec3::X,
        };
        let trace = Trace::default();
        let memo = Memo::new(&c, &trace);
        let product = h * memo.inner.local_y(black_box(tiny));
        assert_eq!(
            product.to_bits(),
            if h == 1. { 0x80000001 } else { 0x80000000 }
        );
        assert_eq!(dirs.len(), want.len());
        for (&d, key) in dirs.iter().zip(want.bytes()) {
            let point = memo.support_point(&c.pose, black_box(d));
            let endpoint = if key == b'a' { c.mover.a } else { c.mover.b };
            assert_eq!(
                bits(point),
                bits(Vec3::ZERO + split(c.pose.rotation, endpoint))
            );
            assert_eq!(
                bits(point),
                bits(Mover::<false>::new(&c).support_point(&c.pose, d))
            );
        }
        let n = trace.transforms.get();
        assert_eq!(trace.points.borrow().len(), want.len());
        assert_eq!(
            n,
            usize::from(want.contains('a')) + usize::from(want.contains('b'))
        );
        println!(
            "control h={h} calls={} sequence={want} transforms={n}",
            dirs.len()
        );
    }
}

pub(super) fn prove(input: &[Case], expected: &[ResultBits]) {
    controls();
    let mut groups = BTreeMap::new();
    let mut oracle = RefCell::new(Vec::new());
    let mut trace = Trace::default();
    let mut digest = Sha256::new();
    let (mut calls, mut transforms, mut stock_diffs) = (0, 0, 0);
    for (i, (c, &want)) in input.iter().zip(expected).enumerate() {
        oracle.get_mut().clear();
        trace.points.get_mut().clear();
        trace.transforms.set(0);
        let full = Audit {
            inner: Mover::<false>::new(c),
            steps: &oracle,
        };
        assert_eq!(measure(c, &c.target, &full), want);
        let got = measure(c, &c.target, &Memo::new(c, &trace));
        assert_eq!(got, want, "audited row {i}");
        assert_eq!(
            measure(c, &c.target, &Memo::new(c, ())),
            want,
            "plain row {i}"
        );
        let steps = oracle.get_mut();
        assert_eq!(steps.len(), trace.points.get_mut().len());
        let mut keys = String::new();
        for (step, &actual) in steps.iter().zip(trace.points.get_mut().iter()) {
            assert_eq!(
                (step.direction, step.endpoint, step.point),
                actual,
                "row {i}"
            );
            keys.push(if step.endpoint == bits(c.mover.a) {
                'a'
            } else {
                'b'
            });
        }
        let n = trace.transforms.get();
        assert_eq!(
            n,
            usize::from(keys.contains('a')) + usize::from(keys.contains('b'))
        );
        *groups.entry((keys, n)).or_insert(0usize) += 1;
        calls += steps.len();
        transforms += n;
        digest.update(format!("{steps:?} {got:?}\n"));
        let stock = measure(c, &c.target, &c.mover);
        if got != stock {
            assert!(matches!(
                (got, stock),
                (ResultBits::Closest(..), ResultBits::Closest(..))
            ));
            println!("stock_diff row={i} split={got:?} stock={stock:?}");
            stock_diffs += 1;
        }
    }
    assert_eq!((calls, stock_diffs), (165_471, 9));
    for ((keys, n), rows) in groups {
        println!("sequence={keys} transforms={n} rows={rows}");
    }
    println!(
        "rows={} supports={calls} transforms={transforms} hits={} payload_bytes={} mask_bytes={} slots_bytes={} mover_bytes={} memo_bytes={} stock_diffs={stock_diffs} sha256={}",
        input.len(),
        calls - transforms,
        size_of::<[Vec3; 2]>(),
        size_of::<Cell<u8>>(),
        size_of::<Slots>(),
        size_of::<Mover<true>>(),
        size_of::<Memo<()>>(),
        digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
}
