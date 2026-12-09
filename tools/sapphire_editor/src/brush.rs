//! The brush on a zone's viewport (M6 T13b): what it paints, how far apart its dabs fall, and its disc.
//!
//! **What it paints** ([`BrushSettings`]): one of W14's terrain edits (`sapphire_zone::terrain::edit::Edit`: raise,
//! lower, smooth, flatten, a layer, a hole, navigation, tint, cover's density) over the zone's terrain, or a kind of
//! the zone's foliage document at a density (G7's stroke), with a radius, a strength and a falloff. A pen's pressure
//! scales a terrain dab's strength where the platform gives one ([`BrushSettings::dab_strength`]); a hole or
//! navigation stroke is a bit a square, set where the weight is at least half, so under a strength of
//! [`MIN_BIT_STRENGTH`] it would change nothing: such a brush is refused ([`BrushSettings::check`]), and pressure
//! never takes one under it. A foliage stroke has no strength or falloff: its density is the kind's share.
//!
//! **A drag is one stroke**, and one step of undo across every document it wrote (the editor's
//! [`Command::BrushDown`], [`Command::BrushTo`] and [`Command::BrushUp`]): a dab where it starts, then a dab each time
//! the point under the pointer has gone [`DAB_SPACING`] of the radius from the last dab, at most one a frame. A
//! terrain dab is one [`Command::TerrainEdit`]'s stroke centred there, so a drag writes the bytes those strokes do; a
//! foliage dab is one [`Command::FoliageStroke`] from the last dab to this one, the first from its point to itself.
//!
//! **Its disc** ([`Disc`]) is drawn by debug draw on the ground under the pointer: a ring at its radius and one where
//! its falloff starts, each point set on the terrain's surface where the terrain is, so the disc lies on the slope it
//! paints.
//!
//! [`Command::BrushDown`]: crate::commands::Command::BrushDown
//! [`Command::BrushTo`]: crate::commands::Command::BrushTo
//! [`Command::BrushUp`]: crate::commands::Command::BrushUp
//! [`Command::TerrainEdit`]: crate::commands::Command::TerrainEdit
//! [`Command::FoliageStroke`]: crate::commands::Command::FoliageStroke

use sapphire_core::debug_draw::{self as dd, Color, Style};
use sapphire_math::Vec3;
use sapphire_zone::terrain::CookedTerrainField;
use sapphire_zone::terrain::edit::{Brush, Edit};
use serde::{Deserialize, Serialize};

/// How far the point under the pointer goes between dabs, as a share of the radius.
pub const DAB_SPACING: f32 = 0.25;

/// The least strength a hole or navigation brush may have: a square's bit is set only where the weight is at least
/// half.
pub const MIN_BIT_STRENGTH: f32 = 0.5;

/// How many points a ring of the disc has.
pub const DISC_POINTS: usize = 48;

/// How far over the ground the disc is drawn, in metres, so it isn't lost in the surface.
const DISC_LIFT: f32 = 0.05;

/// What a brush paints (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Paints {
    /// An edit of the zone's terrain.
    Terrain(Edit),
    /// A kind of the zone's foliage document, set to `density` of what its rules place (255 as they place, 0 none).
    Foliage { kind: String, density: u8 },
}

/// A brush (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrushSettings {
    pub paints: Paints,
    /// In metres.
    pub radius: f32,
    /// A terrain dab's weight at full, from 0 to 1.
    pub strength: f32,
    /// The share of the radius, from the rim inward, a terrain dab's weight eases over.
    pub falloff: f32,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self { paints: Paints::Terrain(Edit::Raise(0.5)), radius: 4.0, strength: 0.5, falloff: 0.5 }
    }
}

impl BrushSettings {
    /// Whether its numbers are ones a brush may have, naming the field if not: a terrain brush's are those of a
    /// stroke, and a hole or navigation brush's strength is at least [`MIN_BIT_STRENGTH`].
    pub fn check(&self) -> Result<(), String> {
        let brush =
            Brush { centre: [0.0; 2], radius: self.radius, strength: self.strength, falloff: self.falloff };
        brush.check().map_err(|error| error.to_string())?;
        if self.is_bits() && self.strength < MIN_BIT_STRENGTH {
            return Err(format!(
                "`brush.strength`: {} sets no square's bit, which takes a weight of at least {MIN_BIT_STRENGTH}",
                self.strength
            ));
        }
        Ok(())
    }

    /// Whether it sets a square's bit: a hole or navigation brush.
    #[must_use]
    pub const fn is_bits(&self) -> bool {
        matches!(self.paints, Paints::Terrain(Edit::Hole(_) | Edit::Navigation(_)))
    }

    /// A terrain dab's strength under a pen pressing at `pressure` (0 to 1; 1 for a mouse): its strength times the
    /// pressure, but never under [`MIN_BIT_STRENGTH`] for a brush that sets bits.
    #[must_use]
    pub fn dab_strength(&self, pressure: f32) -> f32 {
        let pressure = if pressure.is_finite() { pressure.clamp(0.0, 1.0) } else { 1.0 };
        let strength = self.strength * pressure;
        if self.is_bits() { strength.max(MIN_BIT_STRENGTH) } else { strength }
    }

    /// How far the point under the pointer goes between dabs, in metres.
    #[must_use]
    pub fn spacing(&self) -> f32 {
        self.radius * DAB_SPACING
    }

    /// What a stroke of it is in the history.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match &self.paints {
            Paints::Terrain(edit) => edit.label(),
            Paints::Foliage { .. } => "stroke foliage",
        }
    }
}

/// Whether a dab falls at `at`, in X and Z, after the stroke's last at `last`: the first always does, and the next
/// once the point has gone `spacing` from the last.
#[must_use]
pub fn dab_due(last: Option<[f32; 2]>, at: [f32; 2], spacing: f32) -> bool {
    last.is_none_or(|[x, z]| {
        let (dx, dz) = (at[0] - x, at[1] - z);
        (dx * dx + dz * dz).sqrt() >= spacing
    })
}

/// The brush's disc under the pointer (see the [module docs](self)), as points on the ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Disc {
    /// Its rim, [`DISC_POINTS`] points round.
    pub rim: Vec<Vec3>,
    /// Where its falloff starts, as many points; none for a brush with no falloff or all falloff.
    pub inner: Vec<Vec3>,
    /// Whether a stroke is under way, which draws it brighter.
    pub stroking: bool,
}

impl Disc {
    /// `settings`' disc about `centre`, on `field`'s surface where it has one and at `centre`'s height elsewhere.
    #[must_use]
    pub fn of(
        settings: &BrushSettings,
        centre: Vec3,
        field: Option<&CookedTerrainField>,
        stroking: bool,
    ) -> Self {
        let ring = |radius: f32| -> Vec<Vec3> {
            (0..DISC_POINTS)
                .map(|at| {
                    let turn = at as f32 / DISC_POINTS as f32 * std::f32::consts::TAU;
                    let (x, z) = (centre.x + radius * turn.cos(), centre.z + radius * turn.sin());
                    let y = field.and_then(|field| field.height_at(x, z)).unwrap_or(centre.y);
                    Vec3::new(x, y + DISC_LIFT, z)
                })
                .collect()
        };
        let inner_radius = settings.radius * (1.0 - settings.falloff);
        let foliage = matches!(settings.paints, Paints::Foliage { .. });
        let inner = if foliage || inner_radius <= 0.0 || inner_radius >= settings.radius {
            Vec::new()
        } else {
            ring(inner_radius)
        };
        Self { rim: ring(settings.radius), inner, stroking }
    }

    /// How many calls of debug draw [`Self::draw`] makes.
    #[must_use]
    pub fn calls(&self) -> usize {
        self.rim.len() + self.inner.len()
    }

    /// Draws it, for the frame: its rings over everything, since the ground it lies on hides half of each.
    pub fn draw(&self) {
        let rim = Style::new(if self.stroking { Color::YELLOW } else { Color::WHITE }).on_top();
        let inner = Style::new(Color::rgb(150, 150, 150)).on_top();
        for (ring, style) in [(&self.rim, rim), (&self.inner, inner)] {
            for (at, point) in ring.iter().enumerate() {
                dd::line(*point, ring[(at + 1) % ring.len()], style);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dab falls first, then each time the point has gone a quarter of the radius, never by the frame alone.
    #[test]
    fn dabs_fall_a_quarter_radius_apart() {
        let settings = BrushSettings { radius: 4.0, ..BrushSettings::default() };
        assert!((settings.spacing() - 1.0).abs() < f32::EPSILON);
        assert!(dab_due(None, [3.0, 3.0], settings.spacing()));
        assert!(!dab_due(Some([3.0, 3.0]), [3.5, 3.5], settings.spacing()), "0.71 m");
        assert!(dab_due(Some([3.0, 3.0]), [3.0, 4.0], settings.spacing()), "1 m");
    }

    /// A hole or navigation brush under half strength is refused, by its field, and pressure never takes one there;
    /// any other brush's dab is its strength times the pressure.
    #[test]
    fn bits_take_half_strength_and_pressure_scales_the_rest() {
        let hole = BrushSettings {
            paints: Paints::Terrain(Edit::Hole(true)),
            strength: 0.4,
            ..BrushSettings::default()
        };
        let why = hole.check().expect_err("under half");
        assert!(why.contains("`brush.strength`"), "{why}");
        let navigation =
            BrushSettings { paints: Paints::Terrain(Edit::Navigation(false)), strength: 0.8, ..hole.clone() };
        navigation.check().expect("half or more");
        assert!((navigation.dab_strength(0.1) - MIN_BIT_STRENGTH).abs() < f32::EPSILON);
        let raise = BrushSettings { strength: 0.8, ..BrushSettings::default() };
        assert!((raise.dab_strength(0.5) - 0.4).abs() < 1e-6);
        assert!((raise.dab_strength(f32::NAN) - 0.8).abs() < 1e-6, "no pressure is a mouse's");
        let wide = BrushSettings { radius: 0.0, ..BrushSettings::default() };
        assert!(wide.check().expect_err("no radius").contains("`brush.radius`"));
    }

    /// The disc's rings are its radius and its falloff's start about its centre, and a foliage brush has no inner one.
    #[test]
    fn the_disc_rings_its_radius_and_its_falloff() {
        let settings = BrushSettings { radius: 2.0, falloff: 0.25, ..BrushSettings::default() };
        let disc = Disc::of(&settings, Vec3::new(1.0, 3.0, -1.0), None, false);
        assert_eq!((disc.rim.len(), disc.inner.len()), (DISC_POINTS, DISC_POINTS));
        let from = |point: &Vec3| ((point.x - 1.0).hypot(point.z + 1.0), point.y);
        assert!(disc.rim.iter().map(from).all(|(r, y)| (r - 2.0).abs() < 1e-4 && (y - 3.05).abs() < 1e-5));
        assert!(disc.inner.iter().map(from).all(|(r, _)| (r - 1.5).abs() < 1e-4));
        assert_eq!(disc.calls(), 2 * DISC_POINTS);
        let foliage =
            BrushSettings { paints: Paints::Foliage { kind: "fern".to_owned(), density: 0 }, ..settings };
        assert!(Disc::of(&foliage, Vec3::ZERO, None, true).inner.is_empty());
    }
}
