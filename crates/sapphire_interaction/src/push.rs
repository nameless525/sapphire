//! What a blow does to somebody in a group. It goes into bodies of theirs, `sapphire_response`'s, and what those add is laid
//! on the answer. Contacts, judging and the next solve know the answer alone: a push never comes back into them.
//!
//! **Whoever holds somebody gives way with them.** A contact between two bodies goes along as a [`Tie`], so what's held and what
//! holds it stay together wherever the blow takes them. A foot that stands and a hand on a wall or a prop stay where the answer
//! has them, and the leg or the arm gives way. Each has one of the two in a tick, and never both.
//!
//! **What the group keeps out of holds them up too:** whoever is pushed against a wall stays in front of it.
//!
//! **Whose clock stands is held as they are,** against the answer. If everybody's does, as when somebody hits whom they hold,
//! the world's clock has the ticks go on that a blow needs.

use std::ops::Range;

use sapphire_body::{Blow, Frame, Offset, SegmentId, Segments};
use sapphire_contact::{ContactEnd, ContactKind, ContactLoad, GroupClock, MemberKey, Row};
use sapphire_contact_solver::{Obstacle, Solid};
use sapphire_math::Vec3;
use sapphire_math::det::quat_rotate;
use sapphire_response::{GroundPiece, Lost, MAX_GROUND, MAX_TIES, Member, Response, Tick, Tie};

use crate::counts::micrometres;
use crate::goals::{anchored, in_order};
use crate::group::{Group, Seat, Standing, Work};
use crate::groups::GroupSize;
use crate::judge;
use crate::leave::Pose;

/// From how much of its weight on a contact or a sole isn't let go of.
const HOLDS: f32 = 0.5;

const TICK: u64 = GroupClock::SUBTICKS as u64;

/// What bodies take, of which a group has one for as long as it has some.
#[derive(Debug)]
pub(crate) struct Pushes {
    response: Response,
    pub(crate) leads: Leads,
    /// How much of a tick has gone by since their last, in subticks. It's the group's clock's until that has stood still.
    fraction: u32,
}

impl Pushes {
    /// All that a group of so many takes. None if this machine has no solver.
    pub(crate) fn new(members: usize) -> Option<Self> {
        Some(Self { response: Response::new(members).ok()?, leads: Leads::new(), fraction: 0 })
    }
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
    /// A blow for a member, with the next tick. It takes one of `spare` if the group has no bodies. False if there is none,
    /// or the group doesn't pose them yet.
    pub(crate) fn strike(&mut self, member: MemberKey, blow: Blow, spare: &mut Vec<Pushes>) -> bool {
        let fraction = self.clock.fraction();
        if !self.poses(member) {
            return false;
        }
        if self.pushes.is_none() {
            self.pushes = spare.pop().map(|pushes| Pushes { fraction, ..pushes });
        }
        let is_answered = self.pushes.is_some();
        if let Some(seat) = self.seat_mut(member).filter(|_| is_answered) {
            let sum = seat.blow.unwrap_or_default();
            seat.blow = Some(Blow { velocity: sum.velocity + blow.velocity, spin: sum.spin + blow.spin });
        }
        is_answered
    }

    /// Whether a member is posed with the others by now.
    pub(crate) fn poses(&self, member: MemberKey) -> bool {
        self.living().any(|seat| seat.key == member && seat.standing == Standing::In)
    }

    /// Its bodies back, once nothing is left of any push and no blow waits.
    pub(crate) fn done_with(&mut self) -> Option<Pushes> {
        let is_done = |pushes: &mut Pushes| {
            !pushes.response.is_awake() && !self.seats.iter().flatten().any(|seat| seat.blow.is_some())
        };
        self.pushes.take_if(is_done)
    }

    /// The same, whatever they're at: the group goes.
    pub(crate) fn give_back(&mut self) -> Option<Pushes> {
        let mut pushes = self.pushes.take()?;
        pushes.response.clear();
        Some(pushes)
    }

    /// Everybody's answer as it is now.
    pub(crate) fn answers(&self) -> Answers {
        let origin = self.origin.unwrap_or_default();
        std::array::from_fn(|slot| self.seats[slot].as_ref()?.answer(origin))
    }

    /// Step 6: the ticks that bodies are owed, each between the answers `was` before this frame and is now, and what they add.
    /// `span` is how many subticks go by for them.
    pub(crate) fn respond(&mut self, was: &Answers, span: u64, work: &mut Work) {
        let Work { counts, measures_depth, .. } = work;
        let answers = self.answers();
        let (around, count) = self.around_origin();
        let ground = around.map(|obstacle| piece(&obstacle));
        let ground = &ground[..count];
        let Self { pushes, seats, clock, origin, is_drawn_anew, .. } = self;
        let Some(Pushes { response, leads, fraction }) = pushes else { return };
        let gone = u64::from(*fraction) + span;
        for tick in 1..=gone / TICK {
            let at = tick * TICK - u64::from(*fraction);
            let (led, ties) = leads.at(at);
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
            let went =
                response.step(&Tick { share, epoch: clock.epoch(), origin, members: &members, ties, ground });
            match went.lost {
                Some(Lost::NoRoom) => counts.ticks_without_room += 1,
                Some(Lost::Refused) => counts.ticks_refused += 1,
                None => {}
            }
            if *measures_depth {
                counts.pushed_in_um = counts.pushed_in_um.max(micrometres(response.in_ground()));
            }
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
        self.mend(&answers, work);
    }

    /// What's drawn of somebody before it's mended, against their own root. None for whoever isn't pushed.
    #[cfg(test)]
    pub(crate) fn pushed_alone(&self, seat: &Seat) -> Option<Pose> {
        let Pushes { response, fraction, .. } = self.pushes.as_ref()?;
        let origin = self.origin.unwrap_or_default();
        let mut pose = response.pushed(seat.key, *fraction as f32 / TICK as f32, &seat.answer(origin)?)?;
        pose[0] = seat.root(origin).inverse().then(pose[0]);
        Some(pose)
    }
}

const _: () = assert!(GroupSize::MOST_AROUND <= MAX_GROUND);

/// What stands around as bodies meet it.
fn piece(Obstacle { shape, at, .. }: &Obstacle) -> GroundPiece {
    let center = at.translation;
    match *shape {
        Solid::Box { half } => GroundPiece::Box { center, rotation: at.rotation, half_extents: half },
        Solid::Capsule { half: 0.0, radius } => GroundPiece::Sphere { center, radius },
        Solid::Capsule { half, radius } => {
            let up = quat_rotate(at.rotation, Vec3::Y * half);
            GroundPiece::Capsule { a: center - up, b: center + up, radius }
        }
    }
}

/// What everybody has in place through a frame, if somebody was struck: as it begins, and from each tick on.
#[derive(Debug)]
pub(crate) struct Leads {
    moments: Vec<Lead>,
    ties: Vec<Tie>,
}

/// The same from a moment on.
#[derive(Clone, Debug)]
struct Lead {
    /// In subticks from the frame's beginning.
    at: u64,
    /// What the answer doesn't let go of, by everybody's place in the group.
    led: [Segments; MemberKey::SLOTS],
    /// Which of the ties are this moment's.
    ties: Range<usize>,
}

impl Leads {
    pub(crate) fn new() -> Self {
        let moments = 1 + GroupClock::MAX_OWED;
        Self { moments: Vec::with_capacity(moments), ties: Vec::with_capacity(moments * MAX_TIES) }
    }

    pub(crate) fn clear(&mut self) {
        self.moments.clear();
        self.ties.clear();
    }

    /// From `at` on it's what `rows` hold, and everybody's own feet. No row is a keep-out, which would hold nothing.
    pub(crate) fn push(&mut self, at: u64, seats: &[Option<Seat>], rows: &[Row]) {
        let mut led = [Segments::NONE; MemberKey::SLOTS];
        for (led, seat) in led.iter_mut().zip(seats) {
            let Some(seat) = seat else { continue };
            let [left, right] = seat.target.stands.as_chunks::<2>().0 else {
                unreachable!("two soles a foot")
            };
            for (foot, soles) in [(SegmentId::LeftFoot, left), (SegmentId::RightFoot, right)] {
                if soles[0].max(soles[1]) >= HOLDS {
                    *led = led.with(foot);
                }
            }
        }
        let first = self.ties.len();
        // If there are too many, those that grip go before those that only lie there.
        for grips in [true, false] {
            for row in rows.iter().filter(|row| row.weight().share() >= HOLDS) {
                let spec = row.contact().spec();
                if (spec.kind == ContactKind::Grip) != grips {
                    continue;
                }
                let [hand, held] = in_order(spec);
                match [on_body(seats, &held, spec.gap), on_body(seats, &hand, 0.0)] {
                    [Some(held), Some(hand)] => {
                        if self.ties.len() < first + MAX_TIES {
                            self.ties.push(Tie {
                                key: row.key(),
                                ends: [held, hand],
                                // A touch may lie as far off its place as it may slide.
                                tolerance: judge::may_open(spec.tolerance) + spec.slide,
                                is_firm: row.weight() == ContactLoad::FULL,
                            });
                        }
                    }
                    // On the world or a prop, as whoever has no seat has no row either.
                    [Some((member, segment, _)), None] | [None, Some((member, segment, _))]
                        if !Blow::strikes(segment) =>
                    {
                        led[member.slot()] = led[member.slot()].with(segment);
                    }
                    _ => {}
                }
            }
        }
        self.moments.push(Lead { at, led, ties: first..self.ties.len() });
    }

    /// What holds at a moment of the frame: since the tick before it, as a tick's contacts are those of its end.
    pub(crate) fn at(&self, at: u64) -> ([Segments; MemberKey::SLOTS], &[Tie]) {
        match self.moments.iter().rev().find(|lead| lead.at <= at) {
            Some(lead) => (lead.led, &self.ties[lead.ties.clone()]),
            None => Default::default(),
        }
    }
}

/// Where the end of a contact is on a member, `gap` out of their skin.
fn on_body(seats: &[Option<Seat>], end: &ContactEnd, gap: f32) -> Option<(MemberKey, SegmentId, Vec3)> {
    let &ContactEnd::Anchor { member, anchor } = end else { return None };
    let seat = seats[member.slot()].as_ref().filter(|seat| seat.key == member)?;
    let (segment, place) = anchored(&seat.body, anchor)?;
    Some((member, segment, place.point + place.normal * gap))
}
