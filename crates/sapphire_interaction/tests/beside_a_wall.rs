//! Three pairs of shipped bodies who shake hands beside a wall while their clips play: the arm that hangs free between the
//! wall and its own body goes round it at a pace one can watch, out of the wall and with the hold held.
//!
//! [`figures`] prints a table of hundreds of such scenes, embraces among them, for whoever changes how an arm goes round.

/// `kept_bodies` takes its `AssetId` from there, and this is the same one.
extern crate sapphire_serialize as sapphire_assets;

use std::f32::consts::PI;
use std::sync::Arc;

use sapphire_body::{AnchorId, Body, Frame, ProxyId, SegmentId};
use sapphire_contact::{ContactKind, GroupClock, Source};
use sapphire_interaction::{
    Caps, GroupSize, Groups, Hold, HoldContact, HoldNews, Obstacle, Solid, SolveFor, Who, Work,
};
use sapphire_math::det::{cos, quat_from_axis_angle, sin};
use sapphire_math::{Quat, Vec3};

#[path = "../../../tools/sapphire_pipeline/tests/support/kept_bodies.rs"]
#[expect(dead_code, reason = "whoever makes the record writes it too")]
mod kept_bodies;
use kept_bodies::Pose;

/// What the record of `contact_poses` has of six shipped bodies, two by two.
const BODIES: &str = include_str!("../../../tools/sapphire_pipeline/tests/contact_bodies.txt");
const PAIRS: [&str; 3] = ["hero and wren", "character and dockhand", "lady and porter"];

/// A free hand that goes farther than this in a tick of 60, beyond its clip, jumps.
const JUMP: f32 = 15.0;
/// For how long nobody moves, and then for how long their clips play, in seconds.
const STILL: f32 = 2.0;
const PLAYS: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hands {
    Shake,
    Embrace,
}

impl Hands {
    fn hold(self) -> Vec<HoldContact> {
        let hand = |from: (usize, &str), to: (usize, &str), kind, slide| {
            let [from, to] =
                [from, to].map(|(who, anchor)| (who, AnchorId::named(anchor).expect("everybody has it")));
            HoldContact { from, to, kind, facing: true, slide, comes: 18, goes: 18, required: true }
        };
        let touch = |from, to| hand(from, to, ContactKind::Touch, 0.05);
        match self {
            Self::Shake => vec![hand((0, "palm_r"), (1, "palm_r"), ContactKind::Grip, 0.0)],
            Self::Embrace => vec![
                touch((0, "palm_l"), (1, "waist_r")),
                touch((0, "palm_r"), (1, "waist_l")),
                touch((1, "palm_l"), (0, "shoulder_top_r")),
                touch((1, "palm_r"), (0, "shoulder_top_l")),
            ],
        }
    }

    fn apart(self) -> f32 {
        if self == Self::Shake { 0.75 } else { 0.32 }
    }
}

/// What happens to them 5 s into their clips, or when it says.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    Nothing,
    /// Nobody is posed for a second, and the clips go on from there.
    Pause,
    /// They're let go of at once and take hold again, as after a fight that begins anew.
    Restart,
    /// They and the wall are somewhere else from one frame to the next, turned a quarter.
    Teleport,
    /// The clips stop so many seconds after they began. From then on nobody is given a pose, or they all are, each by a
    /// thousandth of a millimetre from the last, so that their group can't rest.
    Stop(f32, bool),
}

/// How the group is told what stands there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    Plainly,
    /// Every sixth frame the wall is 40 cm thinner or thicker again behind its face, which stays, as a caller may cut a box to
    /// what's near. Its middle goes by 20 cm each time.
    Resized,
    /// Twice a frame: how it is, and then with something far off besides.
    Twice,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    pair: usize,
    hands: Hands,
    /// How far the wall is from their pelvises, on the first's right and the second's left. None is told of nothing.
    wall: Option<f32>,
    /// How fast a heavy box comes that goes 20 cm into the second's left arm, in millimetres a tick. None does at 0.
    push: f32,
    /// How far their upper arms swing along the wall, in radians: a sixth of it at the chest besides.
    swing: f32,
    /// How far the second's left upper arm is spread toward the wall and drawn in again, once a second, in radians.
    waves: f32,
    /// Frames a second.
    rate: f32,
    then: Then,
    told: Told,
}

/// A handshake at 60 frames a second.
fn shake(pair: usize, wall: impl Into<Option<f32>>, swing: f32) -> Case {
    Case {
        pair,
        hands: Hands::Shake,
        wall: wall.into(),
        push: 0.0,
        swing,
        waves: 0.0,
        rate: 60.0,
        then: Then::Nothing,
        told: Told::Plainly,
    }
}

/// What was seen from the end of [`STILL`] on, lengths in millimetres.
#[derive(Debug)]
struct Seen {
    /// The most that a free hand went in a tick of 60 beyond its clip, and in how many runs of frames it jumped.
    most: f32,
    jumps: usize,
    /// The most that one was seen to go in such a tick.
    went: f32,
    /// How far a chest was off where its clip has it.
    chest: f32,
    /// How deep anything but a foot was in the wall past what its flesh gives, and in how many frames over 1 mm.
    in_wall: f32,
    in_it: usize,
    /// The same of anything but hands and feet of one in the other, and of each one's arms in their own trunk and thighs.
    in_other: f32,
    in_self: f32,
    /// How far a joint was past its limit, or farther past it than the clip has it, in degrees, and in how many frames over 1°.
    past_limit: f32,
    past_it: usize,
    /// How far a hand was off its place, and in how many frames over 1 mm.
    open: f32,
    open_for: usize,
    lost: usize,
    /// How many solves are said to have spent their work.
    spent: u32,
    /// Where the left hands were in the end.
    rests: [Vec3; 2],
    /// Everything that was drawn, from the first frame on.
    bits: Vec<u32>,
}

/// `pose` as a clip has it `seconds` after it began to play. The swing grows over its first second.
fn playing(pose: &Pose, n: usize, seconds: f32, swing: f32) -> Pose {
    let mut clip = *pose;
    // As shares of the arms' swing: how far the chest turns and bends, and how far the pelvis goes, in metres.
    let (turns, bends, goes) = (0.08 / 0.15, 0.05 / 0.15, 0.02 / 0.15);
    let grown = swing * seconds.clamp(0.0, 1.0);
    let wave = |rate: f32, after: f32| grown * sin(2.0 * PI * rate * seconds + after + n as f32);
    for (id, axis, angle) in [
        (SegmentId::LeftUpperArm, Vec3::X, wave(0.7, 0.0)),
        (SegmentId::RightUpperArm, Vec3::X, wave(0.7, 2.0)),
        (SegmentId::Chest, Vec3::Y, turns * wave(0.4, 1.0)),
        (SegmentId::Chest, Vec3::Z, bends * wave(0.3, 1.0)),
    ] {
        let rotation = &mut clip[id.index()].rotation;
        *rotation *= quat_from_axis_angle(axis, angle);
    }
    clip[0].translation.x += goes * wave(0.3, 0.0);
    clip
}

/// Two ends with the thickness there.
type Capsule = [(Vec3, f32); 2];

/// Somebody's capsules as `pose` has them, where they stand, as thin as their flesh gives, by [`ProxyId`].
fn capsules(body: &Body, at: Frame, pose: &Pose) -> Vec<(ProxyId, Capsule)> {
    let model = Body::in_model(pose);
    let of = |&id: &ProxyId| {
        let proxy = body.proxy(id);
        let regions = body.soft().iter().filter(|region| region.proxy == id);
        let gives = regions.map(|region| region.compression_m).fold(0.0, f32::max);
        let frame = at.then(model[proxy.segment.index()]);
        let end = |end: [f32; 3], radius: f32| (frame.point(end.into()), radius - gives);
        (id, [end(proxy.a, proxy.radius_a), end(proxy.b, proxy.radius_b)])
    };
    ProxyId::ALL.iter().map(of).collect()
}

/// How deep any of some capsules is in any of others, by what's looked at along the first, in millimetres.
fn deep(
    some: &[(ProxyId, Capsule)],
    others: &[(ProxyId, Capsule)],
    counts: fn(ProxyId, ProxyId) -> bool,
) -> f32 {
    let mut deepest = f32::MIN;
    for (one, [(a, thick), (b, thin)]) in some {
        for (_, [(c, wide), (d, narrow)]) in others.iter().filter(|(other, _)| counts(*one, *other)) {
            let line = *d - *c;
            for along in (0..=8).map(|at| at as f32 / 8.0) {
                let point = a.lerp(*b, along);
                let at = ((point - *c).dot(line) / line.length_squared().max(1e-9)).clamp(0.0, 1.0);
                let both = thick + (thin - thick) * along + wide + (narrow - wide) * at;
                deepest = deepest.max(both - point.distance(*c + line * at));
            }
        }
    }
    deepest * 1e3
}

fn is_trunk(id: ProxyId) -> bool {
    use SegmentId as S;
    matches!(id.segment(), S::Pelvis | S::Abdomen | S::Chest | S::LeftThigh | S::RightThigh)
}

fn is_lower_arm(id: ProxyId) -> bool {
    id.segment().is_hand() || matches!(id.segment(), SegmentId::LeftForearm | SegmentId::RightForearm)
}

fn is_foot(id: ProxyId) -> bool {
    matches!(id.segment(), SegmentId::LeftFoot | SegmentId::RightFoot)
}

fn run(case: Case) -> Seen {
    let Case { pair, hands, wall, push, swing, waves, rate, then, told } = case;
    let bodies = kept_bodies::read(BODIES);
    let (bodies, clips): (Vec<_>, Vec<_>) =
        bodies.into_iter().skip(2 * pair).take(2).map(|(_, body, stands)| (Arc::new(body), stands)).unzip();
    let who: Vec<_> = (0..).zip(&bodies).map(|(number, body)| (Who { number, body: 0 }, body)).collect();
    let stands = [0.0, 1.0].map(|n| Frame {
        translation: Vec3::Z * hands.apart() * n,
        rotation: quat_from_axis_angle(Vec3::Y, PI * n),
    });
    let wall_there = wall.map(|wall| Obstacle {
        shape: Solid::Box { half: Vec3::new(0.5, 1.5, 3.0) },
        at: Frame { translation: Vec3::new(-wall - 0.5, 1.5, 0.3), rotation: Quat::IDENTITY },
        key: 4,
    });

    let caps = Caps { groups: 1, size: GroupSize::Six, all_members: 6, responses: 1 };
    let (mut groups, mut work) = (Groups::new(1, caps), Work::new(caps.size));
    let contacts = hands.hold();
    let hold = Hold::new(2, contacts.clone()).expect("a hold");
    groups.hold(&hold, &who, Source::Authored).expect("room for two");

    let mut seen = Seen {
        most: 0.0,
        jumps: 0,
        went: 0.0,
        chest: 0.0,
        in_wall: f32::MIN,
        in_it: 0,
        in_other: f32::MIN,
        in_self: f32::MIN,
        past_limit: 0.0,
        past_it: 0,
        open: f32::MIN,
        open_for: 0,
        lost: 0,
        spent: 0,
        rests: [Vec3::ZERO; 2],
        bits: Vec::new(),
    };
    // Where everything has gone to, and for how many frames more nobody is posed, or what's seen doesn't count.
    let (mut moved, mut paused, mut blind) = (Frame::IDENTITY, 0, 0);
    let (mut next, second) = (Some(then), rate as usize);
    let (mut was, mut jumped) = (None::<[[Vec3; 2]; 2]>, f32::MIN);
    let mut drawn = clips.clone();
    let happens = ((STILL + PLAYS / 2.0) * rate) as usize;
    let mut frame = 0;
    while frame < ((STILL + PLAYS) * rate) as usize {
        let seconds = frame as f32 / rate - STILL;
        if let Some(then) = next.take_if(|_| frame == happens) {
            match then {
                Then::Nothing | Then::Stop(..) => {}
                Then::Pause => paused = second,
                Then::Restart => {
                    groups.restart(2);
                    groups.hold(&hold, &who, Source::Authored).expect("room for two");
                    blind = second;
                }
                Then::Teleport => {
                    let rotation = quat_from_axis_angle(Vec3::Y, PI / 2.0);
                    moved = Frame { translation: Vec3::new(40.0, 0.0, -25.0), rotation };
                }
            }
        }
        let span = if paused > 0 { 0 } else { (GroupClock::SUBTICKS as f32 * 60.0 / rate) as u64 };
        let (stops, given) = if let Then::Stop(at, given) = then { (at, given) } else { (f32::MAX, true) };
        let given = span > 0 && (given || seconds <= stops);
        let mut now: Vec<Pose> = (0..2).map(|n| playing(&clips[n], n, seconds.min(stops), swing)).collect();
        if seconds > stops {
            now.iter_mut().for_each(|pose| pose[0].translation.y += (frame % 2) as f32 * 1e-6);
        }
        let spread = waves * (0.5 - 0.5 * cos(2.0 * PI * seconds.max(0.0)));
        now[1][SegmentId::LeftUpperArm.index()].rotation *= quat_from_axis_angle(Vec3::Z, spread);
        groups.settle(span, |_, _| ());
        for group in groups.groups() {
            let members: Vec<_> = group.members().map(|(key, who)| (key, who.number as usize)).collect();
            for &(key, n) in &members {
                group.pose(key, moved.then(stands[n]), given.then_some((&now[n], [1.0; 4])), span);
            }
            let gone = (push * 1e-3 * 60.0 * seconds.max(0.0)).min(0.2);
            let comes = (push > 0.0).then_some(Obstacle {
                shape: Solid::Box { half: Vec3::new(0.3, 1.5, 0.3) },
                at: Frame { translation: Vec3::new(gone - 0.75, 1.5, 0.75), rotation: Quat::IDENTITY },
                key: 9,
            });
            let mut wall_there = wall_there;
            if let Some(Obstacle { shape: Solid::Box { half }, at, .. }) =
                wall_there.as_mut().filter(|_| told == Told::Resized && frame / 6 % 2 == 1)
            {
                half.x -= 0.2;
                at.translation.x += 0.2;
            }
            let there = wall_there.into_iter().chain(comes);
            let mut there: Vec<_> = there.map(|one| Obstacle { at: moved.then(one.at), ..one }).collect();
            if !there.is_empty() {
                group.stand_among(&there);
            }
            if told == Told::Twice {
                let at = Frame { translation: Vec3::X * 20.0, rotation: Quat::IDENTITY };
                let far = Obstacle { shape: Solid::Capsule { half: 1.0, radius: 0.1 }, at, key: 7 };
                there.push(far);
                group.stand_among(&there);
            }
            group.solve(&mut work);
            for &(key, n) in &members {
                drawn[n] = *group.drawn(key).expect("they have a pose");
            }
        }
        seen.spent += groups.take_counts([&mut work]).solves(SolveFor::Answer).spent;
        groups.close();
        seen.lost += groups.hold_events().iter().filter(|event| event.what != HoldNews::Begun).count();
        let numbers = |frame: &Frame| {
            let Frame { translation: t, rotation: r } = frame;
            [t.x, t.y, t.z, r.x, r.y, r.z, r.w].map(f32::to_bits)
        };
        seen.bits.extend(drawn.iter().flatten().flat_map(numbers));
        let place = |pose: &Pose, id: SegmentId| Body::in_model(pose)[id.index()].translation;
        let off =
            [0, 1].map(|n| place(&drawn[n], SegmentId::Chest).distance(place(&now[n], SegmentId::Chest)));
        seen.chest = seen.chest.max(off[0].max(off[1]) * 1e3);
        let hand = |pose: &Pose| place(pose, SegmentId::LeftHand);
        let hands = [0, 1].map(|n| hand(&drawn[n]));
        seen.rests = hands;
        let beyond = [0, 1].map(|n| hands[n] - hand(&now[n]));
        // The clips stand still in a pause.
        if paused > 0 {
            paused -= 1;
        } else {
            frame += 1;
        }
        if seconds <= 0.0 || blind > 0 {
            blind = blind.saturating_sub(1);
            was = Some([beyond, hands]);
            continue;
        }
        if let Some([were, then]) = was {
            for (now, was) in hands.iter().zip(then) {
                seen.went = seen.went.max(now.distance(was) * 1e3 * rate / 60.0);
            }
            for (now, was) in beyond.iter().zip(were) {
                let went = now.distance(was) * 1e3 * rate / 60.0;
                seen.most = seen.most.max(went);
                if went > JUMP {
                    seen.jumps += usize::from(seconds - jumped > 0.05);
                    jumped = seconds;
                }
            }
        }
        was = Some([beyond, hands]);

        // The wall goes where they go, so it's as if all had stayed.
        let bones = [0, 1].map(|n| capsules(&bodies[n], stands[n], &drawn[n]));
        if let Some(wall) = wall {
            let ends = bones.iter().flatten().filter(|(id, _)| !is_foot(*id)).flat_map(|(_, ends)| ends);
            let in_wall = ends.map(|(at, thick)| (thick - wall - at.x) * 1e3).fold(f32::MIN, f32::max);
            seen.in_wall = seen.in_wall.max(in_wall);
            seen.in_it += usize::from(in_wall > 1.0);
        }
        let apart = |one: ProxyId, other: ProxyId| {
            [one, other].iter().all(|id| !id.segment().is_hand() && !is_foot(*id))
        };
        seen.in_other = seen.in_other.max(deep(&bones[0], &bones[1], apart));
        let mut past_limit = 0.0_f32;
        for (n, bones) in bones.iter().enumerate() {
            let own = deep(bones, bones, |one, other| is_lower_arm(one) && is_trunk(other));
            seen.in_self = seen.in_self.max(own);
            let [past, clips] = [&drawn[n], &now[n]].map(|pose| bodies[n].read_limits(pose));
            for (past, clips) in past.iter().zip(&clips) {
                let [past, clips] = [past, clips].map(|read| read.map_or(0.0, |read| read.past()));
                past_limit = past_limit.max((past - clips).to_degrees());
            }
        }
        seen.past_limit = seen.past_limit.max(past_limit);
        seen.past_it += usize::from(past_limit > 1.0);
        let place = |(n, anchor): (usize, AnchorId)| {
            let anchor = bodies[n].anchor(anchor).expect("everybody has it");
            stands[n].then(Body::in_model(&drawn[n])[anchor.segment.index()]).point(anchor.point.into())
        };
        let gap =
            |contact: &HoldContact| (place(contact.from).distance(place(contact.to)) - contact.slide) * 1e3;
        let open = contacts.iter().map(gap).fold(f32::MIN, f32::max);
        seen.open = seen.open.max(open);
        seen.open_for += usize::from(open > 1.0);
    }
    seen
}

/// Of a hand that goes round and doesn't jump, the worst is 16.6 mm a tick here, or 20.0 with arms that swing by 26°, whose clips
/// go that fast themselves. All of these jumped, by 35 to 41 mm.
fn goes_round(case: Case) {
    let seen = run(case);
    let Seen { most, in_wall, open, lost, spent, .. } = seen;
    eprintln!("{case:?}: {most:.1} mm a tick, {in_wall:.2} mm in the wall, {open:.2} mm open");
    let may = if case.swing < 0.4 { 18.0 } else { 21.0 };
    assert!(most < may, "{case:?}: a free hand went {most} mm in a tick");
    assert!(in_wall < 0.25, "{case:?}: {in_wall} mm deep in the wall");
    assert!(open < 0.5, "{case:?}: the hands that hold are {open} mm apart");
    assert_eq!(lost, 0, "{case:?}: they let go");
    assert_eq!(spent, 0, "{case:?}: an arm on its way is told as one whose solve had no work left");
}

/// Every pair, at the distances where their arms have two places to rest.
#[test]
fn a_free_arm_goes_round_slowly() {
    for (pair, wall, degrees) in [
        (0, 0.28, 8.6_f32),
        (0, 0.30, 17.2),
        (0, 0.35, 25.8),
        (1, 0.25, 8.6),
        (1, 0.28, 25.8),
        (2, 0.25, 8.6),
        (2, 0.25, 17.2),
        (2, 0.28, 25.8),
    ] {
        goes_round(shake(pair, wall, degrees.to_radians()));
    }
}

/// A wall of which another part is told is where it was, and the arms beside it may go no faster for that.
#[test]
fn a_wall_told_in_another_size_hasnt_moved() {
    for (pair, wall, degrees) in [(0, 0.28, 8.6_f32), (0, 0.30, 17.2), (1, 0.25, 8.6), (2, 0.25, 17.2)] {
        goes_round(Case { told: Told::Resized, ..shake(pair, wall, degrees.to_radians()) });
    }
}

/// A wall holds still the hand that a clip waves toward it. The clip goes by 30 to 45 mm a tick meanwhile, so the hand is as far
/// from it, but it hasn't jumped, and isn't to be dragged along. In the last two it does move, and goes no faster than it may:
/// 27 and 31 mm a tick where its clip's own way allows it nothing, and 35 and 33 where only the way that's seen counts.
#[test]
fn a_hand_waved_at_the_wall_lies_still_or_goes_no_faster_than_it_may() {
    for (pair, wall, rate, most) in [
        (1, 0.25, 60.0, 6.0),
        (1, 0.30, 60.0, 12.0),
        (2, 0.25, 60.0, 4.0),
        (1, 0.25, 30.0, 6.0),
        (1, 0.25, 144.0, 6.0),
        (0, 0.30, 60.0, 24.0),
        (0, 0.40, 60.0, 28.5),
    ] {
        let case = Case { waves: 0.9, rate, ..shake(pair, wall, 0.0) };
        let Seen { went, in_wall, open, lost, .. } = run(case);
        eprintln!("{case:?}: {went:.1} mm a tick, {in_wall:.2} mm in the wall, {open:.2} mm open");
        assert!(went < most, "{case:?}: the hand went {went} mm in a tick");
        assert!(in_wall < 0.25, "{case:?}: {in_wall} mm deep in the wall");
        assert!(open < 0.25, "{case:?}: the hands that hold are {open} mm apart");
        assert_eq!(lost, 0, "{case:?}: they let go");
    }
}

/// A heavy box pushes the arm aside. Were the arm held back against it, the chest would give way, by 46 to 83 mm. Nor is it
/// forgotten that the box moved as the group is told of something else before it solves.
#[test]
fn what_comes_at_an_arm_moves_the_arm() {
    for push in [10.0, 20.0, 30.0] {
        for told in [Told::Plainly, Told::Twice] {
            let case = Case { push, told, ..shake(0, None, 0.0) };
            let Seen { chest, open, lost, .. } = run(case);
            eprintln!("{case:?}: the chest {chest:.1} mm off, {open:.2} mm open");
            assert!(chest < 40.0, "{case:?}: a chest was {chest} mm off its clip");
            assert_eq!(lost, 0, "{case:?}: they let go");
        }
    }
}

/// An arm that's on its way round as the clips stop gets there, though nothing new is given and its group could rest. Were it
/// to rest then, the arm would stay 73 to 141 mm from there.
#[test]
fn an_arm_gets_round_after_the_clips_stop() {
    for (pair, wall, degrees, at) in
        [(0, 0.28, 25.8_f32, 4.6), (0, 0.30, 17.2, 3.6), (1, 0.25, 25.8, 4.1), (2, 0.25, 25.8, 4.1)]
    {
        let case = shake(pair, wall, degrees.to_radians());
        let [rests, goes_on] =
            [false, true].map(|given| run(Case { then: Then::Stop(at, given), ..case }).rests);
        for (n, (rests, goes_on)) in rests.iter().zip(goes_on).enumerate() {
            let off = rests.distance(goes_on) * 1e3;
            eprintln!("{case:?}, stopped after {at} s: hand {n} rests {off:.1} mm from where it would go");
            assert!(off < 5.0, "{case:?}, stopped after {at} s: hand {n} rests {off} mm from there");
        }
    }
}

/// How often they're drawn changes nothing about it, nor does what breaks the clips off: none of it is kept.
#[test]
fn at_any_rate_and_after_any_break() {
    let case = shake(0, 0.30, f32::to_radians(17.2));
    for rate in [30.0, 144.0] {
        goes_round(Case { rate, ..case });
    }
    for then in [Then::Pause, Then::Restart, Then::Teleport] {
        goes_round(Case { then, ..case });
    }
}

/// With no wall near, no free hand of a handshake jumps, and a wall that nobody comes to changes no bit.
#[test]
fn with_no_wall_near_nothing_jumps() {
    for (pair, people) in PAIRS.into_iter().enumerate() {
        let case = shake(pair, None, f32::to_radians(25.8));
        let alone = run(case);
        assert!(alone.most < 10.0, "{people}: a free hand went {} mm in a tick", alone.most);
        let far = run(Case { wall: Some(3.0), ..case });
        assert!(far.bits == alone.bits, "{people}: a wall 3 m away moved somebody");
    }
}

/// Hundreds of scenes, as a table: what a change to how an arm goes round does, set beside the same from before it.
#[test]
#[ignore = "two minutes, and it only prints"]
fn figures() {
    for hands in [Hands::Shake, Hands::Embrace] {
        for (degrees, rate) in
            [(4.0, 60.0), (8.6, 60.0), (17.2, 60.0), (25.8, 60.0), (8.6, 30.0), (8.6, 144.0), (17.2, 144.0)]
        {
            for (pair, people) in PAIRS.into_iter().enumerate() {
                let walls = [0.18, 0.20, 0.22, 0.25, 0.28, 0.30, 0.32, 0.35, 0.40].map(Some);
                for wall in std::iter::once(None).chain(walls) {
                    let swing = f32::to_radians(degrees);
                    let seen = run(Case {
                        pair,
                        hands,
                        wall,
                        push: 0.0,
                        swing,
                        waves: 0.0,
                        rate,
                        then: Then::Nothing,
                        told: Told::Plainly,
                    });
                    let Seen { most, jumps, in_wall, in_it, in_other, in_self, .. } = seen;
                    let Seen { past_limit, past_it, open, open_for, lost, bits, .. } = seen;
                    let bits = bits
                        .iter()
                        .fold(0_u64, |hash, &bit| (hash ^ u64::from(bit)).wrapping_mul(0x0100_0000_01b3));
                    eprintln!(
                        "{hands:?}, {people}, {degrees}°, {rate} fps, wall {wall:?}: {most:.1} mm a tick, {jumps} jumps; in the \
                         wall {in_wall:.2} mm, {in_it} frames; in the other {in_other:.2}, in themselves {in_self:.2}; \
                         past a limit {past_limit:.3}°, {past_it} frames; open {open:.2} mm, {open_for} frames; lost {lost}; {bits:016x}"
                    );
                }
            }
        }
    }
}
