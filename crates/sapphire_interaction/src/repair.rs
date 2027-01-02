//! What a push leaves open, closed again.
//!
//! A push gives way with what holds, but it has its own bodies and joints for that, and they aren't as exact as a solve: a heavy
//! blow opens a hand by up to 9 mm and takes an arm up to 8 mm deeper into whoever it lies on. So what was pushed is solved
//! once more, with the pushed poses as the targets.
//!
//! **Everything is asked to stay where the answer has it, and not where the contact wants it.** An answer may be open itself: a
//! hold that's coming, or a straight arm. If this closed that as well, it would go on closing it while the push goes to nothing,
//! and whoever is home would jump. A sole stays where the answer has it too, and not where the push took it.
//!
//! **It's solved for as long as anybody is off their answer,** and laid on by how far it would take them: none of it up to
//! 2 mm, and all from 5 on. Setting in at a bound would be a jump of that bound, or something to remember, and this has nothing
//! to keep from one frame to the next.
//!
//! **While a hold comes in or goes it's laid on by as much as the hold weighs.** At a part weight a contact may have two poses, and
//! this would go from the one to the other in a tick. It's the contact that weighs most that counts: when a third one begins to
//! take hold, the two who hold each other already go on as they were. Whoever has been torn out still counts until they're let go
//! of, or whoever stays would be back in a wall in that tick. One who's elsewhere at once (`Torn::Moved`) doesn't: nobody lets
//! go of them, and this ends in that frame. A hold that's fully in weighs exactly 1, which changes nothing.
//!
//! **Nothing but what's drawn knows of it:** neither the push's own next tick nor the next answer.

use sapphire_body::{Body, Offset, SegmentId};
use sapphire_contact::{GroupClock, MemberKey};
use sapphire_contact_solver::{Free, Member, Problem, solve};

use crate::counts::{SolveCounts, SolveFor};
use crate::goals;
use crate::group::{Group, Lanes, Seat, Standing, Work, in_solve};
use crate::leave::Pose;
use crate::push::Answers;

/// The most steps it takes: past eight the solver may work twice as much. Two or three are what it mostly takes, and one that
/// isn't done by then is laid on as far as it came.
const STEPS: u8 = 8;

/// How far it may take anybody from where the push has them, in metres. With what ships it takes them up to 26 mm. Where two
/// have hardly any room it may find another way for an arm, and then it goes only so far along it.
const MOST: f32 = 0.03;

/// How far somebody has to be off their answer for all of it, in metres. Below that it's laid on by as much less: an answer may
/// have people a little deeper in each other than they like, and what would take them out has to end with the push.
const WHOLE: f32 = 0.01;

/// How far it has to take anybody for none of it and for all of it to be laid on, in metres. What's less nobody sees, and then it
/// isn't there: a light push in a handshake is drawn as it is, and whoever stands still doesn't stir for the hand of somebody
/// who goes home.
const NOTICED: [f32; 2] = [0.002, 0.005];

/// Who isn't pushed: they're there to be kept out of and held on to.
const STAYS: Free = {
    let mut free = Free::ALL.holding_root();
    let mut segment = 0;
    while segment < SegmentId::COUNT {
        free = free.holding(SegmentId::ALL[segment]);
        segment += 1;
    }
    free
};

impl Group {
    /// Step 7: closes what the push has opened against `answers`, and takes out again whom it took deeper into anybody or
    /// anything. Whoever wasn't pushed keeps their bits. If it can't be done the push is drawn as it is.
    pub(crate) fn mend(&mut self, answers: &Answers, work: &mut Work) {
        let off = |seat: &Seat| Some(way(seat, seat.drawn.as_ref()?, seat.pushed.as_ref()?));
        let off = self.seats.iter().flatten().filter_map(off).fold(0.0, f32::max);
        if off == 0.0 {
            return;
        }
        let origin = self.origin.unwrap_or_default();
        let Work { scratch, solution, poses, segments, goals, asked, counts, .. } = work;
        for (slot, seat) in self.seats.iter().enumerate() {
            let (Some(seat), Some(answer)) = (seat, &answers[slot]) else { continue };
            segments[slot] = Body::in_model(answer);
            poses[slot] = *answer;
            if let Some(mut pushed) = seat.pushed {
                pushed[0] = seat.root(origin).then(pushed[0]);
                poses[slot] = pushed;
            }
        }

        // A ghost isn't pushed, and what it held was let go of by the push at once. So it isn't in here either.
        let is_posed = |seat: &Seat| seat.standing == Standing::In && answers[seat.key.slot()].is_some();
        let figures = in_solve(&self.seats, segments, is_posed);
        let share = self.clock.fraction() as f32 / GroupClock::SUBTICKS as f32;
        let rows = [&self.before, self.contacts.rows()];
        goals::list(rows, share, &self.approaches, &figures, goals, asked);
        goals::as_they_are(&figures, goals);
        let weighs = goals::most_weight(rows, share);

        let mut members = [None; MemberKey::SLOTS];
        for (figure, seat) in figures.iter().zip(&self.seats) {
            let (Some(figure), Some(seat)) = (figure, seat) else { continue };
            let is_pushed = seat.pushed.is_some();
            members[usize::from(figure.lane)] = Some(Member {
                body: figure.body,
                target: &poses[seat.key.slot()],
                free: if is_pushed { Free::ALL } else { STAYS },
                solid: true,
                start: None,
                pace: is_pushed.then_some(MOST),
                drawn: None,
            });
        }
        let lanes: Lanes = figures.map(|figure| figure.map(|figure| figure.lane));
        let Some(first) = members[0] else { return };
        let count = members.iter().flatten().count();
        let members = members.map(|member| member.unwrap_or(first));
        let (around, obstacles) = self.around_origin();
        let problem = Problem {
            members: &members[..count],
            goals,
            obstacles: &around[..obstacles],
            keep_out: true,
            iterations: STEPS,
        };
        let report = solve(&problem, scratch, solution);
        counts.solved(SolveFor::Mend, &SolveCounts::of(&problem, &report));
        if !report.is_ok_and(|report| report.gave_up == 0 && report.crossing == 0) {
            return;
        }

        let mut mended = [const { None::<Pose> }; MemberKey::SLOTS];
        let mut farthest = 0.0_f32;
        for ((seat, lane), mended) in self.seats.iter().zip(lanes).zip(&mut mended) {
            let (Some(seat), Some(lane)) = (seat, lane) else { continue };
            let Some(pushed) = &seat.pushed else { continue };
            let mut pose: Pose = std::array::from_fn(|segment| solution.pose(lane.into())[segment]);
            pose[0] = seat.root(origin).inverse().then(pose[0]);
            farthest = farthest.max(way(seat, pushed, &pose));
            *mended = Some(pose);
        }
        let [none, all] = NOTICED;
        let part = ((farthest - none) / (all - none)).clamp(0.0, 1.0) * (off / WHOLE).min(1.0) * weighs;
        if part == 0.0 {
            return;
        }
        for (seat, mended) in self.seats.iter_mut().zip(mended) {
            let (Some(seat), Some(mended)) = (seat, mended) else { continue };
            let Some(pushed) = &mut seat.pushed else { continue };
            *pushed = if part < 1.0 {
                Offset::NOTHING.blend(&Offset::between(pushed, &mended), part).on(pushed)
            } else {
                mended
            };
        }
    }
}

/// How far it is from one pose of somebody to another, by the point of them that it's the most for.
fn way(seat: &Seat, from: &Pose, to: &Pose) -> f32 {
    Offset::between(from, to).way_to(&Offset::NOTHING, &seat.body, from)
}
