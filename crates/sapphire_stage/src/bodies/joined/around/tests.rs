//! Six shipped bodies, two by two, by walls and furniture that are looked for as in a frame.

use std::f32::consts::PI;
use std::sync::Arc;

use sapphire_body::{AnchorId, Body, Capsule, Offset, ProxyId, SegmentId};
use sapphire_contact::{ContactKind, GroupClock, Source};
use sapphire_core::alloc::{self, PER_THREAD_COUNTS};
use sapphire_ground::{GroundProp, PropNumber, Weight};
use sapphire_interaction::{Caps, Groups, Hold, HoldContact, HoldNews, Torn, Who, Work};
use sapphire_math::det::{cos, quat_from_axis_angle, sin};
use sapphire_physics::{ColliderId, Group as Layer, HeightField, PhysicsWorld, StaticCollider, StaticShape};

use super::super::seat_around;
use super::*;

#[path = "../../../../../../tools/sapphire_pipeline/tests/support/kept_bodies.rs"]
#[allow(dead_code, reason = "the file's other user writes them too")]
mod kept_bodies;
use kept_bodies::Pose as Posed;

const BODIES: &str = include_str!("../../../../../../tools/sapphire_pipeline/tests/contact_bodies.txt");
const TICK: u64 = GroupClock::SUBTICKS as u64;

/// A box of the scenery: its middle, its half size and how it's turned.
type Slab = (Vec3, Vec3, Quat);

/// The most that somebody may be in anything, in metres, past what their flesh gives.
const DEEP: f32 = 0.002;
const TICKS: usize = 120;

struct Someone {
    name: &'static str,
    body: Arc<Body>,
    clip: Posed,
    at: Frame,
    stands: [f32; 4],
    /// What's drawn of them, against their root.
    drawn: Posed,
}

struct Scene {
    groups: Groups,
    work: Work,
    who: Vec<Someone>,
    around: Around,
    ground: Ground,
    props: Vec<GroundProp>,
    /// Whether the group hears of what stands around it, and whether clips give nothing new any more.
    is_told: bool,
    is_still: bool,
    /// How often the hold was let go of or didn't come about.
    lost: usize,
    /// For how many frames nothing was posed.
    rests: usize,
}

fn boxed(id: u32, (middle, half, rotation): Slab) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: half }),
        pose: Pose::new(middle, rotation),
        memberships: Layer::World.mask(),
    }
}

fn level(middle: Vec3, half: Vec3) -> Slab {
    (middle, half, Quat::IDENTITY)
}

/// A wall so thick and 3 m high behind the first of two, whose face is so far behind their root.
fn behind(far: f32, thick: f32) -> Slab {
    level(Vec3::new(0.0, 1.5, -far - 0.5 * thick), Vec3::new(3.0, 1.5, 0.5 * thick))
}

/// The same along their side: the right one of the first, and the left one of the other.
fn beside(far: f32, thick: f32) -> Slab {
    level(Vec3::new(-far - 0.5 * thick, 1.5, 0.3), Vec3::new(0.5 * thick, 1.5, 3.0))
}

/// A counter or a rail so high and deep, half way between two who stand 0.75 m apart.
fn between(high: f32, thick: f32) -> Slab {
    level(Vec3::new(0.0, 0.5 * high, 0.375), Vec3::new(1.0, 0.5 * high, 0.5 * thick))
}

fn hand(from: (usize, &str), to: (usize, &str), kind: ContactKind) -> HoldContact {
    let [from, to] = [from, to].map(|(who, anchor)| (who, AnchorId::named(anchor).expect("a place")));
    HoldContact { from, to, kind, facing: true, slide: 0.0, comes: 18, goes: 18, required: true }
}

fn handshake() -> Vec<HoldContact> {
    vec![hand((0, "palm_r"), (1, "palm_r"), ContactKind::Grip)]
}

/// Two who sit next to each other, hand in hand.
fn side_by_side() -> Vec<HoldContact> {
    let hands = hand((0, "palm_l"), (1, "palm_r"), ContactKind::Touch);
    vec![HoldContact { facing: false, slide: 0.05, ..hands }]
}

/// As the pipeline's tests have it for the same bodies.
fn embrace() -> Vec<HoldContact> {
    let touch = |from, to| HoldContact { slide: 0.05, ..hand(from, to, ContactKind::Touch) };
    vec![
        touch((0, "palm_l"), (1, "waist_r")),
        touch((0, "palm_r"), (1, "waist_l")),
        touch((1, "palm_l"), (0, "shoulder_top_r")),
        touch((1, "palm_r"), (0, "shoulder_top_l")),
    ]
}

/// A crate, half a metre across, that stands there.
fn a_crate(number: u64, x: f32, z: f32) -> GroundProp {
    GroundProp {
        number: PropNumber(number),
        named: None,
        shape: Shape::Box { half_extents: Vec3::new(0.25, 0.5, 0.25) },
        pose: Pose::at(Vec3::new(x, 0.5, z)),
        velocity: Vec3::ZERO,
        spin: Vec3::ZERO,
        weight: Weight::Heavy,
    }
}

impl Scene {
    /// Two of the six, who face each other so far apart, as they hold each other.
    fn two(pair: usize, apart: f32, contacts: &[HoldContact], walls: &[Slab]) -> Self {
        let places = [(Vec3::ZERO, 0.0), (Vec3::Z * apart, PI)];
        let mut scene = Self::standing(pair, &places);
        scene.stand_by(walls);
        scene.hold(contacts);
        scene
    }

    fn standing(pair: usize, places: &[(Vec3, f32)]) -> Self {
        let bodies = kept_bodies::read(BODIES);
        let who = places.iter().zip(&bodies[2 * pair..]).map(|(&(translation, yaw), (name, body, clip))| {
            let at = Frame { translation, rotation: quat_from_axis_angle(Vec3::Y, yaw) };
            Someone { name, body: Arc::new(body.clone()), clip: *clip, at, stands: [1.0; 4], drawn: *clip }
        });
        let size = GroupSize::Six;
        Self {
            groups: Groups::new(1, Caps { groups: 1, size, all_members: 6, responses: 1 }),
            work: Work::new(size),
            who: who.collect(),
            around: Around::default(),
            ground: Ground::default(),
            props: Vec::new(),
            is_told: true,
            is_still: false,
            lost: 0,
            rests: 0,
        }
    }

    fn stand_by(&mut self, walls: &[Slab]) {
        let walls = (0..).zip(walls).map(|(id, &wall)| boxed(id, wall)).collect();
        self.ground.stand_on(&PhysicsWorld::new(walls, 0).expect("a world"));
    }

    fn hold(&mut self, contacts: &[HoldContact]) {
        let hold = Hold::new(self.who.len(), contacts.to_vec()).expect("a hold");
        let who = (0..).zip(&self.who).map(|(number, one)| (Who { number, body: 0 }, &one.body));
        let who: Vec<_> = who.collect();
        self.groups.hold(&hold, &who, Source::Authored).expect("they may");
    }

    fn frame(&mut self) {
        let Self { groups, work, who, around, ground, props, is_told, is_still, lost, rests } = self;
        ground.place_props(|placing| props.iter().for_each(|prop| placing.put(prop).expect("there's room")));
        groups.settle(TICK, |_, _| ());
        for group in groups.groups() {
            if around.group != Some(group.key()) {
                *around = Around::of(group.key());
            }
            let mut members = [None; 6];
            group.members().zip(&mut members).for_each(|(member, place)| *place = Some(member));
            for (key, one) in members.into_iter().flatten() {
                let one = &who[one.number as usize];
                group.pose(key, one.at, (!*is_still).then_some((&one.clip, one.stands)), TICK);
            }
            if *is_told {
                around.tell(group, ground);
            }
            group.solve(work);
            *rests = if group.is_drawn_anew() { 0 } else { *rests + 1 };
            for (key, one) in members.into_iter().flatten() {
                who[one.number as usize].drawn = *group.drawn(key).expect("they've given a pose");
            }
        }
        groups.close();
        *lost += groups.hold_events().iter().filter(|event| event.what != HoldNews::Begun).count();
    }

    fn frames(&mut self, count: usize) {
        (0..count).for_each(|_| self.frame());
    }

    /// Runs on with clips that give nothing new until nothing is posed any more.
    fn come_to_rest(&mut self) {
        self.is_still = true;
        let rests = (0..300).any(|_| {
            self.frame();
            self.rests > 2
        });
        assert!(rests, "they never rest");
    }

    /// What the group was told last, by key.
    fn told(&mut self) -> Vec<u64> {
        self.groups.groups()[0].around().iter().map(|obstacle| obstacle.key).collect()
    }

    fn at(&self, (who, anchor): (usize, AnchorId)) -> Vec3 {
        let one = &self.who[who];
        let anchor = one.body.anchor(anchor).expect("everybody has it");
        one.at.then(Body::in_model(&one.drawn)[anchor.segment.index()]).point(anchor.point.into())
    }

    /// How far any hand is from its place, past what it may slide.
    fn open(&self, contacts: &[HoldContact]) -> f32 {
        let gap = |contact: &HoldContact| self.at(contact.from).distance(self.at(contact.to)) - contact.slide;
        contacts.iter().map(gap).fold(0.0, f32::max)
    }

    /// Everything of somebody as they're drawn, as thin as it's pressed, but for a foot that stands: that stays where their clip
    /// has it, in a wall too.
    fn capsules(&self, who: usize) -> Vec<(SegmentId, [(Vec3, f32); 2])> {
        let one = &self.who[who];
        let model = Body::in_model(&one.drawn);
        let stands = |id: SegmentId| match id {
            SegmentId::LeftFoot => one.stands[0].max(one.stands[1]) > 0.0,
            SegmentId::RightFoot => one.stands[2].max(one.stands[3]) > 0.0,
            _ => false,
        };
        let capsules = ProxyId::ALL.iter().map(|&id| {
            let proxy = one.body.proxy(id);
            let frame = one.at.then(model[proxy.segment.index()]);
            let of_it = one.body.soft().iter().filter(|region| region.proxy == id);
            let gives = of_it.map(|region| region.compression_m).fold(0.0, f32::max);
            let ends = [(proxy.a, proxy.radius_a), (proxy.b, proxy.radius_b)];
            (proxy.segment, ends.map(|(end, thick)| (frame.point(end.into()), thick - gives)))
        });
        capsules.filter(|(id, _)| !stands(*id)).collect()
    }

    /// How deep somebody is in a box, as far as they'd have to go to be out of it. Below zero it's how far off they are.
    fn deep(&self, who: usize, &(middle, half, rotation): &Slab) -> f32 {
        let mut most = f32::MIN;
        for (_, [(a, thick), (b, other)]) in self.capsules(who) {
            for share in (0..=32).map(|at| at as f32 / 32.0) {
                let own = quat_rotate(quat_conjugate(rotation), a.lerp(b, share) - middle).abs() - half;
                let off = own.max(Vec3::ZERO).length() + own.max_element().min(0.0);
                most = most.max(thick + (other - thick) * share - off);
            }
        }
        most
    }

    fn deepest(&self, walls: &[Slab]) -> f32 {
        let all = walls.iter().flat_map(|wall| [0, 1].map(|who| self.deep(who, wall)));
        all.fold(f32::MIN, f32::max)
    }

    /// How deep the two are in each other, hands left out: those hold.
    fn in_each_other(&self) -> f32 {
        let [one, other] = [0, 1].map(|who| {
            let is_hand = |id| matches!(id, SegmentId::LeftHand | SegmentId::RightHand);
            let capsules = self.capsules(who).into_iter().filter(|(id, _)| !is_hand(*id));
            let capsule = |(_, [(a, radius_a), (b, radius_b)]): (_, [(Vec3, f32); 2])| Capsule {
                a: a.as_dvec3(),
                b: b.as_dvec3(),
                radius_a: radius_a.into(),
                radius_b: radius_b.into(),
            };
            capsules.map(capsule).collect::<Vec<_>>()
        });
        let gaps = one.iter().flat_map(|one| other.iter().map(|other| one.nearest(other).gap));
        -gaps.fold(f64::INFINITY, f64::min) as f32
    }

    /// The bits of all that's drawn.
    fn bits(&self) -> Vec<u32> {
        let frames = self.who.iter().flat_map(|one| &one.drawn);
        let numbers = frames.flat_map(|frame| {
            frame.translation.to_array().into_iter().chain(frame.rotation.to_array()).map(f32::to_bits)
        });
        numbers.collect()
    }
}

/// A scene against walls: who holds whom, how far apart, what stands there, how deep they may be in it if they're told of
/// it, and whether everybody's hold comes about.
struct Case {
    name: &'static str,
    contacts: fn() -> Vec<HoldContact>,
    apart: f32,
    walls: Vec<Slab>,
    deep: f32,
    is_held: bool,
}

fn cases() -> Vec<Case> {
    let case = |name, contacts: fn() -> Vec<HoldContact>, walls: &[Slab]| {
        let apart = if contacts().len() > 1 { 0.32 } else { 0.75 };
        Case { name, contacts, apart, walls: walls.to_vec(), deep: DEEP, is_held: true }
    };
    vec![
        // Everybody's back is in it from the first.
        case("a wall behind, 10 cm", handshake, &[behind(0.10, 0.2)]),
        case("a wall behind, 15 cm", handshake, &[behind(0.15, 0.2)]),
        case("an embrace, a wall behind, 10 cm", embrace, &[behind(0.10, 0.2)]),
        case("an embrace, a wall behind, 15 cm", embrace, &[behind(0.15, 0.2)]),
        case("a wall beside, 25 cm", handshake, &[beside(0.25, 0.2)]),
        // Arms hang in it, and in a thin one past its middle.
        case("a wall beside, 20 cm", handshake, &[beside(0.20, 0.2)]),
        case("a thin wall beside, 20 cm", handshake, &[beside(0.20, 0.1)]),
        case("an embrace, a wall beside, 20 cm", embrace, &[beside(0.20, 0.2)]),
        case("an embrace, a thin wall beside, 20 cm", embrace, &[beside(0.20, 0.1)]),
        case("a corner", handshake, &[behind(0.15, 0.2), beside(0.25, 0.2)]),
        // Two of the three pairs have their arms hanging, and no way over it.
        Case { is_held: false, ..case("a counter between them", handshake, &[between(0.9, 0.4)]) },
        // A rail as thin as an arm: a forearm lies on its top edge, and the solver has it a little in it.
        Case { is_held: false, deep: 0.020, ..case("a rail between them", handshake, &[between(1.0, 0.05)]) },
    ]
}

/// Nobody stands in a wall who's told of it, whichever two hold each other, their hands stay closed, and they're no deeper in
/// each other for it. Told of nothing they stand in all of these.
#[test]
fn shipped_people_keep_out_of_walls() {
    let mut wrong = Vec::new();
    for Case { name, contacts, apart, walls, deep, is_held } in cases() {
        let contacts = contacts();
        let mut untold_deepest = f32::MIN;
        for pair in 0..3 {
            let [untold, told] = [false, true].map(|is_told| {
                let mut scene = Scene::two(pair, apart, &contacts, &walls);
                scene.is_told = is_told;
                scene.frames(TICKS);
                scene
            });
            let depths = [&untold, &told].map(|scene| scene.deepest(&walls));
            let each_other = [&untold, &told].map(Scene::in_each_other);
            let open = [&untold, &told].map(|scene| scene.open(&contacts));
            let in_mm = |lengths: [f32; 2]| lengths.map(|length| format!("{:.1}", length * 1e3)).join(" -> ");
            let line = format!(
                "{name}, {} and {}: {} mm in it, {} in each other, {} open, lost {} -> {}",
                told.who[0].name,
                told.who[1].name,
                in_mm(depths),
                in_mm(each_other),
                in_mm(open),
                untold.lost,
                told.lost,
            );
            eprintln!("{line}");
            untold_deepest = untold_deepest.max(depths[0]);
            let holds = told.lost == 0 && open[1] < 0.005;
            if depths[1] > deep || each_other[1] > DEEP.max(each_other[0]) || is_held && !holds {
                wrong.push(line);
            }
        }
        assert!(untold_deepest > 0.020, "{name}: {untold_deepest} m untold, so nothing is shown");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Whether two shake hands over a counter or a rail is up to how their clips hold their arms. Hanging ones get over what's 0.7 m
/// high, and two of the three pairs over nothing that's higher. Level ones get over what's lower than the elbows, which three
/// of the six have at 0.95 m, and a rail higher than that wants them raised.
#[test]
fn raised_forearms_reach_over_a_counter() {
    let (counter, rail) = (|high: f32| between(high, 0.4), between(1.0, 0.05));
    for (slab, held) in
        [(counter(0.7), [3, 3, 3]), (counter(0.8), [1, 3, 3]), (counter(0.9), [1, 3, 3]), (rail, [1, 2, 3])]
    {
        let ways = [None, Some(Vec3::Z), Some((Vec3::Z + Vec3::Y).normalize())];
        let holding = ways.map(|way| {
            let holds = |pair: &usize| {
                let mut scene = Scene::two(*pair, 0.75, &handshake(), &[slab]);
                scene.who.iter_mut().for_each(|one| way.iter().for_each(|&way| one.hold_out(way)));
                scene.frames(TICKS);
                scene.lost == 0 && scene.open(&handshake()) < 0.005
            };
            (0..3).filter(holds).count()
        });
        assert_eq!(holding, held, "{} m high", 2.0 * slab.1.y);
    }
}

/// What people stand on and step onto isn't told: IK has their soles on it, and told of it a knee goes 10 cm for a foot that
/// its clip has 7 mm in the floor. On a stair the next step would push a foot out by up to 37 cm.
#[test]
fn what_people_step_on_isnt_in_their_way() {
    let floor = level(Vec3::new(0.0, -0.5, 0.0), Vec3::new(140.0, 0.5, 140.0));
    // Steps of 30 by 18 cm, up the way that the first looks.
    let stairs = (-3..4).map(|step| {
        let (top, z) = (0.18 * step as f32, 0.3 * step as f32);
        level(Vec3::new(0.0, 0.5 * top - 0.5, z), Vec3::new(2.0, 0.5 * top + 0.5, 0.15))
    });
    let ramp = {
        let tilt = quat_from_axis_angle(Vec3::X, -0.4);
        (quat_rotate(tilt, Vec3::NEG_Y * 0.3), Vec3::new(2.0, 0.3, 4.0), tilt)
    };
    let stands_on: [(&str, f32, Vec<Slab>); 4] = [
        ("a floor", 0.0, vec![floor]),
        ("a stair", 0.36, stairs.collect()),
        ("a ramp", 0.75 * 0.4228, vec![ramp]),
        (
            "a crate, and a floor",
            0.5,
            vec![floor, level(Vec3::new(0.0, 0.25, 0.75), Vec3::new(0.5, 0.25, 0.4))],
        ),
    ];
    for (name, up, slabs) in stands_on {
        for pair in 0..3 {
            let places = [(Vec3::ZERO, 0.0), (Vec3::new(0.0, up, 0.75), PI)];
            let [bare, scene] = [false, true].map(|is_there| {
                let mut scene = Scene::standing(pair, &places);
                scene.stand_by(if is_there { &slabs } else { &[] });
                scene.hold(&handshake());
                scene.frames(TICKS);
                scene
            });
            let mut scene = scene;
            assert_eq!(scene.told(), [0; 0], "{name}");
            assert_eq!(scene.bits(), bare.bits(), "{name}");
        }
    }
    // What's as high as a table is.
    let mut scene =
        Scene::two(0, 0.75, &handshake(), &[floor, level(Vec3::new(1.0, 0.37, 0.4), Vec3::splat(0.37))]);
    scene.frame();
    assert_eq!(scene.told(), [1]);
}

/// Turns a segment so that the one after it lies that way from it, in the model's space.
fn lay(clip: &mut Posed, id: SegmentId, next: SegmentId, way: Vec3) {
    let is = Body::in_model(clip)[id.index()].rotation;
    let along = quat_rotate(is, clip[next.index()].translation).normalize();
    let own = clip[id.index()].rotation;
    clip[id.index()].rotation = own * quat_conjugate(is) * Quat::from_rotation_arc(along, way) * is;
}

impl Someone {
    /// Turns both forearms that way.
    fn hold_out(&mut self, way: Vec3) {
        lay(&mut self.clip, SegmentId::LeftForearm, SegmentId::LeftHand, way);
        lay(&mut self.clip, SegmentId::RightForearm, SegmentId::RightHand, way);
    }

    /// Thighs level, shins upright and hands over the lap. What they sit with is down to `seat`.
    fn sit(&mut self, seat: f32) {
        use SegmentId::*;
        for (id, next, way) in [
            (LeftThigh, LeftShin, Vec3::Z),
            (RightThigh, RightShin, Vec3::Z),
            (LeftShin, LeftFoot, Vec3::NEG_Y),
            (RightShin, RightFoot, Vec3::NEG_Y),
        ] {
            lay(&mut self.clip, id, next, way);
        }
        self.hold_out(Vec3::Z);
        let model = Body::in_model(&self.clip);
        let sits = ProxyId::ALL.iter().map(|&id| self.body.proxy(id));
        let sits = sits.filter(|proxy| matches!(proxy.segment, Pelvis | LeftThigh | RightThigh));
        let low = sits.flat_map(|proxy| {
            let frame = model[proxy.segment.index()];
            [(proxy.a, proxy.radius_a), (proxy.b, proxy.radius_b)]
                .map(|(end, thick)| frame.point(end.into()).y - thick)
        });
        self.clip[0].translation.y += seat - low.fold(f32::INFINITY, f32::min);
        self.drawn = self.clip;
    }
}

/// What people sit on and in isn't told either: a cushion gives, and a sofa may be one box up to its back. Told of a cushion that
/// they're 10 cm in, people were lifted by up to 18, and with a sofa or a chair of one box no hold came about.
#[test]
fn what_people_sit_in_isnt_in_their_way() {
    let contacts = side_by_side();
    let bench = level(Vec3::new(0.3, 0.225, 0.0), Vec3::new(1.0, 0.225, 0.22));
    let chair = |x: f32| level(Vec3::new(x, 0.45, 0.0), Vec3::new(0.24, 0.45, 0.24));
    let seats: [(&str, f32, Vec<Slab>); 5] = [
        ("a bench", 0.0, vec![bench]),
        ("a cushion, 6 cm in it", 0.06, vec![bench]),
        ("a cushion, 10 cm in it", 0.10, vec![bench]),
        ("one sofa", 0.0, vec![level(Vec3::new(0.3, 0.4, -0.10), Vec3::new(1.0, 0.4, 0.32))]),
        ("a chair each", 0.0, vec![chair(0.0), chair(0.6)]),
    ];
    let mut wrong = Vec::new();
    for (name, sinks, slabs) in seats {
        for pair in 0..3 {
            let seated = |slabs: &[Slab]| {
                let mut scene = Scene::standing(pair, &[(Vec3::ZERO, 0.0), (Vec3::X * 0.6, 0.0)]);
                scene.who.iter_mut().for_each(|one| one.sit(0.45 - sinks));
                scene.stand_by(slabs);
                scene.hold(&contacts);
                scene.frames(TICKS);
                scene
            };
            let (bare, mut scene) = (seated(&[]), seated(&slabs));
            let open = scene.open(&contacts);
            let off = |one: &Someone| one.drawn[0].translation.distance(one.clip[0].translation);
            let off = scene.who.iter().map(off).fold(0.0, f32::max);
            let (lost, told) = (scene.lost, scene.told());
            let line = format!(
                "{name}, {}: {:.1} mm open, {:.1} mm off the seat, lost {lost}, told of {told:?}",
                scene.who[0].name,
                open * 1e3,
                off * 1e3
            );
            eprintln!("{line}");
            let is_as_good = open < 0.005 && off < 0.005 && lost == 0;
            if !is_as_good || !told.is_empty() || scene.bits() != bare.bits() {
                wrong.push(line);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A seat's own back is told, and so is the table in front of it.
    let back = level(Vec3::new(0.3, 0.5, -0.35), Vec3::new(1.0, 0.5, 0.10));
    let table = level(Vec3::new(0.3, 0.37, 0.75), Vec3::new(1.0, 0.37, 0.30));
    let mut scene = Scene::standing(0, &[(Vec3::ZERO, 0.0), (Vec3::X * 0.6, 0.0)]);
    scene.who.iter_mut().for_each(|one| one.sit(0.45));
    scene.stand_by(&[bench, back, table]);
    scene.hold(&contacts);
    scene.frame();
    assert_eq!(scene.told(), [1, 2]);
}

/// Nobody sits in what they only stand at, however near.
#[test]
fn what_people_stand_at_is_in_their_way() {
    for (name, slab) in [
        ("a counter", between(0.9, 0.5)),
        ("a low one", between(0.7, 0.5)),
        ("a rail", between(1.0, 0.05)),
        ("a wall at their back", behind(0.05, 0.2)),
        ("a wall at their side", beside(0.05, 0.1)),
    ] {
        for pair in 0..3 {
            let mut scene = Scene::two(pair, 0.75, &handshake(), &[slab]);
            scene.frame();
            assert_eq!(scene.told(), [0], "{name}, {pair}");
        }
    }
}

/// Whoever sits down on what they were told of isn't told any more, though they've hardly moved since it was looked for.
#[test]
fn a_seat_is_let_go_of_as_somebody_sits_down() {
    let mut scene = Scene::two(0, 0.75, &handshake(), &[]);
    let pelvis = scene.who[0].clip[0].translation;
    let top = pelvis.y - SEAT - 0.02;
    // In a capsule's case it's over the middle of one that lies.
    let lies = StaticShape::Convex(Shape::Capsule { half_height: 0.5, radius: 0.5 * top });
    let pose = Pose::new(Vec3::Y * (0.5 * top), quat_from_axis_angle(Vec3::Z, 0.5 * PI));
    let beam = StaticCollider { id: ColliderId(0), shape: lies, pose, memberships: Layer::World.mask() };
    let stool = boxed(0, level(Vec3::Y * (0.5 * top), Vec3::new(0.2, 0.5 * top, 0.2)));
    for seat in [stool, beam] {
        scene.ground.stand_on(&PhysicsWorld::new(vec![seat], 0).expect("a world"));
        scene.who[0].clip[0].translation = pelvis;
        scene.frames(2);
        assert_eq!(scene.told(), [0], "they stand over it");
        scene.who[0].clip[0].translation.y -= 0.04;
        scene.frame();
        assert_eq!(scene.told(), [0; 0], "they sit on it");
    }
}

/// How high the top of somebody's head is as they're drawn.
fn crown(scene: &Scene, who: usize) -> f32 {
    scene.at((who, AnchorId::named("crown").expect("everybody has it"))).y
}

impl Scene {
    /// Runs on, and says how far anything of anybody was drawn elsewhere in a tick at most, beyond what their clip and their way
    /// did. `steps` is told the frame and moves them.
    fn fastest(&mut self, frames: usize, mut steps: impl FnMut(&mut Self, usize)) -> f32 {
        let mut most = 0.0_f32;
        for frame in 0..frames {
            let offsets = |scene: &Self| -> Vec<Offset> {
                scene.who.iter().map(|one| Offset::between(&one.clip, &one.drawn)).collect()
            };
            let was = offsets(self);
            steps(self, frame);
            self.frame();
            for ((was, is), one) in was.iter().zip(offsets(self)).zip(&self.who) {
                most = most.max(was.way_to(&is, &one.body, &one.clip));
            }
        }
        most
    }
}

/// The most that [`Scene::fastest`] may say, as `sapphire_interaction`'s tests have it.
const PACE: f32 = Offset::MOST_WAY * 1.05;

/// A chair of one box whose back ends under the head is a seat, and one that goes over it is a cupboard: nobody sits in that.
/// It's how high they sit that counts, so whoever bends over in it still sits.
#[test]
fn nobody_sits_in_what_is_over_their_head() {
    for pair in 0..3 {
        let told = |high: f32, bends: f32| {
            let mut scene = Scene::standing(pair, &[(Vec3::ZERO, 0.0), (Vec3::X * 0.6, 0.0)]);
            scene.who.iter_mut().for_each(|one| one.sit(0.45));
            let chest = &mut scene.who[0].clip[SegmentId::Abdomen.index()].rotation;
            *chest = quat_from_axis_angle(Vec3::X, bends) * *chest;
            scene.who[0].drawn = scene.who[0].clip;
            let head = crown(&scene, 0);
            scene.stand_by(&[level(Vec3::new(0.0, 0.5 * high, 0.0), Vec3::new(0.24, 0.5 * high, 0.24))]);
            scene.hold(&handshake());
            scene.frame();
            (head, scene.told())
        };
        let (head, chair) = told(1.1, 0.0);
        assert!(head > 1.1 && head < 1.4, "{head}");
        assert_eq!(chair, [0; 0]);
        assert_eq!(told(head - 0.01, 0.0).1, [0; 0]);
        assert_eq!(told(head + 0.05, 0.0).1, [0]);
        let (low, chair) = told(1.1, 1.2);
        assert!(low < 1.1, "{low}");
        assert_eq!(chair, [0; 0]);
    }
}

/// Whoever's pelvis is in a wall still has the wall, and comes out of it at the pace of any answer. So they do if they sway
/// through its face.
#[test]
fn a_pelvis_in_a_wall_comes_out_of_it() {
    for pair in 0..3 {
        let mut scene = Scene::two(pair, 0.75, &handshake(), &[]);
        let face = scene.who[0].at.then(scene.who[0].clip[0]).translation.z + 0.02;
        let wall = level(Vec3::new(0.0, 1.25, face - 0.1), Vec3::new(3.0, 1.25, 0.1));
        scene.stand_by(&[wall]);
        let pace = scene.fastest(TICKS, |_, _| ());
        let (told, deep, open) = (scene.told(), scene.deep(0, &wall), scene.open(&handshake()));
        eprintln!(
            "{pair}: {:.1} mm a tick, {:.1} mm in it, {:.1} open, lost {}",
            pace * 1e3,
            deep * 1e3,
            open * 1e3,
            scene.lost
        );
        assert!(
            told == [0] && deep < DEEP && open < 0.005 && scene.lost == 0,
            "{pair}: {told:?}, {deep}, {open}"
        );
        assert!(pace <= PACE, "{pair}: {pace} m in a tick");
        let pace = scene.fastest(600, |scene, frame| {
            scene.who[0].at.translation.z = 0.05 * sin(2.0 * PI * frame as f32 / 120.0);
            assert_eq!(scene.told(), [0]);
        });
        eprintln!("{pair}: {:.1} mm a tick as they sway", pace * 1e3);
        assert!(pace <= PACE, "{pair}: {pace} m in a tick as they sway");
    }
}

/// Somebody slides onto a seat and off it again with another's hand in theirs: as their pelvis comes over its edge it's in their way
/// no more, and nobody jumps for it.
#[test]
fn nobody_jumps_as_somebody_slides_onto_a_seat() {
    let contacts = side_by_side();
    for pair in 0..3 {
        for (name, high) in [("a bench", 0.45), ("a chair of one box", 0.9)] {
            let mut scene = Scene::standing(pair, &[(Vec3::ZERO, 0.0), (Vec3::X * 0.6, 0.0)]);
            scene.who.iter_mut().for_each(|one| one.sit(0.45));
            scene.stand_by(&[level(Vec3::new(-0.45, 0.5 * high, 0.0), Vec3::new(0.24, 0.5 * high, 0.24))]);
            scene.hold(&contacts);
            let (mut was_told, mut was_not) = (0, 0);
            let pace = scene.fastest(600, |scene, frame| {
                let x = -0.225 + 0.225 * cos(2.0 * PI * frame as f32 / 300.0);
                scene.who.iter_mut().zip([0.0, 0.6]).for_each(|(one, own)| one.at.translation.x = own + x);
                if frame > 0 {
                    *(if scene.told().is_empty() { &mut was_not } else { &mut was_told }) += 1;
                }
            });
            eprintln!(
                "{name}, {pair}: {:.1} mm a tick, told {was_told}, not {was_not}, lost {}",
                pace * 1e3,
                scene.lost
            );
            assert!(
                was_told > 50 && was_not > 50,
                "{name}, {pair}: told in {was_told}, and not in {was_not}"
            );
            assert!(pace <= PACE, "{name}, {pair}: {pace} m in a tick");
        }
    }
}

/// Where there's more than a solve has room for, the nearest are told, and the same ones in whatever order they come: a problem
/// with more would be refused as a whole. So what's drawn is the same to the bit.
#[test]
fn of_too_many_things_the_nearest_are_told() {
    // Three by three in one place, so that only one of the sixth three is told.
    let crates: Vec<_> =
        (0..42).map(|number| a_crate(number, -0.5 - 0.02 * (number / 3) as f32, 0.0)).collect();
    let run = |order: fn(&mut Vec<GroundProp>)| {
        let mut scene = Scene::two(0, 0.75, &handshake(), &[]);
        scene.props = crates.clone();
        order(&mut scene.props);
        scene.frames(TICKS);
        assert_eq!(scene.around.left_out as usize, crates.len() - GroupSize::MOST_AROUND);
        (
            scene.told(),
            scene.bits(),
            scene.deepest(&[level(Vec3::new(-0.5, 0.5, 0.0), Vec3::new(0.25, 0.5, 0.25))]),
        )
    };
    let (told, bits, deep) = run(|_| ());
    assert_eq!(told, (PROPS..PROPS + GroupSize::MOST_AROUND as u64).collect::<Vec<_>>());
    assert!(deep < DEEP, "{deep} m in the nearest");
    let back = run(|crates| crates.reverse());
    let mixed = run(|crates| crates.sort_by_key(|one| (one.number.0 * 11 % 42, one.number.0)));
    assert!((&told, &bits) == (&back.0, &back.1) && (&told, &bits) == (&mixed.0, &mixed.1));
}

/// Two who stand still cost nothing and stay as they are to the bit, and a heavy thing that's pushed against one of them moves
/// them. So does a wall that's put there. A can and what's far off don't.
#[test]
fn whatever_comes_up_to_people_at_rest_wakes_them() {
    let mut scene = Scene::two(1, 0.75, &handshake(), &[behind(2.5, 0.2)]);
    scene.frames(60);
    scene.come_to_rest();
    let was = scene.bits();
    let can = GroundProp { weight: Weight::Light, ..a_crate(1, -0.4, 0.0) };
    for harmless in [can, a_crate(2, -4.0, 0.0)] {
        scene.props = vec![harmless];
        scene.frames(3);
        assert!(scene.rests > 5 && scene.bits() == was, "{harmless:?} woke them");
    }
    let slab = |x: f32| level(Vec3::new(x, 0.5, 0.0), Vec3::new(0.25, 0.5, 0.25));
    assert!(scene.deep(0, &slab(-0.38)) > 0.02, "it has to get into them");
    for step in 0..=20 {
        scene.props = vec![a_crate(3, -0.58 + 0.01 * step as f32, 0.0)];
        scene.frame();
        assert_eq!(scene.rests, 0, "{step}: they were posed anew");
    }
    scene.come_to_rest();
    assert!(scene.deep(0, &slab(-0.38)) < DEEP, "{} m in it", scene.deep(0, &slab(-0.38)));
    scene.props.clear();
    scene.frame();
    assert_eq!(scene.rests, 0, "it's gone");
    scene.come_to_rest();

    let wall = beside(0.20, 0.2);
    assert!(scene.deepest(&[wall]) > 0.02);
    scene.stand_by(&[wall]);
    scene.come_to_rest();
    assert!(scene.deepest(&[wall]) < DEEP, "{} m in it", scene.deepest(&[wall]));
}

/// Far from where the world begins a pair walks along a wall for 60 m, past where the group's own origin moves three times.
/// They keep off it all the way, and nothing jumps as it moves. The wall's middle is farther off than a solve can read, so they
/// hear of a part of it, which is another every 32 m.
#[test]
fn a_wall_stays_where_it_is_while_the_groups_origin_moves() {
    let far = Vec3::new(310.0, 2.0, -90.0);
    let wall = level(far + Vec3::new(-0.20 - 0.1, 1.5, -350.0), Vec3::new(0.1, 1.5, 480.0));
    let mut scene = Scene::two(0, 0.75, &handshake(), &[wall]);
    scene.who.iter_mut().for_each(|one| one.at.translation += far);
    scene.frames(TICKS);
    let (mut most, mut way) = (0.0_f32, 0.0_f32);
    let (mut told, mut others) = (scene.groups.groups()[0].around().to_vec(), 0);
    for _ in 0..1200 {
        let before = scene.who.iter().map(|one| one.drawn).collect::<Vec<_>>();
        scene.who.iter_mut().for_each(|one| one.at.translation.z += 0.05);
        scene.frame();
        most = most.max(scene.deepest(&[wall]));
        let now = scene.groups.groups()[0].around();
        if *now != *told {
            (told, others) = (now.to_vec(), others + 1);
        }
        for (one, before) in scene.who.iter().zip(before) {
            let [is, was] = [&one.drawn, &before].map(Body::in_model);
            let ways = is.iter().zip(was).map(|(is, was)| is.translation.distance(was.translation));
            way = ways.fold(way, f32::max);
        }
    }
    assert!(most < DEEP && scene.open(&handshake()) < 0.005, "{most} m in it");
    assert!(way < 0.002, "{way} m in a tick");
    assert_eq!((scene.lost, others), (0, 2));
}

/// Who walks round the end of a wall isn't held by what it goes on with behind: what it's told as is looked at again on the way.
#[test]
fn a_thin_wall_is_told_thicker_only_away_from_everybody() {
    let half = |scene: &mut Scene| {
        let Solid::Box { half } = scene.groups.groups()[0].around()[0].shape else { panic!("a box") };
        let at = scene.groups.groups()[0].around()[0].at.translation;
        (half.z, at.z)
    };
    let wall = level(Vec3::new(0.0, 1.5, -0.5), Vec3::new(1.0, 1.5, 0.05));
    let mut scene = Scene::two(0, 0.75, &handshake(), &[wall]);
    scene.frame();
    let (thick, middle) = half(&mut scene);
    assert!(
        (thick - 0.5).abs() < 1e-6 && (middle + thick + 0.45).abs() < 1e-6,
        "its near face stays: {middle}"
    );
    // Both over to its other side, and then one of them alone.
    scene.who.iter_mut().for_each(|one| one.at.translation.z -= 1.6);
    scene.frame();
    let (thick, middle) = half(&mut scene);
    assert!((thick - 0.5).abs() < 1e-6 && (middle - thick + 0.55).abs() < 1e-6, "{middle}");
    scene.who.iter_mut().for_each(|one| one.at.translation.z += 0.75);
    scene.frame();
    assert_eq!(half(&mut scene), (0.05, -0.5), "it's between them");

    // A tabletop stays as thin as it is: hands lie on it.
    let top = level(Vec3::new(0.0, 0.7, 0.3), Vec3::new(1.0, 0.02, 0.1));
    let mut scene = Scene::two(0, 0.75, &handshake(), &[top]);
    scene.frame();
    let Solid::Box { half } = scene.groups.groups()[0].around()[0].shape else { panic!("a box") };
    assert_eq!(half.y, 0.02);
}

/// A terrain and a mesh aren't told, as the solver has no shape for either: nobody keeps out of them yet.
#[test]
fn a_terrain_and_a_mesh_arent_told() {
    let (columns, rows) = (9, 9);
    let field = HeightField {
        spacing: 0.5,
        columns,
        rows,
        height_min: 0.0,
        height_max: 2.0,
        heights: (0..columns * rows).map(|at| if at % columns < 4 { u16::MAX } else { 0 }).collect(),
        holes: vec![0; HeightField::hole_words(columns, rows)].into(),
    };
    let slope = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::HeightField(field),
        pose: Pose::at(Vec3::new(-2.0, 0.0, -2.0)),
        memberships: Layer::World.mask(),
    };
    let wall = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Mesh {
            vertices: vec![Vec3::new(-1.0, 0.0, -0.1), Vec3::new(1.0, 0.0, -0.1), Vec3::new(0.0, 2.0, -0.1)],
            indices: vec![[0, 1, 2]],
        },
        pose: Pose::IDENTITY,
        memberships: Layer::World.mask(),
    };
    let mut scene = Scene::two(0, 0.75, &handshake(), &[]);
    scene
        .ground
        .stand_on(&PhysicsWorld::new(vec![slope, wall, boxed(2, behind(0.5, 0.2))], 0).expect("a world"));
    scene.frame();
    assert_eq!(scene.told(), [2]);
}

/// Looking, telling and posing allocate nothing, whether something moves or everybody rests.
#[test]
fn nothing_allocates() {
    if !alloc::is_installed() || !PER_THREAD_COUNTS {
        return;
    }
    let mut scene = Scene::two(0, 0.75, &handshake(), &[behind(0.15, 0.2), beside(0.25, 0.2)]);
    scene.props = (0..30).map(|number| a_crate(number, 0.6 + 0.02 * number as f32, 0.0)).collect();
    scene.frames(3);
    let ((), counts) = alloc::count_in_scope(|| {
        for tick in 0..60 {
            scene.props[4].pose.position.x = 0.7 + 0.1 * sin(tick as f32 * 0.1);
            scene.who[0].at.translation.x = 0.3 * sin(tick as f32 * 0.05);
            scene.frame();
        }
    });
    assert_eq!(counts.allocations, 0);
}

/// Each group keeps what it was told, whichever ones before it in the list have gone, and a new one in an old one's place begins
/// with nothing.
#[test]
fn a_group_keeps_its_surroundings_when_others_go() {
    let bodies = kept_bodies::read(BODIES);
    let body = Arc::new(bodies[0].1.clone());
    let caps = Caps { groups: 4, size: GroupSize::Six, all_members: 12, responses: 0 };
    let mut groups = Groups::new(1, caps);
    let hold = Hold::new(2, handshake()).expect("a hold");
    let take = |groups: &mut Groups, first: u64| {
        let who = [first, first + 1].map(|number| (Who { number, body: 0 }, &body));
        groups.hold(&hold, &who, Source::Authored).expect("room");
        groups.seat(who[0].0).expect("they're in one").0
    };
    let keys = [0, 10, 20].map(|first| take(&mut groups, first));
    let mut around = Vec::new();
    seat_around(&mut around, groups.groups());
    // Something to know each by.
    for (number, around) in around.iter_mut().enumerate() {
        around.from[0] = Some(Vec3::X * number as f32);
    }
    groups.tear(Who { number: 0, body: 0 }, Torn::Gone);
    groups.tear(Who { number: 1, body: 0 }, Torn::Gone);
    groups.close();
    assert_eq!(groups.groups().iter().map(Group::key).collect::<Vec<_>>(), keys[1..]);
    seat_around(&mut around, groups.groups());
    let new = take(&mut groups, 30);
    seat_around(&mut around, groups.groups());
    let order: Vec<_> = groups.groups().iter().map(Group::key).collect();
    assert_eq!(
        around.iter().map(|around| around.group).collect::<Vec<_>>(),
        order.iter().copied().map(Some).collect::<Vec<_>>()
    );
    for (number, key) in [(1, keys[1]), (2, keys[2])] {
        let its = around.iter().find(|around| around.group == Some(key)).expect("it's there");
        assert_eq!(its.from[0], Some(Vec3::X * number as f32));
    }
    let its = around.iter().find(|around| around.group == Some(new)).expect("it's there");
    assert!(its.seen.is_none() && its.from[0].is_none());
}
