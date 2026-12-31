//! What a blow does to somebody in a group. It goes into bodies of theirs, `sapphire_response`'s, and what those add is laid
//! on the answer. Contacts, judging and the next solve know the answer alone: a push never comes back into them.
//!
//! **What holds isn't let go of.** A hand that holds, whatever is held, and a foot that stands stay where the answer has them,
//! and the arm or leg gives way: so hands stay together, and nobody feels yet what their partner takes. But a trunk goes with
//! a blow, whoever's hand is on it.
//!
//! **Whose clock stands is held as they are,** against the answer. If everybody's does, as when somebody hits whom they hold,
//! the world's clock has the ticks go on that a blow needs.

use sapphire_body::{Blow, Frame, Offset, SegmentId, Segments};
use sapphire_contact::{ContactEnd, GroupClock, MemberKey, Row};
use sapphire_math::Vec3;
use sapphire_response::{Member, Response, Tick};

use crate::group::{Group, Lead, Seat, Standing, Work};
use crate::leave::Pose;

/// From how much of its weight on a contact or a sole isn't let go of.
const HOLDS: f32 = 0.5;

const TICK: u64 = GroupClock::SUBTICKS as u64;

/// A group's bodies, for as long as it has some.
#[derive(Debug)]
pub(crate) struct Pushes {
    response: Response,
    /// How much of a tick has gone by since their last, in subticks. It's the group's clock's until that has stood still.
    fraction: u32,
}

/// Everybody's answer in a group's space, by their place. None for whoever has none.
pub(crate) type Answers = [Option<Pose>; MemberKey::SLOTS];

impl Seat {
    /// The answer in a space that begins at `origin`.
    fn answer(&self, origin: Vec3) -> Option<Pose> {
        let mut pose = self.drawn.filter(|_| !self.is_ghost())?;
        let root = self.target.root;
        pose[0] = Frame { translation: root.translation - origin, ..root }.then(pose[0]);
        Some(pose)
    }

    /// What's drawn adds to the target, a push too.
    pub(crate) fn drawn_with(&self) -> Offset {
        match &self.pushed {
            Some(pushed) => Offset::between(&self.target.pose, pushed),
            None => self.added.clone(),
        }
    }
}

impl Group {
    /// A blow for a member, with the next tick. It takes a response from `spare` if the group has none. False if there is none,
    /// or the group doesn't pose them yet.
    pub(crate) fn strike(&mut self, member: MemberKey, blow: Blow, spare: &mut Vec<Response>) -> bool {
        let fraction = self.clock.fraction();
        let is_posed = |seat: &&mut Seat| seat.standing == Standing::In;
        if self.seat_mut(member).filter(is_posed).is_none() {
            return false;
        }
        if self.pushes.is_none() {
            self.pushes = spare.pop().map(|response| Pushes { response, fraction });
        }
        let is_answered = self.pushes.is_some();
        if let Some(seat) = self.seat_mut(member).filter(|_| is_answered) {
            let sum = seat.blow.unwrap_or_default();
            seat.blow = Some(Blow { velocity: sum.velocity + blow.velocity, spin: sum.spin + blow.spin });
        }
        is_answered
    }

    /// The response back, once nothing is left of any push and no blow waits.
    pub(crate) fn done_with(&mut self) -> Option<Response> {
        let is_done = |pushes: &mut Pushes| {
            !pushes.response.is_awake() && !self.seats.iter().flatten().any(|seat| seat.blow.is_some())
        };
        self.pushes.take_if(is_done).map(|pushes| pushes.response)
    }

    /// The response back, whatever it's at: the group goes.
    pub(crate) fn give_back(&mut self) -> Option<Response> {
        let mut response = self.pushes.take()?.response;
        response.clear();
        Some(response)
    }

    /// Everybody's answer as it is now.
    pub(crate) fn answers(&self) -> Answers {
        let origin = self.origin.unwrap_or_default();
        std::array::from_fn(|slot| self.seats[slot].as_ref()?.answer(origin))
    }

    /// Step 6: the ticks that bodies are owed, each between the answers `was` before this frame and is now, and what they add.
    /// `span` is how many subticks go by for them.
    pub(crate) fn respond(&mut self, work: &Work, was: &Answers, span: u64) {
        let answers = self.answers();
        let Self { pushes, seats, clock, origin, is_drawn_anew, .. } = self;
        let Some(Pushes { response, fraction }) = pushes else { return };
        let gone = u64::from(*fraction) + span;
        for tick in 1..=gone / TICK {
            let at = tick * TICK - u64::from(*fraction);
            let led = led_at(&work.leads, at);
            let members = std::array::from_fn(|slot| {
                let (seat, is) = (seats[slot].as_ref()?, answers[slot].as_ref()?);
                Some(Member {
                    key: seat.key,
                    body: &seat.body,
                    // Whoever had none before stood there.
                    was: was[slot].as_ref().unwrap_or(is),
                    is,
                    led: led[slot],
                    is_frozen: seat.span == 0,
                    blow: seat.blow.filter(|_| tick == 1),
                })
            });
            let share = at as f32 / span as f32;
            let origin = origin.unwrap_or_default();
            // Nobody is told yet who holds whom: a hand that holds is led.
            let ties = &[];
            response.step(&Tick { share, epoch: clock.epoch(), origin, members: &members, ties });
        }
        *fraction = (gone % TICK) as u32;
        let share = *fraction as f32 / TICK as f32;
        for (seat, answer) in seats.iter_mut().zip(&answers) {
            let Some(seat) = seat else { continue };
            if gone >= TICK {
                seat.blow = None;
            }
            let pushed = answer.as_ref().and_then(|answer| response.pushed(seat.key, share, answer));
            let pushed = pushed.map(|mut pose| {
                let root = seat.target.root;
                let root = Frame { translation: root.translation - origin.unwrap_or_default(), ..root };
                pose[0] = root.inverse().then(pose[0]);
                pose
            });
            *is_drawn_anew |= pushed.is_some() || seat.pushed.is_some();
            seat.pushed = pushed;
        }
    }
}

/// What nobody lets go of at a moment of the frame: since the tick before it, as a tick's contacts are those of its end.
pub(crate) fn led_at(leads: &[Lead], at: u64) -> [Segments; MemberKey::SLOTS] {
    leads.iter().rev().find(|lead| lead.at <= at).map_or_else(Default::default, |lead| lead.led)
}

/// What `rows` and their own feet don't let go of, by each one's place. No row is a keep-out, which would hold nothing.
pub(crate) fn led(seats: &[Option<Seat>], rows: &[Row]) -> [Segments; MemberKey::SLOTS] {
    let mut led = [Segments::NONE; MemberKey::SLOTS];
    for (led, seat) in led.iter_mut().zip(seats) {
        let Some(seat) = seat else { continue };
        let [left, right] = seat.target.stands.as_chunks::<2>().0 else { unreachable!("two soles a foot") };
        for (foot, soles) in [(SegmentId::LeftFoot, left), (SegmentId::RightFoot, right)] {
            if soles[0].max(soles[1]) >= HOLDS {
                *led = led.with(foot);
            }
        }
    }
    let holds = |row: &&Row| row.weight().share() >= HOLDS;
    for spec in rows.iter().filter(holds).map(|row| row.contact().spec()) {
        for end in [spec.a, spec.b] {
            let ContactEnd::Anchor { member, anchor } = end else { continue };
            let seat = seats[member.slot()].as_ref().filter(|seat| seat.key == member);
            let segment = seat.and_then(|seat| seat.body.anchor(anchor)).map(|anchor| anchor.segment);
            if let Some(segment) = segment.filter(|&segment| !Blow::strikes(segment)) {
                led[member.slot()] = led[member.slot()].with(segment);
            }
        }
    }
    led
}
