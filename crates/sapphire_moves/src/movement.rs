//! How a character moves, as numbers a document holds (M2 T2): a fighter's `movement` section, what it
//! may hold, and what a simulation is given when a document says nothing.
//!
//! This holds the plain numbers and their checks, so a cook and a running app refuse the same document.
//! Running on them, and what's worked out from them once, is `sapphire_gameplay`'s `controller` module.
//!
//! It also names the controller's traversal modes ([`TraversalMode`], M6 A14), which the controller holds in
//! the state checksum and a body's graph compares by name, so both sides share one list.

use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
use serde::{Deserialize, Serialize};

use crate::set::MIN_SHAPE_EXTENT;

/// Everything about how a character moves that a game tunes, in metres, seconds and degrees. Every
/// field has a default, so a document names only what it changes.
///
/// The defaults are starting numbers for Zenless Zone Zero's snappy feel (`docs/m2-plan.md` §2),
/// reasoned from the pillar rather than measured from the game, for the maintainer's reviews to move.
/// At a full stick a press moves the character 1.25 cm, 5 cm and 11.25 cm at ticks 1, 2 and 3, and
/// it's at full speed from tick 4. The clips' run stride comes later (M2 N3), so nothing here assumes
/// one.
#[derive(
    Reflect,
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControllerProfile {
    /// The capsule's whole height.
    pub height: f32,
    /// The capsule's radius.
    pub radius: f32,
    /// The gap kept from surfaces, which an actor's feet don't show: on flat ground they're exactly
    /// on it.
    pub skin: f32,

    /// Speed at [`Self::walk_stick`] of tilt, in m/s. Below that, speed scales with the tilt.
    pub walk_speed: f32,
    /// Speed from [`Self::run_stick`] of tilt on, in m/s. Between the two it's a straight line.
    pub run_speed: f32,
    /// How far the stick tilts for a walk, within 0..1.
    pub walk_stick: f32,
    /// How far the stick tilts for a run, above [`Self::walk_stick`] and at most 1.
    pub run_stick: f32,
    /// Speeding up on the ground, in m/s². Pillar 1 lives here.
    pub acceleration: f32,
    /// Slowing down on the ground, in m/s². A reversal takes the larger of the two.
    pub deceleration: f32,
    /// How fast facing turns toward the stick, in degrees a second. Motion doesn't wait for it.
    pub turn_rate_degrees: f32,

    /// Downward, in m/s².
    pub gravity: f32,
    /// A jump's upward speed, in m/s: it reaches `jump_speed² / (2 × gravity)`.
    pub jump_speed: f32,
    /// Steering while airborne, in m/s². A neutral stick keeps what momentum there is.
    pub air_acceleration: f32,
    /// The fastest fall, in m/s.
    pub max_fall_speed: f32,
    /// Ticks of the owner's time after walking off a ledge in which a jump still works.
    pub coyote_ticks: u32,

    /// The steepest ground that can be stood on, in degrees. Steeper slides.
    pub slope_limit_degrees: f32,
    /// The tallest step the feet take without a jump.
    pub step_height: f32,
    /// How far down the feet follow the ground while walking, so a downhill run or a stair going down
    /// stays grounded. A tick's own travel at the slope limit is added to it.
    pub ground_snap: f32,
    /// How far from the capsule's axis a ledge's edge still holds the character: past this it falls
    /// off. Under the radius, because a capsule's round foot would otherwise roll off slowly.
    pub stance_radius: f32,
    /// The fastest slide down ground too steep to stand on, in m/s.
    pub max_slide_speed: f32,

    // Traversal (M6 A14): what each mode and move reads (A15 the mantle and vault, A16 climbing, A17 gliding,
    // A19 swimming). They're the profile's, so a document tunes them as it tunes a run.
    /// The lowest ledge a mantle takes, in metres above the feet. A ledge within [`Self::step_height`] is
    /// stepped onto and never mantled, so A15 mantles from the higher of the two: neither number refuses the
    /// other, since a document written before either existed holds its step height alone.
    pub mantle_min_height: f32,
    /// The highest ledge a mantle reaches, in metres above the feet.
    pub mantle_max_height: f32,
    /// The tallest obstacle a vault carries the character over at a run, in metres above the feet.
    pub vault_max_height: f32,
    /// Speed along a climbed face, in m/s.
    pub climb_speed: f32,
    /// How far from the capsule's surface a climbable face is found and held, in metres.
    pub climb_reach: f32,
    /// The least height above the ground a glide starts from, in metres.
    pub glide_min_height: f32,
    /// A glide's speed across, in m/s.
    pub glide_speed: f32,
    /// A glide's steady fall, in m/s. A17 sinks at the lower of this and [`Self::max_fall_speed`], so neither
    /// number refuses the other: a document written before gliding existed holds its fall speed alone.
    pub glide_sink_speed: f32,
    /// How deep water swims, as a share of the capsule's height, within 0..1: under it the character
    /// wades, and nobody stands with the water over their head.
    pub swim_depth: f32,
    /// Speed through water, in m/s.
    pub swim_speed: f32,
    /// How long, in seconds, a character climbs, glides or dives before it must rest (a swim at the surface costs
    /// none, A19). `None`, the default,
    /// is no stamina at all: traversal never tires.
    pub stamina: Option<f32>,

    /// How hard it pushes a heavy prop it walks into, in newtons, or [`PUSH_FORCE`] for `None`. A prop that takes more
    /// than this to slide stays where it is.
    ///
    /// Not in a document yet, and a cooked set leaves it out: a recording knows a set by its cooked bytes, so a new field
    /// there would refuse every recording made before it.
    #[serde(skip)]
    #[reflect(ignore)]
    #[rkyv(with = rkyv::with::Skip)]
    pub push_force: Option<f32>,
}

/// What a character pushes with whose [`ControllerProfile::push_force`] says nothing, in newtons. Where both frictions are 0.5
/// that slides crates up to 91 kg: one of 60 kg goes at 0.7 m/s for a walker at 2 m/s and at 2 m/s for a runner at 6,
/// and one of 300 kg, which takes 1,472 N, stays.
pub const PUSH_FORCE: f32 = 450.0;

/// How a character is getting about besides its feet (spec §5.22, M6 A14): held beside the controller's
/// ground mode, in the state checksum, and compared by name in a body's graph (`traversal == Climbing`).
/// [`Self::code`] numbers it for both, so a mode's number never moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TraversalMode {
    /// On its feet or in the air, as the ground mode says.
    #[default]
    None = 0,
    /// On a face of `Group::Climbable` scenery (A16).
    Climbing = 1,
    /// Sinking steadily, from a fall above [`ControllerProfile::glide_min_height`] (A17).
    Gliding = 2,
    /// In water deeper than [`ControllerProfile::swim_depth`] of its height (A19), at the surface.
    Swimming = 3,
    /// Swimming under the surface, down toward the floor and back up, from a dive (A19).
    Diving = 4,
}

impl TraversalMode {
    /// Every mode, in [`Self::code`]'s order.
    pub const ALL: [Self; 5] = [Self::None, Self::Climbing, Self::Gliding, Self::Swimming, Self::Diving];

    /// Its number, as the checksum writes it and a compiled graph compares it.
    #[must_use]
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// Its name, as a graph's condition writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Climbing => "Climbing",
            Self::Gliding => "Gliding",
            Self::Swimming => "Swimming",
            Self::Diving => "Diving",
        }
    }
}

impl Default for ControllerProfile {
    fn default() -> Self {
        Self {
            height: 1.6,
            radius: 0.3,
            skin: 0.01,
            walk_speed: 2.0,
            run_speed: 6.0,
            walk_stick: 0.5,
            run_stick: 0.9,
            acceleration: 90.0,
            deceleration: 60.0,
            turn_rate_degrees: 1080.0,
            gravity: 22.0,
            jump_speed: 7.0,
            air_acceleration: 18.0,
            max_fall_speed: 30.0,
            coyote_ticks: 5,
            slope_limit_degrees: 50.0,
            step_height: 0.3,
            ground_snap: 0.3,
            stance_radius: 0.15,
            max_slide_speed: 8.0,
            mantle_min_height: 0.5,
            mantle_max_height: 2.0,
            vault_max_height: 1.0,
            climb_speed: 1.5,
            climb_reach: 0.4,
            glide_min_height: 3.0,
            glide_speed: 6.0,
            glide_sink_speed: 2.0,
            swim_depth: 0.75,
            swim_speed: 2.5,
            stamina: None,
            push_force: None,
        }
    }
}

/// A profile with a number that can't work, named by its field.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[error("the controller profile's {field} is {value}: it must be {expected}")]
pub struct ProfileError {
    pub field: &'static str,
    pub value: f32,
    pub expected: &'static str,
}

/// The highest a jump in a document may reach, in metres. The arena's walls stand 6 m tall, "well over
/// any jump from what can be climbed", and from the ground this reaches nothing taller than 3 m.
pub const MAX_JUMP_REACH: f32 = 2.5;

/// What one number of a document's `movement` may be: `min` to `max`, both good.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovementLimit {
    pub field: &'static str,
    pub min: f32,
    pub max: f32,
    pub unit: &'static str,
}

const fn limit(field: &'static str, min: f32, max: f32, unit: &'static str) -> MovementLimit {
    MovementLimit { field, min, max, unit }
}

/// Every number of a document's `movement`, in the order [`ControllerProfile`] has them, with what a real
/// character can use. Tighter than [`ControllerProfile::check`], which is what the arithmetic needs: this
/// is for a person typing, so `run_speed: 600` is a typo that's refused rather than a character at the far
/// end of the map, and neither a speed nor a rate can leave a character that never gets anywhere.
pub const MOVEMENT_LIMITS: [MovementLimit; 30] = [
    limit("height", 0.5, 3.0, "m"),
    limit("radius", 0.1, 1.0, "m"),
    limit("skin", 0.001, 0.05, "m"),
    limit("walk_speed", 0.1, 15.0, "m/s"),
    limit("run_speed", 0.1, 30.0, "m/s"),
    limit("walk_stick", 0.05, 0.95, "of the stick's tilt"),
    limit("run_stick", 0.1, 1.0, "of the stick's tilt"),
    limit("acceleration", 1.0, 2000.0, "m/s²"),
    limit("deceleration", 1.0, 2000.0, "m/s²"),
    limit("turn_rate_degrees", 30.0, 7200.0, "degrees a second"),
    limit("gravity", 2.0, 200.0, "m/s²"),
    limit("jump_speed", 0.0, 30.0, "m/s"),
    limit("air_acceleration", 0.0, 2000.0, "m/s²"),
    limit("max_fall_speed", 1.0, 100.0, "m/s"),
    limit("coyote_ticks", 0.0, 60.0, "ticks"),
    limit("slope_limit_degrees", 10.0, 85.0, "degrees"),
    limit("step_height", 0.0, 1.0, "m"),
    limit("ground_snap", 0.0, 1.0, "m"),
    limit("stance_radius", 0.0, 1.0, "m"),
    limit("max_slide_speed", 0.5, 50.0, "m/s"),
    limit("mantle_min_height", 0.1, 3.0, "m"),
    limit("mantle_max_height", 0.2, 4.0, "m"),
    limit("vault_max_height", 0.1, 3.0, "m"),
    limit("climb_speed", 0.1, 10.0, "m/s"),
    limit("climb_reach", 0.05, 2.0, "m"),
    limit("glide_min_height", 0.5, 100.0, "m"),
    limit("glide_speed", 0.5, 30.0, "m/s"),
    limit("glide_sink_speed", 0.1, 30.0, "m/s"),
    limit("swim_depth", 0.1, 1.0, "of the capsule's height"),
    limit("swim_speed", 0.1, 15.0, "m/s"),
];

/// The longest [`ControllerProfile::stamina`] a document may hold, in seconds.
pub const MAX_STAMINA: f32 = 600.0;

/// Tolerance in metres at a ledge's height limits. It never extends a mantle into the step.
pub const HEIGHT_SLACK: f32 = 0.01;

impl ControllerProfile {
    /// Maximum rise between consecutive climbing holds, in metres. Even on a faster clock
    /// the hands must test the face at least once per two ticks of upward travel.
    #[must_use]
    pub fn climb_rise_limit(&self) -> f32 {
        self.climb_speed * (2.0 * sapphire_time::TICK_SECONDS)
    }

    /// At the last hold the hands are level with the lip or up to one climb step below it.
    /// Reserve the ledge tolerance at both ends for rounding in the probe.
    #[must_use]
    pub fn can_top_out(&self, highest_mantle: f32) -> bool {
        let hands = self.height + self.skin;
        self.mantle_min_height <= hands
            && self.step_height + 2.0 * HEIGHT_SLACK < hands
            && hands + self.climb_rise_limit() <= self.mantle_max_height.min(highest_mantle)
    }

    /// Whether a controller can run on these numbers: what its arithmetic needs of them. A document may
    /// hold a good deal less ([`Self::document_issues`]).
    pub fn check(&self) -> Result<(), ProfileError> {
        let check = |field, value: f32, good: bool, expected| {
            if value.is_finite() && good { Ok(()) } else { Err(ProfileError { field, value, expected }) }
        };
        let positive = |field, value: f32| check(field, value, value > 0.0, "above 0");
        let not_negative = |field, value: f32| check(field, value, value >= 0.0, "at least 0");

        check("radius", self.radius, self.radius >= MIN_SHAPE_EXTENT, "at least a millimetre")?;
        check(
            "height",
            self.height,
            self.cylinder() >= MIN_SHAPE_EXTENT,
            "at least 2 mm above twice the radius",
        )?;
        check(
            "skin",
            self.skin,
            self.skin > 0.0 && self.skin <= self.radius / 4.0,
            "above 0, up to a quarter of the radius",
        )?;
        positive("walk_speed", self.walk_speed)?;
        check("run_speed", self.run_speed, self.run_speed >= self.walk_speed, "at least the walk speed")?;
        check("walk_stick", self.walk_stick, self.walk_stick > 0.0 && self.walk_stick < 1.0, "within 0..1")?;
        check(
            "run_stick",
            self.run_stick,
            self.run_stick > self.walk_stick && self.run_stick <= 1.0,
            "above the walk stick, at most 1",
        )?;
        positive("acceleration", self.acceleration)?;
        positive("deceleration", self.deceleration)?;
        positive("turn_rate_degrees", self.turn_rate_degrees)?;
        not_negative("gravity", self.gravity)?;
        not_negative("jump_speed", self.jump_speed)?;
        not_negative("air_acceleration", self.air_acceleration)?;
        positive("max_fall_speed", self.max_fall_speed)?;
        check(
            "slope_limit_degrees",
            self.slope_limit_degrees,
            self.slope_limit_degrees > 0.0 && self.slope_limit_degrees <= 85.0,
            "above 0, at most 85",
        )?;
        not_negative("step_height", self.step_height)?;
        not_negative("ground_snap", self.ground_snap)?;
        check(
            "stance_radius",
            self.stance_radius,
            self.stance_radius >= 0.0 && self.stance_radius <= self.radius,
            "within the radius",
        )?;
        positive("max_slide_speed", self.max_slide_speed)?;
        positive("mantle_min_height", self.mantle_min_height)?;
        check(
            "mantle_max_height",
            self.mantle_max_height,
            self.mantle_max_height > self.mantle_min_height,
            "above the lowest mantle",
        )?;
        check(
            "vault_max_height",
            self.vault_max_height,
            self.vault_max_height > 0.0 && self.vault_max_height <= self.mantle_max_height,
            "above 0, up to the highest mantle",
        )?;
        positive("climb_speed", self.climb_speed)?;
        positive("climb_reach", self.climb_reach)?;
        positive("glide_min_height", self.glide_min_height)?;
        positive("glide_speed", self.glide_speed)?;
        positive("glide_sink_speed", self.glide_sink_speed)?;
        check("swim_depth", self.swim_depth, self.swim_depth > 0.0 && self.swim_depth <= 1.0, "within 0..1")?;
        positive("swim_speed", self.swim_speed)?;
        if let Some(stamina) = self.stamina {
            positive("stamina", stamina)?;
        }
        if let Some(force) = self.push_force {
            not_negative("push_force", force)?;
        }
        Ok(())
    }

    /// Everything wrong with these numbers as a document's, one line each, each naming its field. What
    /// passes this also passes [`Self::check`].
    #[must_use]
    pub fn document_issues(&self) -> Vec<String> {
        let mut issues = Vec::new();
        for (limit, value) in MOVEMENT_LIMITS.iter().zip(self.numbers()) {
            if !(limit.min..=limit.max).contains(&value) {
                let MovementLimit { field, min, max, unit } = *limit;
                issues.push(format!("`{field}` is {value}: it must be {min} to {max} {unit}"));
            }
        }
        let Self { height, radius, skin, run_speed, walk_speed, run_stick, walk_stick, .. } = *self;
        if self.cylinder() < MIN_SHAPE_EXTENT {
            issues.push(format!(
                "`height` is {height}: it must be at least 2 mm above twice the radius, {radius}"
            ));
        }
        if skin > radius / 4.0 {
            issues.push(format!("`skin` is {skin}: it must be at most a quarter of the radius, {radius}"));
        }
        if run_speed < walk_speed {
            issues
                .push(format!("`run_speed` is {run_speed}: it must be at least `walk_speed`, {walk_speed}"));
        }
        if run_stick <= walk_stick {
            issues.push(format!("`run_stick` is {run_stick}: it must be above `walk_stick`, {walk_stick}"));
        }
        if self.stance_radius > radius {
            let stance = self.stance_radius;
            issues.push(format!("`stance_radius` is {stance}: it must be within the radius, {radius}"));
        }
        let Self { mantle_min_height, mantle_max_height, vault_max_height, .. } = *self;
        if mantle_max_height <= mantle_min_height {
            issues.push(format!(
                "`mantle_max_height` is {mantle_max_height}: it must be above `mantle_min_height`, \
                 {mantle_min_height}"
            ));
        }
        if vault_max_height > mantle_max_height {
            issues.push(format!(
                "`vault_max_height` is {vault_max_height}: it must be at most `mantle_max_height`, \
                 {mantle_max_height}"
            ));
        }
        if let Some(stamina) = self.stamina
            && !(stamina > 0.0 && stamina <= MAX_STAMINA)
        {
            issues.push(format!(
                "`stamina` is {stamina}: it must be above 0 and at most {MAX_STAMINA} seconds, or left out for none"
            ));
        }
        let (speed, gravity) = (self.jump_speed, self.gravity);
        let reach = speed * speed / (2.0 * gravity);
        if reach > MAX_JUMP_REACH {
            issues.push(format!(
                "`jump_speed` is {speed}: at a `gravity` of {gravity} that reaches {reach} m, past the limit of \
                 {MAX_JUMP_REACH}"
            ));
        }
        issues
    }

    /// The capsule's cylinder's half height, which the physics world holds to its smallest shape: a
    /// capsule that's nearly a ball otherwise compiles, and then no world takes it.
    fn cylinder(&self) -> f32 {
        self.height / 2.0 - self.radius
    }

    /// Every number, in [`MOVEMENT_LIMITS`]' order: destructured, so a new field can't be forgotten.
    fn numbers(&self) -> [f32; 30] {
        let Self {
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
            // Optional, so `document_issues` holds it on its own.
            stamina: _,
            // In no document.
            push_force: _,
        } = *self;
        [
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
            // Rounding only matters far past the 60 a limit asks about.
            coyote_ticks as f32,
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
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Today's numbers with one of them changed, by its name in the limits.
    fn with(field: &str, value: f32) -> ControllerProfile {
        let mut profile = ControllerProfile::default();
        let slots: [&mut f32; 29] = [
            &mut profile.height,
            &mut profile.radius,
            &mut profile.skin,
            &mut profile.walk_speed,
            &mut profile.run_speed,
            &mut profile.walk_stick,
            &mut profile.run_stick,
            &mut profile.acceleration,
            &mut profile.deceleration,
            &mut profile.turn_rate_degrees,
            &mut profile.gravity,
            &mut profile.jump_speed,
            &mut profile.air_acceleration,
            &mut profile.max_fall_speed,
            &mut profile.slope_limit_degrees,
            &mut profile.step_height,
            &mut profile.ground_snap,
            &mut profile.stance_radius,
            &mut profile.max_slide_speed,
            &mut profile.mantle_min_height,
            &mut profile.mantle_max_height,
            &mut profile.vault_max_height,
            &mut profile.climb_speed,
            &mut profile.climb_reach,
            &mut profile.glide_min_height,
            &mut profile.glide_speed,
            &mut profile.glide_sink_speed,
            &mut profile.swim_depth,
            &mut profile.swim_speed,
        ];
        let names = MOVEMENT_LIMITS.iter().map(|limit| limit.field).filter(|name| *name != "coyote_ticks");
        match names.zip(slots).find(|(name, _)| *name == field) {
            Some((_, slot)) => *slot = value,
            None => {
                assert_eq!(field, "coyote_ticks");
                profile.coyote_ticks = value as u32;
            }
        }
        profile
    }

    #[test]
    fn todays_numbers_are_a_good_document() {
        assert_eq!(ControllerProfile::default().document_issues(), Vec::<String>::new());
        assert_eq!(ControllerProfile::default().check(), Ok(()));
    }

    /// The table and the struct name the same numbers in the same order: reading a field through
    /// `numbers` finds the value that was written to that field.
    #[test]
    fn the_limits_read_the_field_they_name() {
        for (index, limit) in MOVEMENT_LIMITS.iter().enumerate() {
            let value = (limit.min + limit.max) / 2.0;
            let value = if limit.field == "coyote_ticks" { value.trunc() } else { value };
            assert_eq!(with(limit.field, value).numbers()[index], value, "{}", limit.field);
        }
    }

    /// Past either end of its limits, each number is refused by its own name.
    #[test]
    fn every_number_is_held_to_its_limits() {
        for limit in MOVEMENT_LIMITS {
            let bad: &[f32] = if limit.field == "coyote_ticks" {
                &[limit.max + 1.0, 4e9]
            } else {
                &[
                    limit.max * 1.5,
                    limit.max + 1.0,
                    limit.min - 1.0,
                    f32::INFINITY,
                    f32::NEG_INFINITY,
                    f32::NAN,
                    1e30,
                ]
            };
            let named = format!("`{}`", limit.field);
            for &value in bad {
                let issues = with(limit.field, value).document_issues();
                assert!(
                    issues.iter().any(|issue| issue.starts_with(&named)),
                    "{named} at {value}: {issues:?}"
                );
            }
        }
    }

    #[test]
    fn what_a_number_must_be_is_said_with_its_unit() {
        let issues = with("deceleration", 6000.0).document_issues();
        assert_eq!(issues, ["`deceleration` is 6000: it must be 1 to 2000 m/s²"]);
    }

    #[test]
    fn numbers_are_held_to_each_other() {
        let good = ControllerProfile::default();
        for (profile, field) in [
            (ControllerProfile { height: 0.6, radius: 0.3, ..good }, "`height`"),
            // The random attack's: a capsule that's nearly a ball, which no physics world takes.
            (
                ControllerProfile { height: 0.625_855_5, radius: 0.312_927_1, stance_radius: 0.0, ..good },
                "`height`",
            ),
            (
                ControllerProfile { skin: 0.05, radius: 0.1, height: 1.0, stance_radius: 0.05, ..good },
                "`skin`",
            ),
            (ControllerProfile { run_speed: 1.0, walk_speed: 2.0, ..good }, "`run_speed`"),
            (ControllerProfile { walk_stick: 0.9, run_stick: 0.5, ..good }, "`run_stick`"),
            (ControllerProfile { stance_radius: 0.5, radius: 0.3, ..good }, "`stance_radius`"),
            (
                ControllerProfile { mantle_max_height: 0.5, vault_max_height: 0.5, ..good },
                "`mantle_max_height`",
            ),
            (
                ControllerProfile { vault_max_height: 2.5, mantle_max_height: 2.0, ..good },
                "`vault_max_height`",
            ),
        ] {
            let issues = profile.document_issues();
            assert!(issues.len() == 1 && issues[0].starts_with(field), "{field}: {issues:?}");
        }
    }

    /// Stamina is off unless a document names it, and then it's a time a person could mean.
    #[test]
    fn stamina_is_off_unless_named() {
        let good = ControllerProfile::default();
        assert_eq!(good.stamina, None);
        for stamina in [1.0, 30.0, MAX_STAMINA] {
            let named = ControllerProfile { stamina: Some(stamina), ..good };
            assert_eq!(named.document_issues(), Vec::<String>::new(), "{stamina}");
            assert_eq!(named.check(), Ok(()));
        }
        for stamina in [0.0, -1.0, MAX_STAMINA + 1.0, f32::NAN, f32::INFINITY] {
            let issues = ControllerProfile { stamina: Some(stamina), ..good }.document_issues();
            assert!(issues.len() == 1 && issues[0].starts_with("`stamina`"), "{stamina}: {issues:?}");
        }
        assert!(ControllerProfile { stamina: Some(0.0), ..good }.check().is_err());
    }

    /// A mode's number is what checksums and compiled graphs hold, so none ever moves, and `ALL` is in their
    /// order.
    #[test]
    fn traversal_modes_keep_their_numbers() {
        let codes = TraversalMode::ALL.map(TraversalMode::code);
        assert_eq!(codes, [0, 1, 2, 3, 4]);
        assert_eq!(
            TraversalMode::ALL.map(TraversalMode::name),
            ["None", "Climbing", "Gliding", "Swimming", "Diving"]
        );
        assert_eq!(TraversalMode::default(), TraversalMode::None);
    }

    /// `2.2` for `22` is a jump that leaves the arena, so the limit reads the pair.
    #[test]
    fn a_jump_can_only_reach_so_high() {
        let good = ControllerProfile::default();
        let issues = ControllerProfile { gravity: 2.2, run_speed: 2.0, ..good }.document_issues();
        assert!(
            issues.iter().any(|issue| issue.starts_with("`jump_speed`") && issue.contains("2.5")),
            "{issues:?}"
        );
        let highest = ControllerProfile { jump_speed: 10.0, gravity: 20.0, run_speed: 6.0, ..good };
        assert_eq!(highest.document_issues(), Vec::<String>::new(), "exactly the limit");
        let none = ControllerProfile { jump_speed: 0.0, ..good };
        assert_eq!(none.document_issues(), Vec::<String>::new(), "a character needn't jump");
    }

    /// Running fast under light gravity is no longer a reach (M3 B4): nothing a character meets in the air
    /// lifts it, so its speed going across stays across. At 13.5 m/s under a gravity of 2, running off a
    /// planter's edge in the air once threw someone 6 m up, and a limit read the three numbers together.
    #[test]
    fn running_fast_under_light_gravity_reaches_nothing() {
        let good = ControllerProfile::default();
        let quick = ControllerProfile { run_speed: 13.5, gravity: 2.0, jump_speed: 0.0, ..good };
        assert_eq!(quick.document_issues(), Vec::<String>::new());
    }

    /// The stricter level holds the other, at each end of each number and all at once.
    #[test]
    fn what_a_document_can_hold_a_controller_can_run() {
        let good = ControllerProfile::default();
        let mut stood = 0;
        for limit in MOVEMENT_LIMITS {
            for value in [limit.min, limit.max] {
                let profile = with(limit.field, value);
                if profile.document_issues().is_empty() {
                    assert_eq!(profile.check(), Ok(()), "{} at {value}", limit.field);
                    stood += 1;
                }
            }
        }
        assert!(stood >= 20, "too few ends stood on their own: {stood}");
        for corner in [
            ControllerProfile { height: 3.0, radius: 1.0, skin: 0.05, stance_radius: 1.0, ..good },
            ControllerProfile { height: 0.5, radius: 0.1, skin: 0.001, stance_radius: 0.0, ..good },
            ControllerProfile { height: 0.603, radius: 0.3, ..good },
            ControllerProfile { walk_speed: 0.1, run_speed: 0.1, walk_stick: 0.05, run_stick: 0.1, ..good },
            ControllerProfile {
                walk_speed: 15.0,
                run_speed: 30.0,
                walk_stick: 0.95,
                run_stick: 1.0,
                gravity: 200.0,
                ..good
            },
        ] {
            assert_eq!(corner.document_issues(), Vec::<String>::new());
            assert_eq!(corner.check(), Ok(()));
        }
    }
}
