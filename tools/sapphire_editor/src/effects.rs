//! The effects pane's model (M6 T14): which effect of a library the look-dev stage plays, where, at which tier and
//! time; an effect's layers (its emitters, its trail, its mesh layers and its decals) and their curves; and what a
//! curve's key edit writes, worked out and checked here so the pane and a script write the same bytes. The pane is
//! `app::effects`; the stage is the look-dev stage's one, stood by `sapphire_stage::lookdev::stand` from the
//! description a `sapphire_sandbox --look-dev <shot> --effect <name>@<seconds>` capture stands by
//! ([`EffectsView::effect_at`]), drawn by [`crate::viewport`].
//!
//! - **A curve's keys** are `(t, value)` with `t` from 0 to 1, rising, at most [`MAX_KEYS`] (`sapphire_vfx::Curve`):
//!   a key moves between its neighbours (onto one is allowed, as a curve allows; past one is refused), a key is added
//!   at a time with the value the curve has there, so the curve's shape doesn't change until it's moved, and the last
//!   key can't go. Each edit writes the whole curve as its file spells a curve, `[(0.0, 0.05), (1.0, 0.0)]`.
//! - **What it edits is schema 5's (M6 N12):** emitters' modules and curves, the trail, mesh layers and decals, and an
//!   emitter's forces ([`ForceKind`], [`force_numbers`]), its ground ([`GROUND_NUMBERS`]), its events and
//!   sub-emitters ([`events_added`]), its painted sheet, its path and wrap box ([`source_numbers`],
//!   [`WRAP_NUMBERS`]), its stepped timing and its light, and the light it casts (M6 N13, [`LIGHT_NUMBERS`],
//!   [`light_added`]), and whether its particles bend the picture rather than draw, and which way ([`bend_added`],
//!   [`BENDS`]); and a stateless emitter's far opacity and the line it grows along (M6 line 51, [`FAR_LINE`],
//!   [`far_numbers`]), turned off with its far opacity back to 1 as one step. A list the pane adds to or reorders is
//!   written whole,
//!   through reflection as every value is, as a curve is; everything else is a splice of one value. What the library
//!   refuses (a seventh force, a ground on a stateless emitter, an event naming an emitter that isn't a burst, a far
//!   opacity with no far line or past what its opacity allows) is refused by the document, in its own words, and the
//!   text stays.
//! - **What an emitter draws as (M6 N11, [`RENDERS`]):** a quad, a ribbon, a beam, a mesh particle or a bend, picked
//!   whole ([`render_picked`]); a mesh's shape, spin and turning edited in place. Each pick the library would refuse
//!   says so beside it before it's made ([`render_refused`]): a mesh emitter, or an effect's mesh emitters together,
//!   keeping more than N7's 48 alive among the reasons.

use std::sync::Arc;

use sapphire_look::VfxDecalShape;
use sapphire_render::quality::TierId;
use sapphire_stage::lookdev::Shot;
use sapphire_stage::vfx::{EffectAt, EffectPlace, MAX_TICKS};
use sapphire_vfx::{
    BeamEnd, Bend, Curve, Distortion, Effect, EffectLibrary, EffectLight, EmitterDesc, EventTrigger, Force,
    Light, MAX_BEND, MAX_EFFECT_LIGHT_INTENSITY, MAX_EFFECT_LIGHT_RADIUS, MAX_FAR_ALPHA, MAX_KEYS, MeshAlign,
    MeshShape, ParticleEvent, Render, RibbonUv, Sim, Source, Stepping, VfxBudget,
};
use serde::{Deserialize, Serialize};

use crate::look::LookShot;

/// How the effects pane shows the stage.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectsView {
    pub shot: LookShot,
    pub tier: TierId,
    pub place: Place,
    /// The effect playing, by name: none plays the library's first.
    pub effect: Option<String>,
    /// The playhead, ticks of the fixed step since the effect started.
    pub ticks: u32,
    /// How long a loop is, ticks: the playhead goes back to 0 past it.
    pub length: u32,
    /// Whether the playhead moves on with the frames, looping.
    pub playing: bool,
}

/// The look-dev stage's hour the pane stands at: `lookdev-town-day`'s.
pub const HOUR: f32 = 13.0;

/// A loop's length unless a person sets one: two seconds.
pub const LENGTH: u32 = 120;

impl Default for EffectsView {
    /// The hero shot on Desktop-High, on the ground, the first effect at its start, paused, over two seconds.
    fn default() -> Self {
        Self {
            shot: LookShot::Hero,
            tier: TierId::DesktopHigh,
            place: Place::Ground,
            effect: None,
            ticks: 0,
            length: LENGTH,
            playing: false,
        }
    }
}

impl EffectsView {
    /// The stage's shot.
    #[must_use]
    pub const fn shot(&self) -> Shot {
        self.shot.shot()
    }

    /// The effect it plays of `library`: the one it names if the library has it, else the first.
    #[must_use]
    pub fn effect_of<'a>(&self, library: &'a EffectLibrary) -> (usize, &'a Effect) {
        let effects = library.effects();
        let at = self
            .effect
            .as_deref()
            .and_then(|name| effects.iter().position(|effect| effect.name == name))
            .unwrap_or(0);
        (at, &effects[at])
    }

    /// What the stage shows of `library`: the effect, at the place and the playhead, as
    /// `sapphire_sandbox --look-dev <shot> --tier <tier> --effect <name>@<seconds> --effect-place <place>` shows it.
    #[must_use]
    pub fn effect_at(&self, library: Arc<EffectLibrary>) -> EffectAt {
        let effect = self.effect_of(&library).1.name.clone();
        EffectAt { library, effect, place: self.place.place(), ticks: self.ticks.min(MAX_TICKS) }
    }

    /// The playhead `frames` ticks on, back to its start past the loop's end.
    #[must_use]
    pub const fn played(&self, frames: u32) -> u32 {
        let length = if self.length == 0 { 1 } else { self.length };
        (self.ticks + frames) % length
    }
}

/// Where in front of the character the pane plays the effect: the stage's [`EffectPlace`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    /// On the paving beside it.
    #[default]
    Ground,
    /// At the height of its blade's hits, turned to the camera's side.
    Hit,
}

impl Place {
    pub const ALL: [Self; 2] = [Self::Ground, Self::Hit];

    #[must_use]
    pub const fn place(self) -> EffectPlace {
        match self {
            Self::Ground => EffectPlace::Ground,
            Self::Hit => EffectPlace::Hit,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ground => "Ground",
            Self::Hit => "Hit",
        }
    }
}

/// A layer of an effect, by its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Layer {
    Emitter(usize),
    Trail,
    Mesh(usize),
    Decal(usize),
}

impl Layer {
    /// Every layer `effect` has, in the document's order.
    #[must_use]
    pub fn all(effect: &Effect) -> Vec<Self> {
        let mut layers: Vec<Self> = (0..effect.emitters.len()).map(Self::Emitter).collect();
        layers.extend(effect.trail.as_ref().map(|_| Self::Trail));
        layers.extend((0..effect.meshes.len()).map(Self::Mesh));
        layers.extend((0..effect.decals.len()).map(Self::Decal));
        layers
    }

    /// Its path under the effect at `effect`: `effects[2].emitters[0]`.
    #[must_use]
    pub fn path(self, effect: usize) -> String {
        match self {
            Self::Emitter(at) => format!("effects[{effect}].emitters[{at}]"),
            Self::Trail => format!("effects[{effect}].trail?"),
            Self::Mesh(at) => format!("effects[{effect}].meshes[{at}]"),
            Self::Decal(at) => format!("effects[{effect}].decals[{at}]"),
        }
    }

    /// What the tree calls it in `effect`: its kind and its name, if it has one.
    #[must_use]
    pub fn label(self, effect: &Effect) -> String {
        let named = |kind: &str, at: usize, name: Option<&str>| match name.filter(|name| !name.is_empty()) {
            Some(name) => format!("{kind} {name}"),
            None => format!("{kind} {}", at + 1),
        };
        match self {
            Self::Emitter(at) => named("Emitter", at, effect.emitters.get(at).map(|e| e.name.as_str())),
            Self::Trail => "Trail".to_owned(),
            Self::Mesh(at) => named("Mesh", at, effect.meshes.get(at).map(|m| m.name.as_str())),
            Self::Decal(at) => named("Decal", at, effect.decals.get(at).map(|d| d.name.as_str())),
        }
    }

    /// Its curves in `effect`, each by its name, its field under the layer, what it holds and what its keys may be.
    #[must_use]
    pub fn curves(self, effect: &Effect) -> Vec<(&'static str, &'static str, Keys, KeyBounds)> {
        let (any, share) = (KeyBounds::all(Bounds::NOT_NEGATIVE), KeyBounds::all(Bounds::SHARE));
        match self {
            Self::Emitter(at) => effect.emitters.get(at).map_or_else(Vec::new, |emitter| {
                let mut curves = vec![("Size", "size", Keys::of(&emitter.size.0), any)];
                // A bend shows no colour (M6 N13): its strength in its place, through the render's variant.
                if let Render::Bend(distortion) = &emitter.render {
                    let bend = KeyBounds::all(Bounds::to(MAX_BEND));
                    curves.push(("Strength", "render[0].strength", Keys::of(&distortion.strength.0), bend));
                } else {
                    curves.push(("Color", "color", Keys::of_color(&emitter.color.0), any));
                }
                curves.push(("Alpha", "alpha", Keys::of(&emitter.alpha.0), share));
                // The light it casts, over its particles' life (M6 N13).
                if let Some(light) = &emitter.point_light {
                    curves.push(("Light", "point_light?.over_life", Keys::of(&light.over_life.0), any));
                }
                curves
            }),
            Self::Trail => effect.trail.as_ref().map_or_else(Vec::new, |trail| {
                // A trail's alpha ends at 0, or its tail pops as points retire.
                let fading = KeyBounds { last: Bounds::ZERO, ..share };
                vec![
                    ("Width", "width", Keys::of(&trail.width.0), any),
                    ("Color", "color", Keys::of_color(&trail.color.0), any),
                    ("Alpha", "alpha", Keys::of(&trail.alpha.0), fading),
                    ("Core color", "core.color", Keys::of_color(&trail.core.color.0), any),
                ]
            }),
            Self::Mesh(at) => effect.meshes.get(at).map_or_else(Vec::new, |mesh| {
                let mut curves = vec![("Scale", "scale", Keys::of_color(&mesh.scale.0), any)];
                // A layer that only bends leaves its colour out: there's no curve to edit.
                if !mesh.color.0.is_empty() {
                    curves.push(("Color", "color", Keys::of_color(&mesh.color.0), any));
                }
                curves.push(("Alpha", "alpha", Keys::of(&mesh.alpha.0), share));
                if let Some(erosion) = &mesh.erosion {
                    curves.push(("Erosion", "erosion?.threshold", Keys::of(&erosion.threshold.0), share));
                }
                if let Some(distortion) = &mesh.distortion {
                    let bend = KeyBounds::all(Bounds::to(MAX_BEND));
                    curves.push(("Strength", "distortion?.strength", Keys::of(&distortion.strength.0), bend));
                }
                curves
            }),
            Self::Decal(at) => effect.decals.get(at).map_or_else(Vec::new, |decal| {
                vec![
                    ("Fill", "fill", Keys::of(&decal.fill.0), share),
                    ("Color", "color", Keys::of_color(&decal.color.0), any),
                    ("Alpha", "alpha", Keys::of(&decal.alpha.0), share),
                ]
            }),
        }
    }

    /// Its plain numbers in `effect`, each by its name, its field under the layer, its value and what it may be:
    /// what the pane edits by dragging, besides its curves. The rest of its fields are Properties'.
    #[must_use]
    pub fn numbers(self, effect: &Effect) -> Vec<(&'static str, &'static str, f32, Bounds)> {
        use Bounds as B;
        match self {
            Self::Emitter(at) => effect.emitters.get(at).map_or_else(Vec::new, |emitter| {
                let (lifetime, speed) = (emitter.lifetime, emitter.motion.speed);
                // A sub-emitter starts at its event, with no delay.
                let fired = effect
                    .emitters
                    .iter()
                    .any(|other| other.events.iter().any(|e| e.emitter == emitter.name));
                vec![
                    ("Delay", "delay", emitter.delay, if fired { B::ZERO } else { B::NOT_NEGATIVE }),
                    ("Lifetime, least", "lifetime[0]", lifetime.0, B::new(B::ABOVE_ZERO.low, lifetime.1)),
                    ("Lifetime, most", "lifetime[1]", lifetime.1, B::new(lifetime.0, f32::MAX)),
                    ("Speed, least", "motion.speed[0]", speed.0, B::to(speed.1)),
                    ("Speed, most", "motion.speed[1]", speed.1, B::new(speed.0, f32::MAX)),
                    ("Spread", "motion.spread", emitter.motion.spread, B::to(180.0)),
                    ("Gravity", "motion.gravity", emitter.motion.gravity, B::FINITE),
                    ("Drag", "motion.drag", emitter.motion.drag, B::NOT_NEGATIVE),
                    ("Additive", "additive", emitter.additive, B::SHARE),
                    ("Soft", "soft", emitter.soft, B::ABOVE_ZERO),
                ]
            }),
            Self::Trail => effect.trail.as_ref().map_or_else(Vec::new, |trail| {
                vec![
                    ("Lifetime", "lifetime", trail.lifetime, B::ABOVE_ZERO),
                    ("Glow reach", "glow_reach", trail.glow_reach, B::ABOVE_ZERO),
                    ("Additive", "additive", trail.additive, B::SHARE),
                    ("Soft", "soft", trail.soft, B::ABOVE_ZERO),
                    ("Start fade", "start_fade", trail.start_fade, B::NOT_NEGATIVE),
                ]
            }),
            Self::Mesh(at) => effect.meshes.get(at).map_or_else(Vec::new, |mesh| {
                vec![
                    ("Delay", "delay", mesh.delay, B::NOT_NEGATIVE),
                    ("Lifetime", "lifetime", mesh.lifetime, B::ABOVE_ZERO),
                    ("Spin", "spin", mesh.spin, B::FINITE),
                    ("Additive", "additive", mesh.additive, B::SHARE),
                    ("Soft", "soft", mesh.soft, B::ABOVE_ZERO),
                ]
            }),
            Self::Decal(at) => effect.decals.get(at).map_or_else(Vec::new, |decal| {
                let size = VfxDecalShape::from(decal.shape).size();
                vec![
                    ("Delay", "delay", decal.delay, B::NOT_NEGATIVE),
                    ("Lifetime", "lifetime", decal.lifetime, B::ABOVE_ZERO),
                    ("Linger", "linger", decal.linger, B::NOT_NEGATIVE),
                    ("Outline", "outline", decal.outline, B::to(size * 0.5)),
                    ("Body", "body", decal.body, B::SHARE),
                    ("Noise", "noise", decal.noise, B::to(size * 0.25)),
                ]
            }),
        }
    }
}

/// What a layer's number, or each number of a curve's key, may be, as the effects library's check holds it (each
/// layer's `problem` in `sapphire_vfx`): from `low` to `high`, both kept. The pane holds what a drag writes to it:
/// a library that doesn't read refuses every edit the pane makes after, the rest of that drag's included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub low: f32,
    pub high: f32,
}

impl Bounds {
    /// Any finite number.
    pub const FINITE: Self = Self { low: f32::MIN, high: f32::MAX };
    /// 0 or more.
    pub const NOT_NEGATIVE: Self = Self { low: 0.0, high: f32::MAX };
    /// Above 0: from a thousandth, the finest the pane writes.
    pub const ABOVE_ZERO: Self = Self { low: 0.001, high: f32::MAX };
    /// A share, 0 to 1.
    pub const SHARE: Self = Self { low: 0.0, high: 1.0 };
    /// 0 alone.
    pub const ZERO: Self = Self { low: 0.0, high: 0.0 };

    /// From `low` to `high`, or to `low` alone if `high` is under it.
    #[must_use]
    pub const fn new(low: f32, high: f32) -> Self {
        Self { low, high: high.max(low) }
    }

    /// From 0 to `high`.
    #[must_use]
    pub const fn to(high: f32) -> Self {
        Self::new(0.0, high)
    }

    /// `value` held to them.
    #[must_use]
    pub const fn clamp(self, value: f32) -> f32 {
        value.clamp(self.low, self.high)
    }

    /// As a drag's range, for egui's `DragValue`.
    #[must_use]
    pub fn range(self) -> std::ops::RangeInclusive<f64> {
        f64::from(self.low)..=f64::from(self.high)
    }
}

/// What a curve's keys may be: each number of each key within `every`, and of the last key within `last`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyBounds {
    pub every: Bounds,
    pub last: Bounds,
}

impl KeyBounds {
    /// The same for every key.
    #[must_use]
    pub const fn all(every: Bounds) -> Self {
        Self { every, last: every }
    }

    /// Key `key`'s of a curve of `count` keys.
    #[must_use]
    pub const fn of(self, key: usize, count: usize) -> Bounds {
        if key + 1 == count { self.last } else { self.every }
    }
}

/// A kind of force on an emitter's particles (M6 N2's [`Force`]), as the pane adds one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceKind {
    Wind,
    Noise,
    Vortex,
    Attract,
    LimitSpeed,
}

impl ForceKind {
    pub const ALL: [Self; 5] = [Self::Wind, Self::Noise, Self::Vortex, Self::Attract, Self::LimitSpeed];

    /// Its variant's name, as the file spells it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Wind => "Wind",
            Self::Noise => "Noise",
            Self::Vortex => "Vortex",
            Self::Attract => "Attract",
            Self::LimitSpeed => "LimitSpeed",
        }
    }

    #[must_use]
    pub const fn of(force: &Force) -> Self {
        match force {
            Force::Wind { .. } => Self::Wind,
            Force::Noise { .. } => Self::Noise,
            Force::Vortex { .. } => Self::Vortex,
            Force::Attract { .. } => Self::Attract,
            Force::LimitSpeed { .. } => Self::LimitSpeed,
        }
    }

    /// What one starts as when the pane adds it: numbers the library allows, each a force a person sees act, where
    /// a blank one (a noise of no cells a meter) wouldn't read.
    #[must_use]
    pub const fn start(self) -> Force {
        match self {
            Self::Wind => Force::Wind { response: 1.0 },
            Self::Noise => Force::Noise { strength: 1.0, frequency: 1.0, octaves: 1, drift: 0.0 },
            Self::Vortex => Force::Vortex { axis: [0.0, 1.0, 0.0], strength: 1.0, pull: 0.0 },
            Self::Attract => Force::Attract { point: [0.0, 0.5, 0.0], strength: 1.0, kill_radius: 0.0 },
            Self::LimitSpeed => Force::LimitSpeed { max: 4.0 },
        }
    }
}

/// A force's plain numbers, each by its name, its field under the emitter's `forces[at]` (`.strength`,
/// `.axis[1]`), its value and what it may be, as the library's check holds it: what the pane drags. A noise's
/// octaves, 1 or 2, are picked, not dragged.
#[must_use]
pub fn force_numbers(force: &Force) -> Vec<(&'static str, &'static str, f32, Bounds)> {
    use Bounds as B;
    match *force {
        Force::Wind { response } => vec![("Response", ".response", response, B::NOT_NEGATIVE)],
        Force::Noise { strength, frequency, drift, .. } => vec![
            ("Strength", ".strength", strength, B::FINITE),
            ("Frequency", ".frequency", frequency, B::ABOVE_ZERO),
            ("Drift", ".drift", drift, B::NOT_NEGATIVE),
        ],
        Force::Vortex { axis, strength, pull } => vec![
            ("Axis, x", ".axis[0]", axis[0], B::FINITE),
            ("Axis, y", ".axis[1]", axis[1], B::FINITE),
            ("Axis, z", ".axis[2]", axis[2], B::FINITE),
            ("Strength", ".strength", strength, B::FINITE),
            ("Pull", ".pull", pull, B::FINITE),
        ],
        Force::Attract { point, strength, kill_radius } => vec![
            ("Point, x", ".point[0]", point[0], B::FINITE),
            ("Point, y", ".point[1]", point[1], B::FINITE),
            ("Point, z", ".point[2]", point[2], B::FINITE),
            ("Strength", ".strength", strength, B::FINITE),
            ("Kill radius", ".kill_radius", kill_radius, B::NOT_NEGATIVE),
        ],
        Force::LimitSpeed { max } => vec![("Most speed", ".max", max, B::ABOVE_ZERO)],
    }
}

/// `forces` with a `kind` added after them: the list the pane writes whole. A seventh is the library's to refuse.
#[must_use]
pub fn forces_added(forces: &[Force], kind: ForceKind) -> Vec<Force> {
    let mut added = forces.to_vec();
    added.push(kind.start());
    added
}

/// `forces` with the one at `from` moved to `to`, the rest in their order, or none if either isn't a place in
/// them or they're the same: an order changes what each force acts on (a speed limit after a vortex holds the
/// vortex's speed, before it doesn't).
#[must_use]
pub fn forces_moved(forces: &[Force], from: usize, to: usize) -> Option<Vec<Force>> {
    if from == to || from >= forces.len() || to >= forces.len() {
        return None;
    }
    let mut moved = forces.to_vec();
    let force = moved.remove(from);
    moved.insert(to, force);
    Some(moved)
}

/// A ground's numbers under the emitter (M6 N2's [`Ground`](sapphire_vfx::Ground)): each a share.
pub const GROUND_NUMBERS: [(&str, &str); 2] =
    [("Bounce", "collide?.bounce"), ("Friction", "collide?.friction")];

/// `events` with one on `on` firing the sub-emitter `emitter` added after them, inheriting none of the particle's
/// velocity: the list the pane writes whole. What the library refuses of it (a fourth, an emitter that isn't a
/// burst with no delay, a collision with no ground, a chain three deep) is the library's to say.
#[must_use]
pub fn events_added(events: &[ParticleEvent], on: EventTrigger, emitter: &str) -> Vec<ParticleEvent> {
    let mut added = events.to_vec();
    added.push(ParticleEvent { on, emitter: emitter.to_owned(), inherit: 0.0 });
    added
}

/// The triggers an event may fire on, by their variants' names.
pub const TRIGGERS: [(EventTrigger, &str); 3] =
    [(EventTrigger::Birth, "Birth"), (EventTrigger::Death, "Death"), (EventTrigger::Collide, "Collide")];

/// The places an emitter's particles may be born in (M6 N8a's among them), by their variants' names.
pub const SOURCES: [&str; 7] = ["Point", "Sphere", "Disc", "Ring", "Cone", "Box", "Line"];

/// Its variant's name.
#[must_use]
pub const fn source_name(source: &Source) -> &'static str {
    match source {
        Source::Point => "Point",
        Source::Sphere(_) => "Sphere",
        Source::Disc(_) => "Disc",
        Source::Ring { .. } => "Ring",
        Source::Cone { .. } => "Cone",
        Source::Box(_) => "Box",
        Source::Line(_) => "Line",
    }
}

/// A source's numbers, each by its name, its field under the emitter (`source[0]` for a tuple variant's), its value
/// and what it may be. A blank variant (each number 0) reads, so a pick is a variant's blank and these move it.
#[must_use]
pub fn source_numbers(source: &Source) -> Vec<(&'static str, &'static str, f32, Bounds)> {
    use Bounds as B;
    match *source {
        Source::Point => Vec::new(),
        Source::Sphere(radius) | Source::Disc(radius) => {
            vec![("Radius", "source[0]", radius, B::NOT_NEGATIVE)]
        }
        Source::Ring { radius, width } => vec![
            ("Radius", "source.radius", radius, B::NOT_NEGATIVE),
            ("Width", "source.width", width, B::NOT_NEGATIVE),
        ],
        Source::Cone { angle, length } => vec![
            // Under 90 degrees, as a thousandth is the finest the pane writes.
            ("Angle", "source.angle", angle, B::to(89.999)),
            ("Length", "source.length", length, B::NOT_NEGATIVE),
        ],
        Source::Box(half) => vec![
            ("Half, x", "source[0][0]", half[0], B::NOT_NEGATIVE),
            ("Half, y", "source[0][1]", half[1], B::NOT_NEGATIVE),
            ("Half, z", "source[0][2]", half[2], B::NOT_NEGATIVE),
        ],
        Source::Line(length) => vec![("Length", "source[0]", length, B::NOT_NEGATIVE)],
    }
}

/// A stateless emitter's wrap box's half extents under the emitter (M6 N8a): each above 0.
pub const WRAP_NUMBERS: [(&str, &str); 3] =
    [("Wrap, half x", "wrap?[0]"), ("Wrap, half y", "wrap?[1]"), ("Wrap, half z", "wrap?[2]")];

/// A wrap box an emitter starts with when the pane turns it on: a room's worth about the centre.
pub const WRAP: [f32; 3] = [2.0, 2.0, 2.0];

/// The far line a stateless emitter starts with when the pane turns its far opacity on (M6 line 51): the falls'
/// haze's, from 80 to 140 m, inert until its far opacity moves from 1.
pub const FAR_LINE: [f32; 2] = [80.0, 140.0];

/// A stateless emitter's far opacity and its far line's ends under the emitter (M6 line 51), each by its name, its
/// field, its value and what it may be, while it has a line; none while it hasn't. The far opacity is held to what
/// the library takes, to the f32: 0 to [`MAX_FAR_ALPHA`], and its opacity curve's highest key times it at most 1. The
/// line's ends are the pane's convention, inside the library's rule that a line grows: a thousandth apart at least, or
/// a step of their own precision where a thousandth is finer than that, so the gap never closes.
#[must_use]
pub fn far_numbers(emitter: &EmitterDesc) -> Vec<(&'static str, &'static str, f32, Bounds)> {
    let Some([from, to]) = emitter.far_line else { return Vec::new() };
    let peak = emitter.alpha.0.iter().fold(0.0_f32, |peak, &(_, alpha)| peak.max(alpha));
    let mut most = MAX_FAR_ALPHA.min(peak.recip());
    // The library multiplies in f32, and the rounded inverse can land either side of its top: step down to a value
    // whose product with the peak is at most 1, then up to the last one.
    while peak * most > 1.0 {
        most = most.next_down();
    }
    while most.next_up() <= MAX_FAR_ALPHA && peak * most.next_up() <= 1.0 {
        most = most.next_up();
    }
    vec![
        ("Far opacity", "far_alpha", emitter.far_alpha, Bounds::to(most)),
        ("Far from", "far_line?[0]", from, Bounds::to((to - 0.001).min(to.next_down()))),
        ("Far to", "far_line?[1]", to, Bounds::new((from + 0.001).max(from.next_up()), f32::MAX)),
    ]
}

/// The light an emitter casts (M6 N13)'s numbers under the emitter, each by its name and what it may be.
pub const LIGHT_NUMBERS: [(&str, &str, Bounds); 5] = [
    ("Light intensity", "point_light?.intensity", Bounds::to(MAX_EFFECT_LIGHT_INTENSITY)),
    ("Light radius", "point_light?.radius", Bounds::new(0.001, MAX_EFFECT_LIGHT_RADIUS)),
    ("Light red", "point_light?.color[0]", Bounds::NOT_NEGATIVE),
    ("Light green", "point_light?.color[1]", Bounds::NOT_NEGATIVE),
    ("Light blue", "point_light?.color[2]", Bounds::NOT_NEGATIVE),
];

/// The light an emitter casts when the pane turns it on (M6 N13): a warm glow reaching a few metres, whole over its
/// particles' life and gone as they die.
#[must_use]
pub fn light_added() -> EffectLight {
    EffectLight {
        color: [1.0, 0.6, 0.3],
        intensity: 4.0,
        radius: 4.0,
        over_life: Curve(vec![(0.0, 1.0), (0.8, 1.0), (1.0, 0.0)]),
    }
}

/// How an emitter's particles bend the picture when the pane turns it on (M6 N13, `Render::Bend`): a heat haze's
/// shimmer, a little less as they age. The pane picks its way among [`BENDS`].
#[must_use]
pub fn bend_added() -> Distortion {
    Distortion { bend: Bend::Shimmer, strength: Curve(vec![(0.0, 0.006), (1.0, 0.004)]) }
}

/// The ways a particle's bend may go, by their variants' names (M6 N13).
pub const BENDS: [(Bend, &str); 2] = [(Bend::Outward, "Outward"), (Bend::Shimmer, "Shimmer")];

/// Its light's numbers' values, in [`LIGHT_NUMBERS`]' order.
#[must_use]
pub fn light_values(light: &EffectLight) -> [f32; 5] {
    [light.intensity, light.radius, light.color[0], light.color[1], light.color[2]]
}

/// The lights an emitter may take (N5's banded among them), by their variants' names.
pub const LIGHTS: [(Light, &str); 3] =
    [(Light::Emissive, "Emissive"), (Light::Lit, "Lit"), (Light::Banded, "Banded")];

/// What an emitter may draw each particle as (M6 N6, N7, N13; the pane's picker, M6 N11), by its variants' names.
pub const RENDERS: [&str; 5] = ["Sprite", "Ribbon", "Beam", "Mesh", "Bend"];

/// The shapes a mesh particle may take (M6 N7), by their variants' names: an effect mesh's, or a small solid's.
pub const MESH_SHAPES: [(MeshShape, &str); 9] = [
    (MeshShape::Shard, "Shard"),
    (MeshShape::Petal, "Petal"),
    (MeshShape::Chip, "Chip"),
    (MeshShape::SlashArc, "SlashArc"),
    (MeshShape::Ring, "Ring"),
    (MeshShape::Column, "Column"),
    (MeshShape::Dome, "Dome"),
    (MeshShape::Card, "Card"),
    (MeshShape::Bolt, "Bolt"),
];

/// How a mesh particle may turn (M6 N7), by their variants' names.
pub const MESH_ALIGNS: [(MeshAlign, &str); 2] =
    [(MeshAlign::Tumble, "Tumble"), (MeshAlign::Velocity, "Velocity")];

/// A mesh particle's spin under the emitter, its least and most, radians a second.
pub const SPIN_NUMBERS: [(&str, &str); 2] =
    [("Spin, least", "render.spin[0]"), ("Spin, most", "render.spin[1]")];

/// `render`'s name in [`RENDERS`].
#[must_use]
pub fn render_name(render: &Render) -> &'static str {
    match render {
        Render::Sprite => "Sprite",
        Render::Ribbon { .. } => "Ribbon",
        Render::Beam { .. } => "Beam",
        Render::Mesh { .. } => "Mesh",
        Render::Bend(_) => "Bend",
    }
}

/// What an emitter draws as when the pane picks `name` from [`RENDERS`]: a quad; a ribbon its whole width along
/// its length; a beam to its cue's target in 12 stretches, straight; shards tumbling, still; a bend as "Bends the
/// picture" lays one ([`bend_added`]).
#[must_use]
pub fn render_picked(name: &str) -> Option<Render> {
    match name {
        "Sprite" => Some(Render::Sprite),
        "Ribbon" => Some(Render::Ribbon { width: Curve(vec![(0.0, 1.0)]), uv: RibbonUv::default() }),
        "Beam" => Some(Render::Beam { to: BeamEnd::Target, segments: 12, jitter: 0.0 }),
        "Mesh" => Some(Render::Mesh { shape: MeshShape::Shard, spin: (0.0, 0.0), align: MeshAlign::Tumble }),
        "Bend" => Some(Render::Bend(bend_added())),
        _ => None,
    }
}

/// Why the library would refuse `effect` with its emitter `at` drawn as `render`, in its words, if it would: what
/// the picker warns of beside a pick before it's made (a mesh emitter keeping more than 48 alive, alone or with the
/// effect's others; a strip or a mesh on the stateless path, with a sheet or with light it can't take).
#[must_use]
pub fn render_refused(effect: &Effect, at: usize, render: Render) -> Option<String> {
    let mut picked = effect.clone();
    picked.emitters.get_mut(at)?.render = render;
    EffectLibrary::new(vec![picked]).err().map(|why| why.to_string())
}

/// Whether an emitter drawing as `render` takes `light`, as its document says: a quad any, a strip (M6 N6b) or a mesh
/// (M6 N7) its own or banded, a bend its own (M6 N13). The pane offers these alone.
#[must_use]
pub fn takes_light(render: &Render, light: Light) -> bool {
    match render {
        Render::Sprite => true,
        Render::Ribbon { .. } | Render::Beam { .. } | Render::Mesh { .. } => light != Light::Lit,
        Render::Bend(_) => light == Light::Emissive,
    }
}

/// How an emitter's look may be timed (M6 N5): every frame, or on a drawing clock's ones, twos or threes.
pub const STEPS: [(Option<Stepping>, &str); 4] = [
    (None, "Every frame"),
    (Some(Stepping::Ones), "Ones"),
    (Some(Stepping::Twos), "Twos"),
    (Some(Stepping::Threes), "Threes"),
];

/// A painted sheet's document's suffix, in any case (M6 N4a: `sapphire_pipeline`'s `effect_sheet::SOURCE_SUFFIX`,
/// whose rule this is).
const SHEET_SUFFIX: &str = ".sheet.ron";

/// A painted sheet's name, its file's less `.sheet.ron`, if `path` is a sheet's document: what an emitter's
/// `sheet` names by its sidecar's ID. Compared in place, with nothing allocated.
#[must_use]
pub fn sheet_name(path: &std::path::Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let cut = name.len().checked_sub(SHEET_SUFFIX.len())?;
    name.as_bytes()[cut..].eq_ignore_ascii_case(SHEET_SUFFIX.as_bytes()).then(|| &name[..cut])
}

/// What an emitter of a library of schema 5 has, as the emitter's view says it at its head (M6 N12): its forces,
/// a ground, events, a painted sheet, the stateless path, a step.
#[must_use]
pub fn emitter_terms(emitter: &EmitterDesc) -> Vec<String> {
    let mut has = Vec::new();
    if !emitter.forces.is_empty() {
        has.push(format!("{} forces", emitter.forces.len()));
    }
    if emitter.collide.is_some() {
        has.push("a ground".to_owned());
    }
    if !emitter.events.is_empty() {
        has.push(format!("{} events", emitter.events.len()));
    }
    if emitter.sheet.is_some() {
        has.push("a painted sheet".to_owned());
    }
    if emitter.sim == Sim::Stateless {
        has.push(if emitter.wrap.is_some() { "stateless, wrapping" } else { "stateless" }.to_owned());
    }
    if let Some(step) = emitter.step {
        has.push(format!("on {}", STEPS.iter().find(|(s, _)| *s == Some(step)).map_or("", |(_, n)| n)));
    }
    if emitter.point_light.is_some() {
        has.push("a light".to_owned());
    }
    if emitter.render.is_bend() {
        has.push("a bend".to_owned());
    }
    // A line beside a far opacity of 1 changes nothing, so it's left unsaid.
    if let Some([from, to]) = emitter.far_line
        && emitter.far_alpha.to_bits() != 1.0_f32.to_bits()
    {
        has.push(format!("opacity times {} from {from} to {to} m", emitter.far_alpha));
    }
    has
}

/// A curve's keys, as the widget handles them: each a time and a value of one number or three.
#[derive(Clone, Debug, PartialEq)]
pub struct Keys {
    pub keys: Vec<(f32, Vec<f32>)>,
    /// Whether each value is a colour's three numbers (or a scale's), not one.
    pub color: bool,
}

impl Keys {
    #[must_use]
    pub fn of(keys: &[(f32, f32)]) -> Self {
        Self { keys: keys.iter().map(|(t, value)| (*t, vec![*value])).collect(), color: false }
    }

    #[must_use]
    pub fn of_color(keys: &[(f32, [f32; 3])]) -> Self {
        Self { keys: keys.iter().map(|(t, value)| (*t, value.to_vec())).collect(), color: true }
    }

    /// How many numbers a value has.
    #[must_use]
    pub const fn width(&self) -> usize {
        if self.color { 3 } else { 1 }
    }

    /// The value at `t`, linear between keys and level past the ends, as the effects crate samples a curve.
    #[must_use]
    pub fn sample(&self, t: f32) -> Vec<f32> {
        if self.keys.is_empty() {
            return vec![0.0; self.width()];
        }
        if self.color {
            let curve =
                Curve(self.keys.iter().map(|(t, value)| (*t, [value[0], value[1], value[2]])).collect());
            curve.sample(t).to_vec()
        } else {
            let curve: Curve<f32> = Curve(self.keys.iter().map(|(t, value)| (*t, value[0])).collect());
            vec![curve.sample(t)]
        }
    }

    /// One number of the value at `t` ([`Self::sample`]'s `channel`), worked out over the keys as they are, with
    /// nothing allocated: what the curve widget draws its line from, 65 times a channel a frame while it plays.
    #[must_use]
    pub fn at(&self, t: f32, channel: usize) -> f32 {
        let Some((first, rest)) = self.keys.split_first() else {
            return 0.0;
        };
        let mut previous = first;
        if t <= previous.0 {
            return previous.1[channel];
        }
        for key in rest {
            if t <= key.0 {
                let span = key.0 - previous.0;
                let share = if span > 0.0 { (t - previous.0) / span } else { 1.0 };
                let (a, b) = (previous.1[channel], key.1[channel]);
                return a + (b - a) * share;
            }
            previous = key;
        }
        previous.1[channel]
    }

    /// The keys as a document spells a curve: `[(0.0, 0.05), (1.0, 0.0)]`, a colour `(4.5, 3.6, 2.2)`.
    #[must_use]
    pub fn literal(&self) -> String {
        let keys: Vec<String> = self
            .keys
            .iter()
            .map(|(t, value)| match value.as_slice() {
                [one] => format!("({t:?}, {one:?})"),
                many => {
                    let parts: Vec<String> = many.iter().map(|part| format!("{part:?}")).collect();
                    format!("({t:?}, ({}))", parts.join(", "))
                }
            })
            .collect();
        format!("[{}]", keys.join(", "))
    }

    /// Key `key` moved to time `t` with `value`, or why not: a key past its neighbour, a time outside 0 to 1, a value
    /// that isn't finite or isn't the curve's width.
    pub fn moved(&self, key: usize, t: f32, value: &[f32]) -> Result<Self, String> {
        let Some(old) = self.keys.get(key) else {
            return Err(format!("the curve has no key {key}: it has {}", self.keys.len()));
        };
        check(t, value, self.width())?;
        if (old.0.to_bits(), &old.1) == (t.to_bits(), &value.to_vec()) {
            return Err("the key is there already".to_owned());
        }
        if let Some(before) = key.checked_sub(1).and_then(|before| self.keys.get(before))
            && t < before.0
        {
            return Err(format!("{t} is before the key before it, at {}: a key keeps its place", before.0));
        }
        if let Some(after) = self.keys.get(key + 1)
            && t > after.0
        {
            return Err(format!("{t} is past the key after it, at {}: a key keeps its place", after.0));
        }
        let mut keys = self.clone();
        keys.keys[key] = (t, value.to_vec());
        Ok(keys)
    }

    /// A key added at time `t` with the value the curve has there, so its shape holds, and where it went; or why not:
    /// a curve with no keys (a layer that only bends has no colour), a curve of [`MAX_KEYS`] already, or a time
    /// outside 0 to 1. A key at a time a key has goes before the first key there: at a step, the curve reads the
    /// earlier key's value at the step itself, which the new key holds, and the step stays where it was.
    pub fn added(&self, t: f32) -> Result<(Self, usize), String> {
        if self.keys.is_empty() {
            return Err("the curve has no keys to shape a new one by: this layer draws no light, so give it a colour \
                 first"
                .to_owned());
        }
        if self.keys.len() >= MAX_KEYS {
            return Err(format!("a curve holds at most {MAX_KEYS} keys"));
        }
        let value = self.sample(t);
        check(t, &value, self.width())?;
        let at = self.keys.iter().position(|(time, _)| *time >= t).unwrap_or(self.keys.len());
        let mut keys = self.clone();
        keys.keys.insert(at, (t, value));
        Ok((keys, at))
    }

    /// Key `key` taken out, or why not: it's the curve's last.
    pub fn removed(&self, key: usize) -> Result<Self, String> {
        if key >= self.keys.len() {
            return Err(format!("the curve has no key {key}: it has {}", self.keys.len()));
        }
        if self.keys.len() == 1 {
            return Err("a curve needs at least one key".to_owned());
        }
        let mut keys = self.clone();
        keys.keys.remove(key);
        Ok(keys)
    }

    /// Key `key`'s time as a drag writes it: `t` held between its neighbours' times and to 0 to 1, at a thousandth.
    /// A first key at 0 and a last key at 1 keep their times, so a drag on either moves only its value: a first key
    /// dragged sideways would otherwise leave t = 0, and the curve would hold its first value flat up to it. An end
    /// key off its bound (a key added past the last, a first key a file left at 0.3) is held as any key is, so a drag
    /// can still bring it to its bound.
    #[must_use]
    pub fn dragged_time(&self, key: usize, t: f32) -> f32 {
        if let Some((own, _)) = self.keys.get(key)
            && ((key == 0 && *own <= 0.0) || (key + 1 == self.keys.len() && *own >= 1.0))
        {
            return *own;
        }
        let low = key.checked_sub(1).and_then(|before| self.keys.get(before)).map_or(0.0, |key| key.0);
        let high = self.keys.get(key + 1).map_or(1.0, |key| key.0);
        let t = ((t * 1000.0).round() / 1000.0).clamp(0.0, 1.0);
        t.clamp(low, high.max(low))
    }
}

/// Why `t` and `value` can't be a key of a curve `width` numbers wide, if they can't.
fn check(t: f32, value: &[f32], width: usize) -> Result<(), String> {
    if !(0.0..=1.0).contains(&t) {
        return Err(format!("a key's time is from 0 to 1, not {t}"));
    }
    if value.len() != width {
        return Err(format!("a key of this curve has {width} numbers, not {}", value.len()));
    }
    if value.iter().any(|part| !part.is_finite()) {
        return Err("a key's value is a number".to_owned());
    }
    Ok(())
}

/// The tier's name as the pane's picker shows it, with what its effects may hold, by world (M6 N10): combat's row,
/// which the stage plays the effect within, and the world's, which a placed effect plays within in a zone; each
/// with the distances past which an effect's particles thin and stop.
#[must_use]
pub fn budget_line(tier: TierId) -> String {
    let (combat, world) = (sapphire_stage::vfx::budget(tier), sapphire_world::effects::world_budget(tier));
    let row = |budget: VfxBudget| {
        format!(
            "{} particles, {} stateless instances, {} events a step, thinned past {} m and stopped past {} m",
            budget.max_particles,
            budget.max_stateless,
            budget.max_events,
            budget.levels.thin,
            budget.levels.stop
        )
    };
    format!(
        "{}: combat at most {}; {} meshes, {} decals, {} bends. The world at most {}",
        tier.name(),
        row(combat),
        combat.max_meshes,
        combat.max_decals,
        combat.max_distortions,
        row(world)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M6 N6b: the pane offers an emitter the lights its document takes, by how it draws: a strip or a mesh (M6 N7)
    /// its own or banded, a bend its own, a quad any.
    #[test]
    fn the_pane_offers_the_lights_a_document_takes() {
        let shipped = EffectLibrary::default_effects();
        let emitters =
            [("hit_spark", 0), ("energy_ribbon", 0), ("arc_beam", 0), ("heat_haze", 0), ("ice_shards", 1)];
        for (effect, emitter) in emitters {
            let id = shipped.find(effect).expect("a shipped effect");
            let render = &shipped.effect(id).expect("there").emitters[emitter].render;
            assert_eq!(
                render.is_mesh(),
                effect == "ice_shards",
                "{effect}: its shards are mesh particles (M6 N7)"
            );
            for (light, name) in LIGHTS {
                let mut effects = shipped.effects().to_vec();
                let desc = &mut effects[usize::from(id.0)].emitters[emitter];
                desc.light = light;
                let offered = takes_light(&desc.render, light);
                assert_eq!(EffectLibrary::new(effects).is_ok(), offered, "{effect} {name}");
            }
        }
    }

    fn size() -> Keys {
        Keys::of(&[(0.0, 0.04), (0.2, 0.24), (1.0, 0.07)])
    }

    /// A curve writes as a document spells it, one number or three.
    #[test]
    fn a_curve_writes_as_its_file_spells_it() {
        assert_eq!(size().literal(), "[(0.0, 0.04), (0.2, 0.24), (1.0, 0.07)]");
        let color = Keys::of_color(&[(0.0, [4.5, 3.6, 2.2]), (1.0, [2.4, 1.1, 0.4])]);
        assert_eq!(color.literal(), "[(0.0, (4.5, 3.6, 2.2)), (1.0, (2.4, 1.1, 0.4))]");
    }

    /// A key moves between its neighbours, onto one but not past it, within 0 to 1.
    #[test]
    fn a_key_moves_between_its_neighbours() {
        let keys = size();
        let moved = keys.moved(1, 0.5, &[0.3]).expect("between");
        assert_eq!(moved.keys[1], (0.5, vec![0.3]));
        assert!(keys.moved(1, 1.0, &[0.3]).is_ok(), "onto a neighbour");
        assert!(keys.moved(1, 1.01, &[0.3]).is_err());
        assert!(keys.moved(2, 0.1, &[0.3]).unwrap_err().contains("before"));
        assert!(keys.moved(0, 0.3, &[0.3]).unwrap_err().contains("past"));
        assert!(keys.moved(1, 0.5, &[f32::NAN]).is_err());
        assert!(keys.moved(1, 0.5, &[0.1, 0.2, 0.3]).is_err(), "one number");
        assert!(keys.moved(3, 0.5, &[0.3]).is_err());
        assert_eq!(keys.dragged_time(1, 0.9), 0.9);
        assert_eq!(keys.dragged_time(1, 1.4), 1.0);
        assert_eq!(keys.dragged_time(1, -0.2), 0.0);
        assert_eq!(keys.dragged_time(1, 0.12345), 0.123);
    }

    /// A drag on a curve's first key at 0 or its last at 1 moves only its value: its time stays wherever the pointer
    /// goes (a review dragged a first key to 0.3).
    #[test]
    fn end_keys_keep_their_times_under_a_drag() {
        let keys = size();
        for t in [-0.2, 0.0, 0.05, 0.3, 1.4] {
            assert_eq!(keys.dragged_time(0, t), 0.0, "the first key, dragged to {t}");
            assert_eq!(keys.dragged_time(2, t), 1.0, "the last key, dragged to {t}");
        }
        let one = Keys::of(&[(0.0, 1.0)]);
        assert_eq!(one.dragged_time(0, 0.9), 0.0, "a lone key at 0 is both ends");
    }

    /// An end key off its bound is held as any key is, so a drag brings it to its bound: a last key added past the
    /// last at 0.6 goes to 1, a first key a file left at 0.3 goes to 0, each kept off its neighbour.
    #[test]
    fn end_keys_off_their_bounds_move_to_them() {
        let added = Keys::of(&[(0.0, 0.04), (0.6, 0.07)]);
        assert_eq!(added.dragged_time(1, 1.4), 1.0, "the last key, out to 1");
        assert_eq!(added.dragged_time(1, 0.8), 0.8);
        assert_eq!(added.dragged_time(1, -0.2), 0.0, "onto the key before it, not past");
        let late = Keys::of(&[(0.3, 0.05), (1.0, 0.008)]);
        assert_eq!(late.dragged_time(0, -0.2), 0.0, "the first key, back to 0");
        assert_eq!(late.dragged_time(0, 0.5), 0.5);
        let lone = Keys::of(&[(0.4, 1.0)]);
        assert_eq!(lone.dragged_time(0, 0.9), 0.9, "a lone key off both bounds moves");
    }

    /// A key added keeps the curve's shape, goes in its place, and a ninth is refused; the last key stays.
    #[test]
    fn keys_are_added_up_to_eight_and_the_last_stays() {
        let keys = size();
        let (added, at) = keys.added(0.6).expect("room");
        assert_eq!(at, 2);
        assert!((added.keys[2].1[0] - keys.sample(0.6)[0]).abs() < 1e-6);
        for t in [0.0, 0.3, 0.5, 0.7, 1.0] {
            assert!((added.sample(t)[0] - keys.sample(t)[0]).abs() < 1e-6, "the shape holds at {t}");
        }
        let mut full = keys.clone();
        while full.keys.len() < MAX_KEYS {
            full = full.added(0.9).expect("room").0;
        }
        assert!(full.added(0.5).unwrap_err().contains("at most 8"));
        assert!(keys.added(1.5).is_err());
        let one = Keys::of(&[(0.0, 1.0)]);
        assert!(one.removed(0).unwrap_err().contains("at least one"));
        assert_eq!(keys.removed(1).expect("three").keys.len(), 2);
    }

    /// A key added at a step's time goes before the step, so the curve reads as it did either side of it; a curve
    /// with no keys takes none.
    #[test]
    fn a_key_added_at_a_step_keeps_the_step_and_an_empty_curve_takes_none() {
        let step = Keys::of(&[(0.0, 1.0), (0.5, 1.0), (0.5, 4.0), (1.0, 4.0)]);
        let (added, at) = step.added(0.5).expect("room");
        assert_eq!(at, 1);
        assert_eq!(added.keys[1], (0.5, vec![1.0]));
        for t in [0.0, 0.25, 0.49, 0.5, 0.51, 0.75, 1.0] {
            assert_eq!(added.sample(t), step.sample(t), "the shape holds at {t}");
        }
        let empty = Keys::of_color(&[]);
        assert_eq!(empty.sample(0.5), vec![0.0; 3]);
        assert_eq!(empty.at(0.5, 2), 0.0);
        assert!(empty.added(0.5).unwrap_err().contains("no keys"));
    }

    /// A number of the value at a time, worked out with nothing allocated, is the effects crate's sample of it, at
    /// each key's time (a step's included) and between them.
    #[test]
    fn a_curves_number_at_a_time_is_the_effects_crates() {
        let color = Keys {
            keys: vec![
                (0.0, vec![4.5, 3.6, 2.2]),
                (0.4, vec![1.0, 2.0, 0.0]),
                (0.4, vec![0.0, 0.5, 1.0]),
                (1.0, vec![2.4, 1.1, 0.4]),
            ],
            color: true,
        };
        let number = Keys::of(&[(0.0, 0.04), (0.2, 0.24), (1.0, 0.07)]);
        for keys in [&color, &number] {
            let between = (0..=64).map(|sample| sample as f32 / 64.0 * 1.2 - 0.1);
            for t in between.chain(keys.keys.iter().map(|(t, _)| *t)) {
                let whole = keys.sample(t);
                for (channel, value) in whole.iter().enumerate() {
                    assert_eq!(keys.at(t, channel), *value, "at {t}, channel {channel}");
                }
            }
        }
    }

    /// A mesh layer's erosion and bend strength are curves of its own (schema 4), when it has them.
    #[test]
    fn a_mesh_lists_its_erosion_and_its_bend() {
        let library = EffectLibrary::default_effects();
        let scorch = library.effect(library.find("scorch_mark").expect("shipped")).expect("there");
        let names = |at: usize| -> Vec<&str> {
            Layer::Mesh(at).curves(scorch).iter().map(|(name, ..)| *name).collect()
        };
        let bends: Vec<usize> =
            (0..scorch.meshes.len()).filter(|at| scorch.meshes[*at].distortion.is_some()).collect();
        assert!(!bends.is_empty(), "scorch_mark bends");
        for at in bends {
            assert!(names(at).contains(&"Strength"), "{:?}", names(at));
        }
        let eroding = library
            .effects()
            .iter()
            .flat_map(|effect| effect.meshes.iter().enumerate().map(move |(at, mesh)| (effect, at, mesh)))
            .find(|(.., mesh)| mesh.erosion.is_some());
        let (effect, at, _) = eroding.expect("a shipped mesh erodes");
        assert!(Layer::Mesh(at).curves(effect).iter().any(|(name, ..)| *name == "Erosion"));
    }

    /// Every shipped layer's numbers and keys are within the bounds the pane holds a drag to: none is narrower
    /// than the library's check, or a drag would move a number the library allows.
    #[test]
    fn the_shipped_layers_are_within_their_bounds() {
        let library = EffectLibrary::default_effects();
        for effect in library.effects() {
            for layer in Layer::all(effect) {
                for (name, _, value, bounds) in layer.numbers(effect) {
                    assert_eq!(bounds.clamp(value), value, "{} {name}: {value} in {bounds:?}", effect.name);
                }
                for (name, _, keys, bounds) in layer.curves(effect) {
                    for (key, (_, value)) in keys.keys.iter().enumerate() {
                        let held = bounds.of(key, keys.keys.len());
                        assert!(
                            value.iter().all(|part| held.clamp(*part) == *part),
                            "{} {name}",
                            effect.name
                        );
                    }
                }
            }
        }
        assert_eq!(Bounds::new(0.001, 0.0005), Bounds { low: 0.001, high: 0.001 }, "never upside down");
        assert_eq!(Bounds::SHARE.clamp(1.4), 1.0);
        assert_eq!(Bounds::NOT_NEGATIVE.clamp(-0.2), 0.0);
    }

    /// The pane names the library's effect, or the first; the playhead loops.
    #[test]
    fn the_view_plays_an_effect_on_a_loop() {
        let library = Arc::new(EffectLibrary::default_effects());
        let mut view = EffectsView::default();
        assert_eq!(view.effect_at(Arc::clone(&library)).effect, library.effects()[0].name);
        view.effect = Some("dust_puff".to_owned());
        view.ticks = 100;
        let at = view.effect_at(Arc::clone(&library));
        assert_eq!((at.effect.as_str(), at.ticks), ("dust_puff", 100));
        assert_eq!(view.played(30), 10);
        view.effect = Some("gone".to_owned());
        assert_eq!(view.effect_of(&library).0, 0, "a name it hasn't plays the first");
    }

    /// A shipped emitter with forces, a ground, events or the stateless path says so beside its name.
    #[test]
    fn what_schema_5_adds_shows() {
        let library = EffectLibrary::default_effects();
        let effect = |name: &str| library.effect(library.find(name).expect("shipped")).expect("there");
        let terms = emitter_terms(&effect("spark_bounce").emitters[0]);
        assert!(terms.iter().any(|term| term == "a ground"), "{terms:?}");
        assert!(emitter_terms(&effect("spark_burst").emitters[0]).iter().any(|term| term.contains("events")));
        let motes = emitter_terms(&effect("drift_motes").emitters[0]);
        assert!(motes.contains(&"stateless, wrapping".to_owned()), "{motes:?}");
        let dust = effect("dust_puff");
        assert!(dust.emitters.iter().all(|emitter| emitter_terms(emitter).is_empty()));
        assert_eq!(Layer::all(dust).len(), dust.emitters.len());
    }

    /// Every shipped emitter's forces, ground, source and wrap are within the bounds the pane holds a drag to, and
    /// each force the pane adds, alone on an emitter, is a library's: none is a blank the library refuses.
    #[test]
    fn the_shipped_terms_are_within_their_bounds_and_an_added_force_reads() {
        let library = EffectLibrary::default_effects();
        let within = |name: &str, value: f32, bounds: Bounds| {
            assert_eq!(bounds.clamp(value), value, "{name}: {value} in {bounds:?}");
        };
        let mut seen = 0;
        for emitter in library.effects().iter().flat_map(|effect| &effect.emitters) {
            for force in &emitter.forces {
                for (name, _, value, bounds) in force_numbers(force) {
                    within(name, value, bounds);
                    seen += 1;
                }
            }
            if let Some(ground) = emitter.collide {
                within("bounce", ground.bounce, Bounds::SHARE);
                within("friction", ground.friction, Bounds::SHARE);
            }
            for (name, _, value, bounds) in source_numbers(&emitter.source) {
                within(name, value, bounds);
            }
            for value in emitter.wrap.into_iter().flatten() {
                within("wrap", value, Bounds::ABOVE_ZERO);
            }
        }
        assert!(seen > 10, "the shipped forces are measured: {seen}");
        let mut effects = library.effects().to_vec();
        let hit = effects.iter().position(|effect| effect.name == "hit_spark").expect("shipped");
        for kind in ForceKind::ALL {
            effects[hit].emitters[0].forces = forces_added(&[], kind);
            assert_eq!(ForceKind::of(&effects[hit].emitters[0].forces[0]), kind);
            EffectLibrary::new(effects.clone()).unwrap_or_else(|error| panic!("{}: {error}", kind.name()));
        }
    }

    /// A stateless emitter's far numbers (M6 line 51) show while it has a far line: the falls' haze's are within their
    /// bounds, whose far opacity's top the library takes and the next value up it refuses, as its opacity peaks at a
    /// tenth, and at 0.08 too, whose rounded inverse falls short; a line's ends past 32,768 m stay apart and read; the
    /// line the pane turns on reads on the flash made stateless, inert until its far opacity moves, and unsaid.
    #[test]
    fn the_far_numbers_hold_what_the_library_allows() {
        let library = EffectLibrary::default_effects();
        let mut effects = library.effects().to_vec();
        let falls = effects.iter().position(|effect| effect.name == "fall_mist").expect("shipped");
        let haze =
            effects[falls].emitters.iter().position(|emitter| emitter.name == "far_haze").expect("there");
        let numbers = far_numbers(&effects[falls].emitters[haze]);
        assert_eq!(
            numbers.iter().map(|(name, ..)| *name).collect::<Vec<_>>(),
            ["Far opacity", "Far from", "Far to"]
        );
        for (name, _, value, bounds) in &numbers {
            assert_eq!(bounds.clamp(*value), *value, "{name}: {value} in {bounds:?}");
        }
        let top = numbers[0].3.high;
        effects[falls].emitters[haze].far_alpha = top;
        EffectLibrary::new(effects.clone()).unwrap_or_else(|error| panic!("{top}: {error}"));
        effects[falls].emitters[haze].far_alpha = top.next_up();
        let error = EffectLibrary::new(effects.clone()).expect_err("past a tenth's inverse").to_string();
        assert!(error.contains("far_alpha"), "{error}");
        effects[falls].emitters[haze].far_alpha = top;
        // A peak whose rounded inverse, 12.5, is one value short of the library's top, 12.500001.
        let mut fainter = effects.clone();
        fainter[falls].emitters[haze].alpha = Curve(vec![(0.0, 0.0), (0.3, 0.08), (1.0, 0.0)]);
        let top = far_numbers(&fainter[falls].emitters[haze])[0].3.high;
        assert_eq!(top, 12.5_f32.next_up());
        fainter[falls].emitters[haze].far_alpha = top;
        EffectLibrary::new(fainter.clone()).unwrap_or_else(|error| panic!("{top}: {error}"));
        fainter[falls].emitters[haze].far_alpha = top.next_up();
        assert!(EffectLibrary::new(fainter).is_err(), "past 0.08's inverse");
        // Past 32,768 m a thousandth is finer than an f32 there: the ends are held a step of it apart, which reads.
        let mut far = effects.clone();
        far[falls].emitters[haze].far_line = Some([40_000.0, 40_000.0_f32.next_up()]);
        let numbers = far_numbers(&far[falls].emitters[haze]);
        let (from_most, to_least) = (numbers[1].3.high, numbers[2].3.low);
        assert!(from_most < 40_000.0_f32.next_up() && to_least > 40_000.0, "{from_most}, {to_least}");
        for line in [[from_most, 40_000.0_f32.next_up()], [40_000.0, to_least]] {
            far[falls].emitters[haze].far_line = Some(line);
            EffectLibrary::new(far.clone()).unwrap_or_else(|error| panic!("{line:?}: {error}"));
        }
        let hit = effects.iter().position(|effect| effect.name == "hit_spark").expect("shipped");
        assert!(far_numbers(&effects[hit].emitters[0]).is_empty(), "no line, no numbers");
        effects[hit].emitters[0].sim = Sim::Stateless;
        effects[hit].emitters[0].far_line = Some(FAR_LINE);
        let said = |emitter: &EmitterDesc| {
            emitter_terms(emitter).iter().any(|term| term.starts_with("opacity times"))
        };
        assert!(
            said(&effects[falls].emitters[haze]) && !said(&effects[hit].emitters[0]),
            "an inert line goes unsaid"
        );
        let opaque = far_numbers(&effects[hit].emitters[0]);
        assert_eq!(opaque[0].3, Bounds::to(1.0), "the flash peaks at 1, so its far opacity can only fade it");
        EffectLibrary::new(effects).unwrap_or_else(|error| panic!("the pane's line on the flash: {error}"));
    }

    /// A list of forces reorders by places in it, and refuses places it hasn't; an event added fires its
    /// sub-emitter with none of the particle's velocity.
    #[test]
    fn forces_reorder_and_events_add() {
        let forces = forces_added(&forces_added(&[], ForceKind::Vortex), ForceKind::LimitSpeed);
        let moved = forces_moved(&forces, 1, 0).expect("two places");
        assert_eq!(
            [ForceKind::of(&moved[0]), ForceKind::of(&moved[1])],
            [ForceKind::LimitSpeed, ForceKind::Vortex]
        );
        assert_eq!(forces_moved(&forces, 0, 0), None);
        assert_eq!(forces_moved(&forces, 0, 2), None);
        let events = events_added(&[], EventTrigger::Death, "embers");
        assert_eq!(
            events,
            [ParticleEvent { on: EventTrigger::Death, emitter: "embers".to_owned(), inherit: 0.0 }]
        );
        assert_eq!(sheet_name(std::path::Path::new("fx/Smoke_Puff.SHEET.RON")), Some("Smoke_Puff"));
        assert_eq!(sheet_name(std::path::Path::new("fx/smoke_puff.sheet.png")), None);
        assert_eq!(sheet_name(std::path::Path::new("fx/é.ron")), None, "shorter than the suffix");
        assert_eq!(sheet_name(std::path::Path::new("fx/ébb.sheet.ron")), Some("ébb"));
    }

    /// The budget line names both worlds' rows at a tier, with their levels by distance (M6 N10).
    #[test]
    fn the_budget_line_names_both_worlds() {
        let line = budget_line(TierId::MobileLow);
        assert!(
            line.starts_with("Mobile-Low: combat at most 512 particles, 16 stateless instances"),
            "{line}"
        );
        assert!(line.contains("The world at most 256 particles, 32 stateless instances"), "{line}");
        assert!(line.contains("thinned past 30 m and stopped past 55 m"), "{line}");
    }

    /// The render picker (M6 N11): every shipped emitter's render is one it lists; each pick reads back as its name;
    /// and a pick the library would refuse is named in its words: a burst of 60 drawn as meshes keeps more than N7's
    /// 48 alive, and two shard emitters of 30 together do, though each alone doesn't.
    #[test]
    fn the_render_picker_names_what_the_library_would_refuse() {
        let library = EffectLibrary::default_effects();
        for emitter in library.effects().iter().flat_map(|effect| &effect.emitters) {
            assert!(RENDERS.contains(&render_name(&emitter.render)), "{}", emitter.name);
        }
        for name in RENDERS {
            assert_eq!(render_picked(name).map(|render| render_name(&render)), Some(name));
        }
        let hit = library.effect(library.find("hit_spark").expect("shipped")).expect("there").clone();
        let mesh = render_picked("Mesh").expect("listed");
        assert_eq!(render_refused(&hit, 0, mesh.clone()), None, "the flash, one particle, as a shard");
        let mut many = hit.clone();
        many.emitters[0].spawn = sapphire_vfx::Spawn::Burst { count: 60 };
        let why = render_refused(&many, 0, mesh.clone()).expect("past 48");
        assert!(why.contains("48"), "{why}");
        let mut two = hit;
        two.emitters.truncate(1);
        two.emitters[0].spawn = sapphire_vfx::Spawn::Burst { count: 30 };
        two.emitters[0].render = mesh.clone();
        let mut glass = two.emitters[0].clone();
        glass.name = "glass".to_owned();
        glass.render = Render::Sprite;
        two.emitters.push(glass);
        assert_eq!(render_refused(&two, 1, Render::Sprite), None);
        assert!(render_refused(&two, 1, mesh).is_some(), "60 together");
    }
}
