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
//! - **[`Joins::finish`]**, once everyone's posed: a job a group solves it, then writes and finishes its members. So
//!   they wait for their own group alone, and nobody else waits for any.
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

use sapphire_anim::{evaluate_all, reuse_list};
use sapphire_body::Body;
use sapphire_contact::{GroupKey, MemberKey};
use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_interaction::{Caps, Group, GroupError, GroupSize, Groups, Torn, Who, Work};
use sapphire_math::Mat4;
use sapphire_render::quality::TierId;
use sapphire_world::light_rig::CharacterLightRig;
use thiserror::Error;

use super::drawn::{Drawn, RenderPose};
use super::finish::FinishWork;
use super::graph::GraphDriver;
use super::list::{List, Listed, line_of, line_of_mut};
use crate::anim_levels::AnimPace;
use crate::extract::RenderTransform;
use crate::scene::Figure;

mod member;
#[cfg(test)]
mod tests;

pub(super) use member::Membership;

/// How many groups a tier has, how large, how many characters in all of them, and in how many somebody can give way to a
/// blow at once. Phones have none for that yet: nobody has measured it there.
const fn caps(tier: TierId) -> Caps {
    let (groups, size, all_members, responses) = match tier {
        TierId::DesktopHigh => (4, GroupSize::Six, 12, 1),
        TierId::DesktopLow => (2, GroupSize::Six, 6, 1),
        TierId::MobileHigh => (2, GroupSize::Four, 4, 0),
        TierId::MobileLow => (1, GroupSize::Four, 4, 0),
    };
    Caps { groups, size, all_members, responses }
}

/// Why somebody isn't let into a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum JoinError {
    #[error("they play no graph")]
    NoGraph,
    /// It reads its hits from the pose that's drawn.
    #[error("the simulation solves their body")]
    Solved,
    #[error("that body is another skeleton's")]
    OtherBody,
    /// Their root stretches or shears them, or is no root.
    #[error("they're drawn at no one size")]
    NoSize,
    /// Between a frame's list and its finish.
    #[error("a frame is being posed")]
    Midway,
    #[error(transparent)]
    Group(#[from] GroupError),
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

/// What a group's job has of a member.
struct Part<'w> {
    seat: Seat,
    driver: Mut<'w, GraphDriver>,
    drawn: Drawn<'w>,
    root: Mat4,
    ticks: Option<f64>,
    is_off_screen: bool,
    did: Option<FinishWork>,
}

/// One group's solve, and its members' finishes.
struct GroupJob<'a, 'w> {
    group: &'a mut Group,
    work: &'a mut Work,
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
    caps: Caps,
    groups: Groups,
    /// The world's time as the last frame began, in subticks.
    world_at: Option<u64>,
    /// One for each place that has had a group.
    works: Vec<Work>,
    seats: Vec<Seat>,
    members: Option<Members>,
    parts: Vec<Part<'static>>,
    jobs: Vec<GroupJob<'static, 'static>>,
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
            groups: Groups::new(run, caps),
            world_at: None,
            works: Vec::new(),
            seats: Vec::new(),
            members: None,
            parts: Vec::new(),
            jobs: Vec::new(),
        }
    }

    pub(crate) fn groups(&self) -> &Groups {
        &self.groups
    }

    /// The groups to change, with as many as `tier` has. Another tier's caps wait until there's no group, nor anything
    /// to say of the last one.
    pub(crate) fn groups_mut(&mut self, tier: TierId) -> &mut Groups {
        if self.caps != caps(tier) && self.groups.groups().is_empty() && self.groups.events().is_empty() {
            // Whoever was in a group learns by their seat that they're out, as the next frame begins.
            let (seats, world_at) = (std::mem::take(&mut self.seats), self.world_at);
            *self = Self { seats, world_at, ..Self::of_run(self.run + 1, tier) };
        }
        &mut self.groups
    }

    /// Ends every group at once, and tells nobody: everything starts over. Allocates nothing.
    pub(crate) fn start_over(&mut self) {
        self.groups.restart(self.run);
    }

    /// Takes `entity` into `group`, with its mesh's `body`, at the size they're drawn. Whoever grows or shrinks from
    /// then on is out.
    pub(crate) fn join(
        &mut self,
        world: &mut World,
        group: GroupKey,
        entity: Entity,
        body: &Arc<Body>,
    ) -> Result<MemberKey, JoinError> {
        let placed = world.get::<RenderTransform>(entity).map_or(Mat4::IDENTITY, |transform| transform.0);
        let mut driver = world.get_mut::<GraphDriver>(entity).ok_or(JoinError::NoGraph)?;
        if !driver.may_join() {
            return Err(JoinError::Solved);
        }
        if !driver.fits_body(body) {
            return Err(JoinError::OtherBody);
        }
        // The body by its skeleton: a mesh that changes under a character makes them a new driver, which is in no
        // group.
        let rig = body.rig().to_bytes();
        let rig = rig.as_chunks::<4>().0.iter().fold(0, |all, &part| all ^ u32::from_le_bytes(part));
        let who = Who { number: entity.to_bits(), body: rig };
        let sized = driver.body_as_drawn(body, &placed).ok_or(JoinError::NoSize)?;
        let key = self.groups.add_member(group, who, &sized)?;
        driver.make_member(who, body, &sized);
        Ok(key)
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

    /// Everyone's posed: solves each group and finishes its members, a job each if `jobs` are on and there's more
    /// than one.
    pub(super) fn finish(&mut self, world: &mut World, lines: &mut [Listed], ground: &Ground, jobs: bool) {
        for seat in &mut self.seats {
            // A graph that jumped by itself is known only now, and it leaves nothing to draw them on with.
            let why = world.get_mut::<GraphDriver>(seat.entity).and_then(|mut driver| driver.leaves_now());
            if let Some(why) = why {
                self.groups.tear(seat.who, why);
                seat.key = None;
            }
        }
        if !self.seats.is_empty() {
            self.run_jobs(world, lines, ground, jobs);
        }
        self.groups.close();
    }

    fn run_jobs(&mut self, world: &mut World, lines: &mut [Listed], ground: &Ground, on_jobs: bool) {
        let Self { groups, works, seats, members, caps, .. } = self;
        let groups = groups.groups();
        while works.len() < groups.len() {
            works.push(Work::new(caps.size));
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

        let mut jobs: Vec<GroupJob<'_, '_>> = reuse_list(std::mem::take(&mut self.jobs));
        let mut rest = &mut parts[..];
        for (place, (group, work)) in groups.iter_mut().zip(works).enumerate() {
            let (parts, others) = rest.split_at_mut(rest.partition_point(|part| part.seat.group <= place));
            rest = others;
            jobs.push(GroupJob { group, work, parts });
        }
        let run = |job: &mut GroupJob<'_, '_>| job.run(ground);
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

impl GroupJob<'_, '_> {
    /// Allocates nothing.
    fn run(&mut self, ground: &Ground) {
        for part in &mut *self.parts {
            // Everybody every frame, also whoever has nothing new: they still go where their root goes.
            if let Some(key) = part.seat.key
                && let Some(place) = part.driver.membership.placed(&part.root)
                && let Some((clip, span)) = part.driver.membership.tell(part.ticks)
            {
                self.group.pose(key, place, clip, span);
            }
        }
        self.group.solve(self.work);
        // Everybody's joints before anybody's finish, so that one may read the others where they're drawn. None does yet.
        // At rest nobody was given anything new, and what's in their joints holds.
        for part in self.parts.iter_mut().filter(|_| self.group.is_drawn_anew()) {
            if let Some(segments) = part.seat.key.and_then(|key| self.group.drawn(key)) {
                part.driver.take_drawn(segments);
            }
        }
        for part in &mut *self.parts {
            let place = (&part.root, part.is_off_screen);
            part.did = part.driver.finish_member(&mut part.drawn, place, ground);
        }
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

/// Whether whoever has `seat` is still who took it: neither gone nor with another mesh or one that's just landing.
fn is_here(world: &World, seat: &Seat) -> bool {
    let (driver, render) = (world.get::<GraphDriver>(seat.entity), world.get::<RenderPose>(seat.entity));
    let is_who = driver.is_some_and(|driver| driver.membership.who() == Some(seat.who));
    is_who && driver.zip(render).is_some_and(|(driver, render)| driver.fits(render))
}

/// Whose pace a group takes: the lowest. Whoever lies still, or holds in the nearest band, isn't between two poses, as
/// that band has none: nothing can pose them, and the others needn't stop for it.
fn rank(&Listed { pace, lies, .. }: &Listed, band: u8) -> (bool, bool, u8) {
    let is_off_screen = pace == AnimPace::Hold { off_screen: true };
    (is_off_screen, lies || band == 0 && !pace.updates(), band)
}
