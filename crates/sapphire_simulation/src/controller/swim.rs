//! A tick in water (M6 A19): what the controller does while [`ControllerState::traversal`] is
//! [`TraversalMode::Swimming`] at the surface or [`TraversalMode::Diving`] under it.
//!
//! # In and out
//!
//! The water comes in with the tick ([`super::ControllerInput::water`]): what `sapphire_zone`'s
//! [`WaterVolumes::at`](sapphire_zone::WaterVolumes::at) answers at the feet as the tick starts, the floor's depth
//! by its rays from the surface, one down and, where that floor doesn't stand over the feet, one up (M6 W2b). The
//! zone's bodies are W2's volumes, flat at rest; the simulation sees no current and no waves (m6-plan §3, "Water
//! beyond the lake").
//!
//! - **In** ([`enters`]): liquid water a character swims in, standing over the feet by at least the profile's
//!   [`swim_line`] (`swim_depth` of its height), or over them at all on a plunge, a fall faster than
//!   [`PLUNGE_SPEED`], and deeper than that line over the floor by [`FLOOR_ROOM`], so a character standing in
//!   shallows wades on. Walking off a deep pool's side, a fall, a glide and a blow's knock come in alike: only a
//!   move that owns its height (a flight move: a mantle, a vault, an air attack) never enters, as it leaves, and the
//!   defeated have no water to enter. Any other move it comes in on ends as it enters (`move_characters`), a
//!   hit's reaction excepted, since nobody fights in the water.
//! - **Out** ([`stays`]): when the water under it is shallower than that, or it's no longer in water at all
//!   (only a move carries it out of a pool's walls; under a frozen body's ice is still in it, M6 V6b), or a move
//!   owns its height (a flight move: the mantle out), or it's defeated (`move_characters` asks no water for the
//!   defeated). At the line, a bank gentle enough to walk that its round foot or its side rests on stands it up too,
//!   though the water under its axis is still deeper. It's back in [`TraversalMode::None`] in the air, and the
//!   ground's probe stands it on whatever it reached. Any other move (a hit's reaction) swims on: the move's table
//!   carries it across, and the water holds it to its line with no gravity.
//!
//! # How it swims
//!
//! - **At the surface:** the feet hold the line under the flat surface, so the head and shoulders are out of it,
//!   and the stick swims it along at the profile's `swim_speed`, reached at its `acceleration`, the facing turning
//!   toward the stick at its `turn_rate` as on foot. It rises or sinks to the line at [`SURFACING_SPEED`], at most,
//!   landing on it exactly.
//! - **Under:** a dive ([`crate::traversal`]'s press) swims down toward the floor, [`FLOOR_CLEARANCE`] over it,
//!   never more than [`DEEPEST`] under the surface nor over the line, at [`DIVE_SPEED`]; the stick swims it along
//!   as at the surface. Another press surfaces it, as does its stamina's end: a dive spends
//!   [`ControllerState::stamina_spent`] as a climb or a glide does, and a swim at the surface spends none, nor
//!   gets it back (only the ground does).
//! - **A plunge:** water takes a fall faster than the line's speed off at [`PLUNGE_BRAKE`], from the surface for
//!   a fall faster than [`PLUNGE_SPEED`], so a high fall sinks a little way under the line and comes back up.
//! - It moves as anyone in the air does, one slide along what it meets, so a pool's walls and floor stop it, and
//!   the rest of its rise after it, so a push into a bank never holds it under. It casts nothing of its own: the
//!   water's sample is the caller's, a body's column by its rays from the surface, one down and, where that floor
//!   doesn't stand over the feet, one up (M6 W2b).
//!
//! Nobody jumps in water: a press of jump at the surface is a climb out over the edge in front, by A15's ledge
//! probe from where it floats ([`crate::traversal`]), and does nothing else.

use std::cell::Cell;

use sapphire_math::{Vec2, Vec3};
use sapphire_physics::PhysicsWorld;
use sapphire_time::SimDuration;
use sapphire_zone::{Floor, WaterSample, WaterSurface};

use super::profile::ResolvedProfile;
use super::{ControllerState, GroundMode, TraversalMode};

/// How fast a swimmer rises or sinks to its line under the surface, at most, in m/s.
pub const SURFACING_SPEED: f32 = 1.5;
/// How fast a diver sinks toward the floor or rises back toward the line, at most, in m/s.
pub const DIVE_SPEED: f32 = 2.0;
/// How fast water takes off a fall or a rise faster than the swim's own, in m/s²: a plunge at the heroine's fall
/// from 6 m (18 m/s) stops in about 1.4 m.
pub const PLUNGE_BRAKE: f32 = 120.0;
/// A fall faster than this, in m/s, is a plunge: the water takes it in as its feet meet the surface, rather than
/// at the line, so it brakes from there. A glide's sink and a step off a pool's side are slower, and come in at the
/// line.
pub const PLUNGE_SPEED: f32 = 4.0;
/// How far over the floor a diver's feet stop, in metres.
pub const FLOOR_CLEARANCE: f32 = 0.3;
/// The deepest a diver's feet go under the surface where the floor is further, in metres.
pub const DEEPEST: f32 = 8.0;
/// The water query's floor in the simulation: the zone's static scenery, a ray down from a body's surface for
/// its floor (`PhysicsWorld::floor_below`, M6 W2) and one up from it for ground standing over it
/// (`PhysicsWorld::ground_over`, M6 W2b), so the sea under a raised lake on open mesh ground holds nobody inside
/// that ground. Each ray is counted in `rays`.
#[derive(Clone, Copy)]
pub struct SceneryFloor<'a> {
    physics: &'a PhysicsWorld,
    rays: &'a Cell<u32>,
}

impl<'a> SceneryFloor<'a> {
    #[must_use]
    pub fn new(physics: &'a PhysicsWorld, rays: &'a Cell<u32>) -> Self {
        Self { physics, rays }
    }
}

impl Floor for SceneryFloor<'_> {
    fn below(&self, x: f32, from_y: f32, z: f32, reach: f32) -> Option<f32> {
        self.rays.set(self.rays.get() + 1);
        self.physics.floor_below(Vec3::new(x, from_y, z), reach)
    }

    fn ground_over(&self, x: f32, y: f32, z: f32, reach: f32) -> bool {
        self.rays.set(self.rays.get() + 1);
        self.physics.ground_over(Vec3::new(x, y, z), reach)
    }
}

/// Minimum depth under the swim line, in metres. On a bank the rounded foot can already stand with
/// deeper water under its axis. At the line the controller also checks for walkable support before
/// entering or continuing a swim or a dive.
pub const FLOOR_ROOM: f32 = 0.1;

/// How far under the surface a swimmer's feet hold, and how deep water must be to swim: the profile's `swim_depth`
/// of its height, in metres.
#[must_use]
pub fn swim_line(profile: &ResolvedProfile) -> f32 {
    let p = profile.authored();
    p.swim_depth * p.height
}

/// Whether `water`, sampled at feet at height `feet`, takes a character on `profile` rising at `rising` m/s in: at
/// its line under the surface, or at the surface on a plunge ([`PLUNGE_SPEED`]).
#[must_use]
pub fn enters(water: &WaterSample, feet: f32, rising: f32, profile: &ResolvedProfile) -> bool {
    let under = water.surface_y - feet;
    let plunge = rising < -PLUNGE_SPEED && under >= 0.0;
    (under >= swim_line(profile) || plunge)
        && water.surface == WaterSurface::Liquid
        && stays(water, feet, profile)
}

/// Whether `water`, sampled at a swimmer's feet at height `feet`, holds it: swum in, with its floor at least
/// [`FLOOR_ROOM`] under where its feet hold, its line (or no floor in reach), and liquid, or frozen with the feet
/// at least the line under its ice (M6 V6b): under the sheet is still water, so a diver who swims under the ice
/// from open water swims on there, the sheet's collider holding it under. Nobody comes in through the ice
/// ([`enters`] takes liquid water only), and a swimmer at its line can't reach under the sheet, whose edge stops
/// its head.
#[must_use]
pub fn stays(water: &WaterSample, feet: f32, profile: &ResolvedProfile) -> bool {
    let open = match water.surface {
        WaterSurface::Liquid => true,
        WaterSurface::Frozen => water.surface_y - feet >= swim_line(profile),
    };
    water.swim && open && water.depth.is_none_or(|depth| depth >= swim_line(profile) + FLOOR_ROOM)
}

/// Whether the mode is one of the water's.
#[must_use]
pub const fn in_water(mode: TraversalMode) -> bool {
    matches!(mode, TraversalMode::Swimming | TraversalMode::Diving)
}

/// Takes a character into the water at the surface: whatever it was doing in the air (a fall, a glide) is over,
/// and its speed is the water's to take off.
pub(super) fn enter(state: &mut ControllerState) {
    state.traversal = TraversalMode::Swimming;
    state.mode = GroundMode::Airborne;
    state.coyote = SimDuration::ZERO;
    state.jump_waiting = false;
    state.jump_preparation = state.jump_preparation.map(|_| SimDuration::ZERO);
    state.jump_preparation_moving = false;
    state.jump_rebound = SimDuration::ZERO;
}

/// Out of the water, in the air, with the speed it had.
pub(super) fn leave(state: &mut ControllerState) {
    state.traversal = TraversalMode::None;
}

/// Final velocity and displacement toward the stick and the swim line over `dt` seconds.
pub(super) fn motion(
    state: &ControllerState,
    profile: &ResolvedProfile,
    water: &WaterSample,
    stick: Vec2,
    feet: f32,
    dt: f32,
) -> (Vec3, Vec3) {
    let p = profile.authored();
    let stick = stick.clamp_length_max(1.0) * p.swim_speed;
    let before = Vec2::new(state.velocity.x, state.velocity.z);
    let change = stick - before;
    let distance = change.length();
    let limit = p.acceleration * dt;
    let across = if distance <= limit { stick } else { before + change * (limit / distance) };
    // A constant acceleration only lasts until the requested speed is reached.
    let accelerating = (distance / p.acceleration).min(dt);
    let travel = across * dt + (before - across) * (0.5 * accelerating);
    let (target, speed) = if state.traversal == TraversalMode::Diving {
        let floor = water.depth.map_or(f32::NEG_INFINITY, |depth| water.surface_y - depth);
        // Over a bed nearer to its line than the clearance, it stays at the line rather than rise out of the water.
        let deep = (floor + FLOOR_CLEARANCE).max(water.surface_y - DEEPEST);
        (deep.min(water.surface_y - swim_line(profile)), DIVE_SPEED)
    } else {
        (water.surface_y - swim_line(profile), SURFACING_SPEED)
    };
    // Exactly onto the target once it's in a tick's reach, so a swimmer holding its line keeps its bits.
    let reach = ((target - feet) / dt).clamp(-speed, speed);
    let up = state.velocity.y;
    let up = if up.abs() > speed {
        let step = PLUNGE_BRAKE * dt;
        if (reach - up).abs() <= step { reach } else { up + step.copysign(reach - up) }
    } else {
        reach
    };
    let mut rise = up * dt;
    if state.velocity.y.abs() > speed {
        let braking = ((reach - state.velocity.y).abs() / PLUNGE_BRAKE).min(dt);
        rise += (state.velocity.y - up) * (0.5 * braking);
    }
    (Vec3::new(across.x, up, across.y), Vec3::new(travel.x, rise, travel.y))
}

#[test]
fn entry_cancels_the_pending_jump_but_keeps_preparation_enabled() {
    let mut state = ControllerState::default();
    enter(&mut state);
    assert_eq!(state.jump_preparation, None);
    state.jump_preparation = Some(SimDuration::from_ticks(2));
    state.jump_preparation_moving = true;
    enter(&mut state);
    assert_eq!(state.jump_preparation, Some(SimDuration::ZERO));
    assert!(!state.jump_preparation_moving);
}
