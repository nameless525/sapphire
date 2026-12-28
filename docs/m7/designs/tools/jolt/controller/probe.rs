// Temporary module in sapphire_physics. Compare exact events, not hashes.
use crate::compat::One;
use crate::narrow::{Contact, Sweep};
use crate::shape::Convex;
use crate::world::{StaticEntry, StaticGeometry};
use crate::{BodyId, HitTarget, MoveOutcome, Penetration};
use glam::Vec3;
use parry3d::math::Pose;
use std::cell::RefCell;

type V = [u32; 3];
type Surface = (V, V, u32, bool);
type Depth = (V, V, u32);
fn bits(v: Vec3) -> V {
    v.to_array().map(f32::to_bits)
}
fn hit(s: Sweep) -> Surface {
    (
        bits(s.normal),
        bits(s.point),
        s.distance.to_bits(),
        s.overlapping,
    )
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Start(V, [u32; 4], V, u32, bool),
    Cast(HitTarget, u32, Option<Surface>),
    Winner(Option<(HitTarget, Surface)>),
    At(V, [u32; 4]),
    Consider(HitTarget, Option<Depth>),
    Deepest(Option<(HitTarget, Depth)>),
    Move(BodyId, V, V, V, V, bool, bool, usize),
    Stop(HitTarget, Surface),
}

// One immutable pure function. Its output contains no IDs or filter decisions.
// Array comparison keeps the sign bit on zero, also for the pose rotations.
type Key = [u32; 24];
type Cache = [Option<(Key, Option<Sweep>)>; 64];
pub const CACHE_BYTES: usize = size_of::<Cache>();
fn key(p: One, d: Vec3, bound: f32, mover: bool) -> Key {
    let mut k = [0u32; 24];
    k[0..3].copy_from_slice(&bits(p.center));
    k[3..7].copy_from_slice(&p.rotation.to_array().map(f32::to_bits));
    k[7..10].copy_from_slice(&bits(p.half));
    k[10..13].copy_from_slice(&bits(p.pos));
    k[13..17].copy_from_slice(&p.orientation.to_array().map(f32::to_bits));
    k[17..20].copy_from_slice(&bits(d));
    k[20..].copy_from_slice(&[p.h.to_bits(), p.r.to_bits(), bound.to_bits(), mover as u32]);
    k
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Counts {
    pub sweeps: u64,
    pub multi: u64,
    pub body_wins: u64,
    pub casts: u64,
    pub hits: u64,
    pub reused: u64,
    pub reused_hits: u64,
    pub contacts: u64,
    pub positive: u64,
    pub moves: u64,
    pub unresolved: u64,
}

struct Trace {
    expected: Vec<Event>,
    cursor: usize,
    candidate: bool,
    cache: Cache,
    count: Counts,
    visits: usize,
}
impl Trace {
    fn fresh() -> Self {
        Self {
            expected: Vec::with_capacity(8192),
            cursor: 0,
            candidate: false,
            cache: [None; 64],
            count: Counts::default(),
            visits: 0,
        }
    }
    fn event(&mut self, e: Event) {
        if self.candidate {
            assert_eq!(
                self.expected.get(self.cursor),
                Some(&e),
                "event {}",
                self.cursor
            );
            self.cursor += 1;
        } else {
            assert!(
                self.expected.len() < self.expected.capacity(),
                "trace overflow"
            );
            self.expected.push(e);
        }
    }
}
thread_local! {
    static TRACE: RefCell<Trace> = RefCell::new(Trace::fresh());
}

pub fn reset() {
    TRACE.with_borrow_mut(|t| *t = Trace::fresh());
}
pub fn begin(candidate: bool) {
    TRACE.with_borrow_mut(|t| {
        if !candidate {
            t.expected.clear();
            t.cursor = 0;
        }
        t.candidate = candidate;
    });
}
pub fn finish() {
    TRACE.with_borrow(|t| assert!(t.candidate && t.cursor == t.expected.len(), "missing event"));
}
pub fn counts() -> Counts {
    TRACE.with_borrow(|t| t.count)
}
pub fn cold() {
    TRACE.with_borrow_mut(|t| {
        t.cache = [None; 64];
        t.count = Counts::default();
    });
}

fn pair(entry: &StaticEntry, mover: &Convex, at: &Pose) -> Option<One> {
    let (StaticGeometry::Convex(Convex::Box(b)), Convex::Capsule(c)) = (&entry.geometry, mover)
    else {
        return None;
    };
    Some(One {
        center: entry.pose.translation,
        rotation: entry.pose.rotation,
        half: b.half_extents,
        pos: at.translation,
        orientation: at.rotation,
        h: c.segment.b.y,
        r: c.radius,
    })
}

pub(crate) fn start(at: &Pose, d: Vec3, range: f32, mover: bool) {
    TRACE.with_borrow_mut(|t| {
        t.visits = 0;
        t.event(Event::Start(
            bits(at.translation),
            at.rotation.to_array().map(f32::to_bits),
            bits(d),
            range.to_bits(),
            mover,
        ));
    });
}

pub(crate) fn sweep(
    entry: &StaticEntry,
    shape: &Convex,
    at: &Pose,
    d: Vec3,
    bound: f32,
    mover: bool,
    stock: impl FnOnce() -> Option<Sweep>,
) -> Option<Sweep> {
    let result = TRACE.with_borrow_mut(|t| {
        if !t.candidate {
            return stock();
        }
        let Some(p) = pair(entry, shape, at) else {
            return stock();
        };
        t.count.casts += 1;
        let k = key(p, d, bound, mover);
        let hash = k
            .iter()
            .fold(0_u32, |v, word| (v ^ word).wrapping_mul(0x9e3779b1));
        let slot = &mut t.cache[(hash >> 26) as usize];
        let s = if let Some((stored, value)) = *slot
            && stored == k
        {
            t.count.reused += 1;
            t.count.reused_hits += u64::from(value.is_some());
            value
        } else {
            let s =
                p.admitted_sweep(d, bound, mover)
                    .map(|(normal, point, distance, overlapping)| Sweep {
                        normal,
                        point,
                        distance,
                        overlapping,
                    });
            *slot = Some((k, s));
            s
        };
        t.count.hits += u64::from(s.is_some());
        s
    });
    visit(HitTarget::Static(entry.id), bound, result)
}

pub(crate) fn visit(id: HitTarget, bound: f32, s: Option<Sweep>) -> Option<Sweep> {
    TRACE.with_borrow_mut(|t| {
        t.visits += 1;
        t.event(Event::Cast(id, bound.to_bits(), s.map(hit)));
    });
    s
}
pub(crate) fn winner(best: Option<(HitTarget, Sweep)>) {
    TRACE.with_borrow_mut(|t| {
        if t.candidate {
            t.count.sweeps += 1;
            t.count.multi += u64::from(t.visits > 1);
            t.count.body_wins += u64::from(matches!(best, Some((HitTarget::Body(_), _))));
        }
        t.event(Event::Winner(best.map(|(id, s)| (id, hit(s)))));
    });
}

pub(crate) fn depth(at: &Pose) {
    TRACE.with_borrow_mut(|t| {
        t.event(Event::At(
            bits(at.translation),
            at.rotation.to_array().map(f32::to_bits),
        ))
    });
}
pub(crate) fn contact(
    entry: &StaticEntry,
    mover: &Convex,
    at: &Pose,
    stock: impl FnOnce() -> Option<Contact>,
) -> Option<Contact> {
    TRACE.with_borrow_mut(|t| {
        if !t.candidate {
            return stock();
        }
        let Some(p) = pair(entry, mover, at) else {
            return stock();
        };
        t.count.contacts += 1;
        let result = p.contact();
        t.count.positive += u64::from(result.is_some());
        result.map(|(normal, point, depth)| Contact {
            normal,
            point,
            separation: -depth,
        })
    })
}
pub(crate) fn consider(id: HitTarget, contact: Option<Contact>) {
    let accepted = contact
        .filter(|c| c.separation < 0.)
        .map(|c| (bits(c.normal), bits(c.point), (-c.separation).to_bits()));
    TRACE.with_borrow_mut(|t| t.event(Event::Consider(id, accepted)));
}
pub(crate) fn deepest(p: Option<Penetration>) {
    TRACE.with_borrow_mut(|t| {
        t.event(Event::Deepest(p.map(|p| {
            (p.target, (bits(p.normal), bits(p.point), p.depth.to_bits()))
        })))
    });
}

pub(crate) fn moved(id: BodyId, m: &MoveOutcome) {
    TRACE.with_borrow_mut(|t| {
        if t.candidate {
            t.count.moves += 1;
            t.count.unresolved += u64::from(m.still_overlapping);
        }
        t.event(Event::Move(
            id,
            bits(m.position),
            bits(m.moved),
            bits(m.remaining),
            bits(m.overlap_push),
            m.started_overlapping(),
            m.still_overlapping,
            m.hits().len(),
        ));
        for h in m.hits() {
            t.event(Event::Stop(
                h.target,
                (
                    bits(h.normal),
                    bits(h.point),
                    h.fraction.to_bits(),
                    h.started_overlapping,
                ),
            ));
        }
    });
}
