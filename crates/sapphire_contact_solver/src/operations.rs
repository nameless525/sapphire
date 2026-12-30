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
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::common::{Dice, Scene, cases, heap};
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
fn price(scene: &Scene, iterations: u8) -> ([u64; 2], Ended) {
    let mut work = Work::<Counted>::new(Room::EIGHT);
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
    ("a ring of six", [640, 86]),
    ("five hold one", [346, 89]),
    ("seven hold one", [646, 131]),
];

#[test]
fn no_case_costs_more_than_it_did() {
    for ((name, iterations, scene), (named, most)) in cases().iter().zip(CEILINGS) {
        assert_eq!(*name, named);
        let (counts, ended) = price(scene, *iterations);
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

/// The dearest solve that a caller can ask for has an end: people who stand in one place, all eight iterations. What it can't
/// go past is a number of rounds, not of operations: eight people share 192, and each try of a step is one solve of its rows
/// more, so 264 at most. Of 13,000 such heaps the dearest took 101 million operations, one of two people 10, and most of them
/// go into matrices as large as the room has. For six in a room of their own it was 81 million and for four 28. Without a
/// stock of rounds for the whole solve one took 248 million, in a room two thirds as large.
#[test]
fn nobody_can_ask_for_an_endless_solve() {
    let mut gave_up = 0;
    for (people, heaps, most) in [(2, 30, [10, 1]), (3, 20, [22, 1]), (5, 4, [50, 4]), (8, 3, [75, 11])] {
        let mut dearest = [0; 2];
        for (wide, bent) in [(0.02, 0.0), (0.2, 0.3)] {
            let mut dice = Dice(5);
            for _ in 0..heaps {
                let (counts, ended) = price(&heap(&mut dice, people, wide, bent), 8);
                gave_up += usize::from(ended.gave_up);
                dearest = [0, 1].map(|at| counts[at].max(dearest[at]));
            }
        }
        let [operations, compared] = dearest.map(|count| count as f64 / 1e6);
        eprintln!("{people} in a heap: {operations:.1} million in all, {compared:.2} million comparisons");
        assert!(operations < most[0].into(), "{people} in a heap: {operations} million operations");
        assert!(compared < most[1].into(), "{people} in a heap: {compared} million comparisons");
    }
    assert!(gave_up > 10, "only {gave_up} ran out of rounds, so nothing is shown");
}
