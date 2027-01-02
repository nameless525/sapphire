//! One tick of one character: velocity, a slide along what it hits, then what's under its feet.

use sapphire_math::{Quat, Vec2, Vec3, det};
use sapphire_physics::{
    BodyId, Group, HitTarget, MoveHit, MoveOptions, MoveOutcome, PhysicsWorld, Pose, QueryFilter, UNDERFOOT,
    WorldError,
};
use sapphire_time::SimDuration;
use sapphire_zone::{WaterSample, WaterSurface};

use super::profile::ResolvedProfile;
use super::{
    ControllerDrive, ControllerEvents, ControllerInput, ControllerState, GroundMode, JUMP_REBOUND_WINDOW,
    MOVING_JUMP_MIN_ALIGNMENT, MOVING_JUMP_MIN_SPEED, MOVING_JUMP_PREPARATION, MovementMode,
    REBOUND_JUMP_PREPARATION, REBOUND_MIN_LANDING_SPEED, STANDING_JUMP_MAX_SPEED, STANDING_JUMP_PREPARATION,
    TraversalMode,
};
use super::{climb, glide, horizontal, swim, tires};
use crate::movement::ActorTransform;
use crate::props::{Met, gives, prop_of};

/// Moves one tick may make, each after turning along what the last one hit.
const MAX_SLIDES: usize = 4;
/// Motion under this is rounding, in metres.
const MIN_MOTION: f32 = 1e-6;
/// A gap this much over where the feet rest is rounding, not ground dropping away, in metres. It's
/// why a character standing still keeps its exact bits.
const SETTLE: f32 = 1e-4;
/// Skins of gap under the feet that count as touching at a landing.
const TOUCHING_SKINS: f32 = 4.0;
/// How far past the edge it hit a step-up looks for the top of the step, in metres.
const STEP_MARGIN: f32 = 0.02;
/// How far over the surface under its axis a step-up may leave the capsule, held up by something
/// else, in metres. It lets a stair's next edge bear a little of it, and refuses an edge the capsule
/// only rises to the corner of, with nothing under its axis yet.
const STEP_PERCH: f32 = 0.04;
/// A slide slower than this can jump, unless only the stick holds it up: it's wedged, and would otherwise never
/// get out, in m/s.
const WEDGED_SPEED: f32 = 0.1;
/// A tick that gets along slower than this, whatever speed it has, gets nowhere, in m/s.
const STILL_SPEED: f32 = 0.006;
/// A slide that gains less than this share of what gravity would give it isn't speeding up.
const STILL_SHARE: f32 = 0.01;
/// How far ahead a press on a slide looks for whether only the stick holds it up, in ticks.
const LET_GO_TICKS: u8 = 8;
/// A slide no faster than this after those ticks, in m/s, may creep for good, as in a crease that's all but level,
/// so a press still jumps off it. It's a little over [`WEDGED_SPEED`], which such a creep reaches.
const CREEP_SPEED: f32 = 0.12;
/// Upward speed under this is what's left of a landing's rounding, not a rise, in m/s.
const RISING: f32 = 0.01;
/// Dividing by a surface's upward part stops meaning anything below this.
const MIN_UPWARD: f32 = 0.05;

/// What a ray for ground can stop on: what a foot does, and what only characters meet. Other characters aren't ground.
fn ground_filter() -> QueryFilter {
    QueryFilter::new(UNDERFOOT | Group::CharacterBlocker)
}

/// Runs one character for one tick of its owner's clock. A body that isn't in `world`, or isn't a
/// sphere or capsule, is an error.
///
/// **Frozen is `delta` zero:** nothing moves and nothing accumulates. Only last tick's
/// [`ControllerState::events`] clear, and a drive's motion is dropped, which a table can't notice:
/// its reading can't move while its clock stands. A jump asked for with the stick its own waits, and goes
/// on the first tick that moves, if the character can jump then and no move has taken the stick.
///
/// **On a face** ([`ControllerState::climb`], M6 A16a), the stick climbs and nothing else here runs, unless a
/// move has the stick: then it lets go first, and the tick goes on as for anyone in the air. A press of jump is
/// a climber's to let go by, which [`crate::traversal`] reads, so here it does nothing.
///
/// **In a glide** ([`TraversalMode::Gliding`] in the air, M6 A17), it sinks steadily and the stick steers it, as
/// the module `glide`'s docs say, until it lands, a move takes the stick or its stamina runs out. A press of jump
/// drops it into a fall, which [`crate::traversal`] reads too.
///
/// **In water** ([`ControllerInput::water`] at the feet, M6 A19), deep enough, unless a move owns its height (a
/// flight move), it swims at the surface or under it ([`TraversalMode::Swimming`], [`TraversalMode::Diving`]), as
/// the module `swim`'s docs say, until the water is too shallow, it's out of it, or a move owns its height (the
/// mantle out); a hit's reaction swims on. It never jumps there.
pub fn step_controller(
    world: &mut PhysicsWorld,
    body: BodyId,
    transform: &mut ActorTransform,
    state: &mut ControllerState,
    profile: &ResolvedProfile,
    input: &ControllerInput,
    delta: SimDuration,
) -> Result<(), WorldError> {
    step_counting(
        world,
        body,
        transform,
        state,
        profile,
        input,
        delta,
        &mut StepContext { world_pace: 1.0, ..StepContext::default() },
    )
}

/// The ECS can sample the zone at the actual release point of a climb. Standalone
/// callers pass an already sampled water column in the controller input.
#[derive(Default)]
pub(super) struct StepContext<'a> {
    pub water: &'a [sapphire_zone::water::CookedWaterVolume],
    pub rays: std::cell::Cell<u32>,
    pub casts: u32,
    pub legacy: bool,
    /// How long the world's clock went on for in this tick, over how long the character's own did. Props move by the
    /// first.
    pub world_pace: f32,
    /// What it did to props, for the caller to carry out.
    pub props: PropsMet,
}

/// What a tick has to say to the props of the world, all of it nothing for a character that didn't move of itself.
#[derive(Clone, Copy, Default)]
pub(super) struct PropsMet {
    /// The heavy ones it ran into, each once.
    pub met: [Option<Met>; MAX_SLIDES],
    /// The velocity it ran into them with, level.
    pub wanted: Vec3,
    /// What's left of its velocity after its move, without what stopped it.
    pub left: Vec3,
}

#[allow(clippy::too_many_arguments, reason = "step_controller's, and the zone queries")]
pub(super) fn step_counting(
    world: &mut PhysicsWorld,
    body: BodyId,
    transform: &mut ActorTransform,
    state: &mut ControllerState,
    profile: &ResolvedProfile,
    input: &ControllerInput,
    delta: SimDuration,
    context: &mut StepContext<'_>,
) -> Result<(), WorldError> {
    if world.body_pose(body).is_none() {
        return Err(WorldError::UnknownBody(body));
    }
    let just_landed = state.events.landed;
    state.events = ControllerEvents::default();
    if delta == SimDuration::ZERO {
        // On a face a press is a let-go's, which a frozen clock doesn't take, as it takes no ledge's.
        state.jump_waiting |=
            input.jump && input.drive.locomotion && state.climb.is_none() && !swim::in_water(state.traversal);
        return Ok(());
    }
    let mut delta = delta;
    let started = transform.position;
    if let Some(hold) = state.climb {
        if input.drive.locomotion {
            let Some(left) = climb::step(
                world,
                body,
                transform,
                state,
                hold,
                profile,
                input.stick,
                delta,
                &mut context.casts,
                context.legacy,
            )?
            else {
                return Ok(());
            };
            // A partial descent or blocked carry already used part of this tick.
            let center = world.body_pose(body).ok_or(WorldError::UnknownBody(body))?.position;
            transform.position = center - profile.feet_to_center();
            if !context.legacy {
                if profile.stamina().is_some_and(|limit| state.stamina_spent < limit) {
                    state.stamina_spent = state.stamina_spent - left;
                }
                delta = left;
            }
        }
        climb::let_go(state);
    }
    let mut input = *input;
    if delta != SimDuration::ZERO && !context.water.is_empty() {
        let feet = if context.legacy { started } else { transform.position };
        input.water = super::water_at(context.water, world, &context.rays, feet);
    }
    if delta != SimDuration::ZERO
        && let Some(water) = in_water(state, profile, world, body, &input, delta, context.legacy)?
    {
        return swim_tick(world, body, transform, state, profile, &input, &water, delta, context);
    }
    let mut gliding = state.traversal == TraversalMode::Gliding && state.mode == GroundMode::Airborne;
    if gliding && (!input.drive.locomotion || tires(state, profile, delta)) {
        // A move has taken the stick, or the stamina's spent: it falls from here.
        glide::drop(state);
        gliding = false;
    }
    // Read after the climb, which may have moved it before it let go.
    let pose = world.body_pose(body).ok_or(WorldError::UnknownBody(body))?;
    let waited = std::mem::take(&mut state.jump_waiting) && input.drive.locomotion;
    let dt = delta.as_secs_f32();
    let drive = sanitized(&input.drive);
    let stick = if drive.locomotion && input.stick.is_finite() { input.stick } else { Vec2::ZERO };
    let want = profile.target_velocity(stick.clamp_length_max(1.0));
    let start = pose.position;
    let world_pace = context.world_pace;
    let legacy = context.legacy;
    let mut tick = Tick { world, body, profile, legacy, world_pace, center: start, rotation: pose.rotation };

    let request = input.jump || waited;
    let jump = release_jump(state, request, just_landed, drive, want, delta);
    if jump
        && drive.gravity
        && (can_jump(state, profile) || tick.rests(state, &drive, want, dt)?)
        && !tick.held_up(state, dt)?
    {
        state.velocity.y = profile.authored().jump_speed;
        state.mode = GroundMode::Airborne;
        state.coyote = SimDuration::ZERO;
        state.events.jumped = true;
    }
    state.coyote = state.coyote - delta;

    // The average of a tick's two velocities is exact for constant acceleration, so a run start and
    // a jump's arc cover the same distance at any time scale.
    if !drive.gravity {
        state.velocity.y = 0.0;
    }
    if !drive.locomotion && state.mode != GroundMode::Sliding {
        // A move's table is all the motion, from its first tick, so what it moves by is exact.
        state.velocity = Vec3::new(0.0, state.velocity.y, 0.0);
    }
    let mut before = state.velocity;
    match state.mode {
        GroundMode::Grounded => ground_velocity(state, profile, want, drive.locomotion, dt),
        GroundMode::Sliding => slide_velocity(state, profile, want, drive.gravity, dt, tick.legacy),
        GroundMode::Airborne if gliding => glide::steer(state, &mut transform.yaw, profile, want, dt),
        GroundMode::Airborne => air_velocity(state, profile, want, drive.gravity, dt),
    }
    let travel = (before + state.velocity) * (0.5 * dt);
    let fall_speed = (-state.velocity.y).max(0.0);

    let root = drive.root_motion;
    if state.mode == GroundMode::Grounded && !drive.gravity && root.y > 0.0 {
        state.mode = GroundMode::Airborne;
        state.events.left_ground = true;
    }
    let motion = match state.mode {
        // While grounded with gravity on, the floor decides the height, a table's included.
        GroundMode::Grounded => {
            let planar = flat(travel + root);
            along_ground(planar, planar.length(), state.ground_normal)
        }
        GroundMode::Sliding | GroundMode::Airborne => travel + root,
    };

    let starting_normal = state.ground_normal;
    let mut aimed = state.velocity;
    let mut met = tick.slide(state, motion, drive.mode == MovementMode::Free)?;
    tick.settle(state, &drive, start, fall_speed)?;
    if drive.locomotion && drive.gravity && !tick.legacy {
        // The stick can push into an edge at least as hard as gravity slides off it, and what it meets
        // never lifts someone in the air, so the push would hold it there for good. It falls without it.
        for _ in 0..MAX_SLIDES {
            if state.mode != GroundMode::Airborne {
                break;
            }
            let Some(freed) = met.unheld(before, aimed, tick.center - start, dt) else { break };
            (before, aimed) = freed;
            state.velocity = aimed;
            tick.place(start)?;
            met = tick.slide(state, (before + aimed) * (0.5 * dt) + root, false)?;
            tick.settle(state, &drive, start, fall_speed)?;
        }
    }
    if state.events.ledge_held {
        state.ground_normal = starting_normal;
    } else if dt > 0.0 {
        context.props = props_met(state, &met, aimed, want, root / dt);
    }
    if gliding && state.mode != GroundMode::Airborne {
        // Down on the ground, or on a slope too steep to stand on: the glide is over.
        glide::drop(state);
    }
    if state.jump_preparation.is_some() {
        state.jump_rebound = if state.events.landed && state.events.landing_speed > REBOUND_MIN_LANDING_SPEED
        {
            JUMP_REBOUND_WINDOW
        } else if state.mode == GroundMode::Grounded {
            state.jump_rebound - delta
        } else {
            SimDuration::ZERO
        };
    }

    // A glide's facing is its heading, which its steering turned at its own rate.
    if !gliding {
        turn(transform, profile, drive.face, want, dt);
    }
    let rotation = det::quat_from_rotation_y(transform.yaw);
    if rotation != tick.rotation {
        tick.rotation = rotation;
        tick.place(tick.center)?;
    }
    transform.position = tick.center - profile.feet_to_center();
    if state.mode == GroundMode::Grounded {
        // Stamina comes back whole on the ground: there is no rate of recovery (M6 A16a).
        state.stamina_spent = SimDuration::ZERO;
    }
    Ok(())
}

/// Settles whether a tick swims (M6 A19), from the water at the feet as it starts: into it, deep enough and not
/// on a face; out of it, too shallow, out of the water, or with a move that owns the height (the mantle out, a
/// flight move); and a dive's end with its stamina. Any other move (a hit's reaction) swims on, and comes in alike:
/// a blow that knocks her into the pool swims her at once. A defeated body has no water (`move_characters` asks
/// none for it). The water the tick swims in, if it does.
fn in_water(
    state: &mut ControllerState,
    profile: &ResolvedProfile,
    world: &mut PhysicsWorld,
    body: BodyId,
    input: &ControllerInput,
    delta: SimDuration,
    legacy: bool,
) -> Result<Option<WaterSample>, WorldError> {
    let water = input.water.filter(|_| input.drive.gravity);
    let pose = world.body_pose(body).ok_or(WorldError::UnknownBody(body))?;
    let feet = pose.position.y - profile.feet_to_center().y;
    // At the swim line the round foot can already rest on a walkable bank even though the
    // floor under its axis is deeper. Bound the extra cast by the steepest walkable slope.
    // Give the same support priority on entry, so standing still doesn't restart the swim.
    let line = swim::swim_line(profile);
    let p = profile.authored();
    let bank = (p.radius + TOUCHING_SKINS * p.skin) / profile.walkable_cos() - p.radius;
    if let Some(water) = water
        && water.surface == WaterSurface::Liquid
        && swim::stays(&water, feet, profile)
        && (swim::in_water(state.traversal) || state.mode == GroundMode::Grounded)
        && water.surface_y - feet <= line + SETTLE
        && water.depth.is_some_and(|depth| depth <= line + bank)
    {
        let (center, rotation) = (pose.position, pose.rotation);
        let tick = Tick { world, body, profile, legacy, world_pace: 1.0, center, rotation };
        let support = match tick.footing(0.0, 0.0)? {
            Footing::Ground { normal, .. } => Some(normal),
            // Where the bed bends up to a bank, the line holds her over the bed under her axis, her side on the bank.
            Footing::Nothing if !legacy => tick.touching()?,
            _ => None,
        };
        if let Some(normal) = support {
            swim::leave(state);
            state.mode = GroundMode::Grounded;
            state.velocity.y = 0.0;
            state.ground_normal = normal;
            return Ok(None);
        }
    }
    if swim::in_water(state.traversal) {
        let Some(water) = water.filter(|water| swim::stays(water, feet, profile)) else {
            swim::leave(state);
            return Ok(None);
        };
        if state.traversal == TraversalMode::Diving && tires(state, profile, delta) {
            // Out of breath: it comes back up.
            state.traversal = TraversalMode::Swimming;
        }
        return Ok(Some(water));
    }
    if state.climb.is_some() || !matches!(state.traversal, TraversalMode::None | TraversalMode::Gliding) {
        return Ok(None);
    }
    let rising = state.velocity.y;
    Ok(water.filter(|water| swim::enters(water, feet, rising, profile)).inspect(|_| swim::enter(state)))
}

/// A tick in water (M6 A19): the swim's velocity, one slide along what it meets, a second up where that took its
/// rise, and the facing toward the stick. With a move on the stick (a hit's reaction) the move's table carries her
/// across and the stick is dropped, while the water still holds her to her line: no gravity pulls a swimmer.
#[allow(clippy::too_many_arguments, reason = "step_controller's, and the water")]
fn swim_tick(
    world: &mut PhysicsWorld,
    body: BodyId,
    transform: &mut ActorTransform,
    state: &mut ControllerState,
    profile: &ResolvedProfile,
    input: &ControllerInput,
    water: &WaterSample,
    delta: SimDuration,
    context: &mut StepContext<'_>,
) -> Result<(), WorldError> {
    let legacy = context.legacy;
    let pose = world.body_pose(body).ok_or(WorldError::UnknownBody(body))?;
    let dt = delta.as_secs_f32();
    let moved = !input.drive.locomotion;
    let stick = if !moved && input.stick.is_finite() { input.stick } else { Vec2::ZERO };
    let feet = pose.position.y - profile.feet_to_center().y;
    state.mode = GroundMode::Airborne;
    let drive = sanitized(&input.drive);
    let (velocity, travel) = swim::motion(state, profile, water, stick, feet, dt);
    state.velocity = velocity;
    // Earlier recordings applied the final velocity throughout even an accelerating step.
    let mut motion = if legacy { velocity * dt } else { travel };
    if moved {
        let table = drive.root_motion;
        state.velocity = Vec3::new(0.0, state.velocity.y, 0.0);
        motion = Vec3::new(table.x, motion.y, table.z);
    }
    let (center, rotation) = (pose.position, pose.rotation);
    let mut tick = Tick { world, body, profile, legacy, world_pace: context.world_pace, center, rotation };
    let met = tick.slide(state, motion, false)?;
    context.props = props_met(state, &met, motion / dt, Vec3::ZERO, Vec3::ZERO);
    // A push into a slope is turned up it, no faster than the tick rises: near the line, that leaves the whole
    // tick pressed into the bank. The water lifts her past it all the same.
    let short = motion.y - (tick.center.y - pose.position.y);
    if motion.y > 0.0 && short > SETTLE && !legacy {
        tick.slide(state, Vec3::Y * short, false)?;
    }
    let facing = if legacy { None } else { drive.face };
    turn(transform, profile, facing, Vec3::new(stick.x, 0.0, stick.y), dt);
    let rotation = det::quat_from_rotation_y(transform.yaw);
    if rotation != tick.rotation {
        tick.rotation = rotation;
        tick.place(tick.center)?;
    }
    transform.position = tick.center - profile.feet_to_center();
    Ok(())
}

fn turn(transform: &mut ActorTransform, profile: &ResolvedProfile, face: Option<f32>, want: Vec3, dt: f32) {
    if let Some(target) = face.or_else(|| (want != Vec3::ZERO).then(|| det::yaw_of_direction(want))) {
        transform.yaw = det::turn_towards(transform.yaw, target, profile.turn_rate() * dt);
    }
}

/// A drive with anything that can't be applied made safe: the world refuses non-finite motion, and
/// one bad table mustn't stop a whole step.
fn sanitized(drive: &ControllerDrive) -> ControllerDrive {
    let root_motion = if drive.root_motion.is_finite() { drive.root_motion } else { Vec3::ZERO };
    let face = drive.face.filter(|face| face.is_finite());
    ControllerDrive { root_motion, face, ..*drive }
}

/// A supported press can load the soles. Turning away releases a pending press, while a move
/// taking the stick cancels it. Coyote and move-authored jumps still use the ordinary path.
fn release_jump(
    state: &mut ControllerState,
    request: bool,
    just_landed: bool,
    drive: ControllerDrive,
    want: Vec3,
    delta: SimDuration,
) -> bool {
    let Some(remaining) = &mut state.jump_preparation else { return request };
    if !drive.locomotion
        || !drive.gravity
        || drive.mode != MovementMode::Free
        || drive.root_motion != Vec3::ZERO
    {
        *remaining = SimDuration::ZERO;
        state.jump_preparation_moving = false;
        return request;
    }
    let velocity = flat(state.velocity);
    let speed = velocity.length();
    let aligned = speed >= MOVING_JUMP_MIN_SPEED
        && velocity.dot(want) >= MOVING_JUMP_MIN_ALIGNMENT * speed * want.length()
        && want != Vec3::ZERO;
    if *remaining != SimDuration::ZERO {
        let follows_plant = if state.jump_preparation_moving { aligned } else { want == Vec3::ZERO };
        *remaining = if follows_plant && state.mode == GroundMode::Grounded && !drive.jump {
            *remaining - delta
        } else {
            SimDuration::ZERO
        };
        if *remaining == SimDuration::ZERO {
            state.jump_preparation_moving = false;
            return true;
        }
        return false;
    }
    if !request || drive.jump || just_landed || state.mode != GroundMode::Grounded {
        return request;
    }
    if speed <= STANDING_JUMP_MAX_SPEED && want == Vec3::ZERO {
        *remaining = if state.jump_rebound > SimDuration::ZERO {
            REBOUND_JUMP_PREPARATION
        } else {
            STANDING_JUMP_PREPARATION
        };
        return false;
    }
    if aligned {
        *remaining = MOVING_JUMP_PREPARATION;
        state.jump_preparation_moving = true;
        return false;
    }
    true
}

/// Whether a press jumps from where it is: from the ground, off a ledge just left, out of a wedge, and from
/// the one slide gentle enough to walk, on another character's top ([`slide_velocity`]), where a stick has it
/// walking and a press can't wait for it to stop. Where none of these holds, [`Tick::rests`] can still find it
/// at rest, and what looks like a wedge is none where only the stick holds it ([`Tick::held_up`]).
fn can_jump(state: &ControllerState, profile: &ResolvedProfile) -> bool {
    match state.mode {
        GroundMode::Grounded => true,
        GroundMode::Airborne => state.coyote > SimDuration::ZERO,
        GroundMode::Sliding => {
            state.velocity.length() < WEDGED_SPEED || profile.walkable(state.ground_normal)
        }
    }
}

fn ground_velocity(
    state: &mut ControllerState,
    profile: &ResolvedProfile,
    want: Vec3,
    locomotion: bool,
    dt: f32,
) {
    if !locomotion {
        return;
    }
    let p = profile.authored();
    let velocity = flat(state.velocity);
    let rate = if velocity.dot(want) < 0.0 {
        p.acceleration.max(p.deceleration)
    } else if want.length_squared() < velocity.length_squared() {
        p.deceleration
    } else {
        p.acceleration
    };
    state.velocity = move_towards(velocity, want, rate * dt);
}

fn air_velocity(state: &mut ControllerState, profile: &ResolvedProfile, want: Vec3, gravity: bool, dt: f32) {
    let p = profile.authored();
    let mut planar = flat(state.velocity);
    if want != Vec3::ZERO {
        planar = move_towards(planar, want, p.air_acceleration * dt);
    }
    let fall = if gravity { (state.velocity.y - p.gravity * dt).max(-p.max_fall_speed) } else { 0.0 };
    state.velocity = Vec3::new(planar.x, fall, planar.z);
}

/// Gravity along the slope, and the stick steering across it: never up it, or a strong enough stick
/// would climb what's too steep to stand on.
///
/// The one slide gentle enough to stand on is on top of another character, which is never ground. There
/// nothing is too steep, and gravity has next to no downhill to go by, and at the very top none at all,
/// so the stick walks it off whichever way it points. Left alone dead center, it stays until a jump or
/// the one under it moves.
fn slide_velocity(
    state: &mut ControllerState,
    profile: &ResolvedProfile,
    want: Vec3,
    gravity: bool,
    dt: f32,
    legacy: bool,
) {
    let p = profile.authored();
    let normal = state.ground_normal;
    let mut velocity = state.velocity;
    if gravity {
        velocity.y -= p.gravity * dt;
    }
    let walks = want != Vec3::ZERO && profile.walkable(normal);
    if walks {
        let planar = move_towards(flat(velocity), want, p.acceleration * dt);
        velocity = Vec3::new(planar.x, velocity.y, planar.z);
    } else if let Some(downhill) = horizontal(normal) {
        let across = Vec3::new(-downhill.z, 0.0, downhill.x);
        let now = velocity.dot(across);
        let next = move_towards_scalar(now, want.dot(across), p.air_acceleration * dt);
        velocity += across * (next - now);
    }
    velocity -= normal * velocity.dot(normal).min(0.0);
    // A run onto a face too steep to stand on goes into it, and turned along it would throw the runner up
    // it, as it still does in recordings on the old timing.
    if !walks && !legacy {
        velocity = no_lift(velocity, state.velocity, RISING);
    }
    state.velocity = velocity.clamp_length_max(p.max_slide_speed);
}

/// Every movement, including a climb or a corrective lift, uses the same sweep
/// rule for the duration of the replay. The controller chooses its own slides.
pub(super) fn sweep(
    world: &mut PhysicsWorld,
    body: BodyId,
    motion: Vec3,
    profile: &ResolvedProfile,
    legacy: bool,
) -> Result<MoveOutcome, WorldError> {
    let options = MoveOptions { skin: profile.authored().skin, max_sweeps: 1 };
    if legacy {
        world.move_and_collide_legacy(body, motion, &options)
    } else {
        world.move_and_collide(body, motion, &options)
    }
}

/// What a move said of the props: `aimed` was its velocity before it met anything, `want` the stick's, and `root` a
/// move's own.
fn props_met(state: &ControllerState, met: &Planes, aimed: Vec3, want: Vec3, root: Vec3) -> PropsMet {
    // A runner stopped by a crate has only what one tick adds to its velocity, and still means to run.
    let means = if state.mode == GroundMode::Grounded && want != Vec3::ZERO { want } else { flat(aimed) };
    let mut left = aimed + root;
    let mut planes = Planes::default();
    for &normal in &met.normals[..met.len] {
        left = planes.clip(left, normal);
    }
    if state.mode == GroundMode::Grounded {
        let level = flat(left);
        left = along_ground(level, level.length(), state.ground_normal);
    }
    PropsMet { met: met.props, wanted: means + flat(root), left }
}

struct Tick<'a> {
    legacy: bool,
    /// See [`StepContext::world_pace`].
    world_pace: f32,
    world: &'a mut PhysicsWorld,
    body: BodyId,
    profile: &'a ResolvedProfile,
    center: Vec3,
    rotation: Quat,
}

impl Tick<'_> {
    fn place(&mut self, center: Vec3) -> Result<(), WorldError> {
        self.center = center;
        self.world.set_body_pose(self.body, Pose::new(center, self.rotation))
    }

    /// Moves by `motion`, turning along what it meets.
    ///
    /// Each move makes one sweep rather than leaving the sliding to `move_and_collide`, whose slide
    /// would carry a character up any slope it meets. A move with no motion still resolves any
    /// overlap (a spawn inside a wall), so only a character standing on the ground skips it.
    ///
    /// A walker stopped by a heavy prop that gives way keeps the prop's own velocity, and walks behind it.
    ///
    /// Returns the surfaces it met, after the ground it walked on.
    fn slide(
        &mut self,
        state: &mut ControllerState,
        mut motion: Vec3,
        may_step: bool,
    ) -> Result<Planes, WorldError> {
        let walking = state.mode == GroundMode::Grounded;
        let mut planes = Planes::default();
        if walking && motion.length_squared() < MIN_MOTION * MIN_MOTION {
            return Ok(planes);
        }
        if walking {
            planes.push(state.ground_normal);
        }
        // A walker's velocity is horizontal, so its surfaces don't include the ground.
        let mut velocity_planes = Planes::default();
        let mut stepped = false;
        let aimed = state.velocity;
        let mut props = [None; MAX_SLIDES];

        for _ in 0..MAX_SLIDES {
            let outcome = sweep(self.world, self.body, motion, self.profile, self.legacy)?;
            self.center = outcome.position;
            state.events.pushed_out |= outcome.started_overlapping();
            let Some(hit) = outcome.hits().first().copied() else { break };
            motion = outcome.remaining;

            if !walking {
                // What it meets never lifts someone in the air: turned along a curb's edge or a steep
                // face, the speed going across would otherwise go up, and throw them higher than a jump
                // reaches (M3 B4). It can still stop a rise, or a fall.
                state.velocity =
                    no_lift(velocity_planes.clip(state.velocity, hit.normal), state.velocity, RISING);
                motion = no_lift(planes.clip(motion, hit.normal), motion, SETTLE);
                if !self.profile.walkable(hit.normal) {
                    note_prop(&mut props, &hit);
                }
            } else if is_solid(hit.target) && self.profile.walkable(hit.normal) {
                state.ground_normal = hit.normal;
                planes = Planes::default();
                planes.push(hit.normal);
                motion = along_ground(flat(motion), motion.length(), hit.normal);
            } else if may_step && !stepped && self.step_up(state, &hit, motion)? {
                stepped = true;
                planes = Planes::default();
                planes.push(state.ground_normal);
                motion = along_ground(flat(motion), motion.length(), state.ground_normal);
            } else {
                // A steep slope stops a walker as a wall would, or the slide would carry it up.
                let wall = horizontal(hit.normal).unwrap_or(hit.normal);
                state.velocity = flat(velocity_planes.clip(state.velocity, wall));
                motion = planes.clip(motion, if hit.normal.y > 0.0 { wall } else { hit.normal });
                note_prop(&mut props, &hit);
            }
            if motion.length_squared() < MIN_MOTION * MIN_MOTION {
                break;
            }
        }
        if walking && let Some(met) = props[0] {
            state.velocity += self.follows(&met, aimed);
        }
        planes.props = props;
        Ok(planes)
    }

    /// The part of `aimed` that goes into a prop and that the prop gives way to. For a turned crate pushed along a wall that's
    /// along the crate's normal, while the runner goes along the wall.
    fn follows(&self, met: &Met, aimed: Vec3) -> Vec3 {
        let Some(prop) = self.world.rigid_body(met.prop) else { return Vec3::ZERO };
        let into = -met.normal;
        let gives = gives(prop, met.point).dot(into) * self.world_pace;
        flat(into * gives.min(aimed.dot(into)).max(0.0))
    }

    /// Tries to take the step in front of a walker: room overhead, room over the step, then ground to
    /// stand on that's no higher than a step. All of it is casts, so a failure moves nothing.
    ///
    /// It lifts the capsule to the top so the tick's motion can carry it on, and [`Self::settle`] then
    /// lowers it onto whatever its round foot meets, which is the step's edge until its axis is over
    /// the step. So a step reads as a short steep ramp over the edge, a few ticks at a run, rather than a
    /// pop, and a character that stops partway stands on the edge, in reach of the floor it came from.
    fn step_up(
        &mut self,
        state: &mut ControllerState,
        hit: &MoveHit,
        motion: Vec3,
    ) -> Result<bool, WorldError> {
        let p = self.profile.authored();
        if !is_solid(hit.target) {
            return Ok(false);
        }
        let Some(into) = horizontal(-hit.normal) else { return Ok(false) };
        if motion.dot(into) <= 0.0 {
            return Ok(false);
        }
        let want = p.step_height + 2.0 * p.skin;
        let rise = match self.world.cast_body(self.body, Vec3::ZERO, Vec3::Y, want)? {
            Some(ceiling) => ceiling.distance - p.skin,
            None => want,
        };
        if rise <= 0.0 {
            return Ok(false);
        }
        let lift = Vec3::Y * rise;
        // Just far enough to stand over what it hit: any further might find the next step's edge.
        let reach = (hit.point - self.center).dot(into).max(0.0) + STEP_MARGIN;
        let across = match self.world.cast_body(self.body, lift, into, reach)? {
            Some(ahead) => ahead.distance - p.skin,
            None => reach,
        };
        if across <= p.skin {
            return Ok(false);
        }
        let over = lift + into * across;
        let Some(top) = self.world.cast_body(self.body, over, Vec3::NEG_Y, rise + 2.0 * p.skin)? else {
            return Ok(false);
        };
        if !is_solid(top.target) || top.started_overlapping {
            return Ok(false);
        }
        // What the axis stands over, which isn't always what the capsule touches first: a stair's
        // tread can be narrower than the capsule, so its round foot meets the next stair's edge.
        let foot = self.center + over - Vec3::Y * self.profile.half_height();
        let ground = self.world.cast_ray(foot, Vec3::NEG_Y, p.radius + rise + 2.0 * p.skin, &ground_filter());
        let Some(ground) = ground.filter(|ground| self.profile.walkable(ground.normal)) else {
            return Ok(false);
        };
        let surface = foot.y - ground.distance;
        let feet = self.center.y - self.profile.feet_to_center().y;
        let up = rise - top.distance + p.skin / top.normal.y.max(MIN_UPWARD);
        // Where the feet would rest on that surface by itself: on a slope, over it by the round foot.
        let reach = p.radius + p.skin;
        let rests_at = surface + reach / ground.normal.y - reach;
        if up <= SETTLE || surface - feet > p.step_height || feet + up - rests_at > STEP_PERCH {
            return Ok(false);
        }
        self.place(self.center + Vec3::Y * up)?;
        state.ground_normal = ground.normal;
        state.events.stepped_up = true;
        state.events.height_pop += up;
        Ok(true)
    }

    /// The walkable surface the round foot rests against, wherever on the foot that is.
    fn touching(&self) -> Result<Option<Vec3>, WorldError> {
        let reach = TOUCHING_SKINS * self.profile.authored().skin;
        let hit = self.world.cast_body(self.body, Vec3::ZERO, Vec3::NEG_Y, reach)?;
        Ok(hit.filter(|hit| is_solid(hit.target) && self.profile.walkable(hit.normal)).map(|hit| hit.normal))
    }

    /// What's under the feet now, within `snap` of where they'd rest, plus what `travelled` metres
    /// would have dropped on ground as steep as what it finds: so a run over the top of a slope keeps
    /// to it, and flat ground far below is still a fall, however fast.
    ///
    /// A capsule's contact normal tilts as its round foot goes over an edge, so a ledge's edge reads
    /// like a slope. A contact near the axis is good either way. Past that, a ray down the axis tells
    /// a slope (it finds the same surface) from an edge (it finds nothing, or a floor further down),
    /// and flat ground and gentle slopes never pay for the ray.
    fn footing(&self, snap: f32, travelled: f32) -> Result<Footing, WorldError> {
        let p = self.profile.authored();
        let reach = |normal: Vec3| {
            let slope = flat(normal).length() / normal.y.max(MIN_UPWARD);
            snap + travelled * slope + TOUCHING_SKINS * p.skin
        };
        let cast = snap + travelled * self.profile.walkable_tan() + TOUCHING_SKINS * p.skin;
        let Some(hit) = self.world.cast_body(self.body, Vec3::ZERO, Vec3::NEG_Y, cast)? else {
            return Ok(Footing::Nothing);
        };
        if !is_solid(hit.target) {
            return Ok(Footing::Steep { normal: hit.normal });
        }
        let drop = hit.distance - p.skin / hit.normal.y.max(MIN_UPWARD);
        let off_axis = flat(hit.point - self.center).length();
        if self.profile.walkable(hit.normal) && off_axis <= p.stance_radius {
            return Ok(if hit.distance <= reach(hit.normal) {
                Footing::Ground { normal: hit.normal, drop }
            } else {
                Footing::Nothing
            });
        }
        let foot = self.center - Vec3::Y * self.profile.half_height();
        let floor_reach = (p.radius + cast) / self.profile.walkable_cos();
        let steep_reach = (p.radius + 2.0 * p.skin) / hit.normal.y.max(MIN_UPWARD);
        let ray = self.world.cast_ray(foot, Vec3::NEG_Y, floor_reach.max(steep_reach), &ground_filter());
        Ok(match ray {
            Some(ray) if self.profile.walkable(ray.normal) => {
                if ray.distance <= (p.radius + reach(ray.normal)) / ray.normal.y {
                    // Keep the round foot's skin over a step lip, even while its normal is
                    // steep. A side graze asking to lift us beyond a step's perch
                    // allowance cannot set the resting height. Use the supporting plane.
                    let drop = if self.profile.walkable(hit.normal) || drop >= -STEP_PERCH {
                        drop
                    } else {
                        let supported = ray.distance - (p.radius + p.skin) / ray.normal.y;
                        supported.min(0.0)
                    };
                    Footing::Ground { normal: ray.normal, drop }
                } else {
                    Footing::Nothing
                }
            }
            Some(ray) if ray.normal.y > 0.0 => Footing::Steep { normal: ray.normal },
            _ => Footing::Nothing,
        })
    }

    /// Decides the mode from what's under the feet, and lowers them onto the ground.
    fn settle(
        &mut self,
        state: &mut ControllerState,
        drive: &ControllerDrive,
        start: Vec3,
        fall_speed: f32,
    ) -> Result<(), WorldError> {
        let p = self.profile.authored();
        if state.mode == GroundMode::Grounded {
            state.velocity.y = 0.0;
            let travelled = flat(self.center - start).length();
            let (snap, followed) = if drive.gravity { (p.ground_snap, travelled) } else { (0.0, 0.0) };
            match self.footing(snap, followed)? {
                Footing::Ground { normal, drop } => {
                    state.ground_normal = normal;
                    self.rest(state, drop)?;
                }
                Footing::Steep { .. } | Footing::Nothing
                    if drive.mode == MovementMode::Combat && drive.gravity && travelled > 0.0 =>
                {
                    // A strike stays on the ledge it started on, rather than leaving it mid-swing. A flight's
                    // table owns the height, so a vault leaves the obstacle it crossed the top of (M6 A15).
                    self.place(start)?;
                    state.velocity = Vec3::ZERO;
                    state.events.ledge_held = true;
                }
                Footing::Steep { normal } => {
                    state.mode = GroundMode::Sliding;
                    state.ground_normal = normal;
                    state.events.left_ground = true;
                }
                Footing::Nothing => {
                    state.mode = GroundMode::Airborne;
                    state.coyote = SimDuration::from_ticks(u64::from(p.coyote_ticks));
                    state.events.left_ground = true;
                }
            }
            return Ok(());
        }
        if state.velocity.y > RISING || drive.root_motion.y > 0.0 {
            state.mode = GroundMode::Airborne;
            return Ok(());
        }
        match self.footing(0.0, 0.0)? {
            Footing::Ground { normal, drop } => {
                state.mode = GroundMode::Grounded;
                state.ground_normal = normal;
                state.velocity.y = 0.0;
                state.coyote = SimDuration::ZERO;
                state.events.landed = true;
                state.events.landing_speed = fall_speed;
                self.rest(state, drop)?;
            }
            Footing::Steep { normal } => {
                state.mode = GroundMode::Sliding;
                state.ground_normal = normal;
                if drive.gravity
                    && !self.legacy
                    && !self.profile.walkable(normal)
                    && self.center.distance(start) < SETTLE
                    && state.velocity.length() >= WEDGED_SPEED
                    && self.wedged(state)?
                {
                    // Speed that moves it nowhere is no slide: kept, it would refuse a wedge's jump.
                    state.velocity = Vec3::ZERO;
                }
            }
            Footing::Nothing
                if drive.gravity
                    && !self.legacy
                    && start.y - self.center.y < SETTLE
                    && self.wedged(state)? =>
            {
                // Nothing here is ground, and nothing lets it fall: level, as on another character's
                // top, so that the stick moves it where there's room and a press always jumps out.
                state.mode = GroundMode::Sliding;
                state.ground_normal = Vec3::Y;
                state.velocity = Vec3::ZERO;
            }
            Footing::Nothing => state.mode = GroundMode::Airborne,
        }
        Ok(())
    }

    /// Whether what a fall from here meets holds it up on all sides, as the rim of a hole narrower than
    /// the capsule does. Swept with the skin, which catches on a rim the bare capsule would pass.
    fn wedged(&mut self, state: &ControllerState) -> Result<bool, WorldError> {
        let center = self.center;
        let mut falling = ControllerState { mode: GroundMode::Airborne, velocity: Vec3::NEG_Y, ..*state };
        let met = self.slide(&mut falling, Vec3::NEG_Y * self.profile.authored().skin, false)?;
        self.place(center)?;
        Ok(met.way_down().is_none())
    }

    /// Whether a slide or a fall is at rest though its speed or its mode says otherwise: with the stick let go,
    /// a tick from here takes it nowhere, and it would stay for good. In a pit, sliding down the face under its
    /// middle can press it into the crease of two others, short of where all three would hold it, with speed a
    /// tick adds nothing to. In the air, what it meets can leave no way down where a fall from a hair above
    /// finds one ([`Self::wedged`]). Only a press asks, and nothing is moved. While a stick is held this is
    /// never rest, since a stick can hold it still on faces it would slide down, and jumping from there would
    /// climb them.
    fn rests(
        &mut self,
        state: &ControllerState,
        drive: &ControllerDrive,
        want: Vec3,
        dt: f32,
    ) -> Result<bool, WorldError> {
        let let_go = drive.locomotion && want == Vec3::ZERO && drive.root_motion == Vec3::ZERO;
        let airborne = state.mode == GroundMode::Airborne && state.traversal != TraversalMode::Gliding;
        if self.legacy || !let_go || !(airborne || state.mode == GroundMode::Sliding) {
            return Ok(false);
        }
        let start = self.center;
        let mut next = *state;
        if airborne {
            air_velocity(&mut next, self.profile, want, drive.gravity, dt);
        } else {
            slide_velocity(&mut next, self.profile, want, drive.gravity, dt, self.legacy);
        }
        let motion = (state.velocity + next.velocity) * (0.5 * dt);
        let met = self.slide(&mut next, motion, false)?;
        let moved = self.center.distance(start);
        self.place(start)?;
        let held = if airborne {
            // On ground it's about to land, as a spawn's first tick does: that comes first.
            met.way_down().is_none() && !matches!(self.footing(0.0, 0.0)?, Footing::Ground { .. })
        } else {
            next.velocity.distance(state.velocity) <= STILL_SHARE * self.profile.authored().gravity * dt
        };
        Ok(held && moved <= STILL_SPEED * dt)
    }

    /// Whether only the stick keeps a slide from going on down: with it let go for [`LET_GO_TICKS`], it would be
    /// sliding faster than [`CREEP_SPEED`], and not down on the ground yet. A press doesn't jump then, or pressing
    /// again and again would climb a corner of two faces too steep to stand on. Whoever is wedged stays so with the
    /// stick let go, and a press jumps. Down a crease that rises gently the slide can take seconds first: the stick
    /// pulled out of it is quicker. Only a press asks, and nothing is moved.
    fn held_up(&mut self, state: &ControllerState, dt: f32) -> Result<bool, WorldError> {
        let steep = state.mode == GroundMode::Sliding && !self.profile.walkable(state.ground_normal);
        if self.legacy || !steep {
            return Ok(false);
        }
        let (start, drive) = (self.center, ControllerDrive::default());
        let mut next = *state;
        let mut halfway = start;
        for tick in 0..LET_GO_TICKS {
            if tick == LET_GO_TICKS / 2 {
                halfway = self.center;
            }
            let (from, before) = (self.center, next.velocity);
            if next.mode == GroundMode::Sliding {
                slide_velocity(&mut next, self.profile, Vec3::ZERO, drive.gravity, dt, self.legacy);
            } else {
                air_velocity(&mut next, self.profile, Vec3::ZERO, drive.gravity, dt);
            }
            let motion = (before + next.velocity) * (0.5 * dt);
            self.slide(&mut next, motion, false)?;
            self.settle(&mut next, &drive, from, 0.0)?;
            if next.mode == GroundMode::Grounded {
                break;
            }
        }
        // Over the second half, so neither the speed it had nor rounding far from the origin reads as a slide.
        let moved = self.center.distance(halfway);
        self.place(start)?;
        let creep = CREEP_SPEED * 0.5 * f32::from(LET_GO_TICKS) * dt;
        Ok(next.mode != GroundMode::Grounded && moved > creep)
    }

    /// Moves the feet by `drop` onto the ground. Down has been cast, so it's clear. Up happens when a
    /// shallow approach left less than the skin, which a sweep doesn't hold, and it stops for a
    /// ceiling. Within [`SETTLE`] nothing moves.
    fn rest(&mut self, state: &mut ControllerState, drop: f32) -> Result<(), WorldError> {
        if drop > SETTLE {
            self.place(self.center - Vec3::Y * drop)?;
            state.events.height_pop -= drop;
        } else if drop < -SETTLE {
            let raised = sweep(self.world, self.body, Vec3::Y * -drop, self.profile, self.legacy)?;
            self.center = raised.position;
            state.events.height_pop += raised.moved.y;
        }
        Ok(())
    }
}

enum Footing {
    /// Nothing to stand on in reach.
    Nothing,
    /// Too steep to stand on, or another character.
    Steep { normal: Vec3 },
    /// Ground: its surface's normal, and how far down the feet rest on it.
    Ground { normal: Vec3, drop: f32 },
}

/// The surfaces a tick has slid along, so that sliding along one can't run back into another.
#[derive(Default)]
struct Planes {
    normals: [Vec3; MAX_SLIDES + 1],
    len: usize,
    /// The heavy props among them, each once.
    props: [Option<Met>; MAX_SLIDES],
}

impl Planes {
    /// How far into a plane counts as rounding, in metres.
    const INTO: f32 = -1e-7;
    /// A way down less steep than this is level, and one this little into a surface isn't blocked by it, as
    /// a sweep passes what it only grazes (about 0.06°).
    const LEVEL: f32 = 1e-3;
    /// A surface facing up less than this is a wall, but for rounding: nothing rests on it.
    const UPRIGHT: f32 = 1e-5;

    fn push(&mut self, normal: Vec3) {
        if self.len < self.normals.len() {
            self.normals[self.len] = normal;
            self.len += 1;
        }
    }

    /// The steepest way down these surfaces leave open, and whether it's along just one of them rather
    /// than straight down or down the crease of two. None if they hold up whatever rests on them.
    fn way_down(&self) -> Option<(Vec3, bool)> {
        let planes = &self.normals[..self.len];
        let mut steepest: Option<(Vec3, bool)> = None;
        let mut consider = |way: Vec3, along_one: bool| {
            let way = way.normalize_or_zero();
            let open = way.y < -Self::LEVEL && planes.iter().all(|plane| way.dot(*plane) > -Self::LEVEL);
            if open && steepest.is_none_or(|(other, _)| way.y < other.y) {
                steepest = Some((way, along_one));
            }
        };
        consider(Vec3::NEG_Y, false);
        for (at, plane) in planes.iter().enumerate() {
            consider(*plane * plane.y - Vec3::Y, true);
            for other in &planes[..at] {
                let crease = plane.cross(*other);
                consider(if crease.y > 0.0 { -crease } else { crease }, false);
            }
        }
        steepest
    }

    /// `before` and `aimed`, a tick's velocities before it met these surfaces, without the push that
    /// holds its fall up on them, if one does. The push is what the tick added between the two: the speed it
    /// came with isn't one while it still gets it somewhere, since a few ticks spend it. `moved` is how far
    /// the tick got, in `dt` seconds.
    fn unheld(&self, before: Vec3, aimed: Vec3, moved: Vec3, dt: f32) -> Option<(Vec3, Vec3)> {
        if aimed.y >= 0.0 || moved.y <= -SETTLE {
            return None;
        }
        let (down, along_one) = self.way_down()?;
        if self.normals[..self.len].iter().all(|normal| normal.y < Self::UPRIGHT) {
            // Nothing here holds a fall up. At the top of a jump it has only yet to begin.
            return None;
        }
        if along_one {
            // Enough of a push to leave no more than rounding of the fall down the surface.
            let into = horizontal(-down)?;
            let push = aimed.dot(into) - before.dot(into).max(0.0);
            let fall = before.y - aimed.y;
            let held = push > 0.0 && RISING - push * down.dot(into) > -down.y * fall;
            return (held && moved.dot(into) < SETTLE).then(|| {
                let before = before - into * before.dot(into).max(0.0);
                (before, aimed - into * (aimed.dot(into) - before.dot(into)).max(0.0))
            });
        }
        // Between surfaces any push turns off one into another, so none of it is left once it's more than
        // what the tick came with, or the tick got nowhere, which spends nothing.
        let spends = moved.length() > STILL_SPEED * dt;
        if spends && flat(aimed - before).length_squared() <= flat(before).length_squared() {
            return None;
        }
        let kept = horizontal(down).map_or(Vec3::ZERO, |out| out * before.dot(out).max(0.0));
        Some((kept.with_y(before.y), kept.with_y(aimed.y)))
    }

    /// What's left of `motion` after meeting a surface facing `normal`: along it, or in the crease
    /// with an earlier surface if that would run back into one, or nothing if the crease does too.
    /// This is what keeps a corner from jittering.
    fn clip(&mut self, motion: Vec3, normal: Vec3) -> Vec3 {
        let along = motion - normal * motion.dot(normal).min(0.0);
        let earlier = self.normals;
        let earlier = &earlier[..self.len];
        self.push(normal);
        let Some(blocking) = earlier.iter().find(|plane| along.dot(**plane) < Self::INTO) else {
            return along;
        };
        let Some(crease) = blocking.cross(normal).try_normalize() else { return Vec3::ZERO };
        let creased = crease * along.dot(crease);
        if earlier.iter().any(|plane| creased.dot(*plane) < Self::INTO) {
            return Vec3::ZERO;
        }
        creased
    }
}

/// `turned`, rising no faster than `before` did, or not at all if `before` wasn't rising. Within
/// `rounding` of that it's left alone, as what a floor's normal a hair off vertical leaves, not a lift.
fn no_lift(turned: Vec3, before: Vec3, rounding: f32) -> Vec3 {
    let most = before.y.max(0.0);
    if turned.y > most + rounding { Vec3::new(turned.x, most, turned.z) } else { turned }
}

/// What a character may stand on, of what stops it: scenery and heavy props. Not another character.
fn is_solid(target: HitTarget) -> bool {
    matches!(target, HitTarget::Static(_)) || prop_of(target).is_some()
}

/// Notes a heavy prop a move ran into the side of, once.
fn note_prop(props: &mut [Option<Met>; MAX_SLIDES], hit: &MoveHit) {
    let (Some(prop), Some(normal)) = (prop_of(hit.target), horizontal(hit.normal)) else { return };
    if let Some(place) = props.iter_mut().find(|met| met.is_none_or(|met| met.prop == prop)) {
        place.get_or_insert(Met { prop, point: hit.point, normal });
    }
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Horizontal motion laid onto ground facing `normal`, keeping its heading and making its length
/// `length`, so authored speeds are speeds over the ground, uphill or down.
fn along_ground(motion: Vec3, length: f32, normal: Vec3) -> Vec3 {
    let on_plane = Vec3::new(motion.x, -(normal.x * motion.x + normal.z * motion.z) / normal.y, motion.z);
    let plane_length = on_plane.length();
    if plane_length > 0.0 { on_plane * (length / plane_length) } else { Vec3::ZERO }
}

fn move_towards(from: Vec3, to: Vec3, max_step: f32) -> Vec3 {
    let between = to - from;
    let distance = between.length();
    if distance <= max_step { to } else { from + between * (max_step / distance) }
}

fn move_towards_scalar(from: f32, to: f32, max_step: f32) -> f32 {
    from + (to - from).clamp(-max_step, max_step)
}

#[cfg(test)]
mod tests {
    use sapphire_physics::{ColliderId, Shape, StaticCollider, StaticShape};

    use super::super::ControllerProfile;
    use super::*;

    #[test]
    fn a_slide_keeps_what_runs_along_the_surface() {
        let mut planes = Planes::default();
        assert_eq!(planes.clip(Vec3::new(3.0, 0.0, -4.0), Vec3::Z), Vec3::new(3.0, 0.0, 0.0));
    }

    /// A square hole a little narrower than the capsule, with nothing under it, holds a character in the air. A
    /// press jumps from there, but not in a recording on the old timing, where it didn't.
    #[test]
    fn a_recording_on_the_old_timing_keeps_its_refused_jump() {
        let edge = |(id, way): (u32, Vec3)| StaticCollider {
            id: ColliderId(id),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(2.0, 0.5, 2.0) }),
            pose: Pose::at(way * 2.25 - Vec3::Y * 0.5),
            memberships: Group::World.mask(),
        };
        let hole = [(1, Vec3::X), (2, Vec3::NEG_X), (3, Vec3::Z), (4, Vec3::NEG_Z)].map(edge);
        let profile = ResolvedProfile::new(&ControllerProfile::default()).unwrap();
        let (body, feet) = (BodyId(1), Vec3::Y * 0.5);
        for (legacy, jumps) in [(true, false), (false, true)] {
            let mut world = PhysicsWorld::new(hole.to_vec(), 1).unwrap();
            world.add_body(profile.body(body, feet, 0.0)).unwrap();
            let mut transform = ActorTransform { position: feet, yaw: 0.0 };
            let mut state = ControllerState::default();
            let mut context = StepContext { legacy, ..StepContext::default() };
            for jump in [false; 120].into_iter().chain([true]) {
                let input = ControllerInput { jump, ..ControllerInput::default() };
                let tick = SimDuration::from_ticks(1);
                let stepped = step_counting(
                    &mut world,
                    body,
                    &mut transform,
                    &mut state,
                    &profile,
                    &input,
                    tick,
                    &mut context,
                );
                stepped.unwrap();
            }
            assert_eq!(
                state.events.jumped, jumps,
                "legacy {legacy}: {:?} at {}",
                state.mode, transform.position
            );
        }
    }

    /// Into a corner of walls facing +x and +z: along the first would run back into the second, so
    /// only their crease is left, which is straight up, and nothing here moves along it.
    #[test]
    fn a_corner_stops_a_slide() {
        let mut planes = Planes::default();
        let along = planes.clip(Vec3::new(-1.0, 0.0, -2.0), Vec3::Z);
        assert_eq!(along, Vec3::new(-1.0, 0.0, 0.0));
        assert_eq!(planes.clip(along, Vec3::X), Vec3::ZERO);
    }

    #[test]
    fn opposite_walls_stop_a_slide_that_runs_back() {
        let mut planes = Planes::default();
        planes.push(Vec3::NEG_X);
        assert_eq!(planes.clip(Vec3::new(1.0, 0.0, 0.0), Vec3::X), Vec3::ZERO);
    }

    /// On a floor, between two walls that meet: a slide along the first runs into the second.
    #[test]
    fn the_floor_and_two_walls_stop_a_slide() {
        let mut planes = Planes::default();
        planes.push(Vec3::Y);
        let along = planes.clip(Vec3::new(1.0, 0.0, 1.0), Vec3::NEG_X);
        assert_eq!(along, Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(planes.clip(along, Vec3::NEG_Z), Vec3::ZERO);
    }

    #[test]
    fn ground_motion_keeps_its_length_and_heading() {
        // 30° up along +x: the normal leans back along -x, and a metre over the ground rises by the
        // slope's sine and covers its cosine.
        let (sin, cos) = det::sin_cos(30.0_f32.to_radians());
        let on_slope = along_ground(Vec3::X, 1.0, Vec3::new(-sin, cos, 0.0));
        assert!((on_slope - Vec3::new(cos, sin, 0.0)).length() < 1e-6, "{on_slope}");
    }

    /// A run at 6 m/s that has just reached a face of 60 degrees, straight into it.
    #[test]
    fn a_run_onto_a_steep_face_isnt_thrown_up_it() {
        let profile = ResolvedProfile::new(&ControllerProfile::default()).unwrap();
        let (sin, cos) = det::sin_cos(60.0_f32.to_radians());
        let mut state = ControllerState {
            mode: GroundMode::Sliding,
            velocity: Vec3::X * 6.0,
            ground_normal: Vec3::new(-sin, cos, 0.0),
            ..ControllerState::default()
        };
        slide_velocity(&mut state, &profile, Vec3::X * 6.0, true, 1.0 / 60.0, false);
        assert!(state.velocity.y <= RISING, "{}", state.velocity);
    }

    #[test]
    fn moving_towards_lands_exactly_on_the_target() {
        assert_eq!(move_towards(Vec3::ZERO, Vec3::X, 0.25), Vec3::new(0.25, 0.0, 0.0));
        assert_eq!(move_towards(Vec3::new(0.9, 0.0, 0.0), Vec3::X, 0.25), Vec3::X);
        assert_eq!(move_towards_scalar(-1.0, 1.0, 0.5), -0.5);
    }
}
