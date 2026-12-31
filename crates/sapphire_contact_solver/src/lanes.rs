//! Whether the compiler's lanes give the bits that one number at a time does, and what a solve takes by the clock.
//!
//! No code here is written in lanes: [`dot`] and the loops round it are laid out so that the compiler can put them there,
//! and it may never change what comes out. This holds it to that. The tests of this crate are built with `opt-level = 3`
//! for it, since below that there are no lanes to compare.

#![expect(clippy::print_stderr, reason = "what a solve takes is the figure owed")]

use std::hint::black_box;
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::time::Instant;

use sapphire_math::det::exp2;

use crate::common::{Bench, Dice, Scene, bits, cases, five_hold_one, heap, playing};
use crate::factor::dot;
use crate::problem::Site;
use crate::real::Real;
use crate::report::{Report, Room};
use crate::solve::Work;

/// An `f32` whose every operation is a call, so that no two are ever done at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
struct Plain(f32);

impl Add for Plain {
    type Output = Self;

    #[inline(never)]
    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0)
    }
}

impl Sub for Plain {
    type Output = Self;

    #[inline(never)]
    fn sub(self, other: Self) -> Self {
        Self(self.0 - other.0)
    }
}

impl Mul for Plain {
    type Output = Self;

    #[inline(never)]
    fn mul(self, other: Self) -> Self {
        Self(self.0 * other.0)
    }
}

impl Div for Plain {
    type Output = Self;

    #[inline(never)]
    fn div(self, other: Self) -> Self {
        Self(self.0 / other.0)
    }
}

impl Neg for Plain {
    type Output = Self;

    #[inline(never)]
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Real for Plain {
    const ZERO: Self = Self(0.0);
    const ONE: Self = Self(1.0);

    fn of(value: f32) -> Self {
        Self(value)
    }

    fn get(self) -> f32 {
        self.0
    }

    #[inline(never)]
    fn sqrt(self) -> Self {
        Self(self.0.sqrt())
    }

    fn atan2(self, x: Self) -> Self {
        Self(Real::atan2(self.0, x.0))
    }

    fn sin_cos(self) -> (Self, Self) {
        let (sine, cosine) = Real::sin_cos(self.0);
        (Self(sine), Self(cosine))
    }
}

/// [`dot`] as it's defined: number by number, each to the next of eight sums. Nothing that takes one at a time by its
/// place goes into lanes.
fn one_by_one(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0; 8];
    for (k, (a, b)) in a.iter().zip(b).enumerate() {
        sums[k % 8] += a * b;
    }
    let [a, b, c, d, e, f, g, h] = sums;
    ((a + e) + (c + g)) + ((b + f) + (d + h))
}

/// Numbers of very different sizes, so that another order comes out as other bits.
fn numbers(dice: &mut Dice, count: usize) -> Vec<f32> {
    (0..count).map(|_| dice.next() * exp2(dice.next() * 12.0)).collect()
}

#[test]
fn a_dot_product_adds_up_in_its_own_order() {
    let mut dice = Dice(1);
    for count in 0..200 {
        let (a, b) = (numbers(&mut dice, count), numbers(&mut dice, count + count % 3));
        assert_eq!(dot(&a, &b).to_bits(), one_by_one(&a, &b).to_bits(), "of {count} numbers");
    }
}

/// Every bit that a solve of `scene` gives in `R`, from the clips and then for `ticks` with them playing.
fn all_bits<R: Real>(scene: &Scene, iterations: u8, ticks: usize) -> Vec<Vec<u32>> {
    let mut work = Work::<R>::new(Room::EIGHT);
    let mut bench = Bench::new();
    let mut starts = Vec::new();
    let mut solved = |now: &Scene| {
        let ended = now.problem(iterations, |problem| work.solve(problem)).expect("it's solved");
        bench.out.fill(&work);
        let report = Report::of(&ended, &work);
        starts = (0..now.targets.len()).map(|member| Some(work.start(member))).collect();
        (bits(now, &bench, &report), std::mem::take(&mut starts))
    };
    let (first, mut starts) = solved(scene);
    let mut all = vec![first];
    for tick in 0..ticks {
        let (bits, next) = solved(&Scene { starts, ..playing(scene, tick) });
        all.push(bits);
        starts = next;
    }
    all
}

#[test]
fn a_solve_in_lanes_gives_the_bits_of_one_that_isnt() {
    let mut digest = 0xcbf2_9ce4_8422_2325_u64;
    for (name, iterations, scene) in cases() {
        let [lanes, plain] = [all_bits::<f32>, all_bits::<Plain>].map(|solve| solve(&scene, iterations, 10));
        for (tick, (lanes, plain)) in lanes.iter().zip(&plain).enumerate() {
            assert!(lanes == plain, "{name}, solve {tick}");
            for &bits in lanes {
                digest = (digest ^ u64::from(bits)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    // Here one processor is held to itself. CI holds three systems' answers to each other (`test-digests` in ci.yml).
    if let Some(dir) = std::env::var_os("SAPPHIRE_TEST_DIGEST_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("the digests' folder");
        std::fs::write(dir.join("contact-solver"), format!("{digest:016x}\n")).expect("a digest");
    }
    let mut dice = Dice(3);
    for people in [2, 5, 8] {
        let scene = heap(&mut dice, people, 0.1, 0.2);
        assert!(all_bits::<f32>(&scene, 8, 2) == all_bits::<Plain>(&scene, 8, 2), "{people} in a heap");
    }
}

/// The most iterations that a group's solve has (`sapphire_interaction`).
const STEPS: u8 = 8;

/// The first `others` of the [five](five_hold_one), and whom they hold.
fn so_many_hold_one(others: usize) -> Scene {
    let mut scene = five_hold_one();
    scene.targets.truncate(others + 1);
    scene.free.truncate(others + 1);
    let is_there = |site: &Site| !matches!(site, Site::On { member, .. } if usize::from(*member) > others);
    scene.goals.retain(|goal| goal.ends.iter().all(is_there));
    scene
}

/// The time of `run` in the quickest of many tries, in nanoseconds: whatever else a machine does only makes it longer.
#[expect(
    clippy::disallowed_methods,
    reason = "a time by the clock is all that's asked for, and no answer hangs on it"
)]
fn quickest(tries: usize, mut run: impl FnMut()) -> f64 {
    let time = |_| {
        let began = Instant::now();
        run();
        began.elapsed().as_secs_f64() * 1e9
    };
    (0..tries).map(time).fold(f64::INFINITY, f64::min)
}

/// What a solve takes, and whether [`dot`] is still in lanes, which no count can tell. For a quiet machine that is measured
/// on, alone and optimised: `cargo test -p sapphire_contact_solver --release --lib -- --ignored --nocapture
/// --test-threads=1 what_it_takes`.
///
/// Each case is asked for as a group asks: in the room for its size, with up to [`STEPS`] iterations, and with the answer
/// taken out. `S9`'s 12 µs a member are for those that hold one, three to six people, on a machine of the lowest desktop
/// tier. These are the least that a solve takes, with its memory at hand: in a frame it comes once.
#[test]
#[ignore = "prints what a solve takes by the clock, for a quiet machine"]
fn what_it_takes_by_the_clock() {
    let mut dice = Dice(1);
    for count in [16, 64, 256] {
        let (a, b) = (numbers(&mut dice, count), numbers(&mut dice, count));
        let of = |dot: fn(&[f32], &[f32]) -> f32| {
            quickest(200, || {
                for _ in 0..1000 {
                    black_box(dot(black_box(&a), black_box(&b)));
                }
            }) / 1000.0
        };
        let [lanes, plain] = [of(dot), of(one_by_one)];
        eprintln!("a dot product of {count}: {lanes:.1} ns, and {plain:.1} one by one");
        assert!(count < 64 || lanes * 2.0 < plain, "of {count} numbers it isn't in lanes any more");
    }
    let cases = cases().into_iter().map(|(name, _, scene)| (name.to_owned(), scene));
    for (name, scene) in
        cases.chain((2..5).map(|others| (format!("{others} hold one"), so_many_hold_one(others))))
    {
        let people = scene.targets.len();
        let mut bench = Bench::with(match people {
            ..=4 => Room::FOUR,
            5 | 6 => Room::SIX,
            _ => Room::EIGHT,
        });
        let mut solve = |now: &Scene| {
            let took = quickest(50, || {
                bench.solve(now, STEPS);
            });
            let starts: Vec<_> = (0..people).map(|member| Some(bench.scratch.start(member))).collect();
            (took / people as f64 / 1e3, starts)
        };
        let (cold, mut starts) = solve(&scene);
        let mut ticks: Vec<f64> = (0..70)
            .map(|tick| {
                let (took, next) =
                    solve(&Scene { starts: std::mem::take(&mut starts), ..playing(&scene, tick) });
                starts = next;
                took
            })
            .skip(10)
            .collect();
        ticks.sort_by(f64::total_cmp);
        let [middle, most] = [ticks[ticks.len() / 2], ticks[ticks.len() - 1]];
        eprintln!("{name}: {middle:.1} µs a member and tick, {most:.1} at most, {cold:.1} from the clips");
    }
}
