//! Move-and-collide: the kinematic sweep character controllers build on.
//!
//! A move pushes the body out of anything it overlaps, though never out of another body into a wall,
//! then sweeps along the motion, stopping a [skin](MoveOptions::skin) short of what it hits and
//! sliding along it. Everything a controller decides from comes back in the [`MoveOutcome`]: each
//! surface's normal and how far along the motion it was met. What the controller decides (what counts
//! as ground, what a step is, when to stop sliding) is M2 G1's, built from these and the queries.

use glam::{Quat, Vec3};
use parry3d::bounding_volume::Aabb;
use parry3d::math::Pose as ParryPose;
use sapphire_colliders::GroupMask;

use crate::narrow::{GRAZE, SweepMode};
use crate::query::{Penetration, QueryFilter, Selector, ShapeHit, shape_hit};
use crate::shape::{Convex, Pose, Shape};
use crate::stats::Counters;
use crate::world::{BodyId, HitTarget, PhysicsWorld, WorldError};

/// The most surfaces one move reports.
pub const MAX_MOVE_HITS: usize = 8;

/// Motion shorter than this isn't worth a sweep, in metres.
const MIN_MOTION: f32 = 1e-5;
/// How many times a move pushes out of overlaps before going on regardless.
const MAX_OVERLAP_PUSHES: u32 = 4;
/// How many walls a push out of another body slides along: a corner's two and the floor.
const MAX_PUSH_SLIDES: u32 = 3;
/// An overlap shallower than this doesn't need resolving, in metres: rounding leaves this much.
const MIN_OVERLAP: f32 = 1e-5;

/// How a move behaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveOptions {
    /// The gap kept from surfaces, in metres. A body left exactly on a surface can't tell moving
    /// along it from moving into it, so it stays this far off.
    pub skin: f32,
    /// How many sweeps a move may make, each after sliding along the last surface. 1 stops at the
    /// first hit, leaving the rest in [`MoveOutcome::remaining`]; at most [`MAX_MOVE_HITS`].
    pub max_sweeps: u32,
}

impl Default for MoveOptions {
    fn default() -> Self {
        Self { skin: 0.01, max_sweeps: 4 }
    }
}

/// A surface a move hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveHit {
    pub target: HitTarget,
    /// Away from the surface, toward the body: `normal.y` near 1 is ground.
    pub normal: Vec3,
    /// On the surface.
    pub point: Vec3,
    /// How far along the whole motion this hit came, in 0..=1: the path travelled before it, over
    /// the motion's length.
    pub fraction: f32,
    /// The body started this sweep overlapping the surface.
    pub started_overlapping: bool,
}

impl MoveHit {
    const NONE: Self = Self {
        target: HitTarget::Body(BodyId(u32::MAX)),
        normal: Vec3::Y,
        point: Vec3::ZERO,
        fraction: 0.0,
        started_overlapping: false,
    };
}

/// What a move did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveOutcome {
    /// Where the body's origin ended up.
    pub position: Vec3,
    /// The whole displacement, overlap pushes included.
    pub moved: Vec3,
    /// Motion not travelled when the sweeps ran out: zero after a clear run. Not yet slid along
    /// the last surface, so with `max_sweeps: 1` this is the part a wall stopped.
    pub remaining: Vec3,
    /// The part of [`Self::moved`] that pushed the body out of overlaps it started in. Pushes back and
    /// forth can add up to nothing, so [`Self::started_overlapping`] is what says whether there were any.
    pub overlap_push: Vec3,
    /// The pushes ended with the body still in something. They ran out, as in a gap narrower than it, where
    /// each one out of one side goes into the other, or a wall stopped one out of another body. The move
    /// goes on from where they left it.
    pub still_overlapping: bool,
    started_overlapping: bool,
    hits: [MoveHit; MAX_MOVE_HITS],
    hit_count: u8,
}

impl MoveOutcome {
    /// The surfaces hit, in the order met.
    pub fn hits(&self) -> &[MoveHit] {
        &self.hits[..usize::from(self.hit_count)]
    }

    /// Whether the body started overlapping something.
    pub fn started_overlapping(&self) -> bool {
        self.started_overlapping
    }
}

impl PhysicsWorld {
    /// Moves a sphere or capsule by `motion`, stopping for what its groups meet and sliding along
    /// it, and returns what happened. The sweeps are continuous, so no speed tunnels through
    /// anything, however thin. Rotation is the caller's, through [`Self::set_body_pose`].
    ///
    /// Motion, skin, derived sweep lengths and resulting bounds must be finite and representable.
    /// An invalid move returns [`WorldError::InvalidBody`] without changing the stored pose.
    ///
    /// Boxes can't move this way: resolving an overlap measures from a shape's core, which a box
    /// has none of ([`WorldError::CannotMove`]).
    pub fn move_and_collide(
        &mut self,
        id: BodyId,
        motion: Vec3,
        options: &MoveOptions,
    ) -> Result<MoveOutcome, WorldError> {
        self.move_body(id, motion, options, false)
    }

    /// Playback of recordings made before sweeps included the skin. The original
    /// sweep looked four skins past the motion and backed off along the hit normal.
    pub fn move_and_collide_legacy(
        &mut self,
        id: BodyId,
        motion: Vec3,
        options: &MoveOptions,
    ) -> Result<MoveOutcome, WorldError> {
        self.move_body(id, motion, options, true)
    }

    fn move_body(
        &mut self,
        id: BodyId,
        motion: Vec3,
        options: &MoveOptions,
        legacy: bool,
    ) -> Result<MoveOutcome, WorldError> {
        profiling::scope!("PhysicsWorld::move_and_collide");
        let slot = self.body_slot(id).map_err(|_| WorldError::UnknownBody(id))?;
        let body = self.bodies[slot];
        let total = motion.length();
        let skin = options.skin.max(0.0);
        // Sweep the clearance itself. At a shallow approach the actual contact can be far
        // beyond the end of the motion, or miss a rounded corner entirely.
        let margin = if legacy { 0.0 } else { skin };
        // Contact within the motion threshold of the endpoint still ends a descent.
        let extension = if legacy { 4.0 * skin } else { MIN_MOTION };
        let mut clearance = body.shape;
        let body_radius = match &mut clearance {
            Shape::Box { .. } => return Err(WorldError::CannotMove(id)),
            Shape::Sphere { radius } | Shape::Capsule { radius, .. } => {
                let original = *radius;
                *radius += margin;
                original
            }
        };
        if !motion.is_finite()
            || !total.is_finite()
            || !options.skin.is_finite()
            || !(total + extension + 2.0 * margin).is_finite()
            || !clearance.is_valid()
            || !(body.position + motion).is_finite()
        {
            return Err(WorldError::InvalidBody(id));
        }
        let clearance = clearance.to_convex();
        let mode = if legacy { SweepMode::Blocking } else { SweepMode::Clearance { body_radius } };
        Counters::add(&self.counters.moves, 1);

        let selector = Selector::Mover { id, groups: body.groups };
        let start = body.position;
        let mut position = start;
        let mut outcome = MoveOutcome {
            position,
            moved: Vec3::ZERO,
            remaining: Vec3::ZERO,
            overlap_push: Vec3::ZERO,
            still_overlapping: false,
            started_overlapping: false,
            hits: [MoveHit::NONE; MAX_MOVE_HITS],
            hit_count: 0,
        };

        let convex = body.shape.to_convex();
        let walls = Selector::Query(QueryFilter::new(body.groups.filter).excluding_groups(GroupMask::ALL));
        let overlap_at = |position, area: &Aabb, with| {
            let at = ParryPose::from_parts(position, body.rotation);
            self.deepest_overlap(&convex, &at, area, with).filter(|overlap| overlap.depth >= MIN_OVERLAP)
        };
        let mut area = body.aabb;
        let mut pushes = 0;
        // Once a wall has stopped a push out of a body, only walls push: more of the other would
        // just press it against the wall again.
        let mut stopped = false;
        while pushes < MAX_OVERLAP_PUSHES
            && let Some(Penetration { target, normal, depth, .. }) =
                overlap_at(position, &area, if stopped { walls } else { selector })
        {
            let push = normal * (depth + skin);
            let clear = position + push;
            position = match target {
                HitTarget::Body(_) if !legacy => {
                    self.pushed_to(position, push, body.rotation, (&convex, &clearance), mode, walls)
                }
                _ => clear,
            };
            stopped |= position != clear;
            if !position.is_finite() {
                return Err(WorldError::InvalidBody(id));
            }
            area = convex
                .checked_bounds(&ParryPose::from_parts(position, body.rotation))
                .ok_or(WorldError::InvalidBody(id))?;
            pushes += 1;
        }
        outcome.overlap_push = position - start;
        outcome.started_overlapping = pushes > 0;
        // Only a squeezed body looks again, so a move through open space pays nothing for this.
        outcome.still_overlapping =
            (stopped || pushes == MAX_OVERLAP_PUSHES) && overlap_at(position, &area, selector).is_some();
        if outcome.still_overlapping {
            Counters::add(&self.counters.overlaps_unresolved, 1);
        } else if outcome.started_overlapping {
            Counters::add(&self.counters.overlaps_resolved, 1);
        }

        let sweeps = options.max_sweeps.clamp(1, MAX_MOVE_HITS as u32);
        let mut remaining = motion;
        let mut travelled = 0.0;
        let mut last_normal: Option<Vec3> = None;
        let mut sweeps_made = 0;
        for sweep_index in 0..sweeps {
            let length = remaining.length();
            let at = ParryPose::from_parts(position, body.rotation);
            // The world's stored bounds or the last overlap push already checked the first position.
            if !length.is_finite()
                || !position.is_finite()
                || (sweep_index > 0 && convex.checked_bounds(&at).is_none())
            {
                return Err(WorldError::InvalidBody(id));
            }
            if length < MIN_MOTION {
                remaining = Vec3::ZERO;
                break;
            }
            sweeps_made += 1;
            let direction = remaining / length;
            let bounds = clearance.checked_bounds(&at).ok_or(WorldError::InvalidBody(id))?;
            let contact =
                self.first_sweep(&clearance, (&at, &bounds), direction, length + extension, selector, mode);
            let Some((target, hit, advance)) = contact.and_then(|(target, hit)| {
                let advance = if legacy {
                    let approach = (-direction.dot(hit.normal)).max(GRAZE);
                    (hit.distance - skin / approach).max(0.0)
                } else {
                    hit.distance.min(length)
                };
                (!legacy || advance < length).then_some((target, hit, advance))
            }) else {
                position += remaining;
                remaining = Vec3::ZERO;
                break;
            };

            position += direction * advance;
            remaining -= direction * advance;
            travelled += advance;
            let count = usize::from(outcome.hit_count);
            outcome.hits[count] = MoveHit {
                target,
                normal: hit.normal,
                point: hit.point,
                fraction: if total > 0.0 { (travelled / total).min(1.0) } else { 0.0 },
                // Starting within the skin alone is never a physical overlap.
                started_overlapping: hit.overlapping,
            };
            outcome.hit_count += 1;

            if sweep_index + 1 < sweeps {
                // An axis of unit magnitude leaves no other component in a unit
                // normal. On a head-on impact GJK's residual bits can introduce
                // metres of sideways movement at high speed. Project onto the
                // resolved axis, keeping any actual tangent in the motion.
                let normal = if !legacy
                    && direction.dot(hit.normal) <= -1.0
                    && hit.normal.abs().max_element() == 1.0
                {
                    hit.normal.trunc()
                } else {
                    hit.normal
                };
                remaining = slide(remaining, normal, last_normal);
                last_normal = Some(normal);
            }
        }

        Counters::add(&self.counters.move_sweeps, sweeps_made);
        Counters::add(&self.counters.move_hits, u32::from(outcome.hit_count));
        outcome.position = position;
        outcome.moved = position - start;
        outcome.remaining = remaining;
        if !position.is_finite()
            || !outcome.moved.is_finite()
            || !remaining.is_finite()
            || !outcome.overlap_push.is_finite()
        {
            return Err(WorldError::InvalidBody(id));
        }
        self.bodies[slot].set_pose(Pose::new(position, body.rotation))?;
        Ok(outcome)
    }

    /// Where a push out of another body leaves a mover of the shape `convex`: at its end, or short of the
    /// `walls` in its way by the skin in `clearance`, slid along them. A push can be longer than a wall is
    /// thick, so its end alone doesn't say whether it went through one.
    fn pushed_to(
        &self,
        from: Vec3,
        push: Vec3,
        rotation: Quat,
        (convex, clearance): (&Convex, &Convex),
        mode: SweepMode,
        walls: Selector,
    ) -> Vec3 {
        let sweep = |shape: &Convex, position, motion: Vec3, mode| {
            let length = motion.length();
            let at = ParryPose::from_parts(position, rotation);
            let bounds = shape.checked_bounds(&at)?;
            let direction = motion / length;
            let (_, hit) = self.first_sweep(shape, (&at, &bounds), direction, length, walls, mode)?;
            Some((direction * hit.distance.min(length), hit.normal))
        };
        // Nearly every push is clear of walls, and then it's taken whole.
        if sweep(convex, from, push, SweepMode::Blocking).is_none() {
            return from + push;
        }
        let mut position = from;
        let mut remaining = push;
        let mut last_normal = None;
        for _ in 0..MAX_PUSH_SLIDES {
            if remaining.length() < MIN_MOTION {
                break;
            }
            let Some((advance, normal)) = sweep(clearance, position, remaining, mode) else {
                return position + remaining;
            };
            position += advance;
            remaining = slide(remaining - advance, normal, last_normal);
            last_normal = Some(normal);
        }
        position
    }

    /// What a body would hit moving `direction` from where it stands, as [`Self::move_and_collide`]
    /// sees it: its own shape and groups, itself excepted, and what it's moving away from ignored.
    /// For ground probes and step-up checks; `offset` starts it from elsewhere, such as over a step.
    /// A translated pose the body cannot take returns [`WorldError::InvalidBody`].
    pub fn cast_body(
        &self,
        id: BodyId,
        offset: Vec3,
        direction: Vec3,
        max_distance: f32,
    ) -> Result<Option<ShapeHit>, WorldError> {
        let slot = self.body_slot(id).map_err(|_| WorldError::UnknownBody(id))?;
        let body = &self.bodies[slot];
        let position = body.position + offset;
        if !position.is_finite() {
            return Err(WorldError::InvalidBody(id));
        }
        let start = ParryPose::from_parts(position, body.rotation);
        let convex = body.shape.to_convex();
        let bounds = convex.checked_bounds(&start).ok_or(WorldError::InvalidBody(id))?;
        let Some(direction) = direction.try_normalize() else {
            return Ok(None);
        };
        let selector = Selector::Mover { id, groups: body.groups };
        Counters::add(&self.counters.shape_casts, 1);
        let hit = self.first_sweep(
            &convex,
            (&start, &bounds),
            direction,
            max_distance,
            selector,
            SweepMode::Blocking,
        );
        Ok(hit.map(|(target, sweep)| shape_hit(target, sweep, max_distance)))
    }
}

/// What's left of `remaining` after sliding along a surface. In the crease with the last surface,
/// if sliding along this one would run back into it, which keeps a body from jittering between
/// two walls.
fn slide(remaining: Vec3, normal: Vec3, last_normal: Option<Vec3>) -> Vec3 {
    let along = remaining - normal * remaining.dot(normal);
    match last_normal {
        Some(last) if along.dot(last) < 0.0 => match last.cross(normal).try_normalize() {
            Some(crease) => crease * along.dot(crease),
            None => Vec3::ZERO,
        },
        _ => along,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliding_removes_only_the_part_into_the_surface() {
        let slid = slide(Vec3::new(3.0, -4.0, 0.0), Vec3::Y, None);
        assert_eq!(slid, Vec3::new(3.0, 0.0, 0.0));
    }

    #[test]
    fn a_second_wall_turns_a_slide_into_its_crease() {
        // Into a corner between +x and +z walls: along the first wall, then the second would send
        // it back through the first, so only the crease (Y here) remains.
        let slid = slide(Vec3::new(-1.0, 2.0, -1.0), Vec3::X, Some(Vec3::Z));
        assert_eq!(slid, Vec3::new(0.0, 2.0, 0.0));
    }

    #[test]
    fn parallel_walls_stop_a_slide_that_runs_back() {
        let slid = slide(Vec3::new(1.0, 0.0, 0.0), Vec3::NEG_X, Some(Vec3::new(1.0, 0.0, 0.0)));
        assert_eq!(slid, Vec3::ZERO);
    }
}
