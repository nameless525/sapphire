//! How those who hold on to each other are drawn on their way to an answer that jumped.
//!
//! What's drawn goes a share of its way a tick, each joint by itself. In two poses the hands of a pair are closed, and half way
//! from the one to the other they may be a hand's length apart. And of two who hold on to each other the one with less to go is
//! there first.
//!
//! **Where that would open what holds, a solve takes them there.** Its targets are the answer, it goes on from where they're
//! drawn, nobody goes farther than their pace, and what holds is all that's asked of it. Nobody keeps out of anybody
//! in it, as in any other way that's drawn: whoever begins inside somebody couldn't get out.
//!
//! **It can come to rest elsewhere:** two who stand on the other side of their hands stay there. Then it's the answer that
//! gives in, and the next solve for everybody goes on from where they're drawn.

use sapphire_body::{Body, Frame, Offset, SegmentId};
use sapphire_contact::{ContactKey, ContactLoad, MemberKey, Row};
use sapphire_contact_solver::{Free, Member, Problem, Report, Start, solve};

use crate::counts::{SolveCounts, SolveFor};
use crate::goals::{self, names};
use crate::group::{Group, Lanes, STEPS, Work, in_solve};
use crate::judge::GONE;
use crate::leave::Pose;

/// How far a contact that holds may be drawn open on the way before a solve takes those it's on, in metres.
const MAY_OPEN: f32 = 0.01;

/// What each place's pose adds to the clip, and that pose, against their own root. None for whoever isn't drawn.
pub(crate) type Drawn = [Option<(Offset, Pose)>; MemberKey::SLOTS];

impl Group {
    /// Those of these places, a bit each, with everybody whom something that holds joins to them, over others too.
    pub(crate) fn joined(&self, mut places: u8) -> u8 {
        loop {
            let before = places;
            for row in self.contacts.rows().iter().filter(|row| self.holds_firmly(row)) {
                let on = self.on(row);
                if on & places != 0 {
                    places |= on;
                }
            }
            if places == before {
                return places;
            }
        }
    }

    /// Whether a contact is in full force and has closed. One that hasn't is still on its way, and may be open.
    fn holds_firmly(&self, row: &Row) -> bool {
        row.weight() == ContactLoad::FULL && self.notes.have_met(row.key())
    }

    /// Whether a contact is as far open as one that's gone, the way those it's on were drawn last and where their clips have
    /// them now. After a jump the answer may be, while they hold on to each other on their way there. Whoever runs off is
    /// drawn as the answer has them.
    pub(crate) fn looks_open(&self, contact: ContactKey, tolerance: f32) -> bool {
        let Some(row) = self.contacts.rows().iter().find(|row| row.key() == contact) else { return false };
        let spec = row.contact().spec();
        let origin = self.origin.unwrap_or_default();
        let mut segments = [[Frame::IDENTITY; SegmentId::COUNT]; MemberKey::SLOTS];
        for (seat, segments) in self.seats.iter().zip(&mut segments) {
            if let Some(seat) = seat.as_ref().filter(|seat| names(spec, seat.key)) {
                let drawn = placed(&seat.root(origin), &seat.added.on(&seat.target.pose));
                *segments = Body::in_model(&drawn);
            }
        }
        let figures = in_solve(&self.seats, &segments, |seat| names(spec, seat.key));
        goals::far(spec, &figures) > GONE.max(tolerance)
    }

    /// The places of those whom a contact is on, a bit each.
    fn on(&self, row: &Row) -> u8 {
        let on = self.living().filter(|seat| names(row.contact().spec(), seat.key));
        on.fold(0, |on, seat| on | 1 << seat.key.slot())
    }

    /// Takes those by a solve toward their `answers` whose hands `drawn` would have open, as far as they may be drawn after
    /// `ticks`, and puts that in `drawn`. `farther` than that from their answer somebody isn't there yet.
    pub(crate) fn walk(
        &mut self,
        work: &mut Work,
        lanes: &Lanes,
        answers: &Drawn,
        drawn: &mut Drawn,
        [ticks, farther]: [f32; 2],
    ) {
        self.ask_what_holds(work);
        let mut starts = [const { None::<Start> }; MemberKey::SLOTS];
        // Without a step it says how far open they'd be.
        if work.asked.is_empty() || self.pose_toward(work, lanes, drawn, &starts, 0, None).is_none() {
            return;
        }
        let gap = |place: usize| work.solution.goal(place).gap;
        let open = work.asked.iter().enumerate().filter(|&(place, _)| gap(place) > MAY_OPEN);
        let rows = self.contacts.rows();
        let open = open.filter_map(|(_, asked)| rows.iter().find(|row| row.key() == asked.key));
        let walkers = self.joined(open.fold(0, |open, row| open | self.on(row)));
        if walkers == 0 {
            return;
        }

        let origin = self.origin.unwrap_or_default();
        let is_one = |slot: usize| walkers >> slot & 1 != 0;
        for (slot, seat) in self.seats.iter().enumerate().filter(|&(slot, _)| is_one(slot)) {
            let (Some(seat), Some((_, answer))) = (seat, &answers[slot]) else { continue };
            let root = seat.root(origin);
            let now = placed(&root, &seat.added.on(&seat.target.pose));
            starts[slot] = Start::at(&seat.body, &placed(&root, answer), &now);
        }
        let pace = Some(Offset::MOST_WAY * ticks);
        let Some(report) = self.pose_toward(work, lanes, answers, &starts, STEPS, pace) else { return };

        let (mut under_way, mut away) = (0_u8, 0_u8);
        for slot in (0..MemberKey::SLOTS).filter(|&slot| is_one(slot)) {
            let (Some(seat), Some(lane), Some((answer, _))) =
                (&self.seats[slot], lanes[slot], &answers[slot])
            else {
                continue;
            };
            let mut pose: Pose = std::array::from_fn(|s| work.solution.pose(lane.into())[s]);
            pose[0] = seat.root(origin).inverse().then(pose[0]);
            let added = Offset::between(&seat.target.pose, &pose);
            under_way |= (report.held_back >> lane & 1) << slot;
            away |= u8::from(added.way_to(answer, &seat.body, &seat.target.pose) > farther) << slot;
            drawn[slot] = Some((added, pose));
        }
        for slot in (0..MemberKey::SLOTS).filter(|&slot| is_one(slot)) {
            let together = self.joined(1 << slot);
            if together & under_way != 0 || together & away == 0 {
                continue;
            }
            // Nothing stopped them, and they aren't there: they rest where they are.
            let (Some(seat), Some((_, pose))) = (&mut self.seats[slot], &drawn[slot]) else { continue };
            let root = seat.root(origin);
            seat.start = Start::at(&seat.body, &placed(&root, &seat.target.pose), &placed(&root, pose));
        }
    }

    /// Leaves of what the last solve was asked what holds, and the feet, which come after the contacts.
    fn ask_what_holds(&self, work: &mut Work) {
        let Work { goals, asked, .. } = work;
        let rows = self.contacts.rows();
        let holds = |key| rows.iter().any(|row| row.key() == key && self.holds_firmly(row));
        let mut each = asked.iter();
        goals.retain(|_| each.next().is_none_or(|asked| asked.is_full && holds(asked.key)));
        asked.retain(|asked| asked.is_full && holds(asked.key));
    }

    /// Solves what's asked with `targets` for everybody who was in the last solve, from their `starts`. None if it can't be.
    fn pose_toward(
        &self,
        work: &mut Work,
        lanes: &Lanes,
        targets: &Drawn,
        starts: &[Option<Start>; MemberKey::SLOTS],
        iterations: u8,
        pace: Option<f32>,
    ) -> Option<Report> {
        let origin = self.origin.unwrap_or_default();
        let Work { scratch, solution, poses, goals, counts, .. } = work;
        for ((seat, target), pose) in self.seats.iter().zip(targets).zip(poses.iter_mut()) {
            // A ghost isn't drawn, and stays where it was put.
            if let (Some(seat), Some((_, target))) = (seat, target) {
                *pose = placed(&seat.root(origin), target);
            }
        }
        let mut members = [None; MemberKey::SLOTS];
        for (slot, seat) in self.seats.iter().enumerate() {
            let (Some(seat), Some(lane)) = (seat, lanes[slot]) else { continue };
            members[usize::from(lane)] = Some(Member {
                body: &seat.body,
                target: &poses[slot],
                free: Free::ALL,
                solid: false,
                start: starts[slot].as_ref(),
                pace,
                drawn: None,
            });
        }
        let first = members[0]?;
        let count = members.iter().flatten().count();
        let members = members.map(|member| member.unwrap_or(first));
        let members = &members[..count];
        // Nobody keeps out of anything, so what stands around is no matter.
        let problem = Problem { members, goals, obstacles: &[], keep_out: false, iterations };
        let report = solve(&problem, scratch, solution);
        let purpose = if iterations == 0 { SolveFor::Look } else { SolveFor::Walk };
        counts.solved(purpose, &SolveCounts::of(&problem, &report));
        report.ok()
    }
}

/// A pose against somebody's own root, as a solve has it.
fn placed(root: &Frame, pose: &Pose) -> Pose {
    let mut placed = *pose;
    placed[0] = root.then(pose[0]);
    placed
}
