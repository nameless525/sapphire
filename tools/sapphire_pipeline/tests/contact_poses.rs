//! Shipped people in contact (M7 I4): six bodies, two by two, in the pose their idle clip begins with, and the contact
//! solver run until it settles. Its poses are held to those that the solver's prototype came to on the same bodies, in
//! `contact_poses.txt` beside this, and what each answer costs to what it did. Where the prototype went another way, that
//! file says why, and has the crate's own.
//!
//! **The bodies are kept too,** in `contact_bodies.txt`: what the solver reads of each, and how it stands. A body's limits
//! come from every clip on its skeleton, so the ones that ship change with any of those, and the record would with them.
//! These don't, so only the solver can move a case.
//!
//! **When the solver changes on purpose,** `every_case_ends_where_it_did` fails and names each case with how far off it
//! is. Run this file's ignored test, which writes `contact_poses.txt` from the solver as it is, and say in the change that
//! it did:
//!
//! ```sh
//! cargo test -p sapphire_pipeline --test contact_poses -- --ignored --nocapture
//! ```
//!
//! It prints first how far each case has moved and how much dearer it is, and it fails once it has written anything new, so
//! that cargo shows them: read that before you keep what it wrote. The prototype isn't in this repository, so from then on
//! the file holds the solver to itself, and `STOPS_SHORT` is empty. For bodies as they ship now set
//! `SAPPHIRE_BAKE_CONTACT_BODIES`: then it writes `contact_bodies.txt` too, and never otherwise. Do that only while
//! `every_case_ends_where_it_did` passes, or nobody can tell what the bodies changed from what the solver did.
//!
//! Each case is solved with bodies free to be in each other, and again with them kept apart. Three more are solved only
//! kept apart: an embrace, a palm on one's own chest, and palms on a table.
//!
//! Huddles and rows of three to eight aren't held to a pose, only to [`Room`]: they fill it as nothing else does. They
//! are of the bodies as they ship, cooked here, since a room has to hold those. The same groups also play the first ticks of
//! their clips, each going on from the last, for what a room lets a solve work.
//!
//! And two by two, as they ship, one is hit while they shake hands, by the game's own blows.

#![expect(clippy::print_stderr, reason = "how far off each case is, is the figure owed")]

use std::f32::consts::PI;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use sapphire_anim::{Clip, HitTaken, Skeleton};
use sapphire_assets::physique::body_on;
use sapphire_body::{AnchorId, Body, Frame, Physique, SegmentId};
use sapphire_contact::{
    Contact, ContactEnd, ContactFlags, ContactId, ContactKind, ContactLoad, ContactSpec, Endpoint,
    GroupClock, MemberKey, Motion, Request, Source, SupportMode,
};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_interaction::{Caps, GroupSize, Groups, Who, Work};
use sapphire_math::det::{
    quat_angle_between, quat_from_axis_angle, quat_mul, quat_normalize, quat_rotate, sin, sin_cos,
};
use sapphire_math::{Mat4, Quat, Transform, Vec2, Vec3};
use sapphire_pipeline::cook::{Cook, CookReport};
use sapphire_ragdoll::RagdollReactions;

#[path = "support/characters.rs"]
mod characters;
#[path = "support/kept_bodies.rs"]
mod kept_bodies;

use characters::{TestDir, aligned, characters, cook_tree};
use kept_bodies::Pose;

/// The most that a place on a body may be from where the file has it, in millimetres.
const NEAR: f32 = 0.1;

/// What's left of a pose's distance from the file when that was written from it: the file has hundredths of a millimetre.
const SAME: f32 = 0.01;

/// The most that an answer's cost may differ from the file's, as a share of it.
const COST_NEAR: f32 = 1e-3;

/// The cases that end farther off, and the most each may, in millimetres. The file has where the prototype stood when
/// nothing moved any more, and the crate stops once it reckons less than a millimetre is left (`SETTLED_WAY` in its
/// `tuning.rs`). Where steps shrink slowly, some of that is, and which step it stops at hangs on rounding. So each has the
/// most of 400 tries whose targets lay up to a thousandth of a millimetre from the case's, measured when arms began to give
/// (`arms.rs` there). Run on in `f64` until nothing moves, every case that the file has from the prototype ended within
/// 0.01 mm then. Those whose most is over [`NEAR`] are here, wherever they end now. One that ends where the file has it
/// ([`SAME`]) was recorded from the crate since, and leaves this list.
///
/// Nothing says so when a case gets better: it keeps the most it's given here until the 400 tries are run again.
const STOPS_SHORT: &[(&str, f32)] = &[
    ("hero wren: a handshake out of reach", 0.11),
    ("hero wren: five hold one", 0.21),
    ("hero wren: seven hold one", 0.19),
    ("character dockhand: a handshake out of reach", 0.56),
    ("character dockhand: one alone on low ground", 0.11),
    ("character dockhand: a ring of six", 0.23),
    ("character dockhand: five hold one", 0.41),
    ("character dockhand: seven hold one", 0.42),
    ("lady porter: a handshake out of reach", 0.32),
    ("lady porter: one alone on low ground", 0.19),
    ("lady porter: five hold one", 0.35),
    ("lady porter: seven hold one", 0.20),
    ("hero wren: a handshake out of reach, kept apart", 0.15),
    ("hero wren: leaning back to back, kept apart", 0.24),
    ("hero wren: five hold one, kept apart", 1.63),
    ("character dockhand: a handshake at half weight, kept apart", 0.12),
    ("character dockhand: a handshake out of reach, kept apart", 0.58),
    ("character dockhand: one alone on low ground, kept apart", 0.18),
    ("lady porter: a handshake out of reach, kept apart", 0.30),
    ("lady porter: leaning back to back, kept apart", 0.20),
    ("lady porter: one alone on low ground, kept apart", 0.19),
    ("lady porter: five hold one, kept apart", 0.61),
    ("lady porter: seven hold one, kept apart", 0.29),
];

/// Who meets whom: a body and the clip it stands in, twice.
const PAIRS: [[(&str, &str); 2]; 3] = [
    [("hero", "idle_combat"), ("wren", "idle_combat")],
    [("character", "idle"), ("dockhand", "stand")],
    [("lady", "stand"), ("porter", "look_around")],
];

/// Set, the ignored test takes the bodies as they ship now.
const NEW_BODIES: &str = "SAPPHIRE_BAKE_CONTACT_BODIES";

/// How long the groups play, in ticks of a sixtieth of a second. In 54 other groups the dearest of 60 ticks took 2.1, 3.0
/// and 8.7 million of work for four, six and eight, and the dearest of the first ten 2.0, 2.9 and 8.7.
const PLAYS: usize = 60;

struct Someone {
    name: &'static str,
    body: Body,
    stands: Pose,
    /// Their clip's first [`PLAYS`] ticks. The bodies that are kept have none.
    plays: Vec<Pose>,
}

fn poses_file() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contact_poses.txt")
}

fn bodies_file() -> PathBuf {
    poses_file().with_file_name("contact_bodies.txt")
}

/// The file of everybody of [`PAIRS`] as they were when the record was begun.
fn kept() -> String {
    fs::read_to_string(bodies_file()).unwrap_or_else(|error| {
        panic!(
            "{error}: contact_bodies.txt. Restore it, or see the top of this file for how to take new bodies"
        )
    })
}

/// Everybody that such a file has.
fn everybody_in(file: &str) -> Vec<Someone> {
    let bodies = kept_bodies::read(file);
    assert!(bodies.iter().map(|body| body.0).eq(PAIRS.iter().flatten().map(|&(name, _)| name)));
    (PAIRS.iter().flatten().zip(bodies))
        .map(|(&(name, _), (_, body, stands))| Someone { name, body, stands, plays: Vec::new() })
        .collect()
}

/// What [`everybody_in`] reads.
fn written(everybody: &[Someone]) -> String {
    let mut text = String::from(
        "# The six bodies that `contact_poses.rs` solves for, and how each stands: what the contact solver reads of them.\n\
         # `support/kept_bodies.rs` says what each line holds.\n",
    );
    for Someone { name, body, stands, .. } in everybody {
        kept_bodies::write(&mut text, name, body, stands);
    }
    text
}

/// Everybody of [`PAIRS`] as they ship, cooked once for the whole binary.
fn everybody() -> &'static [Someone] {
    static EVERYBODY: OnceLock<Vec<Someone>> = OnceLock::new();
    EVERYBODY.get_or_init(|| {
        let (tree, out) = (characters(), TestDir::new("contact_poses"));
        let report =
            cook_tree(&tree.0, &out.0, None, Cook::Desktop).unwrap_or_else(|error| panic!("{error:?}"));
        PAIRS.iter().flatten().map(|&(name, clip)| someone(&report, name, clip)).collect()
    })
}

/// `name`'s body, as `clip` begins on it and goes on, over and over if it's short.
fn someone(report: &CookReport, name: &'static str, clip: &str) -> Someone {
    let read = |path: &Path| aligned(&fs::read(path).unwrap());
    let of = |extension: &'static str| {
        report.assets.iter().filter(move |asset| asset.output.extension().is_some_and(|e| e == extension))
    };
    let physique = of("sphysique").find(|asset| asset.output.file_stem().unwrap() == name).expect("its body");
    let physique = Physique::from_cooked(&read(&physique.output)).unwrap();
    let rig = physique.rig;
    let bytes = read(&report.assets.iter().find(|asset| asset.id == rig).expect("its rig").output);
    let skeleton = Skeleton::read(&bytes).unwrap();
    let rest: Vec<Transform> = sapphire_anim::rest_pose(skeleton);
    let mut joints = vec![rest.clone(); PLAYS];
    let found = of("sclip").any(|asset| {
        let bytes = read(&asset.output);
        let clip = Clip::read(&bytes)
            .ok()
            .filter(|found| found.name.as_str() == clip && found.check_skeleton(skeleton).is_ok());
        if let Some(clip) = clip {
            for (tick, joints) in joints.iter_mut().enumerate() {
                let seconds = tick as f32 / 60.0;
                let whole = if clip.duration() > 0.0 { seconds % clip.duration() } else { 0.0 };
                sapphire_anim::sample(clip, clip.position(whole), &rest, joints);
            }
        }
        clip.is_some()
    });
    assert!(found, "{clip} on {name}'s rig");
    let body = body_on(physique, rig, skeleton).unwrap().expect("a body");
    let plays: Vec<_> = joints.iter().map(|joints| body.segments_from_joints(joints)).collect();
    Someone { name, body, stands: plays[0], plays }
}

/// What one case asks.
struct Case<'a> {
    name: &'static str,
    who: Vec<&'a Someone>,
    /// Where each stands (x, z and the way they face).
    at: Vec<(f32, f32, f32)>,
    targets: Vec<Pose>,
    goals: Vec<Goal>,
    obstacles: Vec<Obstacle>,
    /// Whether bodies are kept apart.
    apart: bool,
}

impl<'a> Case<'a> {
    /// `who` in turns at the places `at`, with their feet planted where they are.
    fn new(name: &'static str, who: &[&'a Someone], at: &[(f32, f32, f32)]) -> Self {
        let who: Vec<_> = (0..at.len()).map(|member| who[member % who.len()]).collect();
        let mut case = Self {
            name,
            targets: who.iter().zip(at).map(|(who, &at)| placed(who.stands, at)).collect(),
            at: at.to_vec(),
            who,
            goals: Vec::new(),
            obstacles: Vec::new(),
            apart: false,
        };
        for member in 0..at.len() {
            case.plant(member, [0.0; 2]);
        }
        case
    }

    /// Everybody as they are `tick` ticks on in their clips. What they hold and stand on stays.
    fn play(&mut self, tick: usize) {
        for ((target, who), &at) in self.targets.iter_mut().zip(&self.who).zip(&self.at) {
            *target = placed(who.plays[tick], at);
        }
    }

    fn on(&self, member: usize, anchor: &str) -> Site {
        let anchor = self.who[member].body.anchor(AnchorId::named(anchor).expect(anchor)).unwrap();
        let [point, normal, tangent] = [anchor.point, anchor.normal, anchor.tangent].map(Vec3::from);
        Site::On { member: member as u8, segment: anchor.segment, place: Place { point, normal, tangent } }
    }

    fn add(&mut self, ends: [Site; 2], kind: ContactKind) {
        let (flags, weight, key) = (ContactFlags::NONE, ContactLoad::FULL, self.goals.len() as u64);
        self.goals.push(Goal { ends, kind, flags, gap: 0.0, slide: 0.0, weight, key });
    }

    /// Lays a palm there, where it may slide by 5 cm.
    fn lay(&mut self, a: (usize, &str), there: Site) {
        self.add([self.on(a.0, a.1), there], ContactKind::Touch);
        self.goals.last_mut().unwrap().slide = 0.05;
    }

    /// The palm of `member` that is nearer to `other`.
    fn palm_by(&self, member: usize, other: usize) -> &'static str {
        let hands = Body::in_model(&self.targets[member]);
        let far =
            |hand: SegmentId| hands[hand.index()].translation.distance(self.targets[other][0].translation);
        if far(SegmentId::LeftHand) < far(SegmentId::RightHand) { "palm_l" } else { "palm_r" }
    }

    /// Lays the nearer palm of `member` on `other`, on whichever of these places is farther from them.
    fn reach_over(&mut self, member: usize, other: usize, places: &[&str]) {
        let own = self.targets[member][0].translation;
        let far = |place: &&&str| {
            let Site::On { segment, place, .. } = self.on(other, place) else { unreachable!() };
            Body::in_model(&self.targets[other])[segment.index()].point(place.point).distance(own)
        };
        let farther = |a: &&&str, b: &&&str| far(a).total_cmp(&far(b));
        let there = self.on(other, places.iter().max_by(farther).unwrap());
        self.lay((member, self.palm_by(member, other)), there);
    }

    fn grip(&mut self, a: (usize, &str), b: (usize, &str)) {
        self.add([self.on(a.0, a.1), self.on(b.0, b.1)], ContactKind::Grip);
    }

    /// Holds both feet where the target has them, `lift` higher under the left and under the right.
    fn plant(&mut self, member: usize, lift: [f32; 2]) {
        for (anchor, lift) in
            [("heel_l", lift[0]), ("ball_l", lift[0]), ("heel_r", lift[1]), ("ball_r", lift[1])]
        {
            let foot = self.on(member, anchor);
            let Site::On { segment, place: Place { point, normal, tangent }, .. } = foot else {
                unreachable!()
            };
            let frame = Body::in_model(&self.targets[member])[segment.index()];
            let turned = |v| quat_rotate(frame.rotation, v);
            let point = frame.point(point) + Vec3::Y * lift;
            let ground = Place { point, normal: -turned(normal), tangent: turned(tangent) };
            self.add([foot, Site::At(ground)], ContactKind::Support);
        }
    }

    /// Solves it, going on from `starts` if there are any.
    fn solve(&self, starts: &[Start], iterations: u8, scratch: &mut Scratch, out: &mut Solution) -> Report {
        let members: Vec<_> = (self.who.iter().zip(&self.targets).enumerate())
            .map(|(member, (who, target))| Member {
                body: &who.body,
                target,
                free: Free::ALL,
                solid: true,
                start: starts.get(member),
                pace: None,
            })
            .collect();
        solve(
            &Problem {
                members: &members,
                goals: &self.goals,
                obstacles: &self.obstacles,
                keep_out: self.apart,
                iterations,
            },
            scratch,
            out,
        )
        .unwrap()
    }
}

/// `pose` at a place, turned the way that one faces.
fn placed(mut pose: Pose, (x, z, yaw): (f32, f32, f32)) -> Pose {
    let turn = quat_from_axis_angle(Vec3::Y, yaw);
    pose[0].translation = quat_rotate(turn, pose[0].translation) + Vec3::new(x, 0.0, z);
    pose[0].rotation = quat_normalize(quat_mul(turn, pose[0].rotation));
    pose
}

/// `count` places round a circle, facing in, one every `count`th of the way round.
fn circle(count: usize, radius: f32) -> impl Iterator<Item = (f32, f32, f32)> {
    (0..count).map(move |at| {
        let round = at as f32 / count as f32 * 2.0 * PI;
        let (sin, cos) = sin_cos(round);
        (radius * sin, radius * cos, round + PI)
    })
}

/// What a pair does twice over.
fn both_ways(pair: [&Someone; 2]) -> Vec<Case<'_>> {
    let facing = |apart: f32| [(0.0, 0.0, 0.0), (0.0, apart, PI)];
    let handshake = |name, apart, weight| {
        let mut case = Case::new(name, &pair, &facing(apart));
        case.grip((0, "palm_r"), (1, "palm_r"));
        let hands = case.goals.last_mut().unwrap();
        (hands.flags, hands.weight) = (ContactFlags::ALIGN_NORMAL, ContactLoad::from_share(weight).unwrap());
        case
    };
    let mut cases = vec![
        handshake("a handshake", 0.8, 1.0),
        handshake("a handshake at half weight", 0.8, 0.5),
        handshake("a handshake out of reach", 1.9, 1.0),
    ];

    let mut leaning = Case::new("leaning back to back", &pair, &facing(-0.45));
    leaning.grip((0, "upper_back"), (1, "upper_back"));
    let mut alone = Case::new("one alone on low ground", &pair, &[(0.0, 0.0, 0.0)]);
    alone.goals.clear();
    alone.plant(0, [-0.25, 0.05]);

    let mut ring = Case::new("a ring of six", &pair, &circle(6, 0.95).collect::<Vec<_>>());
    // Each faces in, so the next one round is beside the hand on that side.
    let hand = ring.palm_by(0, 1);
    let other = if hand == "palm_l" { "palm_r" } else { "palm_l" };
    for member in 0..6 {
        ring.grip((member, hand), ((member + 1) % 6, other));
    }

    let round_one =
        |count, radius| [(0.0, 0.0, 0.0)].into_iter().chain(circle(count, radius)).collect::<Vec<_>>();
    let mut five = Case::new("five hold one", &pair, &round_one(5, 0.75));
    for (at, held) in
        ["sternum", "shoulder_top_l", "upper_back", "scapula_l", "shoulder_top_r"].iter().enumerate()
    {
        five.grip((at + 1, "palm_r"), (0, held));
    }
    let mut seven = Case::new("seven hold one", &pair, &round_one(7, 0.85));
    let held = [
        ["chest_front_l", "chest_front_r"],
        ["shoulder_top_l", "upper_arm_l"],
        ["elbow_l", "waist_l"],
        ["scapula_l", "mid_back"],
        ["scapula_r", "lower_back"],
        ["elbow_r", "waist_r"],
        ["shoulder_top_r", "upper_arm_r"],
    ];
    for (at, [right, left]) in held.into_iter().enumerate() {
        seven.grip((at + 1, "palm_r"), (0, right));
        seven.grip((at + 1, "palm_l"), (0, left));
    }
    cases.extend([leaning, alone, ring, five, seven]);
    cases
}

/// What a pair does only kept apart.
fn kept_apart(pair: [&Someone; 2]) -> Vec<Case<'_>> {
    let mut embrace = Case::new("an embrace", &pair, &[(0.0, 0.0, 0.0), (0.0, 0.32, PI)]);
    for (palm, waist) in [("palm_l", "waist_r"), ("palm_r", "waist_l")] {
        embrace.lay((0, palm), embrace.on(1, waist));
    }
    for (palm, shoulder) in [("palm_l", "shoulder_top_r"), ("palm_r", "shoulder_top_l")] {
        embrace.lay((1, palm), embrace.on(0, shoulder));
    }

    let alone = |name| Case::new(name, &pair, &[(0.0, 0.0, 0.0)]);
    let mut chest = alone("a palm on their own chest");
    chest.lay((0, "palm_r"), chest.on(0, "sternum"));
    chest.goals.last_mut().unwrap().flags = ContactFlags::ALIGN_NORMAL;

    let mut table = alone("palms on a table");
    let hip = table.targets[0][0].translation;
    let (top, edge) = (hip.y - 0.035, hip.z + 0.2);
    let half = Vec3::new(0.6, 0.02, 0.3);
    let at = Frame { translation: Vec3::new(0.0, top - half.y, edge + half.z), rotation: Quat::IDENTITY };
    table.obstacles.push(Obstacle { shape: Solid::Box { half }, at, key: 0 });
    let x_of = |hand: SegmentId| Body::in_model(&table.targets[0])[hand.index()].translation.x;
    let left = if x_of(SegmentId::LeftHand) > x_of(SegmentId::RightHand) { 0.18 } else { -0.18 };
    for (palm, x) in [("palm_l", left), ("palm_r", -left)] {
        let point = Vec3::new(x, top, edge + 0.13);
        table.lay((0, palm), Site::At(Place { point, normal: Vec3::Y, tangent: Vec3::Z }));
        table.goals.last_mut().unwrap().flags = ContactFlags::ALIGN_NORMAL;
    }
    vec![embrace, chest, table]
}

/// Groups as close as people stand, whoever begins: rings with their arms over the neighbours' shoulders, and rows with
/// their arms round them.
fn close_groups() -> Vec<Case<'static>> {
    let mut cases = Vec::new();
    for from in 0..6 {
        let who: Vec<_> = everybody().iter().cycle().skip(from).take(6).collect();
        for count in 3..=8 {
            let radius = (0.24 / sin(PI / count as f32)).max(0.35);
            let mut ring = Case::new("a huddle", &who, &circle(count, radius).collect::<Vec<_>>());
            for member in 0..count {
                for other in [member + 1, member + count - 1] {
                    ring.reach_over(member, other % count, &["shoulder_top_l", "shoulder_top_r"]);
                }
            }
            let at: Vec<_> = (0..count).map(|member| (0.45 * member as f32, 0.0, 0.0)).collect();
            let mut row = Case::new("a row", &who, &at);
            for right in 1..count {
                row.reach_over(right - 1, right, &["lower_back"]);
                row.reach_over(right, right - 1, &["scapula_l"]);
            }
            cases.extend([ring, row].map(|case| Case { apart: true, ..case }));
        }
    }
    cases
}

/// The places of a member that the file has: six segments' joints, and a place 0.1 m from each along its x.
fn places(pose: &Pose) -> Vec<Vec3> {
    use SegmentId as S;
    let frames = Body::in_model(pose);
    [S::Pelvis, S::Head, S::LeftHand, S::RightHand, S::LeftFoot, S::RightFoot]
        .into_iter()
        .flat_map(|id| [Vec3::ZERO, Vec3::X * 0.1].map(|place| frames[id.index()].point(place)))
        .collect()
}

/// A case as the file has it.
struct Recorded<'a> {
    name: &'a str,
    cost: f32,
    /// Each member's [`places`].
    poses: Vec<Vec<Vec3>>,
}

fn read_poses(file: &str) -> Vec<Recorded<'_>> {
    let mut recorded: Vec<Recorded<'_>> = Vec::new();
    for line in file.lines().filter(|line| !line.starts_with('#')) {
        if let Some(name) = line.strip_prefix("case ") {
            recorded.push(Recorded { name, cost: f32::NAN, poses: Vec::new() });
            continue;
        }
        let case = recorded.last_mut().expect("a case's name first");
        if let Some(cost) = line.strip_prefix("cost ") {
            case.cost = cost.parse().unwrap();
        } else {
            let numbers: Vec<f32> = line.split(' ').map(|n| n.parse::<f32>().unwrap() * 1e-5).collect();
            case.poses.push(numbers.as_chunks::<3>().0.iter().copied().map(Vec3::from).collect());
        }
    }
    recorded
}

/// A case solved: its name in the file, what the solver says of it, and its members' places.
type Solved = (String, Report, Vec<Vec<Vec3>>);

/// Every case of every pair of `everybody`.
fn solved(everybody: &[Someone]) -> Vec<Solved> {
    let (mut scratch, mut out) = (Scratch::new(Room::EIGHT), Solution::new(Room::EIGHT));
    let mut solved = Vec::new();
    for pair in everybody.as_chunks::<2>().0 {
        let pair = pair.each_ref();
        let apart =
            both_ways(pair).into_iter().chain(kept_apart(pair)).map(|case| Case { apart: true, ..case });
        for case in both_ways(pair).into_iter().chain(apart) {
            let report = case.solve(&[], 200, &mut scratch, &mut out);
            let poses = (0..case.who.len()).map(|member| places(out.pose(member).try_into().unwrap()));
            solved.push((
                format!(
                    "{} {}: {}{}",
                    pair[0].name,
                    pair[1].name,
                    case.name,
                    if case.apart { ", kept apart" } else { "" }
                ),
                report,
                poses.collect(),
            ));
        }
    }
    solved
}

/// How far a case ends from where the file has it, in millimetres, and how much dearer it is, as a share. It says so.
fn change((name, report, poses): &Solved, Recorded { cost, poses: before, .. }: &Recorded<'_>) -> [f32; 2] {
    assert_eq!(poses.len(), before.len(), "{name}");
    let places = poses.iter().flatten().zip(before.iter().flatten());
    let off = places.map(|(a, b)| a.distance(*b)).fold(0.0, f32::max) * 1e3;
    let dearer = report.cost / cost - 1.0;
    eprintln!(
        "{name}: {off:.3} mm off, {} iterations, cost {} ({dearer:+.1e})",
        report.iterations, report.cost
    );
    [off, dearer]
}

#[test]
fn the_kept_bodies_are_read_as_they_were_written() {
    assert_eq!(written(&everybody_in(&kept())), kept());
}

#[test]
fn every_case_ends_where_it_did() {
    let file = fs::read_to_string(poses_file()).unwrap();
    let recorded = read_poses(&file);
    let mut wrong = Vec::new();
    let solved = solved(&everybody_in(&kept()));
    assert_eq!(solved.len(), recorded.len());
    for (case, recorded) in solved.iter().zip(&recorded) {
        let (name, report, _) = case;
        assert_eq!(name, recorded.name);
        let [off, dearer] = change(case, recorded);
        let listed = STOPS_SHORT.iter().find(|(short, _)| short == name).map(|&(_, most)| most);
        let near = off <= listed.unwrap_or(NEAR) && dearer.abs() < COST_NEAR;
        if !near || !report.settled || report.past_limit > 1e-4 || report.deepest > 1e-3 {
            wrong.push(format!("{name}: {off:.3} mm off, {dearer:+.1e} dearer, {report:?}"));
        } else if listed.is_some() && off <= SAME {
            wrong.push(format!("{name}: {off:.3} mm off, so it leaves STOPS_SHORT"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A room holds every limit and pair of the closest group of its size, in what a tick has for iterations. No step takes a
/// limb through another, and the stock of rounds is enough.
#[test]
fn close_groups_fit_their_rooms() {
    let rooms = [Room::FOUR, Room::SIX, Room::EIGHT];
    let mut benches = rooms.map(|room| (room, Scratch::new(room), Solution::new(room)));
    let mut wrong = Vec::new();
    for case in close_groups() {
        let count = case.who.len();
        let (_, scratch, out) = benches.iter_mut().find(|(room, ..)| room.members >= count).unwrap();
        for iterations in [4, 8] {
            let report = case.solve(&[], iterations, scratch, out);
            if report.left_out > 0 || report.crossing | report.gave_up != 0 {
                wrong.push(format!("{} of {count} from {}: {report:?}", case.name, case.who[0].name));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of them, {wrong:#?}", wrong.len());
}

/// Hardly a solve leaves a row out while such a group plays its clips, each tick going on from the last, and none uses up
/// the work that its room lets it do. That can take more than a solve from the clips. Seven tenths of each limit is enough
/// for these, and half isn't in the smallest and the largest room.
#[test]
fn close_groups_have_work_left() {
    let rooms = [Room::FOUR, Room::SIX, Room::EIGHT];
    let mut benches = rooms.map(|room| (room, Scratch::new(room), Solution::new(room)));
    let (mut wrong, mut full) = (Vec::new(), 0);
    for mut case in close_groups() {
        let count = case.who.len();
        let (_, scratch, out) = benches.iter_mut().find(|(room, ..)| room.members >= count).unwrap();
        let mut starts = Vec::new();
        for tick in 0..PLAYS {
            case.play(tick);
            let report = case.solve(&starts, 8, scratch, out);
            starts = (0..count).map(|member| scratch.start(member)).collect();
            full += usize::from(report.left_out > 0);
            // One that has used it up gives up, or takes fewer steps than it was asked for.
            if report.gave_up | report.crossing != 0 || !report.settled && report.iterations < 8 {
                let who = case.who[0].name;
                wrong.push(format!("{} of {count} from {who}, tick {tick}: {report:?}", case.name));
            }
        }
    }
    eprintln!("{full} solves left some rows out");
    assert!(wrong.is_empty(), "{} of them, {wrong:#?}", wrong.len());
    // Of 4,320 it was 3 when arms began to give, and 705 in rooms with 340, 260 and 210 rows. Two in those went through
    // each other.
    assert!(full <= 10, "{full} solves left some rows out, so the rooms are getting too small");
}

/// Two who shake hands, a frame of a tick at a time.
struct Pair {
    groups: Groups,
    work: Work,
    who: [(Arc<Body>, Pose); 2],
    /// What's drawn of each, where they stand.
    drawn: [Pose; 2],
}

impl Pair {
    /// Their hands have met.
    fn shaking(pair: [&Someone; 2]) -> Self {
        let size = GroupSize::Four;
        let mut groups = Groups::new(1, Caps { groups: 1, size, all_members: 2, responses: 1 });
        let group = groups.create_group().unwrap();
        let who = pair.map(|one| (Arc::new(one.body.clone()), one.stands));
        let members = [0, 1].map(|n| groups.add_member(group, Self::name(n), &who[n].0).unwrap());
        let mut pair = Self { groups, work: Work::new(size), drawn: who.each_ref().map(|who| who.1), who };
        pair.frame();
        pair.groups.want(group, Source::Authored, &[grip(members)]).unwrap();
        (0..60).for_each(|_| pair.frame());
        pair
    }

    fn name(number: usize) -> Who {
        Who { number: number as u64, body: 0 }
    }

    fn frame(&mut self) {
        let tick = u64::from(GroupClock::SUBTICKS);
        self.groups.settle(tick, |_, _| {});
        let group = &mut self.groups.groups()[0];
        for (member, who) in group.members().collect::<Vec<_>>() {
            let number = who.number as usize;
            group.pose(member, root(number), Some((&self.who[number].1, [1.0; 4])), tick);
        }
        group.solve(&mut self.work);
        for (member, who) in group.members() {
            let mut drawn = *group.drawn(member).unwrap();
            drawn[0] = root(who.number as usize).then(drawn[0]);
            self.drawn[who.number as usize] = drawn;
        }
        self.groups.close();
    }

    /// How far their palms are drawn apart, in metres.
    fn hands(&self) -> f32 {
        let palm = |number: usize| {
            let palm = self.who[number].0.anchor(AnchorId::named("palm_r").unwrap()).unwrap();
            Body::in_model(&self.drawn[number])[palm.segment.index()].point(Vec3::from_array(palm.point))
        };
        palm(0).distance(palm(1))
    }
}

/// Where each of two stands who shake hands.
fn root(number: usize) -> Frame {
    let facing = if number == 0 { 0.0 } else { PI };
    Frame { translation: Vec3::Z * (0.8 * number as f32), rotation: quat_from_axis_angle(Vec3::Y, facing) }
}

fn grip(members: [MemberKey; 2]) -> Request {
    let anchor = AnchorId::named("palm_r").unwrap();
    let [a, b] = members.map(|member| ContactEnd::Anchor { member, anchor });
    let contact = Contact::new(ContactSpec {
        id: ContactId::new(1).unwrap(),
        generation: 0,
        a,
        b,
        kind: ContactKind::Grip,
        effector_end: Some(Endpoint::A),
        support_modes: [SupportMode::Free; 2],
        gap: 0.0,
        tolerance: 0.0,
        slide: 0.0,
        weight: ContactLoad::FULL,
        priority: 0,
        flags: ContactFlags::ALIGN_NORMAL,
        breaks: None,
    });
    let motion = Motion::Ramp { ticks: 0 };
    Request { contact: contact.unwrap(), motion, let_go_ticks: 0, make_way_ticks: 0 }
}

/// Each of the six is hit while they shake hands, light to heavy, from in front, from their left and from behind, as the
/// game's hits have it. How far their joints go, and that they come back to the bit with their hand in the other's.
#[test]
fn whoever_is_hit_in_a_handshake_comes_back() {
    let reactions = RagdollReactions::shipped();
    let mut wrong = Vec::new();
    for (pair, struck) in everybody().chunks(2).flat_map(|pair| [(pair, 0), (pair, 1)]) {
        let pair = [&pair[0], &pair[1]];
        for (weight, (least, most, ticks)) in
            [(0.012, 0.03, 24), (0.022, 0.045, 30), (0.035, 0.065, 36)].into_iter().enumerate()
        {
            for from in [Vec2::Y, Vec2::X, Vec2::NEG_Y] {
                let [mut hit, mut quiet] = [(); 2].map(|()| Pair::shaking(pair));
                let Frame { translation, rotation } = root(struck);
                let place = Mat4::from_rotation_translation(rotation, translation);
                let blow = HitTaken::new(from, None, weight as u8, 0.0).unwrap();
                assert!(hit.groups.strike(Pair::name(struck), reactions.strike(&blow, &place)));
                let (mut far, mut back, mut open) = (0.0_f32, 0, 0.0_f32);
                for tick in 1..=75 {
                    hit.frame();
                    quiet.frame();
                    let [now, without] = [&hit, &quiet].map(|pair| Body::in_model(&pair.drawn[struck]));
                    let off = now.iter().zip(&without).map(|(a, b)| a.translation.distance(b.translation));
                    let off = off.fold(0.0, f32::max);
                    far = far.max(off);
                    let turned =
                        now.iter().zip(&without).map(|(a, b)| quat_angle_between(a.rotation, b.rotation));
                    if off > 0.005 || turned.fold(0.0, f32::max) > 1.0_f32.to_radians() {
                        back = tick;
                    }
                    open = open.max(hit.hands() - quiet.hands());
                    assert!(hit.drawn[1 - struck] == quiet.drawn[1 - struck], "the other feels nothing yet");
                }
                let name = pair[struck].name;
                eprintln!(
                    "{name}, weight {weight}, from {from}: {:.1} mm, under 5 and 1° after {back} ticks, hands {:.2} mm",
                    far * 1e3,
                    open * 1e3
                );
                // The character's arm is all but straight in this hold (0.98 of its length, where the others' are 0.78 to
                // 0.85), so it can't follow its trunk as far as that goes.
                let gap = if name == "character" { 0.007 } else { 0.001 };
                let is_right = (least..most).contains(&far) && back <= ticks && open < gap;
                if !is_right || hit.drawn != quiet.drawn {
                    wrong.push(format!(
                        "{name}, weight {weight}, from {from}: {far} m, {back} ticks, {open} m"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "writes contact_poses.txt again, and contact_bodies.txt if it's told to; see the top of this file"]
fn record_where_every_case_ends() {
    let new_bodies = std::env::var_os(NEW_BODIES).map(|_| written(everybody()));
    let solved = solved(&everybody_in(&new_bodies.clone().unwrap_or_else(kept)));
    // What changes is said before anything is written.
    let file = fs::read_to_string(poses_file()).unwrap_or_default();
    let recorded = read_poses(&file);
    for case in &solved {
        match recorded.iter().find(|recorded| recorded.name == case.0) {
            Some(recorded) => _ = change(case, recorded),
            None => eprintln!("{}: new", case.0),
        }
    }
    for Recorded { name, .. } in recorded.iter().filter(|old| solved.iter().all(|case| case.0 != old.name)) {
        eprintln!("{name}: gone");
    }
    let mut text = String::from(
        "# Where the contact solver settled when `contact_poses.rs` last recorded it, by which that holds it: for each\n\
         # member, the pelvis, the head, the hands and the feet (left, right), each its joint and the place 0.1 m from it\n\
         # along its x, in hundredths of a millimetre. Before them what the answer costs (`Report::cost`).\n",
    );
    for (name, report, poses) in &solved {
        assert!(report.settled, "{name}: {report:?}");
        writeln!(text, "case {name}\ncost {}", report.cost).unwrap();
        for pose in poses {
            let numbers: Vec<String> = (pose.iter().flat_map(|place| place.to_array()))
                .map(|n| ((f64::from(n) * 1e5).round() as i64).to_string())
                .collect();
            writeln!(text, "{}", numbers.join(" ")).unwrap();
        }
    }
    let cases = |text: &str| -> Vec<String> {
        text.lines().filter(|line| !line.starts_with('#')).map(String::from).collect()
    };
    let same = cases(&text) == cases(&file);
    if let Some(bodies) = new_bodies {
        fs::write(bodies_file(), bodies).unwrap();
    }
    fs::write(poses_file(), text).unwrap();
    assert!(same, "it's written, and it changed: read above how far each case moved before you keep it");
}
