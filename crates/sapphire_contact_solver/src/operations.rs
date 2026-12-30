//! What each case costs: the same solve, in a number that counts what is done to it.
//!
//! A count is the same on every machine, so it can be held in CI, and time can't. It holds additions, subtractions,
//! multiplications, divisions and square roots at 1 each, and an angle's sine and cosine, or an angle from them, at
//! [`ANGLE`]. Negations, comparisons and the maths of whole numbers aren't counted.

#![expect(clippy::print_stderr, reason = "what each case costs is the figure owed")]

use std::cell::Cell;
use std::cmp::Ordering;
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::common::{Scene, cases};
use crate::real::Real;
use crate::report::Room;
use crate::solve::Work;

/// What `det::atan2` and `det::sin_cos` do, about.
const ANGLE: u64 = 20;

thread_local! {
    static DONE: Cell<u64> = const { Cell::new(0) };
}

fn count(operations: u64) {
    DONE.set(DONE.get() + operations);
}

/// An `f32` that counts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Counted(f32);

impl PartialOrd for Counted {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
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

/// How many operations `scene` takes, and how many iterations.
fn price(scene: &Scene, iterations: u8) -> (u64, u8) {
    let mut work = Work::<Counted>::new(Room::EIGHT);
    DONE.set(0);
    let ended = scene.problem(iterations, |problem| work.solve(problem)).expect("it's solved");
    (DONE.get(), ended.iterations)
}

/// The most that each of [`cases`] may cost, in thousands of operations a member: what it costs now, and 3 % for a
/// change that means no harm. A dearer one says why.
///
/// The aim is 120 a tick. These begin at the clips, which takes more iterations than going on from the last tick will, and
/// the matrix is made anew each time a limit comes or goes. A goal that's under way costs 5 more: its rows ask of each
/// entry how it was before the legs were folded.
///
/// What keeps bodies apart is most of it: the list, the capsules and the pairs that the first steps cross.
const CEILINGS: [(&str, u64); 9] = [
    ("a handshake", 356),
    ("a handshake at half weight", 239),
    ("a handshake out of reach", 471),
    ("a palm on their own chest", 458),
    ("one alone on low ground", 262),
    ("two back to back", 161),
    ("a ring of six", 1118),
    ("five hold one", 914),
    ("seven hold one", 1687),
];

#[test]
fn no_case_costs_more_than_it_did() {
    for ((name, iterations, scene), (named, most)) in cases().iter().zip(CEILINGS) {
        assert_eq!(*name, named);
        let (operations, taken) = price(scene, *iterations);
        let each = operations.div_ceil(scene.targets.len() as u64).div_ceil(1000);
        eprintln!("{name}: {each} thousand a member, {taken} iterations");
        assert!(each <= most, "{name}: {each} thousand operations a member, over {most}");
    }
}
