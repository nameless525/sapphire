//! What a group of four and one of six have to do in each phase of a hold (M7 I20's first part): counted, not timed, so it's held
//! on every machine.
//!
//! They're shipped bodies as `contact_bodies.txt` keeps them, in a ring as close as people stand, each with a hand on both
//! neighbours' shoulders: the closest that people are in a hold, and the dearest. Six rings of each size, each from another of the
//! six bodies on. Once in the open, and once with a wall on all four sides, 12 cm behind whoever stands outermost.
//!
//! **A ring has to hold before its steps are bounded.** A hand that doesn't get to its shoulder makes all let go and try again, and
//! a group that nobody poses would keep a bound best of all. So each ring is either in [`Case::held`], and then every hand is on
//! its shoulder from the first tick that they sway to the last that they stand, with a solve for every tick in which somebody
//! moves. Or it isn't, and then what it does is printed, and that it holds if it ever does. All that's bounded then is how often a
//! solve gives up or crosses somebody ([`Case::others_give_up`]).
//!
//! ```sh
//! cargo test -p sapphire_pipeline --test group_counts -- --nocapture
//! ```
//!
//! **Where the bounds come from:** in 20 tries everybody stood up to a micrometre from where the test has them, and the ignored
//! test adds up the most that each ring took. A solve has the same bits on every machine, so what the bounds have over what the
//! test takes (up to 4 %, and 9 % while all let go) is for changes that aren't meant to cost anything and only end elsewhere in
//! the last bits. When one costs more on purpose, run that again.
//!
//! **Steps don't tell what they're worth.** While somebody moves nearly every solve takes all eight, and a solver that stopped
//! after seven would keep each bound on them. So it's also counted how many come to rest within them ([`Case::settled`]).
//!
//! **CI holds three systems' counts to each other** ([`Case::leave`]), as the bounds would let a difference pass. What a push
//! does is left out of them, since it isn't the same on every machine ([`show`]).
//!
//! **What hangs on the last bits isn't pinned to one number,** or each such change would fail here. A solve may give up twice
//! while a held ring comes, and a limb cross somebody once. How soon a ring is at rest is bounded by the two seconds that it has,
//! and one or two of a case may miss that ([`Case::awake`]). For the rest no ring in [`Case::held`] missed anything in the 20
//! tries. In 100 others five did, all as they swayed: the one from 4 in `six by walls` four times, and the one from 3 in `six`
//! once. A solve gave up with somebody up to 1.9 mm deep, or in one of them not every hand was there yet.
//!
//! **So about one change in twenty that costs nothing still fails here.** Before a bound is touched, run [`each_try_passes`]: it
//! tells in how many of 20 tries each case misses something. One or two is chance. A solver that's worse misses in far more: one
//! that goes at most 1.2 times as far as a step says, and not 1.5, in 8 to 20 of each case's.

#![expect(clippy::print_stderr, reason = "the counts are the figure owed")]

use std::f32::consts::PI;
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

use sapphire_body::{AnchorId, Blow, Body, Frame, SegmentId};
use sapphire_contact::{ContactKind, GroupClock, Source};
use sapphire_interaction::{
    Caps, GroupCounts, GroupSize, Groups, Hold, HoldContact, HoldKey, Obstacle, Solid, SolveCounts, SolveFor,
    TouchState, Who, Work,
};
use sapphire_math::det::{quat_from_axis_angle, quat_mul, quat_normalize, quat_rotate, sin, sin_cos};
use sapphire_math::{Quat, Vec3};
use sapphire_ragdoll::RagdollReactions;

#[expect(dead_code, reason = "nothing is written here")]
#[path = "support/kept_bodies.rs"]
mod kept_bodies;

use kept_bodies::Pose;

const TICK: u64 = GroupClock::SUBTICKS as u64;

/// How far a wall is from the back of whoever stands outermost, in metres. A heavy blow takes people to it.
const BEHIND: f32 = 0.12;

struct Someone {
    body: Arc<Body>,
    stands: Pose,
    root: Frame,
}

/// A ring of people, a frame of a tick at a time.
struct Ring {
    groups: Groups,
    work: Work,
    people: Vec<Someone>,
    hold: HoldKey,
    walls: Vec<Obstacle>,
    ticks: u64,
}

/// What a phase came to: its frames' counts together, and how its contacts were drawn.
#[derive(Clone, Copy, Debug, Default)]
struct Phase {
    frames: u32,
    counts: GroupCounts,
    /// How many contacts were drawn held and how many otherwise, and how far open the widest of the first was.
    met: u32,
    others: u32,
    widest: f32,
}

impl Phase {
    fn answers(&self) -> &SolveCounts {
        self.counts.solves(SolveFor::Answer)
    }

    fn add(&mut self, other: &Self) {
        self.frames += other.frames;
        self.counts.add(&other.counts);
        self.met += other.met;
        self.others += other.others;
        self.widest = self.widest.max(other.widest);
    }
}

/// What a ring came to, phase by phase.
type Did = [Phase; PHASES.len()];

/// What they do, one after the other, and for how many ticks.
const PHASES: [(&str, usize); 6] = [
    ("they come", 90),
    ("they sway", 120),
    ("one is struck", 60),
    ("they stop", 120),
    ("they stand", 60),
    ("they let go", 60),
];

impl Ring {
    /// `count` of the kept bodies in turns from number `from` on, facing in. With a `nudge` other than 0 each is up to a
    /// micrometre from there.
    fn new(size: GroupSize, count: usize, from: usize, has_walls: bool, nudge: u32) -> Self {
        let radius = (0.24 / sin(PI / count as f32)).max(0.35);
        let kept = kept_bodies::read(include_str!("contact_bodies.txt"));
        let someone = |(at, (_, body, stands)): (usize, &(&str, Body, Pose))| {
            let round = at as f32 / count as f32 * 2.0 * PI;
            let (sin, cos) = sin_cos(round);
            let nudged = |by: f32| 1e-6 * sin_cos(nudge as f32 * (by + at as f32)).0;
            let translation = Vec3::new(radius * sin + nudged(1.3), 0.0, radius * cos + nudged(2.1));
            let root = Frame { translation, rotation: quat_from_axis_angle(Vec3::Y, round + PI) };
            Someone { body: Arc::new(body.clone()), stands: *stands, root }
        };
        let people: Vec<_> = kept.iter().cycle().skip(from).take(count).enumerate().map(someone).collect();

        // The nearer palm on whichever shoulder is farther, as an arm round somebody lies.
        let place = |member: usize, anchor: &str| {
            let Someone { body, stands, root } = &people[member];
            let anchor = body.anchor(named(anchor)).unwrap();
            root.then(Body::in_model(stands)[anchor.segment.index()]).point(Vec3::from_array(anchor.point))
        };
        let contact = |member: usize, other: usize| {
            let middle = place(other, "sternum");
            let far = |of: usize, from: Vec3, [a, b]: [&'static str; 2]| {
                if place(of, a).distance(from) > place(of, b).distance(from) { [a, b] } else { [b, a] }
            };
            let [_, palm] = far(member, middle, ["palm_l", "palm_r"]);
            let [shoulder, _] = far(other, place(member, "sternum"), ["shoulder_top_l", "shoulder_top_r"]);
            HoldContact {
                from: (member, named(palm)),
                to: (other, named(shoulder)),
                kind: ContactKind::Touch,
                facing: false,
                slide: 0.05,
                comes: 18,
                goes: 18,
                required: true,
            }
        };
        let contacts = (0..count)
            .flat_map(|member| [member + 1, member + count - 1].map(|other| contact(member, other % count)));
        let hold = Hold::new(count, contacts.collect()).unwrap();
        let mut groups = Groups::new(1, Caps { groups: 1, size, all_members: count as u8, responses: 1 });
        let who: Vec<_> = people.iter().enumerate().map(|(at, one)| (who(at), &one.body)).collect();
        let hold = groups.hold(&hold, &who, Source::Authored).unwrap();

        let wall = |(key, way): (u64, Vec3)| {
            let far = people.iter().map(|one| one.root.translation.dot(way)).fold(0.0, f32::max);
            // A back is 12 cm behind the middle, and the wall is a metre thick.
            let middle = way * (far + 0.12 + BEHIND + 0.5) + Vec3::Y * 1.5;
            let half = Vec3::new(3.0, 1.5, 3.0) - way.abs() * 2.5;
            let at = Frame { translation: middle, rotation: Quat::IDENTITY };
            Obstacle { shape: Solid::Box { half }, at, key }
        };
        let ways = [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z];
        let walls = if has_walls { (0..).zip(ways).map(wall).collect() } else { Vec::new() };
        let mut work = Work::new(size);
        work.measure_depth();
        Self { groups, work, people, hold, walls, ticks: 0 }
    }

    /// One frame. Whoever sways has a new pose in it, and nobody else has.
    fn frame(&mut self, sways: bool, into: &mut Phase) {
        self.ticks += 1;
        self.groups.settle(TICK, |_, _| {});
        for group in self.groups.groups() {
            for (member, who) in group.members().collect::<Vec<_>>() {
                let someone = &self.people[who.number as usize];
                let pose = swaying(&someone.stands, who.number as usize, self.ticks as f32 / 60.0);
                let clip = (sways || self.ticks == 1).then_some((&pose, [1.0; 4]));
                group.pose(member, someone.root, clip, TICK);
            }
            group.stand_among(&self.walls);
            group.solve(&mut self.work);
            group.touches(|touch| {
                let is_met = touch.state == TouchState::Met;
                *if is_met { &mut into.met } else { &mut into.others } += 1;
                into.widest = if is_met { into.widest.max(touch.gap) } else { into.widest };
            });
        }
        into.frames += 1;
        into.counts.add(&self.groups.take_counts([&mut self.work]));
        self.groups.close();
    }

    /// All of it, a phase at a time.
    fn play(mut self) -> Did {
        PHASES.map(|(name, ticks)| {
            let mut phase = Phase::default();
            match name {
                "one is struck" => {
                    let heavy = RagdollReactions::shipped().strike[2];
                    // From behind, into the ring.
                    let velocity = quat_rotate(self.people[0].root.rotation, Vec3::Z * heavy);
                    assert!(self.groups.strike(who(0), Blow { velocity, spin: Vec3::ZERO }));
                }
                "they let go" => assert!(self.groups.let_go(self.hold)),
                _ => {}
            }
            let sways = !matches!(name, "they stop" | "they stand");
            (0..ticks).for_each(|_| self.frame(sways, &mut phase));
            phase
        })
    }
}

fn who(number: usize) -> Who {
    Who { number: number as u64, body: 0 }
}

fn named(anchor: &str) -> AnchorId {
    AnchorId::named(anchor).unwrap()
}

/// A kept pose, swaying as somebody does who stands for a while: each at their own time.
fn swaying(stands: &Pose, member: usize, seconds: f32) -> Pose {
    let mut pose = *stands;
    let wave = |times: f32| sin_cos((seconds * times + member as f32 * 0.3) * 2.0 * PI).0;
    pose[0].translation += Vec3::new(0.01 * wave(0.5), 0.005 * wave(1.0), 0.0);
    for (id, axis, most) in [
        (SegmentId::Chest, Vec3::X, 0.03 * wave(0.5)),
        (SegmentId::Head, Vec3::Y, 0.1 * wave(0.5)),
        (SegmentId::LeftUpperArm, Vec3::X, 0.06 * wave(1.0)),
        (SegmentId::RightUpperArm, Vec3::X, 0.06 * wave(1.0)),
    ] {
        let rotation = &mut pose[id.index()].rotation;
        *rotation = quat_normalize(quat_mul(*rotation, quat_from_axis_angle(axis, most)));
    }
    pose
}

/// Who stands how, and what's known of them. A ring goes by the number of the body that it begins with.
struct Case {
    name: &'static str,
    size: GroupSize,
    count: usize,
    has_walls: bool,
    /// The rings in which every hand gets to its shoulder and stays there, in each try too. The one from 3 in `six by walls`
    /// does as well, but in 3 of its 20 tries a solve gives up beside a wall while they sway or one is struck, with somebody
    /// up to 4 mm deep.
    held: &'static [usize],
    /// How many of these may still be solved once they've stood for two seconds: in one try, and in the 20 of
    /// [`each_try_passes`] together. In `four` it was none. In each of the others it was one in a try at most, and in `six` the one
    /// from 3 besides: there two answers take turns, a tick each, so it may never come to rest. Together it was 3, 16 and 2, and
    /// the rest of the bound is for chance: in five times 20 others it was 1, 12 and 1 at most.
    awake: [usize; 2],
    /// The most steps of all held rings together while they come, sway, are struck and let go. While one is struck `four by walls`
    /// took 1919 in one of the 100 others, one more than its 20 tries add up to.
    steps: [u32; 4],
    /// How many of their solves come to rest while they come, sway and are struck. The fewest is what each ring had at least in
    /// the 20 tries, added up. The test has 1.3 to 2.3 times as many, and with seven steps for a solve it's 2, 5, 18 and 28.
    /// The most is twice what any of 120 tries had: a solver that calls itself settled while it still moves twice as far has
    /// 231, 229, 477 and 309.
    settled: RangeInclusive<u32>,
    /// How many solves may give up or cross somebody in the rings that aren't held, from beginning to end. One that does both
    /// counts twice. **The worst is the ring from 2 in `four`.** Once they've stopped it gave up in some 20 solves and crossed
    /// in 17, with somebody 11 to 25 mm deep. Of 120 tries 11 had that, which makes 34 to 49, and by walls one did, with 34, so
    /// it has as much room there: 76 is half as much again as the most. In `six` it was 6 at most and 5 by walls, and both have
    /// twice that.
    others_give_up: u32,
    /// The members of all held rings in the frames in which they let go: whose hands are back leaves.
    leaving: u32,
}

/// How many solves may give up in a held ring while they come: the next one begins before it. In the tries it was this at most,
/// and none after.
const GIVES_UP: u32 = 2;
/// In how many a limb may cross somebody meanwhile. It was one, in one ring of 320.
const CROSSES: u32 = 1;

const CASES: [Case; 4] = [
    Case {
        name: "four",
        size: GroupSize::Four,
        count: 4,
        has_walls: false,
        held: &[0, 1, 3, 4],
        awake: [0, 0],
        steps: [2003, 3838, 1919, 464],
        settled: 25..=178,
        others_give_up: 76,
        leaving: 667,
    },
    Case {
        name: "four by walls",
        size: GroupSize::Four,
        count: 4,
        has_walls: true,
        held: &[0, 1, 3, 4],
        awake: [1, 8],
        steps: [2041, 3837, 1919, 458],
        settled: 26..=168,
        others_give_up: 76,
        leaving: 667,
    },
    Case {
        name: "six",
        size: GroupSize::Six,
        count: 6,
        has_walls: false,
        held: &[0, 1, 2, 3, 4],
        awake: [2, 24],
        steps: [2528, 4793, 2398, 468],
        settled: 97..=284,
        others_give_up: 12,
        leaving: 1171,
    },
    Case {
        name: "six by walls",
        size: GroupSize::Six,
        count: 6,
        has_walls: true,
        held: &[0, 1, 4],
        awake: [1, 6],
        steps: [1523, 2875, 1435, 279],
        settled: 51..=274,
        others_give_up: 10,
        leaving: 705,
    },
];

/// How far open a hand that's held may be drawn, in metres. In the tries it was 11.8 mm at most.
const OPEN: f32 = 0.013;

/// How deep the solver may leave somebody in another or in a wall while all hold, in micrometres. In the tries it was 0.5 mm at
/// most.
const DEEP: u32 = 600;

impl Case {
    /// What its six rings do. `nudge` is as in [`Ring::new`].
    fn rings(&self, nudge: u32) -> [Did; 6] {
        [0, 1, 2, 3, 4, 5].map(|from| Ring::new(self.size, self.count, from, self.has_walls, nudge).play())
    }

    /// Plays all six rings, prints what they did and looks at it. Gives how many held ones are still solved in the end.
    fn play(&self, nudge: u32) -> usize {
        let rings = self.rings(nudge);
        let name = |from: usize| format!("{} from {from}", self.name);
        let mut lines = String::new();
        for (from, did) in rings.iter().enumerate() {
            for ((phase, _), did) in PHASES.iter().zip(did) {
                lines += &show(&name(from), phase, did);
            }
        }
        if nudge == 0 {
            self.leave(&lines);
        }

        let mut all = [Phase::default(); PHASES.len()];
        let (mut gave_up, mut awake) = (0, 0);
        for (from, did) in rings.iter().enumerate() {
            let name = name(from);
            for (((phase, _), did), sum) in PHASES.iter().zip(did).zip(&mut all) {
                let (counts, answers) = (&did.counts, did.answers());
                // Nobody is refused and nothing is lost, whether all hold or not.
                assert_eq!((answers.without_room, answers.refused), (0, 0), "{name}, {phase}");
                assert_eq!(
                    (counts.contacts_without_room, counts.holds_without_room),
                    (0, 0),
                    "{name}, {phase}"
                );
                let lost = [counts.blows_without_bodies, counts.ticks_without_room, counts.ticks_refused];
                assert_eq!((lost, counts.obstacles_left_out), ([0; 3], 0), "{name}, {phase}");
                if self.held.contains(&from) {
                    sum.add(did);
                } else {
                    gave_up += answers.gave_up + answers.crossing;
                }
            }
            if self.held.contains(&from) {
                awake += usize::from(self.holds(&name, did));
            } else if did[1..5].iter().all(|phase| phase.others == 0) {
                eprintln!("{name}: every hand stays, though it isn't held to its counts");
            }
        }

        let [come, sway, struck, _, _, let_go] = &all;
        let steps = [come, sway, struck, let_go].map(|did| did.answers().steps);
        let settled = settled(&all);
        eprintln!(
            "{}: {steps:?} steps of {:?}, {settled} settled of {:?}, {awake} held rings not at rest, {gave_up} solves gave \
             up or crossed in the others",
            self.name, self.steps, self.settled
        );
        assert!(steps.iter().zip(&self.steps).all(|(took, most)| took <= most), "{}: {steps:?}", self.name);
        assert!(self.settled.contains(&settled), "{}: {settled} solves settled while they move", self.name);
        assert_eq!(let_go.counts.members, self.leaving, "{}", self.name);
        // The walls are where a push reaches them, and not only told.
        assert_eq!(struck.counts.pushed_in_um > 0, self.has_walls, "{}: a push reaches a wall", self.name);
        assert!(awake <= self.awake[0], "{}: {awake} rings are still solved with nobody moving", self.name);
        assert!(
            gave_up <= self.others_give_up,
            "{}: {gave_up} solves gave up or crossed in the others",
            self.name
        );
        awake
    }

    /// Plays all rings 20 times and prints what each bound comes from.
    fn say_how_far(&self) {
        let tries: Vec<_> = (1..=20).map(|nudge| self.rings(nudge)).collect();
        let of = |from: usize| tries.iter().map(move |rings| &rings[from]);
        let (mut steps, mut least) = ([0; PHASES.len()], 0);
        for &from in self.held {
            for (at, steps) in steps.iter_mut().enumerate() {
                *steps += of(from).map(|did| did[at].answers().steps).max().unwrap();
            }
            least += of(from).map(settled).min().unwrap();
        }
        let all_settled = |rings: &[Did; 6]| self.held.iter().map(|&from| settled(&rings[from])).sum::<u32>();
        let most = tries.iter().map(all_settled).max().unwrap();
        eprintln!(
            "{}: {steps:?} steps at most, {least} solves settled at least and {most} in a try at most",
            self.name
        );

        // The most of any held ring in some of its phases.
        let most = |at: Range<usize>, of: fn(&Phase) -> u32| {
            let held = tries.iter().flat_map(|rings| self.held.iter().map(|&from| &rings[from]));
            held.flat_map(|did| &did[at.clone()]).map(of).max().unwrap()
        };
        let [gave_up, later] = [0..1, 1..6].map(|at| most(at, |phase| phase.answers().gave_up));
        let [crossed, crossed_later] = [0..1, 1..6].map(|at| most(at, |phase| phase.answers().crossing));
        eprintln!(
            "{}: in one ring {gave_up} gave up and {crossed} crossed at most while they came, {later} and {crossed_later} after; \
             {} hands not there, {} um open, {} um deep",
            self.name,
            most(1..5, |phase| phase.others),
            most(1..5, |phase| (phase.widest * 1e6) as u32),
            most(1..5, |phase| phase.answers().deepest_um),
        );

        let awake =
            |rings: &[Did; 6]| self.held.iter().filter(|&&from| rings[from][4].answers().solves > 0).count();
        let others = |rings: &[Did; 6]| {
            let others = (0..6).filter(|from| !self.held.contains(from)).flat_map(|from| &rings[from]);
            others.map(|phase| phase.answers().gave_up + phase.answers().crossing).sum::<u32>()
        };
        eprintln!(
            "{}: {} held rings of {} not at rest, {} in a try at most; {} gave up or crossed in the others at most",
            self.name,
            tries.iter().map(awake).sum::<usize>(),
            tries.len() * self.held.len(),
            tries.iter().map(awake).max().unwrap(),
            tries.iter().map(others).max().unwrap(),
        );
    }

    /// Leaves what the rings did for CI, which holds three systems' to each other (`test-digests` in ci.yml). It's before anything
    /// is looked at, so that a count past its bound is compared as well.
    fn leave(&self, lines: &str) {
        if let Some(dir) = std::env::var_os("SAPPHIRE_TEST_DIGEST_DIR") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).expect("the digests' folder");
            let file = format!("group-counts-{}", self.name.replace(' ', "-"));
            std::fs::write(dir.join(file), lines).expect("the counts for other systems");
        }
    }

    /// Looks at one that holds, and says whether it's still solved once they stand.
    fn holds(&self, name: &str, did: &[Phase]) -> bool {
        let mut awake = false;
        for (at, ((phase, ticks), did)) in PHASES.iter().zip(did).enumerate() {
            let (counts, ticks) = (&did.counts, *ticks as u32);
            let answer = did.answers();
            let SolveCounts { gave_up, crossing, .. } = *answer;
            let [may_give_up, may_cross] = if at == 0 { [GIVES_UP, CROSSES] } else { [0, 0] };
            assert!(gave_up <= may_give_up, "{name}, {phase}: {gave_up} gave up");
            assert!(crossing <= may_cross, "{name}, {phase}: {crossing} crossed");
            if *phase == "they let go" {
                continue;
            }
            assert_eq!(
                (counts.groups, counts.members, counts.holds),
                (ticks, ticks * self.count as u32, ticks),
                "{name}, {phase}"
            );
            // The solver has the walls in every solve, and not only the group.
            let walls = if self.has_walls { (4 * ticks, answer.solves) } else { (0, 0) };
            assert_eq!((counts.obstacles, answer.among_obstacles), walls, "{name}, {phase}: the walls");
            if at < 3 {
                assert_eq!(answer.solves, ticks, "{name}, {phase}");
            } else if *phase == "they stand" {
                awake = answer.solves > 0;
            }
            if at > 0 {
                let Phase { met, others, widest, .. } = *did;
                assert_eq!((met, others), (ticks * 2 * self.count as u32, 0), "{name}, {phase}");
                assert!(
                    widest < OPEN && answer.deepest_um < DEEP,
                    "{name}, {phase}: {widest} m open, {} um deep",
                    answer.deepest_um
                );
                assert_eq!((answer.spent, answer.held_back), (0, 0), "{name}, {phase}");
            }
            if *phase == "one is struck" {
                assert!(counts.responses > 0, "{name}: somebody gives way");
            }
        }
        awake
    }
}

/// How many solves came to rest while somebody moved.
fn settled(did: &Did) -> u32 {
    did[..3].iter().map(|phase| phase.answers().settled).sum()
}

/// Prints what a ring did in a phase, and gives what of it is the same on every system: whole numbers, and a gap in hundredths of
/// a millimetre, all of answers that are worked out in scalars.
///
/// **A push isn't in it.** Its bodies are the physics crate's, whose bits are an architecture's own. No answer knows of it, but
/// where a hand is drawn does. So the hands are left out of both phases that it can last into: it's over 73 ticks after the blow
/// at the latest.
fn show(name: &str, phase: &str, did: &Phase) -> String {
    let Phase { counts: c, met, others, widest, .. } = did;
    let a = did.answers();
    let [bad, look, walk] = [SolveFor::BadTry, SolveFor::Look, SolveFor::Walk].map(|by| c.solves(by).solves);
    let answers = format!(
        "{name}, {phase}: {} groups, {} members, {} holds; {} solves, {} near something, {} steps, {} settled, {} spent, {} held \
         back, {} gave up, {} crossed, {} left out, {} um deep; {bad} bad, {look} looks, {walk} walks",
        c.groups,
        c.members,
        c.holds,
        a.solves,
        a.among_obstacles,
        a.steps,
        a.settled,
        a.spent,
        a.held_back,
        a.gave_up,
        a.crossing,
        a.most_left_out,
        a.deepest_um,
    );
    let hands = format!("{met} hands there, {others} not, {:.2} mm", widest * 1e3);
    let mends = c.solves(SolveFor::Mend).solves;
    eprintln!("{answers}; {} pushed, {mends} mends, {} um in a wall; {hands}", c.responses, c.pushed_in_um);
    if matches!(phase, "one is struck" | "they stop") {
        format!("{answers}\n")
    } else {
        format!("{answers}; {hands}\n")
    }
}

#[test]
fn four_do_as_much_as_they_did() {
    CASES[0].play(0);
}

#[test]
fn four_by_walls_do_as_much_as_they_did() {
    CASES[1].play(0);
}

#[test]
fn six_do_as_much_as_they_did() {
    CASES[2].play(0);
}

#[test]
fn six_by_walls_do_as_much_as_they_did() {
    CASES[3].play(0);
}

/// A change that only ends elsewhere in the last bits should pass, so what's held here holds in each try. Where it doesn't, all 20
/// are played all the same, as it's how many miss that tells chance from a worse solver.
#[test]
#[ignore = "plays everything 20 times, in minutes; for whoever changes what's held here"]
fn each_try_passes() {
    std::thread::scope(|scope| {
        for case in &CASES {
            scope.spawn(move || {
                let tries = (1..=20).map(|nudge| std::panic::catch_unwind(|| case.play(nudge)));
                let passed: Vec<usize> = tries.flatten().collect();
                let (missed, awake) = (20 - passed.len(), passed.iter().sum::<usize>());
                eprintln!(
                    "{}: {missed} of 20 tries miss something, and in the others {awake} held rings aren't at rest",
                    case.name
                );
                assert!(awake <= case.awake[1], "{}: {awake} rings weren't at rest in 20 tries", case.name);
                assert_eq!(
                    missed, 0,
                    "{}: tries that miss something. One or two are chance, more are a worse solver: see the head of this \
                     file",
                    case.name
                );
            });
        }
    });
}

#[test]
#[ignore = "prints how far the counts go when everybody stands a micrometre off"]
fn how_far_the_counts_go() {
    std::thread::scope(|scope| {
        for case in &CASES {
            scope.spawn(|| case.say_how_far());
        }
    });
}
