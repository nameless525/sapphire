//! Poses several bodies in contact at once: from the pose that each member's clip gives and what should meet what, to
//! the nearest poses in which it does. A hand reaches a hand, the feet stay where they stand, and the hips and backs
//! give as much as their joints' weights say.
//!
//! # Owns
//!
//! - **The question** ([`Problem`]): who may move and from where ([`Member`], [`Free`]), and what is asked ([`Goal`],
//!   between two [`Site`]s), and what stands in the way ([`Obstacle`]).
//! - **The answer** ([`Solution`]): each member's pose and what it adds to its target, how each goal came out ([`Met`]),
//!   and what a caller may make of the whole ([`Report`]).
//! - **How firmly a contact holds.** Of two that can't both be met, a support beats a grip and a grip a touch, and
//!   none pulls a joint past its limit, or a body into another or an obstacle.
//!
//! # Does not own
//!
//! - **Which contacts there are,** their weights and their ramps (`sapphire_contact`), and what a body is
//!   (`sapphire_body`). A [`Goal`] carries what it takes from a contact.
//! - **What an answer means.** Whether a gap is close enough, whether to let go or look for a better pose, and how fast
//!   what is drawn may follow: the group's (`sapphire_interaction`). It reads the contact's tolerance,
//!   [`REQUIRED`](sapphire_contact::ContactFlags::REQUIRED) and
//!   [`LOAD_BEARING`](sapphire_contact::ContactFlags::LOAD_BEARING), which this ignores.
//! - **Time.** A solve has no velocity, no mass and no tick. A push is `sapphire_response`'s, to come.
//! - **Finding the ground and what stands near,** and fingers.
//!
//! # Use
//!
//! Make a [`Scratch`] and a [`Solution`] once, for the largest group they'll see. After that nothing allocates.
//!
//! ```
//! use sapphire_body::{Body, Frame, SegmentId};
//! use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
//! use sapphire_contact_solver::{
//!     Free, Goal, Member, Place, Problem, Room, Scratch, Site, Solution, Unsolved, solve,
//! };
//! use sapphire_math::Vec3;
//!
//! /// Lays a right hand on a place in the group's frame, and says how far off it ended.
//! fn reach(body: &Body, clip: &[Frame], to: Vec3) -> Result<f32, Unsolved> {
//!     let palm = Place { point: Vec3::new(0.0, -0.08, 0.0), normal: Vec3::NEG_X, tangent: Vec3::NEG_Y };
//!     let there = Place { point: to, normal: Vec3::Y, tangent: Vec3::Z };
//!     let goal = Goal {
//!         ends: [Site::On { member: 0, segment: SegmentId::RightHand, place: palm }, Site::At(there)],
//!         kind: ContactKind::Touch,
//!         flags: ContactFlags::ALIGN_NORMAL,
//!         gap: 0.0,
//!         slide: 0.05,
//!         weight: ContactLoad::FULL,
//!         key: 1,
//!     };
//!     let members = [Member { body, target: clip, free: Free::ALL, solid: true, start: None, pace: None, drawn: None }];
//!     let problem = Problem {
//!         members: &members,
//!         goals: &[goal],
//!         obstacles: &[],
//!         keep_out: true,
//!         iterations: 8,
//!     };
//!
//!     // A caller that solves each tick keeps these two.
//!     let (mut scratch, mut out) = (Scratch::new(Room::SIX), Solution::new(Room::SIX));
//!     let report = solve(&problem, &mut scratch, &mut out)?;
//!     // `out.pose(0)` goes to `Body::joints_from_segments`, settled or not: it's the best there is by now.
//!     let _ = (report.settled, out.pose(0));
//!     Ok(out.goal(0).gap)
//! }
//! # assert!(reach as usize != 0);
//! ```
//!
//! A goal that can't be met is no error: the pose goes as near as it may, and [`Met::gap`] says how near. Only a
//! question that can't be read is refused ([`Unsolved`]), and then the last answer stays.
//!
//! **From tick to tick** a group's clips move by a few millimetres, and the last answer is nearly the next. So a caller
//! takes each member's [`Start`] out of the scratch after a solve ([`Scratch::start`]) and hands it in with the next
//! ([`Member::start`]). That takes fewer iterations, and where a hold has several answers it stays with the one it had. A
//! start is laid on whatever the clip does now, wherever the group's origin is, and whoever else is there. A member
//! without one begins at the clip, among others who go on.
//!
//! # How it works
//!
//! The pose sought is the one that costs least: the square of each joint's turn from its clip, by the joint's weight,
//! and of what each contact leaves open, by its softness. The arm of a hand that holds somebody weighs less while it
//! reaches them, and the trunk more, so that it's the arm that reaches (`arms`). A contact at part weight asks for its
//! share of the way, which together with a facing is no cost to make least, only a balance to find. Each iteration works
//! on the last one's pose:
//!
//! 1. **Rows** (`rows`, `limits`, `slide`, `pairs`). Each contact is three numbers that should be zero, or two where it may
//!    slide. A facing is two or three more, and each joint near its limit is one that shouldn't be below zero, as is
//!    the gap of each two capsules (`capsule`) that are near each other, or of one and an obstacle (`obstacles`). A row
//!    is kept as the push that changes it: one force and torque on a segment.
//! 2. **Stiffness** (`curvature`). A pulled arm swings on an arc, so its joints are stiffened a little, by how hard the
//!    last step pulled.
//! 3. **The matrix** (`spread`, `matrix`, `factor`). How far a pull along one row moves another's number comes from one
//!    6×6 matrix where the two rows' ways through a body part. Planted legs are folded in first, and what's left is a
//!    few rows a member, solved for all of them at once. A goal that ramps in has its weight here. Limits and pairs that
//!    would pull are let go and those that break are taken up, until none is wrong (`solve`).
//! 4. **The step** (`sweeps`, `figure`). The pulls go through each body once, from the tips in, and give every joint's
//!    turn. How much of it is taken depends on how it agrees with the last, for each part of the group by itself
//!    (`parts`): people whom no row joins don't slow each other. Where it would take two capsules through each other, or
//!    one through an obstacle, they get a row and it's worked out again, a few times over ([`Report::crossing`]).
//!
//! It stops when every row is met and what's left to go is under a millimetre, by how fast its steps shrink, or when it
//! has had its iterations. It gives up when it can't find in its share of rounds what presses, and says for whom
//! ([`Report::gave_up`]). It also ends when it has done the work that its room allows ([`Room::work`]). It goes on until
//! its last part is done or has gone as far as its caller lets it ([`Member::pace`]), and one that can't be solved ends
//! it for the others as far as they have come.
//!
//! Every number that was chosen is in `tuning`, with its unit and its reason. What only keeps a length of nothing from
//! being divided by stands beside the shapes that need it. Everything is written over a number type (`real`), so that a
//! test can count what a solve costs with the code that runs.
//!
//! **To add a kind of row,** see the page of `rows`.
//!
//! **Lanes** are the compiler's: nothing here is written for one processor. A dot product keeps eight partial sums and takes
//! its numbers in whole chunks of eight, which it puts into two registers of four (`factor`). `lanes`, a test, holds every
//! bit of a solve to a number that's never in lanes, and says how to time one. The crate's tests are built with
//! `opt-level = 3` for that.
//!
//! # Determinism
//!
//! An answer depends on the problem alone: not on what the scratch solved before, on the order of the goals or the
//! obstacles, or on the thread. Angles go through `sapphire_math::det`. `[simulation]` in `xtask/layers.toml` forbids it
//! to the simulation all the same, as poses are what is drawn.
//!
//! **The order of the members is part of the problem.** Where two limbs lie across each other, the places that keep them
//! apart are read along the first one's (`capsule`), so people in a huddle who are seated otherwise can end in another
//! pose. Keep who comes before whom from tick to tick.

#![forbid(unsafe_code)]

mod arms;
mod capsule;
mod curvature;
mod factor;
mod figure;
mod joins;
mod limits;
mod maths;
mod matrix;
mod obstacles;
mod pace;
mod pairs;
mod parts;
mod problem;
mod real;
mod report;
mod rows;
mod slide;
mod solve;
mod spread;
mod start;
mod straight;
mod sweeps;
mod swing;
mod tuning;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;
/// `kept_bodies` takes its `AssetId` from there, and this is the same one.
#[cfg(test)]
extern crate sapphire_serialize as sapphire_assets;
#[cfg(test)]
#[path = "../../../tools/sapphire_pipeline/tests/support/kept_bodies.rs"]
#[expect(dead_code, reason = "whoever makes the record writes it too")]
mod kept_bodies;
#[cfg(test)]
mod lanes;
#[cfg(test)]
mod operations;

pub use problem::{Free, Goal, Member, Obstacle, Place, Problem, Site, Solid};
pub use report::{Met, Report, Room, Scratch, Solution, Unsolved};
pub use solve::check_target;
pub use start::Start;

/// Solves `problem` and writes the poses to `out`. It allocates nothing.
///
/// A goal that can't be met is no error: `out` has its gap.
pub fn solve(problem: &Problem<'_>, scratch: &mut Scratch, out: &mut Solution) -> Result<Report, Unsolved> {
    let work = &mut scratch.work;
    let ended = work.solve(problem)?;
    // The step that a part gave up in comes from no solution, so of the poses round it the less deep one is given. The next
    // solve goes on from the step all the same: a few more come apart from there than from before it.
    let deeper = work.ended_deeper(&ended);
    if deeper {
        work.swap_back(ended.gave_up);
    }
    out.fill(work);
    let report = Report::of(&ended, work);
    if deeper {
        work.swap_back(ended.gave_up);
    }
    Ok(report)
}
