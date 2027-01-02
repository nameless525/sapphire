//! What a frame did for those who hold each other, in numbers. Nothing here is read by a solve, nor by the simulation.
//!
//! **All of it adds up by sums and maxima alone.** Groups are solved in any order and in as many jobs as there are, and the
//! counts of a frame are the same. They're whole numbers, so that they're the same to the bit as well: a depth is in
//! micrometres and an angle in thousandths of a degree.
//!
//! **Five are refused for want of room, and none stands for another:** a solve ([`SolveCounts::without_room`]), a contact
//! ([`GroupCounts::contacts_without_room`]), a hold ([`GroupCounts::holds_without_room`]), a blow
//! ([`GroupCounts::blows_without_bodies`]) and a tick of a push ([`GroupCounts::ticks_without_room`]). What a step leaves out of
//! its rows ([`SolveCounts::most_left_out`]) and a group of what stands around it ([`GroupCounts::obstacles_left_out`]) refuses
//! nothing.
//!
//! **No number here is how deep anybody is drawn in anybody.** An answer's depth is the solver's, and a walk and a push come
//! after it. That of a [mend](SolveFor::Mend) is the nearest to it, but only a part of one is laid on as a push ends.

use sapphire_contact_solver::{Problem, Report, Unsolved};

/// What a solve was for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolveFor {
    /// How everybody is to be drawn, of which a group has one a frame. Somebody new may be among them.
    Answer,
    /// The same with somebody new who doesn't come in with it, so that nothing of it is shown. An answer without them follows.
    BadTry,
    /// How far open hands would be drawn on the way to an answer that jumped. It takes no step.
    Look,
    /// That way itself, for those whose hands would be.
    Walk,
    /// What a push has opened, closed again. A group has one a frame for as long as anybody is off their answer.
    Mend,
}

/// What solves for one purpose came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SolveCounts {
    /// How many there were, those that were refused among them.
    pub solves: u32,
    /// Of these, those refused as the problem was larger than the [`Work`](crate::Work), and those refused for what's in it.
    pub without_room: u32,
    pub refused: u32,
    /// The steps of all of them.
    pub steps: u32,
    /// How many came to rest.
    pub settled: u32,
    /// How many neither did nor took all their steps nor gave up, with nobody held back and no [free arm](Report::swings) on its
    /// way round its body: they had spent the work that they may take. One that had and has either isn't told apart from one
    /// that ended for that, and isn't here.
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
    /// joint was past its limit, in thousandths of a degree. **The first is 0 for a [look](SolveFor::Look) and a
    /// [walk](SolveFor::Walk),** in which nobody keeps out of anybody, however deep they are.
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

    /// What one solve came to.
    pub(crate) fn of(problem: &Problem<'_>, solved: &Result<Report, Unsolved>) -> Self {
        Self::of_one(problem.iterations, !problem.obstacles.is_empty(), solved)
    }

    fn of_one(iterations: u8, is_among_obstacles: bool, solved: &Result<Report, Unsolved>) -> Self {
        let one = Self { solves: 1, among_obstacles: is_among_obstacles.into(), ..Self::default() };
        let report = match solved {
            Ok(report) => report,
            Err(Unsolved::NoRoom) => return Self { without_room: 1, ..one },
            Err(_) => return Self { refused: 1, ..one },
        };
        let (gave_up, held_back) = (report.gave_up != 0, report.held_back != 0);
        let is_on_its_way = held_back || report.swings != 0;
        Self {
            steps: report.iterations.into(),
            settled: report.settled.into(),
            spent: (report.iterations < iterations && !report.settled && !gave_up && !is_on_its_way).into(),
            held_back: held_back.into(),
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

/// What solves came to, by what they were for. Each has a field and no place in an array, so that a purpose without one is an
/// error as this is compiled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Solves {
    answer: SolveCounts,
    bad_try: SolveCounts,
    look: SolveCounts,
    walk: SolveCounts,
    mend: SolveCounts,
}

impl Solves {
    fn add(&mut self, Self { answer, bad_try, look, walk, mend }: &Self) {
        self.answer.add(answer);
        self.bad_try.add(bad_try);
        self.look.add(look);
        self.walk.add(walk);
        self.mend.add(mend);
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
    /// [`Self::solves`] gives them.
    pub(crate) solves: Solves,
    /// Contacts that a tick left out as those that go before them fill a limit, once for each tick.
    pub contacts_without_room: u32,
    /// Holds refused as there are as many groups, people or contacts as there may be. Which of these it was isn't said. **It
    /// counts the asks:** one that waits is asked for with every frame.
    pub holds_without_room: u32,
    /// The groups that have bodies to give way with.
    pub responses: u32,
    /// Blows for somebody who's posed with others, when no bodies were left for them: other groups had all there are, or there
    /// are none at all ([`Caps::responses`](crate::Caps::responses)), as on a phone. There it's every one. A blow for whoever is
    /// in no group or still waits to come in isn't one.
    pub blows_without_bodies: u32,
    /// Ticks of a push that came to nothing, as more met than there's room for, and those that the solver refused. The first
    /// asks for more room, and the second is a fault of what it was given: a blow that's no number, for one. Of either kind what
    /// was there fades.
    pub ticks_without_room: u32,
    pub ticks_refused: u32,
    /// How deep a push had anybody in what stands around at most, in micrometres, with what the answer has there. What the answer
    /// keeps in place isn't in it, nor is what's drawn while a push fades. **0 unless it's asked for**
    /// ([`Work::measure_depth`](crate::Work::measure_depth)).
    pub pushed_in_um: u32,
    /// What the groups keep out of, by what each was told last, and what was there as well and is left out: past the
    /// [most](crate::GroupSize::MOST_AROUND), too far off, or unreadable. A group is told only as many as it takes, so whoever
    /// tells it adds the others. **0 left out isn't all that there is:** what has no such shape, as a mesh or terrain, isn't told
    /// and isn't here.
    pub obstacles: u32,
    pub obstacles_left_out: u32,
}

impl GroupCounts {
    #[must_use]
    pub fn solves(&self, purpose: SolveFor) -> &SolveCounts {
        let Solves { answer, bad_try, look, walk, mend } = &self.solves;
        match purpose {
            SolveFor::Answer => answer,
            SolveFor::BadTry => bad_try,
            SolveFor::Look => look,
            SolveFor::Walk => walk,
            SolveFor::Mend => mend,
        }
    }

    /// Notes a solve.
    pub(crate) fn solved(&mut self, purpose: SolveFor, one: &SolveCounts) {
        let Solves { answer, bad_try, look, walk, mend } = &mut self.solves;
        let all = match purpose {
            SolveFor::Answer => answer,
            SolveFor::BadTry => bad_try,
            SolveFor::Look => look,
            SolveFor::Walk => walk,
            SolveFor::Mend => mend,
        };
        all.add(one);
    }

    /// Another frame's with these: sums, and the most of both.
    pub fn add(&mut self, other: &Self) {
        self.groups += other.groups;
        self.members += other.members;
        self.holds += other.holds;
        self.ticks += other.ticks;
        self.solves.add(&other.solves);
        self.contacts_without_room += other.contacts_without_room;
        self.holds_without_room += other.holds_without_room;
        self.responses += other.responses;
        self.blows_without_bodies += other.blows_without_bodies;
        self.ticks_without_room += other.ticks_without_room;
        self.ticks_refused += other.ticks_refused;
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
        swings: 0,
        crossing: 0,
        left_out: 0,
        gave_up: 0,
    };

    /// What two memories have makes sums, and of depths the most, whichever is first.
    #[test]
    fn what_groups_have_adds_up() {
        let of = |by: u32| {
            let solves = |some: u32| SolveCounts { solves: some * by, ..SolveCounts::default() };
            GroupCounts {
                groups: by,
                members: 2 * by,
                holds: 3 * by,
                ticks: 4 * by,
                solves: Solves {
                    answer: solves(1),
                    bad_try: solves(2),
                    look: solves(3),
                    walk: solves(4),
                    mend: solves(13),
                },
                contacts_without_room: 5 * by,
                holds_without_room: 6 * by,
                responses: 7 * by,
                blows_without_bodies: 8 * by,
                ticks_without_room: 9 * by,
                ticks_refused: 10 * by,
                pushed_in_um: 1_000 * by,
                obstacles: 11 * by,
                obstacles_left_out: 12 * by,
            }
        };
        for order in [[1, 2], [2, 1]] {
            let mut all = GroupCounts::default();
            order.iter().for_each(|&by| all.add(&of(by)));
            assert_eq!(all, GroupCounts { pushed_in_um: 2_000, ..of(3) });
        }
        let purposes = [SolveFor::Answer, SolveFor::BadTry, SolveFor::Look, SolveFor::Walk, SolveFor::Mend];
        let mut all = of(1);
        for purpose in purposes {
            all.solved(purpose, &SolveCounts { steps: 7, ..SolveCounts::default() });
        }
        assert_eq!(
            purposes.map(|purpose| (all.solves(purpose).solves, all.solves(purpose).steps)),
            [(1, 7), (2, 7), (3, 7), (4, 7), (13, 7)]
        );
    }

    /// Each that a report says goes to one place, in the units that are promised, and two reports make sums and maxima.
    #[test]
    fn a_report_is_counted_by_its_parts() {
        let of = |is_among: bool, report: Result<Report, Unsolved>| SolveCounts::of_one(8, is_among, &report);
        let one = SolveCounts { solves: 1, ..SolveCounts::default() };
        let cases = [
            (Err(Unsolved::NoRoom), SolveCounts { without_room: 1, ..one }),
            (Err(Unsolved::NotFinite), SolveCounts { refused: 1, ..one }),
            (
                Ok(Report { iterations: 3, settled: true, ..NOTHING }),
                SolveCounts { steps: 3, settled: 1, ..one },
            ),
            (Ok(Report { iterations: 3, ..NOTHING }), SolveCounts { steps: 3, spent: 1, ..one }),
            (
                Ok(Report { iterations: 3, held_back: 0b1, ..NOTHING }),
                SolveCounts { steps: 3, held_back: 1, ..one },
            ),
            (Ok(Report { iterations: 3, swings: 0b10, ..NOTHING }), SolveCounts { steps: 3, ..one }),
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
            solves: 11,
            without_room: 1,
            refused: 1,
            steps: 39,
            settled: 1,
            spent: 1,
            held_back: 2,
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
