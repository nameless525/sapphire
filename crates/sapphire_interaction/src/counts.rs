//! What a frame did for those who hold each other, in numbers. Nothing here is read by a solve, nor by the simulation.
//!
//! **All of it adds up by sums and maxima alone.** Groups are solved in any order and in as many jobs as there are, and the
//! counts of a frame are the same. They're whole numbers, so that they're the same to the bit as well: a depth is in
//! micrometres and an angle in thousandths of a degree.
//!
//! **Five things can find no room, and none stands for another:** a solve ([`SolveCounts::without_room`]), a contact
//! ([`GroupCounts::contacts_without_room`]), a hold ([`GroupCounts::holds_without_room`]), a blow
//! ([`GroupCounts::blows_without_bodies`]) and a tick of a push ([`GroupCounts::ticks_lost`]).

use sapphire_contact_solver::{Problem, Report, Unsolved};

/// What a solve was for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolveFor {
    /// How everybody is to be drawn. There are two in the frame of a try that was bad.
    Answer,
    /// How far open hands would be drawn on the way to an answer that jumped. It takes no step.
    Look,
    /// That way itself, for those whose hands would be.
    Walk,
}

impl SolveFor {
    pub const ALL: [Self; 3] = [Self::Answer, Self::Look, Self::Walk];
}

/// What solves for one purpose came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SolveCounts {
    /// How many there were, those that were refused and those that nothing was shown of among them.
    pub solves: u32,
    /// Of these, those refused as the problem was larger than the [`Work`](crate::Work), and those refused for what's in it.
    pub without_room: u32,
    pub refused: u32,
    /// The steps of all of them.
    pub steps: u32,
    /// How many came to rest.
    pub settled: u32,
    /// How many neither did nor took all their steps nor gave up, as they had spent the work that they may take.
    pub spent: u32,
    /// In how many somebody was stopped on their way by their pace.
    pub held_back: u32,
    /// In how many a limb may have gone through somebody.
    pub crossing: u32,
    /// In how many somebody got no pose that's to be shown.
    pub gave_up: u32,
    /// How many had something to keep out of beside each other, and how many of those gave up. Each costs more than the same
    /// with nothing around, so these may give up where that wouldn't.
    pub among_obstacles: u32,
    pub gave_up_among_obstacles: u32,
    /// The most limits and pairs that one step left out for want of room.
    pub most_left_out: u32,
    /// The deepest that anybody was in anybody or anything, past what flesh gives, in micrometres, and the farthest that a
    /// joint was past its limit, in thousandths of a degree. They're of any solve, so of a bad try as well.
    pub deepest_um: u32,
    pub past_limit_mdeg: u32,
}

impl SolveCounts {
    fn add(&mut self, other: &Self) {
        self.solves += other.solves;
        self.without_room += other.without_room;
        self.refused += other.refused;
        self.steps += other.steps;
        self.settled += other.settled;
        self.spent += other.spent;
        self.held_back += other.held_back;
        self.crossing += other.crossing;
        self.gave_up += other.gave_up;
        self.among_obstacles += other.among_obstacles;
        self.gave_up_among_obstacles += other.gave_up_among_obstacles;
        self.most_left_out = self.most_left_out.max(other.most_left_out);
        self.deepest_um = self.deepest_um.max(other.deepest_um);
        self.past_limit_mdeg = self.past_limit_mdeg.max(other.past_limit_mdeg);
    }

    /// What one solve of so many `iterations` came to.
    fn of(iterations: u8, is_among_obstacles: bool, solved: &Result<Report, Unsolved>) -> Self {
        let one = Self { solves: 1, among_obstacles: is_among_obstacles.into(), ..Self::default() };
        let report = match solved {
            Ok(report) => report,
            Err(Unsolved::NoRoom) => return Self { without_room: 1, ..one },
            Err(_) => return Self { refused: 1, ..one },
        };
        let gave_up = report.gave_up != 0;
        Self {
            steps: report.iterations.into(),
            settled: report.settled.into(),
            spent: (report.iterations < iterations && !report.settled && !gave_up).into(),
            held_back: (report.held_back != 0).into(),
            crossing: (report.crossing != 0).into(),
            gave_up: gave_up.into(),
            gave_up_among_obstacles: (gave_up && is_among_obstacles).into(),
            most_left_out: report.left_out.into(),
            deepest_um: micrometres(report.deepest),
            past_limit_mdeg: (report.past_limit.to_degrees() * 1e3).round() as u32,
            ..one
        }
    }
}

/// What a frame did for all groups ([`Groups::take_counts`](crate::Groups::take_counts)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupCounts {
    /// The groups there are, at rest too, everybody who's in one, and the holds that they're asked for, those that wait among
    /// them.
    pub groups: u32,
    pub members: u32,
    pub holds: u32,
    /// The ticks that their contacts went through, a group's each.
    pub ticks: u32,
    /// By [`SolveFor`]. [`Self::solves`] gives them.
    pub(crate) solves: [SolveCounts; SolveFor::ALL.len()],
    /// Contacts that a tick left out as those that go before them fill a limit, once for each tick.
    pub contacts_without_room: u32,
    /// Holds refused as there are as many groups, people or contacts as there may be. **It counts the asks:** one that waits is
    /// asked for with every frame.
    pub holds_without_room: u32,
    /// The groups that have bodies to give way with.
    pub responses: u32,
    /// Blows for somebody who's posed with others, when other groups had all the bodies there are. A blow for whoever is in no
    /// group or still waits to come in isn't one.
    pub blows_without_bodies: u32,
    /// Ticks of a push that came to nothing, as more met than there's room for or the solver refused them. What was there fades.
    pub ticks_lost: u32,
    /// How deep a push had anybody in what stands around at most, in micrometres, with what the answer has there.
    pub pushed_in_um: u32,
    /// What the groups keep out of, by what each was told last, and what was there as well and is left out: past the
    /// [most](crate::GroupSize::MOST_AROUND), too far off, or unreadable. A group is told only as many as it takes, so whoever
    /// tells it adds the others.
    pub obstacles: u32,
    pub obstacles_left_out: u32,
}

impl GroupCounts {
    #[must_use]
    pub fn solves(&self, purpose: SolveFor) -> &SolveCounts {
        &self.solves[purpose as usize]
    }

    /// Notes a solve.
    pub(crate) fn solved(
        &mut self,
        purpose: SolveFor,
        problem: &Problem<'_>,
        solved: &Result<Report, Unsolved>,
    ) {
        let one = SolveCounts::of(problem.iterations, !problem.obstacles.is_empty(), solved);
        self.solves[purpose as usize].add(&one);
    }

    pub(crate) fn add(&mut self, other: &Self) {
        self.groups += other.groups;
        self.members += other.members;
        self.holds += other.holds;
        self.ticks += other.ticks;
        self.solves.iter_mut().zip(&other.solves).for_each(|(all, one)| all.add(one));
        self.contacts_without_room += other.contacts_without_room;
        self.holds_without_room += other.holds_without_room;
        self.responses += other.responses;
        self.blows_without_bodies += other.blows_without_bodies;
        self.ticks_lost += other.ticks_lost;
        self.pushed_in_um = self.pushed_in_um.max(other.pushed_in_um);
        self.obstacles += other.obstacles;
        self.obstacles_left_out += other.obstacles_left_out;
    }
}

pub(crate) fn micrometres(metres: f32) -> u32 {
    (metres * 1e6).round() as u32
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use super::*;

    const NOTHING: Report = Report {
        iterations: 0,
        settled: false,
        cost: 0.0,
        deepest: 0.0,
        depths: [0.0; _],
        past_limit: 0.0,
        past_limits: [0.0; _],
        root_stopped: 0,
        held_back: 0,
        crossing: 0,
        left_out: 0,
        gave_up: 0,
    };

    /// Each that a report says goes to one place, in the units that are promised, and two reports make sums and maxima.
    #[test]
    fn a_report_is_counted_by_its_parts() {
        let of = |is_among: bool, report: Result<Report, Unsolved>| SolveCounts::of(8, is_among, &report);
        let one = SolveCounts { solves: 1, ..SolveCounts::default() };
        let cases = [
            (Err(Unsolved::NoRoom), SolveCounts { without_room: 1, ..one }),
            (Err(Unsolved::NotFinite), SolveCounts { refused: 1, ..one }),
            (
                Ok(Report { iterations: 3, settled: true, ..NOTHING }),
                SolveCounts { steps: 3, settled: 1, ..one },
            ),
            (Ok(Report { iterations: 3, ..NOTHING }), SolveCounts { steps: 3, spent: 1, ..one }),
            (Ok(Report { iterations: 8, ..NOTHING }), SolveCounts { steps: 8, ..one }),
            (
                Ok(Report { iterations: 3, gave_up: 0b110, ..NOTHING }),
                SolveCounts { steps: 3, gave_up: 1, ..one },
            ),
            (
                Ok(Report { iterations: 8, held_back: 0b11, crossing: 0b100, left_out: 7, ..NOTHING }),
                SolveCounts { steps: 8, held_back: 1, crossing: 1, most_left_out: 7, ..one },
            ),
            (
                Ok(Report { iterations: 8, deepest: 0.012_345_6, past_limit: PI / 180.0, ..NOTHING }),
                SolveCounts { steps: 8, deepest_um: 12_346, past_limit_mdeg: 1_000, ..one },
            ),
        ];
        let mut all = SolveCounts::default();
        for (report, counts) in cases {
            assert_eq!(of(false, report), counts, "{report:?}");
            let gave_up_among_obstacles = counts.gave_up;
            assert_eq!(
                of(true, report),
                SolveCounts { among_obstacles: 1, gave_up_among_obstacles, ..counts },
                "{report:?}"
            );
            all.add(&counts);
        }
        all.add(&of(
            true,
            Ok(Report { deepest: 0.002, past_limit: 0.01, left_out: 3, gave_up: 1, ..NOTHING }),
        ));
        let sums = SolveCounts {
            solves: 9,
            without_room: 1,
            refused: 1,
            steps: 33,
            settled: 1,
            spent: 1,
            held_back: 1,
            crossing: 1,
            gave_up: 2,
            among_obstacles: 1,
            gave_up_among_obstacles: 1,
            most_left_out: 7,
            deepest_um: 12_346,
            past_limit_mdeg: 1_000,
        };
        assert_eq!(all, sums);
    }
}
