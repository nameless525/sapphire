//! What each case costs: the same solve, in a number that counts what is done to it.
//!
//! A count is the same on every machine, so it can be held in CI, and time can't. It holds additions, subtractions,
//! multiplications, divisions and square roots at 1 each, and an angle's sine and cosine, or an angle from them, at
//! [`ANGLE`]. Comparisons are a count of their own, those of [`Real::max`] and its like among them: a search among boxes
//! is made of nothing else. Negations and the maths of whole numbers aren't counted.
//!
//! **It isn't time.** A processor does several of these at once, and waits for memory. A handshake from the clips took some
//! 28 µs a member by the clock on a busy laptop, a number at a time, for 160 thousand operations.

#![expect(clippy::print_stderr, reason = "what each case costs is the figure owed")]

use std::cell::Cell;
use std::cmp::Ordering;
use std::f32::consts::PI;
use std::ops::{Add, Div, Mul, Neg, Sub};

use sapphire_math::Vec3;
use sapphire_math::det::sin_cos;

use crate::common::{Dice, Pose, Scene, block, cases, handshake, heap, hug, playing};
use crate::figure::Figure;
use crate::problem::Obstacle;
use crate::real::Real;
use crate::report::Room;
use crate::solve::{Ended, Work};

/// What `det::atan2` and `det::sin_cos` do, about.
const ANGLE: u64 = 20;

thread_local! {
    static DONE: Cell<u64> = const { Cell::new(0) };
    static COMPARED: Cell<u64> = const { Cell::new(0) };
}

fn count(operations: u64) {
    DONE.set(DONE.get() + operations);
}

fn compare() {
    COMPARED.set(COMPARED.get() + 1);
}

/// An `f32` that counts.
#[derive(Clone, Copy, Debug, Default)]
struct Counted(f32);

impl PartialEq for Counted {
    fn eq(&self, other: &Self) -> bool {
        compare();
        self.0 == other.0
    }
}

impl PartialOrd for Counted {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        compare();
        self.0.partial_cmp(&other.0)
    }
}

macro_rules! counts {
    ($($op:ident $name:ident $sign:tt),*) => {$(
        impl $op for Counted {
            type Output = Self;

            fn $name(self, other: Self) -> Self {
                count(1);
                Self(self.0 $sign other.0)
            }
        }
    )*};
}

counts!(Add add +, Sub sub -, Mul mul *, Div div /);

impl Neg for Counted {
    type Output = Self;

    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Real for Counted {
    const ZERO: Self = Self(0.0);
    const ONE: Self = Self(1.0);

    fn of(value: f32) -> Self {
        Self(value)
    }

    fn get(self) -> f32 {
        self.0
    }

    fn sqrt(self) -> Self {
        count(1);
        Self(self.0.sqrt())
    }

    fn atan2(self, x: Self) -> Self {
        count(ANGLE);
        Self(Real::atan2(self.0, x.0))
    }

    fn sin_cos(self) -> (Self, Self) {
        count(ANGLE);
        let (sin, cos) = Real::sin_cos(self.0);
        (Self(sin), Self(cos))
    }
}

/// How many operations and comparisons `scene` takes, and how many iterations.
fn price(scene: &Scene, iterations: u8, room: Room) -> ([u64; 2], Ended) {
    let mut work = Work::<Counted>::new(room);
    DONE.set(0);
    COMPARED.set(0);
    let ended = scene.problem(iterations, |problem| work.solve(problem)).expect("it's solved");
    ([DONE.get(), COMPARED.get()], ended)
}

/// The most that each of [`cases`] may cost, in thousands of operations a member and of comparisons: what it costs now,
/// and 3 % for a change that means no harm. A dearer one says why.
///
/// The aim is 120 thousand operations a tick. These begin at the clips, which takes more iterations than going on from
/// the last tick will. A goal that's under way costs 5 more: its rows ask of each entry how it was before the
/// legs were folded.
///
/// What keeps bodies apart is most of it: the list, the capsules and the pairs that the first steps cross. The crowds went
/// up by about a fifth when a step could be taken back more than three times, which is what kept limbs from going through,
/// and when their rows all had room. Looking at whatever goes farther than the list costs them up to 9 % more, and a
/// third more comparisons.
const CEILINGS: [(&str, [u64; 2]); 10] = [
    ("a handshake", [224, 24]),
    ("a handshake at half weight", [164, 13]),
    ("a handshake out of reach", [321, 41]),
    ("a palm on their own chest", [309, 29]),
    ("one alone on low ground", [182, 24]),
    ("palms on a table", [247, 26]),
    ("two back to back", [95, 12]),
    ("a ring of six", [709, 86]),
    ("five hold one", [346, 89]),
    ("seven hold one", [646, 131]),
];

#[test]
fn no_case_costs_more_than_it_did() {
    for ((name, iterations, scene), (named, most)) in cases().iter().zip(CEILINGS) {
        assert_eq!(*name, named);
        let (counts, ended) = price(scene, *iterations, Room::EIGHT);
        let each = counts.map(|count| count.div_ceil(scene.targets.len() as u64).div_ceil(1000));
        let [operations, compared] = each;
        eprintln!(
            "{name}: {operations} thousand a member, {compared} comparisons, {} iterations",
            ended.iterations
        );
        assert!(operations <= most[0], "{name}: {operations} thousand operations a member, over {}", most[0]);
        assert!(compared <= most[1], "{name}: {compared} thousand comparisons a member, over {}", most[1]);
    }
}

/// The most that each may cost with its clips playing, once it goes on from tick to tick: in the middle one of 60 ticks and
/// in the dearest, in thousands of operations a member, and what's kept for the next tick with it.
///
/// **An idle crowd isn't free.** Nobody rests by themselves: whoever stands still already is still listed and solved, some
/// 17 thousand operations each time, for as long as anybody in the group takes another step. Where two shake hands beside
/// four who only stand, with clips playing, that is 14 % on top of what the six cost by themselves. Where all have to do
/// with each other it's nothing.
///
/// **Neither is a wall.** What lies against one has rows for it, and an arm that's held back there (`swing`) takes more steps
/// to come to rest: without that it's 140 and 273 in the last of these.
const PLAYING: [(&str, [u64; 2]); 11] = [
    ("a handshake", [104, 124]),
    ("a handshake at half weight", [116, 119]),
    ("a handshake out of reach", [183, 185]),
    ("a palm on their own chest", [202, 233]),
    ("one alone on low ground", [139, 142]),
    ("palms on a table", [143, 168]),
    ("two back to back", [117, 135]),
    ("a ring of six", [186, 201]),
    ("five hold one", [118, 128]),
    ("seven hold one", [210, 230]),
    ("a handshake beside a wall", [163, 287]),
];

/// Two who shake hands, 17 cm from a wall that the second's free arm lies against.
fn beside_a_wall() -> Scene {
    let mut scene = handshake(0.75, 1.0);
    scene.pace = Some(0.05);
    scene.obstacles.push(block(Vec3::new(-0.67, 1.0, 0.3), Vec3::new(0.5, 1.5, 3.0)));
    scene
}

/// What each tick of `scene` costs with its clips playing, in thousands of operations a member, from the tenth on, in order, and
/// how many iterations it takes on average. The first few come from the clips.
fn plays(scene: &Scene, iterations: u8) -> (Vec<u64>, f64) {
    let mut work = Work::<Counted>::new(Room::EIGHT);
    let people = scene.targets.len();
    let (mut starts, mut drawn) = (Vec::new(), Vec::new());
    let (mut costs, mut took) = (Vec::new(), 0);
    for tick in 0..70 {
        let now = Scene { starts, drawn, ..playing(scene, tick) };
        DONE.set(0);
        let ended = now.problem(iterations, |problem| work.solve(problem)).expect("it's solved");
        starts = (0..people).map(|member| Some(work.start(member))).collect();
        drawn = work.figures.iter().map(Figure::frames).collect();
        if tick >= 10 {
            costs.push(DONE.get().div_ceil(people as u64).div_ceil(1000));
            took += u32::from(ended.iterations);
        }
    }
    costs.sort_unstable();
    let mean = f64::from(took) / costs.len() as f64;
    (costs, mean)
}

#[test]
fn no_tick_costs_more_than_it_did() {
    let mut all = cases();
    all.push(("a handshake beside a wall", 8, beside_a_wall()));
    assert_eq!(all.len(), PLAYING.len());
    for ((name, iterations, scene), (named, most)) in all.iter().zip(PLAYING) {
        assert_eq!(*name, named);
        let (costs, mean) = plays(scene, *iterations);
        let [middle, dearest] = [costs[costs.len() / 2], costs[costs.len() - 1]];
        eprintln!("{name}: {middle} thousand a member and tick, {dearest} at most, {mean:.1} iterations");
        assert!(middle <= most[0], "{name}: {middle} thousand operations a member, over {}", most[0]);
        assert!(dearest <= most[1], "{name}: {dearest} thousand operations a member, over {}", most[1]);
    }
}

/// As many obstacles as a room has places for, in a ring of `radius` about `middle`: a wall behind everybody and one beside
/// them, each a metre thick, and posts between.
fn hemmed_in(scene: &Scene, middle: Vec3, radius: f32) -> Scene {
    let most = Room::EIGHT.obstacles;
    let mut scene = scene.clone();
    for (key, number) in (100..).zip(0..most) {
        let obstacle = match number {
            0 => block(middle + Vec3::new(0.0, 1.0, -radius - 0.5), Vec3::new(3.0, 1.5, 0.5)),
            1 => block(middle + Vec3::new(-radius - 0.5, 1.0, 0.0), Vec3::new(0.5, 1.5, 3.0)),
            _ => {
                let (sine, cosine) = sin_cos(number as f32 * 2.0 * PI / most as f32);
                let way = Vec3::new(sine, 0.0, cosine);
                block(middle + way * (radius + 0.1) + Vec3::Y, Vec3::new(0.1, 1.0, 0.1))
            }
        };
        scene.obstacles.push(Obstacle { key, ..obstacle });
    }
    scene
}

/// How far from the outermost of them the ring is, and the most that each may cost in it, as [`PLAYING`] has it. What's in
/// nobody's way costs 2 to 3 thousand operations a member. Somebody who's pressed from two sides has rows for it in every
/// step, and takes all eight iterations.
const HEMMED_IN: [(&str, f32, [u64; 2]); 7] = [
    ("a handshake", 0.35, [104, 110]),
    ("a handshake out of reach", 0.35, [179, 187]),
    ("two back to back", 0.35, [121, 171]),
    ("a ring of six", 0.35, [190, 207]),
    ("seven hold one", 0.35, [196, 207]),
    ("an embrace", 0.35, [610, 745]),
    ("an embrace", 0.20, [1000, 1900]),
];

#[test]
fn a_full_list_of_obstacles_costs_little_till_somebody_is_pressed() {
    let mut all = cases();
    all.push(("an embrace", 8, hug()));
    for (name, gap, most) in HEMMED_IN {
        let (_, iterations, scene) = all.iter().find(|(other, ..)| *other == name).expect("a case");
        let flat = |target: &Pose| target[0].translation * Vec3::new(1.0, 0.0, 1.0);
        let middle = scene.targets.iter().map(flat).sum::<Vec3>() / scene.targets.len() as f32;
        let out = scene.targets.iter().map(|target| flat(target).distance(middle)).fold(0.0, f32::max);
        let (bare, _) = plays(scene, *iterations);
        let (costs, mean) = plays(&hemmed_in(scene, middle, out + gap), *iterations);
        let of = |costs: &[u64]| [costs[costs.len() / 2], costs[costs.len() - 1]];
        let ([middle, dearest], [without, _]) = (of(&costs), of(&bare));
        eprintln!(
            "{name}, {gap} m: {middle} thousand a member and tick, {dearest} at most, {mean:.1} iterations, and \
             {without} without"
        );
        assert!(middle <= most[0], "{name}: {middle} thousand operations a member, over {}", most[0]);
        assert!(dearest <= most[1], "{name}: {dearest} thousand operations a member, over {}", most[1]);
    }
}

/// The dearest solve that a caller can ask for has an end: people who stand in one place, all eight iterations. What it can't
/// go past is [`Room::work`], and what comes on top of that is for its rounds and its pairs. Of 20,000 such heaps, each in
/// the room for its size, the dearest took 40 million operations in [`Room::EIGHT`], 23 in [`Room::SIX`] and 15 in
/// [`Room::FOUR`]. With a stock of rounds alone it was 101, 81 and 28 million: that holds 264 solves of the matrix at most,
/// and one is anything from 20 thousand operations to over a million.
///
/// These are drawn, and a search finds dearer ones: with whole frames asked for in every row, and then changed little by
/// little for the worse, 73 million, 39 and 18. All that was with arms that gave no more than their pose weights say, and with
/// nothing round them. With 16 obstacles 15 cm from a heap's middle, the dearest of a few dozen took 28 million in [`Room::SIX`] and 17
/// in [`Room::FOUR`].
#[test]
fn nobody_can_ask_for_an_endless_solve() {
    let mut gave_up = 0;
    let rooms = [
        (2, 30, Room::FOUR, [9, 1]),
        (4, 12, Room::FOUR, [14, 2]),
        (6, 6, Room::SIX, [20, 3]),
        (8, 4, Room::EIGHT, [38, 6]),
    ];
    for (people, heaps, room, most) in rooms {
        let mut dearest = [0; 2];
        for (wide, bent) in [(0.02, 0.0), (0.2, 0.3)] {
            let mut dice = Dice(5);
            for _ in 0..heaps {
                let (counts, ended) = price(&heap(&mut dice, people, wide, bent), 8, room);
                gave_up += usize::from(ended.gave_up != 0);
                dearest = [0, 1].map(|at| counts[at].max(dearest[at]));
            }
        }
        let [operations, compared] = dearest.map(|count| count as f64 / 1e6);
        eprintln!("{people} in a heap: {operations:.1} million in all, {compared:.2} million comparisons");
        assert!(operations < most[0].into(), "{people} in a heap: {operations} million operations");
        assert!(compared < most[1].into(), "{people} in a heap: {compared} million comparisons");
    }
    assert!(gave_up > 10, "only {gave_up} gave up, so nothing is shown");
}
