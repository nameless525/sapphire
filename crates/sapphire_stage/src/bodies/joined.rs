//! Characters joined together: where a [group](sapphire_interaction) comes into a frame.
//!
//! The group says how its members are posed. Which characters those are, where each stands, how much time went by for
//! them and whose clip is new, it's told here, and nobody else tells it. What it answers goes to the joints here too,
//! before anything is hung on them, so whoever reads a drawn pose reads a member's like anybody's, and needn't know
//! of groups.
//!
//! - **[`Joins::settle`]**, once everyone's listed: whoever isn't here any more, falls or was stood somewhere else is
//!   torn out, those who have left get what they keep, and everybody in a group takes one pace.
//! - **The poses**, each in its own job: `GraphDriver::join_pose`, after IK. A member's job stops there.
//! - **[`Joins::finish`]**, once everyone's posed: a group is solved, and then its members are written and finished. Groups
//!   take turns in the memory for that ([`Work`]), of which a tier has few. Each is a job with the groups that fall to it.
//!   So members wait for the groups of their own job alone, and nobody else waits for any.
//!   Before its solve a group is told of the walls, the furniture and the heavy props around it, if they aren't what they were
//!   (`around`), and after it each member's hair and clothes are told of everybody else's body (`partners`).
//!
//! **A group's pace is one member's:** whoever shows, moves and is in the nearest band, of equals the first. If each kept
//! their own, two of one band would be posed in turns, and the group solved twice as often as either is seen to move.
//!
//! **Its time goes on where nobody looks,** or whoever has let go there would never be out. That takes no pose, and a
//! solve only while a hold comes or goes.
//!
//! The simulation reads none of this, and a body that it solved is in no group: it reads its hits from the very pose
//! that's drawn. With nobody in a group nothing here runs, and nothing is made until somebody asks for the groups.

use std::sync::Arc;

use bevy_ecs::change_detection::Tick;
use sapphire_anim::{evaluate_all, reuse_list};
use sapphire_body::{Blow, Body};
use sapphire_contact::{MemberKey, Source};
use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_interaction::{
    Caps, Group, GroupCounts, GroupSize, Groups, Hold, HoldKey, NoHold, Torn, Who, Work,
};
use sapphire_math::Mat4;
use sapphire_render::quality::TierId;
use sapphire_world::light_rig::CharacterLightRig;
use thiserror::Error;

use super::drawn::{Drawn, RenderPose};
use super::finish::FinishWork;
use super::graph::GraphDriver;
use super::list::{List, Listed, line_of, line_of_mut};
use super::read::Finished;
use crate::LOG_TARGET;
use crate::anim_levels::AnimPace;
use crate::extract::RenderMesh;
use crate::scene::Figure;

mod around;
mod member;
mod partners;
#[cfg(test)]
pub(super) mod tests;

use around::Around;
pub(super) use member::Membership;

/// What a tier has for groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TierCaps {
    groups: Caps,
    /// How many [`Work`]s there are at most, each of which takes some 300 kB. Nothing that's drawn depends on it.
    works: usize,
}

/// How many groups a tier has, how large, how many characters in all of them, in how many somebody can give way to a blow at
/// once, and how many groups are solved at once. Phones have no bodies for blows yet: nobody has measured it there.
const fn caps(tier: TierId) -> TierCaps {
    let (groups, size, all_members, responses, works) = match tier {
        TierId::DesktopHigh => (4, GroupSize::Six, 12, 1, 1),
        TierId::DesktopLow => (2, GroupSize::Six, 6, 1, 1),
        TierId::MobileHigh => (2, GroupSize::Four, 4, 0, 1),
        TierId::MobileLow => (1, GroupSize::Four, 4, 0, 1),
    };
    TierCaps { groups: Caps { groups, size, all_members, responses }, works }
}

/// How many a hold has at most.
pub(crate) const MOST_PEOPLE: usize = GroupSize::Six.members();

/// A timeline's check of its holds goes by the largest group, and can't link this crate's to ask.
const _: () = assert!(sapphire_timeline::MAX_HOLD_PEOPLE == MOST_PEOPLE);

/// Why there's no hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum HoldError {
    /// It may be had later, so ask again.
    #[error("not now: {0}")]
    NotNow(#[from] NotNow),
    /// The same people never have it.
    #[error("never: {0}")]
    Never(#[from] Never),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum NotNow {
    /// There was no frame yet, or one is being posed.
    #[error("no frame is finished")]
    Midway,
    /// Somebody isn't in the last frame, falls, or hasn't been posed since they came or were stood where they are. So it is
    /// with an entity that plays no graph, as one may be given to it.
    #[error("somebody isn't drawn where they are")]
    NotDrawn,
    /// It reads its hits from the pose that's drawn.
    #[error("the simulation solves somebody's body")]
    Solved,
    /// Their root stretches or shears them, or is no root.
    #[error("somebody is drawn at no one size")]
    NoSize,
    #[error("there are as many groups, people in them or contacts as there may be")]
    NoRoom,
    #[error("they're in two groups already")]
    TwoGroups,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum Never {
    #[error("there's no hold of that name")]
    NoSuchHold,
    #[error("it's for another number of people, or somebody is in it twice")]
    WrongPeople,
    /// On this tier: phones have smaller groups.
    #[error("it has more people or contacts than a group may have")]
    TooMany,
    #[error("somebody isn't there any more")]
    Gone,
    #[error("somebody's mesh has no body")]
    NoBody,
    #[error("a body has no such place, or none that can take hold")]
    NoAnchor,
}

impl From<NoHold> for HoldError {
    fn from(why: NoHold) -> Self {
        match why {
            NoHold::NoRoom => NotNow::NoRoom.into(),
            NoHold::TwoGroups => NotNow::TwoGroups.into(),
            NoHold::WrongPeople => Never::WrongPeople.into(),
            NoHold::TooMany => Never::TooMany.into(),
            NoHold::NoAnchor => Never::NoAnchor.into(),
        }
    }
}

/// A member in this frame.
#[derive(Clone, Copy, Debug)]
struct Seat {
    entity: Entity,
    who: Who,
    /// The place of their group among [`Groups::groups`].
    group: usize,
    /// None once they're torn out of it, after the poses.
    key: Option<MemberKey>,
}

/// What a job has of a member.
struct Part<'w> {
    seat: Seat,
    driver: Mut<'w, GraphDriver>,
    drawn: Drawn<'w>,
    root: Mat4,
    ticks: Option<f64>,
    is_off_screen: bool,
    did: Option<FinishWork>,
}

/// Some groups' solves, one after the other in the same memory, and their members' finishes.
struct GroupsJob<'a, 'w> {
    work: &'a mut Work,
    /// Those from the place `first` on, and the members of all of them, by group.
    groups: &'a mut [Group],
    /// By group.
    around: &'a mut [Around],
    first: usize,
    parts: &'a mut [Part<'w>],
}

type Members = QueryState<(
    Entity,
    &'static mut GraphDriver,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
)>;

/// Every group on the stage, and what their frame needs.
pub(crate) struct Joins {
    run: u64,
    caps: TierCaps,
    groups: Groups,
    /// The world's time as the last frame began, in subticks.
    world_at: Option<u64>,
    /// As many as there have been jobs at once.
    works: Vec<Work>,
    /// What each group was told of what stands in its way, by the group's place.
    around: Vec<Around>,
    seats: Vec<Seat>,
    members: Option<Members>,
    parts: Vec<Part<'static>>,
    jobs: Vec<GroupsJob<'static, 'static>>,
    /// What the last frame did for them.
    counts: GroupCounts,
    /// Whether it's been said since these began that a push came to nothing for want of room, and that one was refused.
    are_losses_said: [bool; 2],
}

impl Joins {
    pub(crate) fn new(tier: TierId) -> Self {
        Self::of_run(0, tier)
    }

    fn of_run(run: u64, tier: TierId) -> Self {
        let caps = caps(tier);
        Self {
            run,
            caps,
            groups: Groups::new(run, caps.groups),
            world_at: None,
            works: Vec::new(),
            around: Vec::new(),
            seats: Vec::new(),
            members: None,
            parts: Vec::new(),
            jobs: Vec::new(),
            counts: GroupCounts::default(),
            are_losses_said: [false; 2],
        }
    }

    pub(crate) fn groups(&self) -> &Groups {
        &self.groups
    }

    /// What the last frame did for them, with what was refused since the one before.
    pub(crate) fn counts(&self) -> GroupCounts {
        self.counts
    }

    #[cfg(test)]
    pub(crate) fn groups_mut(&mut self) -> &mut Groups {
        &mut self.groups
    }

    /// Goes over to the caps of `tier`, once there's no group nor anything to say of the last one.
    fn follow_tier(&mut self, tier: TierId) {
        let has_said_all = self.groups.events().is_empty() && self.groups.hold_events().is_empty();
        if self.caps != caps(tier) && self.groups.groups().is_empty() && has_said_all {
            // Whoever was in a group learns by their seat that they're out, as the next frame begins.
            let (seats, world_at, counts) = (std::mem::take(&mut self.seats), self.world_at, self.counts);
            *self = Self { seats, world_at, counts, ..Self::of_run(self.run + 1, tier) };
        }
    }

    /// Ends every group at once, and tells nobody: everything starts over. Allocates nothing.
    pub(crate) fn start_over(&mut self) {
        self.groups.restart(self.run);
        (self.counts, self.are_losses_said) = (GroupCounts::default(), [false; 2]);
    }

    /// Has `who` take hold of each other as `hold` says, with as many groups as `tier` has. `last` is the frame that's
    /// drawn now. Each comes as they're drawn there, and at that size: whoever grows or shrinks from then on is out.
    pub(crate) fn hold(
        &mut self,
        world: &mut World,
        last: &Finished,
        tier: TierId,
        hold: &Hold,
        who: &[Entity],
        by: Source,
    ) -> Result<HoldKey, HoldError> {
        self.follow_tier(tier);
        // No list on the way to an error: whoever waits for a hold asks with every frame.
        let mut people = [const { None }; MOST_PEOPLE];
        if who.len() > people.len() {
            return Err(Never::WrongPeople.into());
        }
        for (person, &entity) in people.iter_mut().zip(who) {
            *person = Some(come(world, last, entity)?);
        }
        let Some((first, body)) = &people[0] else { return Err(Never::WrongPeople.into()) };
        let named: [_; MOST_PEOPLE] =
            std::array::from_fn(|at| people[at].as_ref().map_or((*first, body), |(who, body)| (*who, body)));
        let named = &named[..who.len()];
        let is_new: [_; MOST_PEOPLE] =
            std::array::from_fn(|at| named.get(at).is_some_and(|(who, _)| self.groups.seat(*who).is_none()));
        // Whoever has just come back as somebody else is still in the old one's group.
        if who.iter().zip(is_new).any(|(&entity, is_new)| !is_new && !is_still(world, entity)) {
            return Err(NotNow::NotDrawn.into());
        }
        let key = self.groups.hold(hold, named, by)?;
        for ((&entity, &(who, body)), is_new) in who.iter().zip(named).zip(is_new) {
            let mesh_since = mesh_since(world, entity);
            if let Some(mut driver) = world.get_mut::<GraphDriver>(entity).filter(|_| is_new) {
                driver.make_member(who, body, mesh_since);
            }
        }
        Ok(key)
    }

    pub(crate) fn let_go(&mut self, hold: HoldKey) -> bool {
        self.groups.let_go(hold)
    }

    /// A blow for whoever `entity` is in a group, if a body answers for them.
    pub(crate) fn strike(&mut self, world: &World, entity: Entity, blow: Blow) -> bool {
        let who = world.get::<GraphDriver>(entity).and_then(|driver| driver.membership.who());
        who.is_some_and(|who| self.groups.strike(who, blow))
    }

    /// Whoever is in a group now, by group.
    fn seat_everyone(&mut self) {
        self.seats.clear();
        for (group, joined) in self.groups.groups().iter().enumerate() {
            self.seats.extend(joined.members().filter_map(|(key, who)| {
                let entity = Entity::try_from_bits(who.number)?;
                Some(Seat { entity, who, group, key: Some(key) })
            }));
        }
    }

    /// Everyone's listed and nobody has moved: who's in a group this frame, and at what pace.
    pub(super) fn settle(&mut self, world: &mut World, list: &mut List) {
        for seat in &self.seats {
            if let Some(mut driver) = world.get_mut::<GraphDriver>(seat.entity) {
                driver.membership.settle(false);
            }
        }
        self.seat_everyone();
        for seat in &self.seats {
            // Before the poses, as a fall starts from the pose drawn and so needs what they keep.
            let why = match list.of(seat.entity) {
                Some(listed) if is_here(world, seat) => why_not(world, listed),
                _ => Some(Torn::Gone),
            };
            if let Some(why) = why {
                self.groups.tear(seat.who, why);
            }
        }
        let now = list.world_ticks().map(member::subticks);
        let before = std::mem::replace(&mut self.world_at, now);
        let span = now.zip(before).map_or(0, |(now, before)| now.saturating_sub(before));
        self.groups.settle(span, |who, kept| {
            let driver =
                Entity::try_from_bits(who.number).and_then(|entity| world.get_mut::<GraphDriver>(entity));
            if let Some(mut driver) = driver.filter(|driver| driver.membership.who() == Some(who)) {
                driver.membership.keep(kept);
            }
        });
        self.seat_everyone();
        for seat in &self.seats {
            if let Some(mut driver) = world.get_mut::<GraphDriver>(seat.entity) {
                driver.membership.settle(true);
            }
        }
        for group in self.seats.chunk_by(|a, b| a.group == b.group) {
            let ranked = group.iter().filter_map(|seat| {
                let band = world.get::<GraphDriver>(seat.entity)?.level.band();
                let listed = list.of(seat.entity)?;
                Some((rank(listed, band), listed.pace))
            });
            // The first of equals.
            let Some((_, pace)) = ranked.min_by_key(|&(rank, _)| rank) else { continue };
            for seat in group {
                list.set_pace(seat.entity, pace);
            }
        }
    }

    /// Everyone's posed: solves each group and finishes its members, in jobs if `jobs` are on and there's more than one.
    pub(super) fn finish(&mut self, world: &mut World, lines: &mut [Listed], ground: &Ground, jobs: bool) {
        for seat in &mut self.seats {
            // A graph that jumped by itself is known only now, and it leaves nothing to draw them on with.
            let why = world.get_mut::<GraphDriver>(seat.entity).and_then(|mut driver| driver.leaves_now());
            if let Some(why) = why {
                self.groups.tear(seat.who, why);
                seat.key = None;
            }
        }
        let mut left_out = 0;
        if !self.seats.is_empty() {
            self.run_jobs(world, lines, ground, jobs);
            left_out = self.around.iter().map(|around| around.left_out).sum();
        }
        let mut counts = self.groups.take_counts(&mut self.works);
        counts.obstacles_left_out += left_out;
        self.groups.close();
        self.note(counts);
    }

    /// Keeps what a frame did, and says it when a push was lost, or nobody would see why somebody gives way no more. Each of the
    /// two ways once, until all this starts over: with a run, a zone or a tier.
    fn note(&mut self, counts: GroupCounts) {
        self.counts = counts;
        let [no_room, refused] = &mut self.are_losses_said;
        if counts.ticks_without_room > 0 && !std::mem::replace(no_room, true) {
            tracing::warn!(
                target: LOG_TARGET,
                ticks = counts.ticks_without_room,
                "a push on people who hold each other is lost: more met than there's room for"
            );
        }
        if counts.ticks_refused > 0 && !std::mem::replace(refused, true) {
            tracing::warn!(
                target: LOG_TARGET,
                ticks = counts.ticks_refused,
                "a push on people who hold each other is refused: a blow or a wall is no number, or past what the solver takes"
            );
        }
    }

    fn run_jobs(&mut self, world: &mut World, lines: &mut [Listed], ground: &Ground, on_jobs: bool) {
        let Self { groups, works, around, seats, members, caps, .. } = self;
        let groups = groups.groups();
        seat_around(around, groups);
        // By place, as even as they go.
        let each = groups.len().div_ceil(caps.works).max(1);
        while works.len() < groups.len().div_ceil(each) {
            let mut work = Work::new(caps.groups.size);
            // Only the view of holds and tests read it.
            if cfg!(any(test, feature = "dev")) {
                work.measure_depth();
            }
            works.push(work);
        }
        let mut parts: Vec<Part<'_>> = reuse_list(std::mem::take(&mut self.parts));
        let members = members.get_or_insert_with(|| world.query());
        for (entity, driver, render, figure, rig) in members.iter_mut(world) {
            let (Some(&seat), Some(listed)) =
                (seats.iter().find(|seat| seat.entity == entity), line_of(lines, entity))
            else {
                continue;
            };
            parts.push(Part {
                seat,
                driver,
                drawn: Drawn::new(render, figure, rig),
                root: listed.root,
                ticks: listed.ticks,
                is_off_screen: listed.pace == (AnimPace::Hold { off_screen: true }),
                did: None,
            });
        }
        parts.sort_unstable_by_key(|part| (part.seat.group, part.seat.who));

        let mut jobs: Vec<GroupsJob<'_, '_>> = reuse_list(std::mem::take(&mut self.jobs));
        let mut rest = &mut parts[..];
        let chunks = groups.chunks_mut(each).zip(around.chunks_mut(each)).zip(works);
        for (place, ((groups, around), work)) in chunks.enumerate() {
            let first = place * each;
            let end = first + groups.len();
            let (parts, others) = rest.split_at_mut(rest.partition_point(|part| part.seat.group < end));
            rest = others;
            jobs.push(GroupsJob { work, groups, around, first, parts });
        }
        let run = |job: &mut GroupsJob<'_, '_>| job.run(ground);
        if on_jobs && jobs.len() > 1 {
            evaluate_all(&mut jobs, run);
        } else {
            jobs.iter_mut().for_each(run);
        }
        self.jobs = reuse_list(jobs);
        for part in parts.drain(..) {
            if let (Some(did), Some(listed)) = (part.did, line_of_mut(lines, part.seat.entity)) {
                listed.outcome.finished(did);
            }
        }
        self.parts = reuse_list(parts);
    }
}

impl GroupsJob<'_, '_> {
    fn run(&mut self, ground: &Ground) {
        let mut rest = &mut self.parts[..];
        for (place, (group, around)) in (self.first..).zip(self.groups.iter_mut().zip(&mut *self.around)) {
            let (parts, others) = rest.split_at_mut(rest.partition_point(|part| part.seat.group == place));
            rest = others;
            solve(group, around, self.work, parts, ground);
        }
    }
}

/// Has each group's surroundings at the group's own place, wherever groups before it have gone. A new one's have yet to be
/// looked for.
fn seat_around(around: &mut Vec<Around>, groups: &[Group]) {
    for (place, group) in groups.iter().enumerate() {
        let is_its = |around: &Around| around.group == Some(group.key());
        match around[place.min(around.len())..].iter().position(is_its) {
            Some(after) => around.swap(place, place + after),
            // It may have come before others that stay.
            None => around.insert(place, Around::of(group.key())),
        }
    }
    around.truncate(groups.len());
}

/// Solves a group and finishes its members. Allocates nothing.
fn solve(group: &mut Group, around: &mut Around, work: &mut Work, parts: &mut [Part<'_>], ground: &Ground) {
    for part in &mut *parts {
        // Everybody every frame, also whoever has nothing new: they still go where their root goes.
        if let Some(key) = part.seat.key
            && let Some(place) = part.driver.membership.placed(&part.root)
            && let Some((clip, span)) = part.driver.membership.tell(part.ticks)
        {
            group.pose(key, place, clip, span);
        }
    }
    // By now everything that moves lies where this frame draws it.
    around.tell(group, ground);
    group.solve(work);
    // Everybody's joints before anybody's finish, so that each one's hair is told of the others where they're drawn.
    // At rest nobody was given anything new, and what's in their joints holds.
    for part in parts.iter_mut().filter(|_| group.is_drawn_anew()) {
        if let Some(segments) = part.seat.key.and_then(|key| group.drawn(key)) {
            part.driver.take_drawn(segments);
        }
    }
    partners::tell(group, parts);
    for part in &mut *parts {
        let place = (&part.root, part.is_off_screen);
        part.did = part.driver.finish_member(&mut part.drawn, place, ground);
    }
}

/// Why whoever's there can't stay as they're `listed`: they're somewhere else at once, or fall, or are drawn at another
/// size than when they came. Their body is of that size, and no hold is solved for one that grows.
fn why_not(world: &World, listed: &Listed) -> Option<Torn> {
    let is_as_large = || {
        let driver = world.get::<GraphDriver>(listed.entity);
        driver.is_some_and(|driver| driver.membership.placed(&listed.root).is_some())
    };
    match listed {
        Listed { cut: true, .. } => Some(Torn::Moved),
        Listed { falls: true, .. } => Some(Torn::Fell),
        _ => (!is_as_large()).then_some(Torn::Forced),
    }
}

/// `entity` as a hold takes them: who they are, and their mesh's body at the size that `last` draws them.
fn come(world: &mut World, last: &Finished, entity: Entity) -> Result<(Who, Arc<Body>), HoldError> {
    let mut there = world.get_entity_mut(entity).map_err(|_| Never::Gone)?;
    let mut driver = there.get_mut::<GraphDriver>().ok_or(NotNow::NotDrawn)?;
    // Whoever was cut and isn't posed there yet, or falls, would only be torn out as the next frame begins.
    let is_drawn =
        |listed: &&Listed| driver.posed.is_some() && !listed.falls && (!listed.cut || listed.pace.updates());
    let listed = last.of(entity).filter(is_drawn).ok_or(NotNow::NotDrawn)?;
    if !driver.may_join() {
        return Err(NotNow::Solved.into());
    }
    let made = driver.mesh_body.clone().ok_or(Never::NoBody)?;
    // The body by its skeleton: a mesh that changes under a character makes them a new driver, which is in no group.
    let rig = made.rig().to_bytes();
    let rig = rig.as_chunks::<4>().0.iter().fold(0, |all, &part| all ^ u32::from_le_bytes(part));
    let who = Who { number: entity.to_bits(), body: rig };
    let body = driver.bypass_change_detection().body_as_drawn(&made, &listed.root);
    Ok((who, body.ok_or(NotNow::NoSize)?))
}

/// Since when `entity` has had a mesh. One that's put away has none, and has one again as it comes back as somebody else,
/// maybe before anybody has looked.
fn mesh_since(world: &World, entity: Entity) -> Option<Tick> {
    Some(world.get_entity(entity).ok()?.get_change_ticks::<RenderMesh>()?.added)
}

/// Whether `entity`, whom a group has or had, wasn't put away since they came to it.
fn is_still(world: &World, entity: Entity) -> bool {
    let driver = world.get::<GraphDriver>(entity);
    driver.is_some_and(|driver| driver.membership.mesh_since() == mesh_since(world, entity))
}

/// Whether whoever has `seat` is still who took it: neither gone nor with another mesh or one that's just landing.
fn is_here(world: &World, seat: &Seat) -> bool {
    let (driver, render) = (world.get::<GraphDriver>(seat.entity), world.get::<RenderPose>(seat.entity));
    let is_who = driver.is_some_and(|driver| driver.membership.who() == Some(seat.who));
    is_who
        && is_still(world, seat.entity)
        && driver.zip(render).is_some_and(|(driver, render)| driver.fits(render))
}

/// Whose pace a group takes: the lowest. Whoever lies still, or holds in the nearest band, isn't between two poses, as
/// that band has none: nothing can pose them, and the others needn't stop for it.
fn rank(&Listed { pace, lies, .. }: &Listed, band: u8) -> (bool, bool, u8) {
    let is_off_screen = pace == AnimPace::Hold { off_screen: true };
    (is_off_screen, lies || band == 0 && !pace.updates(), band)
}
