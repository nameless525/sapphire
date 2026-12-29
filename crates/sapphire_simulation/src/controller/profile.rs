//! What's worked out once from a character's numbers ([`ControllerProfile`], which a document can hold).

use std::time::Duration;

use sapphire_math::{Vec2, Vec3, det};
use sapphire_moves::{ControllerProfile, MAX_JUMP_REACH, PUSH_FORCE, ProfileError};
use sapphire_physics::{BodyDesc, BodyId, CollisionGroups, Group, GroupMask, Pose, Shape};
use sapphire_time::SimDuration;

use crate::checksum::StateHasher;
use crate::props::FALLEN;

/// What a character's capsule hits: the scenery, invisible walls and other characters, and in a world with `props`,
/// those. The checksum holds this, so in a world without any it says nothing of them.
pub(super) fn capsule_groups(props: bool) -> CollisionGroups {
    let scenery = Group::World | Group::Character | Group::CharacterBlocker;
    CollisionGroups::new(Group::Character.mask(), if props { scenery | Group::Prop } else { scenery })
}

/// What a defeated character's capsule is: in no group, so nothing meets it, and meeting only scenery. Among props, a
/// heavy one is a floor to it still ([`FALLEN`]).
pub(super) fn fallen_groups(props: bool) -> CollisionGroups {
    let scenery = Group::World | Group::CharacterBlocker;
    if props {
        CollisionGroups::new(FALLEN, scenery | Group::Prop)
    } else {
        CollisionGroups::new(GroupMask::NONE, scenery)
    }
}

/// Writes every number as canonical bytes: destructured, so a new field can't be forgotten.
pub(super) fn write_canonical(profile: &ControllerProfile, hasher: &mut StateHasher) {
    let ControllerProfile {
        height,
        radius,
        skin,
        walk_speed,
        run_speed,
        walk_stick,
        run_stick,
        acceleration,
        deceleration,
        turn_rate_degrees,
        gravity,
        jump_speed,
        air_acceleration,
        max_fall_speed,
        coyote_ticks,
        slope_limit_degrees,
        step_height,
        ground_snap,
        stance_radius,
        max_slide_speed,
        mantle_min_height,
        mantle_max_height,
        vault_max_height,
        climb_speed,
        climb_reach,
        glide_min_height,
        glide_speed,
        glide_sink_speed,
        swim_depth,
        swim_speed,
        stamina,
        push_force,
    } = *profile;
    hasher.f32s(&[
        height,
        radius,
        skin,
        walk_speed,
        run_speed,
        walk_stick,
        run_stick,
        acceleration,
        deceleration,
        turn_rate_degrees,
        gravity,
        jump_speed,
        air_acceleration,
        max_fall_speed,
    ]);
    hasher.u32(coyote_ticks);
    hasher.f32s(&[slope_limit_degrees, step_height, ground_snap, stance_radius, max_slide_speed]);
    // Traversal's (M6 A14), written whole, so a profile hashes the same however a document spelt it.
    hasher.f32s(&[
        mantle_min_height,
        mantle_max_height,
        vault_max_height,
        climb_speed,
        climb_reach,
        glide_min_height,
        glide_speed,
        glide_sink_speed,
        swim_depth,
        swim_speed,
    ]);
    match stamina {
        Some(seconds) => {
            hasher.u8(1);
            hasher.f32(seconds);
        }
        None => hasher.u8(0),
    }
    // Nothing unless it's set, so a recording made before there was one still finds its profiles.
    if let Some(newtons) = push_force {
        hasher.u8(1);
        hasher.f32(newtons);
    }
}

/// A checked [`ControllerProfile`], with what ticks read worked out once: the only form a controller
/// runs on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedProfile {
    authored: ControllerProfile,
    half_height: f32,
    walkable_cos: f32,
    walkable_tan: f32,
    /// In radians a second.
    turn_rate: f32,
    /// [`ControllerProfile::stamina`] on the owner's clock, to the sub-tick at or below it (M6 A16a).
    stamina: Option<SimDuration>,
}

impl ResolvedProfile {
    /// Checks every number, and works out what ticks read.
    pub fn new(profile: &ControllerProfile) -> Result<Self, ProfileError> {
        profile.check()?;
        let limit = profile.slope_limit_degrees.to_radians();
        Ok(Self {
            authored: *profile,
            half_height: profile.height / 2.0 - profile.radius,
            walkable_cos: det::cos(limit),
            walkable_tan: det::tan(limit),
            turn_rate: profile.turn_rate_degrees.to_radians(),
            // `check` held it to a positive number of seconds no longer than a document may hold.
            stamina: profile
                .stamina
                .map(|seconds| SimDuration::from_duration(Duration::from_secs_f32(seconds))),
        })
    }

    /// How much of a cosine a surface may fall short of the slope limit by and still count as
    /// walkable: about a tenth of a degree. A sweep reads a slope at the limit with rounding in it,
    /// and flickering between standing and sliding there would be the worst answer.
    const WALKABLE_SLACK: f32 = 1e-3;

    /// The numbers as authored.
    #[must_use]
    pub const fn authored(&self) -> &ControllerProfile {
        &self.authored
    }

    /// The capsule, as `sapphire_physics` has it.
    #[must_use]
    pub const fn capsule(&self) -> Shape {
        Shape::Capsule { half_height: self.half_height, radius: self.authored.radius }
    }

    /// The capsule's cylinder's half height.
    #[must_use]
    pub const fn half_height(&self) -> f32 {
        self.half_height
    }

    /// What's left of a velocity that other numbers gave someone, as these take over: a live edit landing
    /// on them, or a party's next member taking over their jump. All of it, to the bit, unless gravity this
    /// light would carry what's rising higher than these numbers could jump ([`MAX_JUMP_REACH`]). Then
    /// that's cut to it, with nothing moved. A jump begun at a gravity of 22 and finishing under a typed 2
    /// would rise 7 m more, which is over the arena's walls. What's going across stays, since nothing it
    /// meets in the air turns it upward (M3 B4), and a fall is its own limit's to hold.
    #[must_use]
    pub fn carried(&self, velocity: Vec3) -> Vec3 {
        let twice_gravity = 2.0 * self.authored.gravity;
        if twice_gravity <= 0.0 {
            return velocity;
        }
        Vec3::new(velocity.x, velocity.y.min((twice_gravity * MAX_JUMP_REACH).sqrt()), velocity.z)
    }

    /// Whether a body made from this stands where one made from `other` would, with the same shape.
    pub(super) fn same_body(&self, other: &Self) -> bool {
        let (a, b) = (&self.authored, &other.authored);
        (a.height, a.radius, a.skin) == (b.height, b.radius, b.skin)
    }

    /// From an actor's feet up to its capsule's center.
    #[must_use]
    pub fn feet_to_center(&self) -> Vec3 {
        Vec3::Y * (self.half_height + self.authored.radius + self.authored.skin)
    }

    /// The body for a character standing at `feet`, facing `yaw`.
    #[must_use]
    pub fn body(&self, id: BodyId, feet: Vec3, yaw: f32) -> BodyDesc {
        BodyDesc {
            id,
            shape: self.capsule(),
            pose: Pose::new(feet + self.feet_to_center(), det::quat_from_rotation_y(yaw)),
            groups: capsule_groups(false),
        }
    }

    /// The horizontal velocity a stick asks for, its x along world +X and its y along world +Z.
    #[must_use]
    pub fn target_velocity(&self, stick: Vec2) -> Vec3 {
        let tilt = stick.length();
        if tilt <= 0.0 {
            return Vec3::ZERO;
        }
        let p = &self.authored;
        let speed = if tilt <= p.walk_stick {
            p.walk_speed * tilt / p.walk_stick
        } else {
            let run = ((tilt - p.walk_stick) / (p.run_stick - p.walk_stick)).min(1.0);
            p.walk_speed + (p.run_speed - p.walk_speed) * run
        };
        Vec3::new(stick.x, 0.0, stick.y) * (speed / tilt)
    }

    /// Whether a surface facing `normal` can be stood on.
    pub(crate) fn walkable(&self, normal: Vec3) -> bool {
        normal.y >= self.walkable_cos - Self::WALKABLE_SLACK
    }

    pub(super) const fn walkable_tan(&self) -> f32 {
        self.walkable_tan
    }

    pub(super) const fn walkable_cos(&self) -> f32 {
        self.walkable_cos
    }

    /// The most it pushes a prop with, in newtons.
    pub(crate) fn push_force(&self) -> f32 {
        self.authored.push_force.unwrap_or(PUSH_FORCE)
    }

    pub(super) const fn turn_rate(&self) -> f32 {
        self.turn_rate
    }

    /// How long this character climbs and glides before it must let go or fall, on its own clock, or `None` if it
    /// never tires (M6 A16a, A17). Worked out once from the authored seconds.
    #[must_use]
    pub const fn stamina(&self) -> Option<SimDuration> {
        self.stamina
    }

    /// How fast a glide sinks, in m/s (M6 A17): the lower of [`ControllerProfile::glide_sink_speed`] and
    /// [`ControllerProfile::max_fall_speed`], so a document whose fastest fall is slower than its glide's sink
    /// glides at that fall, and neither number refuses the other.
    #[must_use]
    pub const fn glide_sink_speed(&self) -> f32 {
        self.authored.glide_sink_speed.min(self.authored.max_fall_speed)
    }
}
