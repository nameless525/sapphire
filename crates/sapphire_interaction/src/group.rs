//! One group: who sits in it, its clock, and what a frame does to it. [`Group::solve`] is that frame, a call a step.
//!
//! **What stands around is told in the world's space** ([`Group::stand_among`]) and kept until it's told otherwise. A solve takes
//! the group's origin from it. So an origin that moves asks for nothing new, and nobody who tells it has to know where
//! that is.

use std::sync::Arc;

use sapphire_body::{AnchorId, Blow, Body, Frame, Offset, SegmentId};
use sapphire_contact::{
    ContactEnd, ContactKey, ContactLoad, ContactSet, ContactSpec, DEFAULT_RAMP_TICKS, Draft, GroupClock,
    GroupKey, GroupTick, MemberKey, Row,
};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Problem, Report, Room, Scratch, Solid, Solution, Start, check_target, solve,
};
use sapphire_math::{Vec3, det};

use crate::approach::{Approaches, ramp_ticks};
use crate::counts::{GroupCounts, SolveCounts, SolveFor};
use crate::event::{GroupEvent, HoldEvent, What, Who, Why};
use crate::goals::{self, Asked, Figure, Figures, names};
use crate::groups::GroupSize;
use crate::holds::{Asks, Holds, Present, without_room};
use crate::judge::{Answer, Finding, Notes, Patience, Tries};
use crate::leave::{Pose, Torn};
use crate::push::Pushes;
use crate::walk::Drawn;

/// How far most members may be from the group's origin, in metres, before that moves. Up to here `f32` counts in a thousandth
/// of a millimetre, a quarter of what a pose may still move by and be settled. Whoever walks gets this far in eleven seconds,
/// and whoever runs in three. What's kept from one solve to the next is against each one's clip, so a move changes nothing in
/// it.
const FAR: f32 = 16.0;
/// Within how much of somebody who is tried others make room for them at once, in metres. Whoever stands farther off goes on
/// at their pace: a hand on its way round somebody would come through them otherwise, whoever joins, and wherever.
const BESIDE: f32 = 1.0;
/// How far somebody has to move against the others for another try to be worth it, or a hand against its place, in metres.
pub(crate) const ELSEWHERE: f32 = 0.10;
/// The most iterations a solve has, for any number of members. Whoever has just come in begins at their clip. With four, a
/// hand that could reach a neighbour's shoulder from there stops so far short that the hold is let go as open.
pub(crate) const STEPS: u8 = 8;
/// How far anything may be from the group's origin along an axis for a solve to read it, in metres. It's the solver's own
/// limit, and it refuses a whole problem for one place past it.
pub(crate) const FARTHEST: f32 = 256.0;
/// The most time a frame may owe, in subticks.
pub(crate) const MOST_SPAN: u64 = GroupClock::MAX_OWED as u64 * GroupClock::SUBTICKS as u64;
/// How much farther than its pace an answer may be from what's drawn and still be drawn as it is: the solver adds up its
/// steps as if they were straight.
const NEARLY: f32 = 1.02;

/// How many ticks a ghost may be there at most: it has a place in every solve until then. From an arm's length that lets a
/// hand go home at some 25 mm a tick, and from farther away faster.
pub(crate) const LONGEST_GHOST: u16 = 18;

/// The memory that solving takes, one a job. Groups may take turns in it: it holds nothing from one solve to the next but what
/// it counts.
#[derive(Debug)]
pub struct Work {
    pub(crate) scratch: Scratch,
    pub(crate) solution: Solution,
    /// By place in the group: each pose that goes into the solve, as the solver takes it, and where its segments are in
    /// the group's frame.
    pub(crate) poses: Vec<Pose>,
    pub(crate) segments: Vec<Pose>,
    pub(crate) goals: Vec<Goal>,
    /// The contacts of the first goals.
    pub(crate) asked: Vec<Asked>,
    /// What a frame's ticks ask for, and what one of them makes of it.
    asks: Asks,
    draft: Draft,
    /// What was done in it since [`crate::Groups::take_counts`] took this last. No solve reads it.
    pub(crate) counts: GroupCounts,
    /// Whether it's measured how deep a push has anybody in what stands around.
    pub(crate) measures_depth: bool,
}

impl Work {
    /// Room for any group of this size, its ghosts among them. For a larger one it may be too small, and then that group has
    /// no pose.
    #[must_use]
    pub fn new(size: GroupSize) -> Self {
        Self::with_room(size.room())
    }

    pub(crate) fn with_room(room: Room) -> Self {
        Self {
            scratch: Scratch::new(room),
            solution: Solution::new(room),
            poses: vec![[Frame::IDENTITY; SegmentId::COUNT]; MemberKey::SLOTS],
            segments: vec![[Frame::IDENTITY; SegmentId::COUNT]; MemberKey::SLOTS],
            goals: Vec::with_capacity(room.goals),
            asked: Vec::with_capacity(ContactSet::MAX_ROWS * 2),
            asks: Asks::new(),
            draft: Draft::new(),
            counts: GroupCounts::default(),
            measures_depth: false,
        }
    }

    /// From here on it's measured how deep a push has anybody in what stands around ([`GroupCounts::pushed_in_um`]), which costs
    /// about a seventh of each of its ticks. So it's for a view, a test or a bench, and nobody else asks.
    pub fn measure_depth(&mut self) {
        self.measures_depth = true;
    }
}

/// Where somebody is, by their place in the group. None for whoever has no place this frame.
pub(crate) type Places = [Option<Vec3>; MemberKey::SLOTS];

/// What somebody in a seat is to the group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Standing {
    /// Not posed with the others yet. No hold on them begins before they are.
    New {
        /// Whether that was said.
        told: bool,
        /// Where the others were against them when a try with them was bad.
        tried_at: Option<Places>,
    },
    In,
    /// Out of the group since a tick, and only here with their last target, until partners have let go. Nobody draws them,
    /// and nobody keeps out of them: they themselves are drawn elsewhere by now.
    Ghost {
        since: u64,
    },
}

/// Whom the group itself is to tear out, by their place, and what for.
type Lost = [Option<Torn>; MemberKey::SLOTS];

/// Whether somebody has ever given a clip's pose, and whether it's this frame's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Given {
    Never,
    Before,
    Now,
}

/// What a member's clip gives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clip {
    /// Where the member is in the world.
    pub(crate) root: Frame,
    /// Its segments against that.
    pub(crate) pose: Pose,
    pub(crate) stands: [f32; 4],
}

impl Clip {
    /// Whether a solve could read it if it were near.
    fn is_readable(&self) -> bool {
        let Self { root, mut pose, .. } = *self;
        pose[0] = Frame { translation: Vec3::ZERO, ..root }.then(pose[0]);
        root.translation.is_finite() && check_target(&pose).is_ok()
    }
}

/// Somebody in the group. All poses are against the member's own root.
#[derive(Clone, Debug)]
pub(crate) struct Seat {
    pub(crate) key: MemberKey,
    pub(crate) who: Who,
    pub(crate) body: Arc<Body>,
    pub(crate) standing: Standing,
    /// Where they said last that they stand, with the last pose they gave, readable or not.
    pub(crate) given_clip: Clip,
    /// What the solve has as their target: the last of those that could be read, once they're in.
    pub(crate) target: Clip,
    /// What was drawn last without any push, once anything was, and what it adds to the target.
    pub(crate) drawn: Option<Pose>,
    pub(crate) added: Offset,
    /// What's drawn in its place while a push has them off it.
    pub(crate) pushed: Option<Pose>,
    /// All that struck them since the last tick, added up.
    pub(crate) blow: Option<Blow>,
    /// How far their own clock moved this frame, in subticks.
    pub(crate) span: u64,
    /// Where the next solve goes on from: what the last one with them in it came to. It's kept against the target, so it
    /// stays whatever the clip and the group's origin do. None at first, after a hold that couldn't be had from there, and after a solve in which a limb went
    /// through somebody.
    pub(crate) start: Option<Start>,
    /// How long they couldn't be led, for a pose that nobody can read or a place that's too far off.
    pub(crate) astray: Patience,
    /// How long solves have been bad for them, once they're in.
    pub(crate) trouble: Patience,
    /// Whether all that held them was let go for that. Until the last of it has ended nothing begins on them.
    pub(crate) is_let_go: bool,
    pub(crate) given: Given,
    /// Whether the target can be in a solve, as [`Group::place`] last had it.
    pub(crate) has_place: bool,
    /// Whether this frame counts for `astray`: without a new pose nobody can tell whether the last one would do.
    pub(crate) is_judged: bool,
}

impl Seat {
    pub(crate) fn is_ghost(&self) -> bool {
        matches!(self.standing, Standing::Ghost { .. })
    }

    fn is_new(&self) -> bool {
        matches!(self.standing, Standing::New { .. })
    }

    /// Its root in the frame of a group whose origin is there.
    pub(crate) fn root(&self, origin: Vec3) -> Frame {
        Frame { translation: self.target.root.translation - origin, ..self.target.root }
    }

    /// How far what a contact has of somebody is drawn from where their clip has it.
    fn way_home(&self, spec: &ContactSpec) -> f32 {
        let drawn = Body::in_model(&self.added.on(&self.target.pose));
        let clip = Body::in_model(&self.target.pose);
        let way = |end: &ContactEnd| {
            let ContactEnd::Anchor { member, anchor } = *end else { return 0.0 };
            let Some(anchor) = self.body.anchor(anchor).filter(|_| member == self.key) else { return 0.0 };
            let [drawn, clip] =
                [&drawn, &clip].map(|pose| pose[anchor.segment.index()].point(anchor.point.into()));
            drawn.distance(clip)
        };
        [spec.a, spec.b].iter().map(way).fold(0.0, f32::max)
    }
}

pub(crate) fn key_of(group: GroupKey, spec: &ContactSpec) -> ContactKey {
    ContactKey { group, contact: spec.id, generation: spec.generation }
}

/// Whether a contact has ended: it's listed for one more tick, at a weight of zero.
pub(crate) fn has_let_go(row: &Row) -> bool {
    row.is_leaving() && row.weight() == ContactLoad::ZERO
}

/// Characters who are posed together. [`crate::Groups`] makes them.
#[derive(Debug)]
pub struct Group {
    pub(crate) key: GroupKey,
    pub(crate) clock: GroupClock,
    pub(crate) contacts: ContactSet,
    /// The contacts of the tick before the last, to blend weights from.
    pub(crate) before: Vec<Row>,
    pub(crate) holds: Holds,
    /// By a member's slot.
    pub(crate) seats: Vec<Option<Seat>>,
    /// How often each has been taken.
    pub(crate) generations: [u32; MemberKey::SLOTS],
    /// Where the group's own frame begins, in the world. Its axes are the world's.
    pub(crate) origin: Option<Vec3>,
    /// How far the group's clock is to move this frame, in subticks, and how far the world's did.
    pub(crate) span: u64,
    world: u64,
    /// What stands around, in the world's space.
    around: Vec<Obstacle>,
    /// What of that is new since the last solve.
    news_around: Around,
    /// Whether anybody gave a pose this frame, moved, or had time go by.
    pub(crate) has_news: bool,
    /// Whether a solve could come out otherwise than the last one did, or has something to count.
    pub(crate) is_stale: bool,
    /// Whether this frame was solved, or a push drawn on or gone.
    pub(crate) is_drawn_anew: bool,
    /// The bodies of whoever was struck, until they're home.
    pub(crate) pushes: Option<Pushes>,
    pub(crate) notes: Notes,
    pub(crate) approaches: Approaches,
    pub(crate) tries: Tries,
    /// How many places may be taken, ghosts among them.
    most: usize,
    /// What happened since the last frame ended.
    pub(crate) events: Vec<GroupEvent>,
    pub(crate) news: Vec<HoldEvent>,
}

/// What's new of what stands around since the last solve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Around {
    #[default]
    Same,
    New,
    /// Something that stood there is somewhere else. It may push an arm, which then has to go as fast as it does, so no arm
    /// is held back in that solve (`sapphire_contact_solver`'s `swing`).
    Moved,
}

/// Who went into a solve, and what it came to.
struct Solved {
    /// What it came to for each, by their place. None for whoever wasn't in it.
    answers: [Option<Answer>; MemberKey::SLOTS],
    /// Whether another solve would come to the same.
    is_settled: bool,
    /// The places of those whom the pace stopped on their way, a bit each.
    held_back: u8,
    /// The places of those who were tried, a bit each.
    tried: u8,
    lanes: Lanes,
    counts: SolveCounts,
}

impl Solved {
    /// Whether it's bad for any of `places`, a bit each.
    fn is_bad_for(&self, places: u8) -> bool {
        let is_bad = |answer: &Option<Answer>| answer.is_some_and(|answer| answer != Answer::Good);
        self.answers.iter().enumerate().any(|(slot, answer)| places >> slot & 1 != 0 && is_bad(answer))
    }

    /// Whose place it is in the solve, if there's a pose for them.
    fn posed(&self, slot: usize) -> Option<usize> {
        self.answers[slot].filter(|answer| answer.has_a_pose()).and(self.lanes[slot]).map(usize::from)
    }
}

/// Where somebody in a group is, in the world.
#[derive(Clone, Copy, Debug)]
pub struct Whereabouts<'a> {
    pub pelvis: Vec3,
    /// Their root, which their soles are level with.
    pub stands: Vec3,
    pub body: &'a Body,
    pose: &'a Pose,
}

impl Whereabouts<'_> {
    /// How high the top of their head is when they sit up: as far over their pelvis as it's from there in the pose they gave. So
    /// it's the same for whoever bends over or lies down.
    #[must_use]
    pub fn sits_up_to(&self) -> f32 {
        let crown = AnchorId::named("crown").and_then(|crown| self.body.anchor(crown));
        let from_pelvis = crown.map_or(Vec3::ZERO, |crown| {
            let (mut point, mut segment) = (crown.point.into(), crown.segment);
            while let Some(parent) = segment.parent() {
                point = self.pose[segment.index()].point(point);
                segment = parent;
            }
            point
        });
        self.pelvis.y + from_pelvis.length()
    }
}

/// Whether a solve could read it if it were near.
fn is_readable(Obstacle { shape, at, .. }: &Obstacle) -> bool {
    let size = match *shape {
        Solid::Capsule { half, radius } => Vec3::new(half, radius, 0.0),
        Solid::Box { half } => half,
    };
    let is_sized = size.cmpge(Vec3::ZERO).all() && size.max_element() <= FARTHEST;
    is_sized && at.translation.is_finite() && det::quat_is_normalized(at.rotation)
}

/// Which of the solve's members each place is.
pub(crate) type Lanes = [Option<u8>; MemberKey::SLOTS];

impl Group {
    /// This frame, once every member has said where it stands ([`Self::pose`]). If none has a new pose or has moved, and no
    /// time has gone by, nothing runs, and what's drawn stays to the bit. If only time goes by, the contacts run, and once
    /// they stay as they are nothing else does. While somebody who was struck isn't home their bodies run, by the world's
    /// clock if no member's moves. A second call in a frame has no time left to go by, and changes nothing.
    pub fn solve(&mut self, work: &mut Work) {
        let has_news = std::mem::take(&mut self.has_news) || self.news_around != Around::Same;
        let Some(pushes) = &mut self.pushes else {
            if has_news {
                self.answer(work);
            }
            return;
        };
        pushes.leads.clear();
        pushes.leads.push(0, &self.seats, self.contacts.rows());
        // Both are taken, the group's own by `run`.
        let world = std::mem::take(&mut self.world);
        let span = if self.span > 0 { self.span } else { world }.min(MOST_SPAN);
        let (mut was, origin) = (self.answers(), self.origin.unwrap_or_default());
        if has_news {
            self.answer(work);
        }
        let moved = origin - self.origin.unwrap_or_default();
        was.iter_mut().flatten().for_each(|pose| pose[0].translation += moved);
        self.respond(&was, span, work);
    }

    /// Steps 1 to 5: how everybody would be drawn if nobody were struck.
    fn answer(&mut self, work: &mut Work) {
        if !self.living().any(|seat| seat.given != Given::Never) {
            return;
        }
        // Where somebody moves and nobody's clock does, the hands on them still have to follow. So has everybody who's in the
        // way of what moves around them.
        let is_moved =
            |seat: &Seat| seat.given == Given::Now || !is_same(&seat.given_clip.root, &seat.target.root);
        let news_around = std::mem::take(&mut self.news_around);
        let moves_out_of_time =
            self.span == 0 && (news_around != Around::Same || self.living().any(is_moved));
        let span = if moves_out_of_time { GroupClock::SUBTICKS.into() } else { self.span.min(MOST_SPAN) };
        let ticks = span as f32 / GroupClock::SUBTICKS as f32;
        let lost = self.place(work);
        self.run(work);
        if !self.is_stale {
            return;
        }
        let waiting = |seat: &&Seat| seat.is_new() && seat.has_place;
        let waiting = self.living().filter(waiting).fold(0, |places, seat| places | 1 << seat.key.slot());
        let tried = self.tries.pick(self.clock.tick(), waiting);
        let mut solved = self.pose_all(work, tried, ticks, news_around);
        if solved.is_bad_for(tried) {
            work.counts.solved(SolveFor::BadTry, &solved.counts);
            // The others were moved for those who don't come in, so nothing of that is shown.
            self.wait(work, tried);
            solved = self.pose_all(work, 0, ticks, news_around);
        }
        work.counts.solved(SolveFor::Answer, &solved.counts);
        // Whatever comes from here on is for the next solve.
        self.is_stale = false;
        self.judge(work, &solved);
        self.let_the_lost_go(lost);
        let is_behind = self.show(work, &solved, ticks);
        self.is_stale |=
            is_behind || !solved.is_settled || self.before != self.contacts.rows() || self.is_counting();
    }

    /// Whether something will come of it that nothing changes: whoever is new is tried again, and what's bad is borne for
    /// so long only. Neither goes on for somebody who has to give another pose first.
    fn is_counting(&self) -> bool {
        let waits = |seat: &Seat| {
            (seat.is_new() && seat.has_place)
                || (seat.is_judged && seat.astray.is_counting())
                || seat.trouble.is_counting()
                || seat.is_let_go
        };
        self.living().any(waits) || self.notes.are_counting()
    }

    /// Step 1: everybody's target in the group's own frame, whose origin stays near them. Whoever is in and has no new pose,
    /// or none that can be read, goes on with their last target, as free as before: a partner's hand sees no difference.
    /// Whoever is new and can't be read is in no solve. Gives those who couldn't be read for too long.
    fn place(&mut self, work: &mut Work) -> Lost {
        let origin = self.near_origin();
        // Somebody new who's let in can move it, and then who's far from it is another, though nobody has moved.
        self.is_stale |= origin != self.origin;
        self.origin = origin;
        let origin = origin.unwrap_or_default();
        let now = self.clock.tick();
        let mut lost = Lost::default();
        for seat in self.seats.iter_mut().flatten().filter(|seat| seat.given != Given::Never) {
            let is_posed = seat.given == Given::Now;
            let mut put = |&Clip { root, mut pose, .. }: &Clip| {
                pose[0] = Frame { translation: root.translation - origin, ..root }.then(pose[0]);
                work.poses[seat.key.slot()] = pose;
                work.segments[seat.key.slot()] = Body::in_model(&pose);
                check_target(&pose).is_ok()
            };
            let is_new = seat.is_new();
            // Where they stand now, with the last pose that could be read there.
            let moved = Clip { root: seat.given_clip.root, ..seat.target };
            let is_led = put(&seat.given_clip);
            let is_there = is_led || is_new || put(&moved);
            if is_led || is_new {
                seat.target = seat.given_clip;
            } else if is_there {
                seat.target = moved;
            }
            seat.has_place = if is_new { is_led } else { is_there || put(&seat.target) };
            // Without a new pose all there is to tell is whether they're within reach.
            seat.is_judged = !is_new && (is_posed || !is_there);
            if seat.is_judged && seat.astray.is_over(now, !is_led) {
                let is_unread = !seat.given_clip.is_readable();
                lost[seat.key.slot()] = Some(if is_unread { Torn::Unread } else { Torn::TooFar });
            }
        }
        let has_moved = |seat: &Seat| match seat.standing {
            Standing::New { tried_at: Some(then), .. } => {
                have_moved(&self.seats, &then, &others_around(&self.seats, &work.poses, seat.key))
            }
            // They couldn't be read before, and can now.
            Standing::New { tried_at: None, told: true } => true,
            _ => false,
        };
        if self.living().filter(|seat| seat.has_place).any(has_moved) {
            self.tries.begin_afresh();
        }
        lost
    }

    /// The one of those who are in whom most others are near, and where the origin was if that's near them and has as many
    /// near it: somebody who is suddenly far away mustn't take it along. Whoever is new has a say only while nobody is in.
    fn near_origin(&self) -> Option<Vec3> {
        let roots = |of_new: bool| {
            let has_place = move |seat: &&Seat| seat.given != Given::Never && seat.is_new() == of_new;
            let placed = self.seats.iter().flatten().filter(has_place);
            placed.map(|seat| seat.given_clip.root.translation).filter(|root| root.is_finite())
        };
        let of_new = roots(false).next().is_none();
        let is_near = |one: Vec3, other: Vec3| one.distance(other) <= FAR;
        let near = |root: Vec3| roots(of_new).filter(|&other| is_near(root, other)).count();
        // Of equals the first, where `max_by_key` has the last.
        let best = roots(of_new).reduce(|best, root| if near(root) > near(best) { root } else { best });
        let stays =
            |origin: &Vec3| best.is_none_or(|best| is_near(best, *origin) && near(*origin) >= near(best));
        self.origin.filter(stays).or(best)
    }

    /// Step 2: the ticks owed, and each one's contacts. They follow from time and from the holds, whatever becomes of
    /// the pose.
    fn run(&mut self, work: &mut Work) {
        let span = std::mem::take(&mut self.span);
        if span > MOST_SPAN {
            // What's past four ticks is dropped. The clock's own numbers run out long after its cuts do.
            self.clock = self.clock.cut().unwrap_or(self.clock);
        }
        let Ok(interval) = self.clock.advance(&[span.min(MOST_SPAN)]) else { return };
        let ticks = interval.ticks().len() as u64;
        work.counts.ticks += ticks as u32;
        for seat in self.seats.iter_mut().flatten() {
            if !seat.is_judged {
                seat.astray.pause(ticks);
            }
        }
        if ticks > 0 {
            self.let_go_of_ghosts(work);
        }
        for tick in interval.ticks() {
            self.tick(work, tick);
            if let Some(pushes) = &mut self.pushes {
                pushes.leads.push(tick.crossing().numerator.into(), &self.seats, self.contacts.rows());
            }
            let Self { seats, contacts, before, approaches, .. } = &mut *self;
            let figures = in_solve(seats, &work.segments, |seat| !seat.is_new());
            let far = |spec: &ContactSpec| goals::far(spec, &figures);
            let run_off = approaches.step([before, contacts.rows()], far, |spec| goals::out(spec, &figures));
            for key in run_off.into_iter().flatten() {
                // One that has let go is still listed. It takes whichever ends sooner.
                let _ = contacts.release(key, DEFAULT_RAMP_TICKS);
            }
        }
        self.clock = interval.end();
    }

    /// One tick's contacts. What some hold can't do without may be out of its reach or another's. Then that hold has none,
    /// and the tick is decided anew.
    fn tick(&mut self, work: &mut Work, tick: GroupTick) {
        let Work { poses, segments, asks, draft, counts, .. } = work;
        let Self { key, contacts, before, holds, notes, events, news, seats, is_stale, .. } = self;
        let number = tick.number();
        let mut say = |what| events.push(GroupEvent { group: *key, tick: number, what });
        before.clear();
        before.extend_from_slice(contacts.rows());
        let figures = in_solve(seats, segments, |seat| !seat.is_new());
        holds.choose(number, &Present { seats, poses, figures: &figures }, contacts, asks);
        loop {
            // The clock is the group's, no hold's contact is mandatory, and each source has room for all that it asks for.
            let proposal =
                contacts.propose(tick, &asks.batch(), draft).expect("a batch that can't be refused");
            if let Some(had_no_room) = holds.take_back(proposal.left_out(), asks) {
                counts.contacts_without_room += had_no_room;
                continue;
            }
            counts.contacts_without_room += without_room(proposal.left_out(), |_| true);
            for former in before.iter().filter(|row| !has_let_go(row)) {
                let ended = former.key();
                if proposal.rows().iter().any(|row| row.key() == ended && !has_let_go(row)) {
                    continue;
                }
                let by_itself = if holds.have(ended.contact) { Why::GaveWay } else { Why::Asked };
                say(What::Ended(ended, notes.ended(ended).unwrap_or(by_itself)));
            }
            holds.note_room(proposal.left_out(), |contact, cap| {
                // Of one that was in force it's said that it gave way.
                if before.iter().all(|row| row.key() != contact) {
                    say(What::NoRoom(contact, cap));
                }
            });
            *is_stale |= before[..] != *proposal.rows();
            proposal.commit();
            break;
        }
        holds.say_who_waits(number, news);
    }

    /// Step 3: one solve for everybody, as firm as the contacts are at the moment drawn. Each goes on from where the last
    /// solve left them, and no farther than they may in `ticks`. Of those who are new only the `tried` are in it.
    fn pose_all(&mut self, work: &mut Work, tried: u8, ticks: f32, around: Around) -> Solved {
        let goes_in = |seat: &Seat| !seat.is_new() || tried >> seat.key.slot() & 1 != 0;

        let Work { scratch, solution, poses, segments, goals, asked, .. } = work;
        let figures = in_solve(&self.seats, segments, goes_in);
        let share = self.clock.fraction() as f32 / GroupClock::SUBTICKS as f32;
        goals::list([&self.before, self.contacts.rows()], share, &self.approaches, &figures, goals, asked);

        // Whoever comes to stand on somebody's spot has a way to go, and those around them make room.
        let is_beside_who_is_tried = |seat: &Seat| {
            let mut tried = self.living().filter(|other| tried >> other.key.slot() & 1 != 0);
            let at = seat.target.root.translation;
            tried.any(|other| other.target.root.translation.distance(at) < BESIDE)
        };
        let mut members = [None; MemberKey::SLOTS];
        for (figure, seat) in figures.iter().zip(&self.seats) {
            let (Some(figure), Some(seat)) = (figure, seat) else { continue };
            let target = &poses[seat.key.slot()][..];
            members[usize::from(figure.lane)] = Some(Member {
                body: figure.body,
                target,
                free: Free::ALL,
                solid: !seat.is_ghost(),
                start: seat.start.as_ref(),
                pace: (!is_beside_who_is_tried(seat)).then_some(Offset::MOST_WAY * ticks),
                drawn: seat.drawn.as_ref().filter(|_| around != Around::Moved).map(|pose| &pose[..]),
            });
        }
        let count = members.iter().flatten().count();
        let (around, obstacles) = self.around_origin();
        let lanes = figures.map(|figure| figure.map(|figure| figure.lane));
        let mut counts = SolveCounts::default();
        let report = members[0].map(|first| {
            let members = members.map(|member| member.unwrap_or(first));
            let problem = Problem {
                members: &members[..count],
                goals,
                obstacles: &around[..obstacles],
                keep_out: true,
                iterations: STEPS,
            };
            let report = solve(&problem, scratch, solution);
            counts = SolveCounts::of(&problem, &report);
            report
        });
        let is_settled = matches!(report, None | Some(Ok(Report { settled: true, .. })));
        let answers = lanes.map(|lane| {
            let (report, lane) = (report.as_ref()?, usize::from(lane?));
            Some(Answer::of(report, lane))
        });
        let stopped = report.and_then(Result::ok).map_or(0, |report| report.held_back);
        let is_stopped = |lane: &Option<u8>| lane.is_some_and(|lane| stopped >> lane & 1 != 0);
        let held_back = lanes.iter().rev().fold(0, |places, lane| places << 1 | u8::from(is_stopped(lane)));
        let solved = Solved { answers, is_settled, held_back, tried, lanes, counts };
        if let Some(Ok(report)) = report {
            self.keep_starts(scratch, &lanes, [report.crossing, report.gave_up], solved.is_bad_for(tried));
        }
        solved
    }

    /// What stands around in the group's own frame, and how much of it there is. What a solve couldn't read isn't in it, or one
    /// box would leave everybody without a pose.
    pub(crate) fn around_origin(&self) -> ([Obstacle; GroupSize::MOST_AROUND], usize) {
        const NOTHING: Obstacle =
            Obstacle { shape: Solid::Capsule { half: 0.0, radius: 0.0 }, at: Frame::IDENTITY, key: 0 };
        let origin = self.origin.unwrap_or_default();
        let (mut around, mut count) = ([NOTHING; GroupSize::MOST_AROUND], 0);
        for obstacle in &self.around {
            let at = Frame { translation: obstacle.at.translation - origin, ..obstacle.at };
            if at.translation.abs().max_element() <= FARTHEST {
                around[count] = Obstacle { at, ..*obstacle };
                count += 1;
            }
        }
        (around, count)
    }

    /// Takes out where the next solve goes on from. `crossing` has whose limbs may have gone through somebody in this one, a
    /// bit each of its members. From there they'd stay on the wrong side. So whoever is in goes on from where they were
    /// before it, as they're drawn, and whoever is new begins at their clip again. Of a bad try only those who are new keep
    /// anything, to come apart a little further with each. The others were moved aside for them. And of a try that `gave_up`
    /// they keep it even if it crossed: people on one spot come apart from there, and hardly ever from their clips.
    pub(crate) fn keep_starts(
        &mut self,
        scratch: &Scratch,
        lanes: &Lanes,
        [crossing, gave_up]: [u8; 2],
        was_bad_try: bool,
    ) {
        for (seat, lane) in self.seats.iter_mut().zip(lanes) {
            let (Some(seat), &Some(lane)) = (seat, lane) else { continue };
            let [crossed, gave_up] = [crossing, gave_up].map(|who| who >> lane & 1 != 0);
            if seat.is_new() {
                seat.start = (!crossed || gave_up).then(|| scratch.start(usize::from(lane)));
            } else if !crossed && !was_bad_try {
                seat.start = Some(scratch.start(usize::from(lane)));
            }
        }
    }

    /// Step 4: who's in, what's met, and what's let go from the next tick on. An answer that somebody new was tried for is a
    /// good one.
    fn judge(&mut self, work: &Work, solved: &Solved) {
        let now = self.clock.tick();
        if solved.tried != 0 {
            let mut still = false;
            for seat in self.seats.iter_mut().flatten().filter(|seat| seat.is_new()) {
                if solved.tried >> seat.key.slot() & 1 != 0 {
                    seat.standing = Standing::In;
                } else {
                    still = true;
                }
            }
            self.tries.was_good(now, still);
        }
        let mut in_trouble = [None; MemberKey::SLOTS];
        for (slot, seat) in self.seats.iter_mut().enumerate() {
            let Some(seat) = seat.as_mut().filter(|seat| !seat.is_new() && !seat.is_ghost()) else {
                continue;
            };
            if seat.trouble.is_over(now, solved.is_bad_for(1 << slot)) {
                in_trouble[slot] = Some(seat.key);
                seat.is_let_go = true;
            }
        }
        if in_trouble.iter().any(Option::is_some) {
            // What already lets go does so at its own pace.
            let theirs: [Option<ContactKey>; ContactSet::MAX_ROWS] = {
                let is_theirs =
                    |row: &&Row| !row.is_leaving() && self.holds.is_of(row.key().contact, &in_trouble);
                let mut theirs = self.contacts.rows().iter().filter(is_theirs).map(Row::key);
                std::array::from_fn(|_| theirs.next())
            };
            self.let_go(work, |row| theirs.contains(&Some(row.key())), Why::Deep);
            self.holds.have_opened(&in_trouble, now, &mut self.news);
        }
        self.begin_anew(solved);
        let mut open = [None; ContactSet::MAX_ROWS * 2];
        for (place, asked) in work.asked.iter().enumerate() {
            // Until a tick is owed what holds a new ghost is still full, and nothing is met with who has left.
            let can_tell =
                asked.is_full && !self.is_on_a_ghost(asked.key) && self.have_a_pose(asked.key, solved);
            let gap = can_tell.then(|| work.solution.goal(place).gap);
            let goes_on =
                self.seats.iter().flatten().any(|seat| {
                    solved.held_back >> seat.key.slot() & 1 != 0 && self.is_on(asked.key, seat.key)
                });
            match self.notes.judge(asked.key, now, gap, asked.tolerance, goes_on) {
                Finding::Nothing => {}
                Finding::Met => self.say(What::Met(asked.key)),
                Finding::Open => open[place] = gap,
                Finding::Gone => open[place] = gap.filter(|_| self.looks_open(asked.key, asked.tolerance)),
            }
        }
        if open.iter().any(Option::is_some) {
            self.let_go_of_the_open(work, &open);
        }
        self.holds.say_who_is_held(self.key, &self.notes, now, &mut self.news);
    }

    /// Lets go of what's been open for too long, one a member at a time: a hand that can't get to its place pulls on all
    /// that its body holds, and often the others close once it's gone. So first the least important, of those the widest,
    /// and what else is on the same two is counted anew. With what a hold can't do without goes all of that hold. `open`
    /// has the gap of each contact that the solve was asked for.
    fn let_go_of_the_open(&mut self, work: &Work, open: &[Option<f32>; ContactSet::MAX_ROWS * 2]) {
        let Self { seats, contacts, notes, .. } = &mut *self;
        let rows = contacts.rows();
        let mut open = open.iter().zip(&work.asked).filter_map(|(gap, asked)| {
            let row = rows.iter().find(|row| row.key() == asked.key && !row.is_leaving())?;
            Some((row, (*gap)?))
        });
        let mut left: [Option<(&Row, f32)>; ContactSet::MAX_ROWS] = std::array::from_fn(|_| open.next());
        let mut picked = [None; ContactSet::MAX_ROWS];
        for picked in &mut picked {
            let goes_first = |&(one, gap): &(&Row, f32), &(other, other_gap): &(&Row, f32)| {
                let [one, other] = [one, other].map(|row| (row.source(), row.contact().spec().priority));
                other.0.cmp(&one.0).then(one.1.cmp(&other.1)).then(other_gap.total_cmp(&gap))
            };
            let Some((first, _)) = left.iter().flatten().copied().min_by(goes_first) else { break };
            *picked = Some(first.key());
            let hangs_together = |row: &Row| {
                let [one, other] = [first, row].map(|row| row.contact().spec());
                seats.iter().flatten().any(|seat| names(one, seat.key) && names(other, seat.key))
            };
            for beside in &mut left {
                *beside = beside.filter(|(row, _)| !hangs_together(row));
            }
            for beside in rows.iter().filter(|row| hangs_together(row)) {
                notes.begin_afresh(beside.key());
            }
        }
        let mut begin_at_clips = [false; ContactSet::MAX_ROWS];
        for (begins, open) in begin_at_clips.iter_mut().zip(picked.iter().flatten()) {
            *begins = self.holds.has_opened(open.contact, self.clock.tick(), &mut self.news);
        }
        // Each that goes, and whether it's to begin anew.
        let mut goes = [None; ContactSet::MAX_ROWS];
        for (goes, row) in goes.iter_mut().zip(self.contacts.rows()) {
            let is_with = |open: &ContactKey| self.holds.go_together(open.contact, row.key().contact);
            let with = picked.iter().flatten().position(is_with).filter(|_| !row.is_leaving());
            *goes = with.map(|open| (row.key(), begin_at_clips[open]));
        }
        for seat in self.seats.iter_mut().flatten() {
            let mut theirs = self.contacts.rows().iter().filter(|row| names(row.contact().spec(), seat.key));
            let begins_anew = |row: &Row| goes.contains(&Some((row.key(), true)));
            if theirs.clone().any(begins_anew) && theirs.all(|row| begins_anew(row) || row.is_leaving()) {
                seat.start = None;
            }
        }
        self.let_go(work, |row| goes.iter().flatten().any(|(key, _)| *key == row.key()), Why::Open);
    }

    /// Whoever was let go of for being deep in somebody, and nothing holds any more: if that has helped they stay. If not
    /// they're new again and wait like anybody who comes, or people who stand in each other would be solved at full price in
    /// every frame for good. What they were drawn with fades meanwhile.
    fn begin_anew(&mut self, solved: &Solved) {
        let Self { seats, contacts, tries, .. } = self;
        for (slot, seat) in seats.iter_mut().enumerate() {
            let Some(seat) = seat.as_mut().filter(|seat| seat.is_let_go) else { continue };
            if contacts.rows().iter().any(|row| names(row.contact().spec(), seat.key)) {
                continue;
            }
            seat.is_let_go = false;
            if seat.standing == Standing::In && solved.is_bad_for(1 << slot) {
                seat.standing = Standing::New { told: false, tried_at: None };
                (seat.start, seat.trouble) = (None, Patience::default());
                tries.begin_anew();
            }
        }
    }

    /// Whether a contact in force is on somebody.
    fn is_on(&self, contact: ContactKey, member: MemberKey) -> bool {
        let row = self.contacts.rows().iter().find(|row| row.key() == contact);
        row.is_some_and(|row| names(row.contact().spec(), member))
    }

    /// Whether the solve has a pose for everybody that a contact is on.
    fn have_a_pose(&self, contact: ContactKey, solved: &Solved) -> bool {
        let Some(row) = self.contacts.rows().iter().find(|row| row.key() == contact) else { return false };
        let on = self.seats.iter().flatten().filter(|seat| names(row.contact().spec(), seat.key));
        on.clone().all(|seat| solved.posed(seat.key.slot()).is_some())
    }

    fn is_on_a_ghost(&self, contact: ContactKey) -> bool {
        let mut ghosts = self.seats.iter().flatten().filter(|seat| seat.is_ghost());
        ghosts.any(|ghost| self.is_on(contact, ghost.key))
    }

    /// Whoever can't be read waits if they're new, and is torn out if they were in and it has been so for too long. The
    /// others go on.
    fn let_the_lost_go(&mut self, lost: Lost) {
        for (slot, why) in lost.into_iter().enumerate() {
            let has_place = |seat: &&mut Seat| seat.given != Given::Never && !seat.is_ghost();
            let Some(seat) = self.seats[slot].as_mut().filter(has_place) else { continue };
            let key = seat.key;
            if let Some(why) = why {
                let kept = self.tear(key, why);
                debug_assert!(kept.is_none(), "nobody is drawn on from there");
            } else if let Standing::New { told, .. } = &mut seat.standing
                && !seat.has_place
                && !std::mem::replace(told, true)
            {
                self.say(What::Waits(key));
            }
        }
    }

    /// A try with somebody new was bad: they wait, and the others go on without them.
    fn wait(&mut self, work: &Work, tried: u8) {
        for slot in (0..MemberKey::SLOTS).filter(|slot| tried >> slot & 1 != 0) {
            let Some(seat) = &self.seats[slot] else { continue };
            let (key, was_told) = (seat.key, matches!(seat.standing, Standing::New { told: true, .. }));
            let around = others_around(&self.seats, &work.poses, key);
            if let Some(seat) = self.seat_mut(key) {
                seat.standing = Standing::New { told: true, tried_at: Some(around) };
            }
            if !was_told {
                self.say(What::Waits(key));
            }
        }
        self.tries.was_bad(self.clock.tick(), tried);
    }

    /// A new ghost is let go of at the pace of the hands, however slowly its holds would have.
    fn let_go_of_ghosts(&mut self, work: &Work) {
        let is_new = Standing::Ghost { since: self.clock.tick() };
        let leaving: [Option<MemberKey>; MemberKey::SLOTS] = std::array::from_fn(|slot| {
            let seat = self.seats[slot].as_ref().filter(|seat| seat.standing == is_new)?;
            Some(seat.key)
        });
        let is_theirs = |row: &Row| leaving.iter().flatten().any(|&who| names(row.contact().spec(), who));
        self.let_go(work, is_theirs, Why::Torn);
    }

    /// Lets go of the contacts that `of` picks, each over as many ticks as its hands have a way: from where they're
    /// drawn, as whoever they held may have run off. What the group has let go of before goes on as it does, but for a
    /// ghost's: that has to be gone in time.
    fn let_go(&mut self, work: &Work, of: impl Fn(&Row) -> bool, because: Why) {
        let Self { seats, contacts, notes, .. } = self;
        let figures = in_solve(seats, &work.segments, |seat| !seat.is_new());
        let is_torn = because == Why::Torn;
        let mut picked = [None; ContactSet::MAX_ROWS];
        for (picked, row) in picked.iter_mut().zip(contacts.rows()) {
            if of(row) && !has_let_go(row) && (is_torn || !notes.was_let_go(row.key())) {
                let spec = row.contact().spec();
                let home = seats.iter().flatten().map(|seat| seat.way_home(spec)).fold(0.0, f32::max);
                let ticks = ramp_ticks(DEFAULT_RAMP_TICKS, goals::way(spec, &figures).min(home));
                *picked = Some((row.key(), if is_torn { ticks.min(LONGEST_GHOST) } else { ticks }));
            }
        }
        for (key, ticks) in picked.into_iter().flatten() {
            if contacts.release(key, ticks).is_ok() {
                notes.let_go(key, because);
            }
        }
    }

    /// Step 5: what's drawn, against each member's own root. It's so for whoever has no new pose too, whose joined hands go
    /// on with their partners'. Gives whether anybody's answer is still ahead of what's drawn of them.
    ///
    /// **Whoever has a pace is drawn as the answer has them,** since that came no farther than it. Only after a jump that no
    /// solve made does what's drawn go there by itself, as an [`Offset`] fades, `ticks` of it a frame: for somebody new, whom a
    /// good try has at its answer at once and whose clip drew them until now, for whoever made room for them, for
    /// whoever begins at their clip again, and for whoever is new again. Those who hold on to each other go there
    /// with their hands [closed](Self::walk).
    fn show(&mut self, work: &mut Work, solved: &Solved, ticks: f32) -> bool {
        let origin = self.origin.unwrap_or_default();
        let farther = Offset::MOST_WAY * NEARLY * ticks;
        let mut answers: Drawn = [const { None }; MemberKey::SLOTS];
        let mut behind = 0_u8;
        self.is_drawn_anew = true;
        for (slot, seat) in self.seats.iter().enumerate() {
            let is_drawn = |seat: &&Seat| seat.given != Given::Never && !seat.is_ghost();
            let Some(seat) = seat.as_ref().filter(is_drawn) else { continue };
            let target = &seat.target.pose;
            let (answer, pose) = match solved.posed(slot) {
                // Who waits is drawn as if there were no group.
                _ if seat.is_new() => (Offset::NOTHING, *target),
                Some(lane) => {
                    let mut pose: Pose = std::array::from_fn(|s| work.solution.pose(lane)[s]);
                    pose[0] = seat.root(origin).inverse().then(pose[0]);
                    (Offset::between(target, &pose), pose)
                }
                // Without an answer they stay as far from their clip as they last were.
                None => (seat.added.clone(), seat.added.on(target)),
            };
            behind |= u8::from(seat.added.way_to(&answer, &seat.body, target) > farther) << slot;
            answers[slot] = Some((answer, pose));
        }
        if behind != 0 {
            let mut drawn = answers.clone();
            for (slot, (seat, drawn)) in self.seats.iter().zip(&mut drawn).enumerate() {
                let (Some(seat), Some((added, pose))) = (seat, drawn) else { continue };
                if behind >> slot & 1 != 0 {
                    let target = &seat.target.pose;
                    *added = seat.added.toward(added, ticks, &seat.body, target);
                    *pose = added.on(target);
                }
            }
            self.walk(work, &solved.lanes, &answers, &mut drawn, [ticks, farther]);
            answers = drawn;
        }
        for (seat, drawn) in self.seats.iter_mut().zip(answers) {
            if let (Some(seat), Some((added, pose))) = (seat, drawn) {
                (seat.added, seat.drawn) = (added, Some(pose));
            }
        }
        behind != 0
    }

    /// Everybody who's in the group, with the key that contacts name them by. Ghosts aren't.
    pub fn members(&self) -> impl Iterator<Item = (MemberKey, Who)> {
        self.living().map(|seat| (seat.key, seat.who))
    }

    #[must_use]
    pub fn key(&self) -> GroupKey {
        self.key
    }

    /// Says how a member is this frame, and is called for each of them every frame: where its root is in the world, what its
    /// clip gives if that's new, and how many subticks its own clock moved ([`GroupClock::SUBTICKS`] a tick).
    ///
    /// The clip's part is the segments against the root, as [`Body::segments_from_joints`] gives them, and how much each
    /// sole stands from 0 to 1 (the left heel and ball, then the right). It's the clip's own, with the feet on the ground
    /// and **never with what the group added last**. Whoever's clip has nothing new gives none: it stands still, and they
    /// still go where their root goes and along with who holds them. So [`Self::drawn`] is new for them too, and is to be
    /// written. What a [`Kept`](crate::Kept) from an earlier group adds is part of the clip, so it's laid on before this. A
    /// stale key does nothing.
    pub fn pose(
        &mut self,
        member: MemberKey,
        root: Frame,
        clip: Option<(&[Frame; SegmentId::COUNT], [f32; 4])>,
        span: u64,
    ) {
        let Some(seat) = self.seat_mut(member).filter(|seat| !seat.is_ghost()) else { return };
        let is_moved = clip.is_some() || !is_same(&root, &seat.given_clip.root);
        seat.given_clip.root = root;
        if let Some((&pose, stands)) = clip {
            (seat.given_clip.pose, seat.given_clip.stands) = (pose, stands);
            seat.given = Given::Now;
        }
        seat.span = span;
        self.has_news |= is_moved || span > 0;
        self.is_stale |= is_moved;
        self.span = self.span.max(span);
    }

    /// Says what stands in everybody's way, in the world's space: scenery and heavy props, of which the first
    /// [`GroupSize::MOST_AROUND`] are taken. It holds until it's told otherwise, so it's only to be told when it has changed. What's
    /// the same to the bit, in the same order, changes nothing, and anything else has the next [`Self::solve`] pose
    /// everybody again, however still they stand. A group is made with nothing around it.
    ///
    /// Bodies keep out of it as they do of each other. What a hold lays on one, and a sole that stands on it, joins it. Each
    /// has a key of its own, which stays its own from frame to frame.
    pub fn stand_among(&mut self, around: &[Obstacle]) {
        let around = around.iter().filter(|obstacle| is_readable(obstacle)).take(GroupSize::MOST_AROUND);
        if !around.clone().eq(&self.around) {
            // One in another size isn't where it was either, as its middle is elsewhere, but its sides may be: a caller that
            // makes a wall thicker behind, or cuts it shorter, moves nothing. The same size somewhere else still counts as
            // moved: another piece of a very long wall, or a thin post that everybody has passed.
            let has_moved = |now: &Obstacle| {
                let is_it = |was: &Obstacle| (was.key, was.shape) == (now.key, now.shape);
                self.around.iter().any(|was| is_it(was) && was.at != now.at)
            };
            let news = if around.clone().any(has_moved) { Around::Moved } else { Around::New };
            (self.news_around, self.is_stale) = (self.news_around.max(news), true);
            self.around.clear();
            self.around.extend(around);
        }
    }

    /// What [`Self::stand_among`] was told last.
    #[must_use]
    pub fn around(&self) -> &[Obstacle] {
        &self.around
    }

    /// Where everybody is who's in the group, told for this frame or before: their pelvis in the world, where they stand, and
    /// their body. Whoever never gave a pose isn't among them, and neither is one that nobody can read.
    pub fn whereabouts(&self) -> impl Iterator<Item = Whereabouts<'_>> {
        let given = self.living().filter(|seat| seat.given != Given::Never);
        given.filter_map(|seat| {
            let Clip { root, pose, .. } = &seat.given_clip;
            let pelvis = root.then(pose[0]).translation;
            let can_tell = pelvis.is_finite() && root.translation.is_finite();
            can_tell.then_some(Whereabouts { pelvis, stands: root.translation, body: &seat.body, pose })
        })
    }

    /// A member's segments as they're to be drawn, against the root it gave last. A group at rest still has them, and
    /// [`Self::is_drawn_anew`] says whether they're this frame's. None for whoever has never given a pose, and for whoever is
    /// out.
    #[must_use]
    pub fn drawn(&self, member: MemberKey) -> Option<&[Frame; SegmentId::COUNT]> {
        let seat =
            self.seats[member.slot()].as_ref().filter(|seat| seat.key == member && !seat.is_ghost())?;
        seat.pushed.as_ref().or(seat.drawn.as_ref())
    }

    /// Whether [`Self::solve`] had something to draw in this frame. If so, what's drawn is new **for every member who has a
    /// pose, also for one whose clip had nothing new.** Whoever never gave one, or was just lost, has none. If not, it's last
    /// frame's for all of them, to the bit.
    #[must_use]
    pub fn is_drawn_anew(&self) -> bool {
        self.is_drawn_anew
    }
}

/// What [`crate::Groups`] does to one of its groups.
impl Group {
    pub(crate) fn new(key: GroupKey, size: GroupSize) -> Self {
        let clock = GroupClock::start(key);
        Self {
            key,
            clock,
            contacts: ContactSet::within(clock, size.budget()),
            before: Vec::with_capacity(ContactSet::MAX_ROWS),
            holds: Holds::new(),
            seats: (0..MemberKey::SLOTS).map(|_| None).collect(),
            generations: [0; MemberKey::SLOTS],
            origin: None,
            span: 0,
            world: 0,
            around: Vec::with_capacity(GroupSize::MOST_AROUND),
            news_around: Around::Same,
            has_news: false,
            is_stale: true,
            is_drawn_anew: false,
            pushes: None,
            notes: Notes::with_room(2 * ContactSet::MAX_ROWS),
            approaches: Approaches::with_room(2 * ContactSet::MAX_ROWS),
            tries: Tries::default(),
            most: size.seats(),
            events: Vec::with_capacity(ContactSet::MAX_ROWS),
            news: Vec::with_capacity(ContactSet::MAX_ROWS),
        }
    }

    /// A frame begins, `world` subticks after the last: nobody has a pose for it yet.
    pub(crate) fn begin(&mut self, world: u64) {
        (self.world, self.has_news, self.is_drawn_anew) = (world, false, false);
        for seat in self.seats.iter_mut().flatten() {
            if seat.given == Given::Now {
                seat.given = Given::Before;
            }
        }
    }

    /// What there is of it as a frame ends, at rest too. What was done for it is 0 here: its solves are counted with those of
    /// all others ([`Groups::take_counts`](crate::Groups::take_counts)).
    #[must_use]
    pub fn counts(&self) -> GroupCounts {
        let (_, obstacles) = self.around_origin();
        GroupCounts {
            groups: 1,
            members: self.living().count() as u32,
            holds: self.holds.len() as u32,
            responses: u32::from(self.pushes.is_some()),
            obstacles: obstacles as u32,
            obstacles_left_out: (self.around.len() - obstacles) as u32,
            ..GroupCounts::default()
        }
    }

    pub(crate) fn seat_of(&self, who: Who) -> Option<MemberKey> {
        self.living().find(|seat| seat.who == who).map(|seat| seat.key)
    }

    /// Takes somebody in, where fewer are than may be members: [`crate::Groups::hold`] has seen to that. They're drawn as
    /// their own clip has them until a solve with them in it is good.
    pub(crate) fn add(&mut self, who: Who, body: &Arc<Body>) -> MemberKey {
        // Nobody holds hands with themselves as they were.
        let same = self.seats.iter().flatten().find(|seat| seat.who == who).map(|seat| seat.key);
        if let Some(ghost) = same {
            self.empty(ghost, Why::Torn);
        }
        // The ghost that has been one for longest makes room.
        let since = |seat: &Seat| match seat.standing {
            Standing::Ghost { since } => Some((since, seat.key)),
            _ => None,
        };
        if self.seats.iter().flatten().count() >= self.most {
            let (_, ghost) =
                self.seats.iter().flatten().filter_map(since).min().expect("it isn't all members");
            self.empty(ghost, Why::Torn);
        }
        let slot = self.seats.iter().position(Option::is_none).expect("a ghost has made room");
        let generation = self.generations[slot] + 1;
        let key = MemberKey::new(slot as u8, generation).expect("a slot, and not its first number");
        self.contacts
            .bind_member(key, body.effectors().clone())
            .expect("the place is empty and its generation new");
        self.generations[slot] = generation;
        let rest = Clip { root: Frame::IDENTITY, pose: *body.rest(), stands: [0.0; 4] };
        self.seats[slot] = Some(Seat {
            key,
            who,
            body: Arc::clone(body),
            standing: Standing::New { told: false, tried_at: None },
            given_clip: rest,
            target: rest,
            drawn: None,
            added: Offset::NOTHING,
            pushed: None,
            blow: None,
            span: 0,
            start: None,
            astray: Patience::default(),
            trouble: Patience::default(),
            is_let_go: false,
            given: Given::Never,
            has_place: false,
            is_judged: false,
        });
        self.tries.begin_anew();
        key
    }

    pub(crate) fn living(&self) -> impl Iterator<Item = &Seat> + Clone {
        self.seats.iter().flatten().filter(|seat| !seat.is_ghost())
    }

    pub(crate) fn seat_mut(&mut self, member: MemberKey) -> Option<&mut Seat> {
        self.seats[member.slot()].as_mut().filter(|seat| seat.key == member)
    }

    pub(crate) fn say(&mut self, what: What) {
        self.events.push(GroupEvent { group: self.key, tick: self.clock.tick(), what });
    }
}

/// Where the others are against somebody.
pub(crate) fn others_around(seats: &[Option<Seat>], poses: &[Pose], member: MemberKey) -> Places {
    let pelvis = |slot: usize| poses[slot][0].translation;
    std::array::from_fn(|slot| {
        let other = seats[slot].as_ref().filter(|other| other.has_place && !other.is_ghost())?;
        (other.key != member).then(|| pelvis(slot) - pelvis(member.slot()))
    })
}

/// Whether anybody who's in has moved against somebody between two such places, or anybody at all while nobody is in.
pub(crate) fn have_moved(seats: &[Option<Seat>], then: &Places, now: &Places) -> bool {
    let nobody_is_in = seats.iter().flatten().filter(|seat| !seat.is_ghost()).all(Seat::is_new);
    let counts = |slot: usize| seats[slot].as_ref().is_some_and(|seat| nobody_is_in || !seat.is_new());
    let moved = |slot: usize| match (then[slot], now[slot]) {
        (Some(then), Some(now)) => then.distance(now) > ELSEWHERE,
        _ => false,
    };
    (0..MemberKey::SLOTS).any(|slot| counts(slot) && moved(slot))
}

/// Whether two places are the same to the bit. One that's no number is the same as itself here, and not by `==`.
fn is_same(a: &Frame, b: &Frame) -> bool {
    let bits = |frame: &Frame| {
        (frame.translation.to_array().map(f32::to_bits), frame.rotation.to_array().map(f32::to_bits))
    };
    bits(a) == bits(b)
}

/// Those of the seats that `goes_in` picks, as this frame has them. They're numbered in the order of their places, and
/// whoever is new after all others: so those have the same numbers with them and without, by which starts know each other.
pub(crate) fn in_solve<'a>(
    seats: &'a [Option<Seat>],
    segments: &'a [Pose],
    goes_in: impl Fn(&Seat) -> bool,
) -> Figures<'a> {
    let picked = |slot: usize| seats[slot].as_ref().filter(|seat| seat.has_place && goes_in(seat));
    std::array::from_fn(|slot| {
        let seat = picked(slot)?;
        let is_before = |other: &usize| {
            picked(*other).is_some_and(|other| (other.is_new(), other.key.slot()) < (seat.is_new(), slot))
        };
        let lane = (0..seats.len()).filter(is_before).count() as u8;
        Some(Figure {
            key: seat.key,
            body: &seat.body,
            segments: &segments[slot],
            // There's no room for a ghost's feet. Without them a partner's hand goes up to 5 mm elsewhere, at 1.4 m apart.
            stands: if seat.is_ghost() { [0.0; 4] } else { seat.target.stands },
            lane,
        })
    })
}
