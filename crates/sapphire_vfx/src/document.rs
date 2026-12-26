//! Effects as documents: an [`EffectLibrary`] (schema 5), named [`Effect`]s of emitters with modules
//! and curves, at most one trail, mesh layers and ground decals, checked whole however they were made, so
//! what plays is valid and an author's mistake names its field. A library is written as a `.effects.ron`
//! document and cooks as its own asset kind (M6 N1, `sapphire_assets::effects`), or is compiled in
//! ([`EffectLibrary::default_effects`]). An emitter may name a painted sheet by its source's ID (M6 N4a,
//! `sapphire_assets::effect_sheet`): the cook holds that it is one, and the library depends on it.

use std::collections::BTreeSet;

use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
use glam::Vec3;
use sapphire_look::vfx::stateless::{
    MAX_STATELESS_SLOTS, STATELESS_KEYS, StatelessEmitter, StatelessFacing, StatelessNoise, StatelessParams,
    StatelessSource, StatelessSpawn,
};
use sapphire_look::{VfxLight, VfxShape};
use sapphire_reflect::{Decoder, VersionError, Versioned};
use sapphire_serialize::{AssetId, DocumentError};
use serde::{Deserialize, Serialize};

use crate::curve::{Curve, MAX_KEYS};
use crate::decal::{DecalLayerDesc, MAX_DECAL_LAYERS};
use crate::events::{MAX_EVENTS, ParticleEvent, effect_problem};
use crate::forces::{Force, Ground, MAX_FORCES};
use crate::mesh::{Distortion, MAX_BEND, MAX_MESH_LAYERS, MeshLayerDesc, MeshShape};

/// The shipped effects (see [`EffectLibrary::default_effects`]).
const DEFAULT_EFFECTS: &str = include_str!("../default_effects.ron");

/// What a game's effects library's file name ends with (M6 N1): `combat.effects.ron`, which cooks to
/// `combat.seffects`.
pub const LIBRARY_SUFFIX: &str = ".effects.ron";

/// The compiled-in library's file name, beside this crate's manifest ([`EffectLibrary::default_effects`]): a
/// library by its whole name, which predates [`LIBRARY_SUFFIX`].
pub const DEFAULT_LIBRARY_FILE: &str = "default_effects.ron";

/// Whether a file is an effects library, by its name, in any case: one ending in [`LIBRARY_SUFFIX`], or the
/// compiled-in [`DEFAULT_LIBRARY_FILE`]. The one rule the cook, the editor and live tuning read, so a library
/// that opens as one cooks as one; a name that merely ends `_effects.ron`, as the world's
/// `default_screen_effects.ron` does, is none. Git's attribute patterns are case-sensitive unless
/// `core.ignorecase` is set, as it isn't by default on Linux, so name a library in lower case: one named
/// `COMBAT.EFFECTS.RON` cooks and opens, but merges by lines there rather than through the merge driver.
#[must_use]
pub fn is_library_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(LIBRARY_SUFFIX) || name == DEFAULT_LIBRARY_FILE
}

/// The most emitters an effect has: each playing effect keeps this many emission states inline, so
/// a spawn never allocates.
pub const MAX_EMITTERS: usize = 8;

/// How many socket samples a trail keeps at most, whatever its document asks: 48 is a fifth of a
/// second at 240 samples a second.
pub const MAX_TRAIL_SAMPLES: usize = 64;

/// The most particles a burst fires at once.
const MAX_BURST: u32 = 4096;

/// The most particles a [`Spawn::PerMeter`] fires a meter: a particle a millimeter. Past this it's a typo.
const MAX_PER_METER: f32 = 1000.0;

/// The most an emitter's opacity is multiplied by far from the eye ([`EmitterDesc::far_alpha`], M6 line 51).
pub const MAX_FAR_ALPHA: f32 = 16.0;

/// The most particles a rate fires a second: a burst's worth every tick at 60 Hz, which fills the
/// largest budget in one. Past this it's a typo.
pub(crate) const MAX_RATE: f32 = 245_760.0;

/// An inclusive range a particle draws from at birth: a document writes `(low, high)`, and equal
/// ends fix it.
pub type Range = (f32, f32);

/// When an emitter's particles appear.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Spawn {
    /// `count` all at once.
    Burst { count: u32 },
    /// `per_second`, at most 245,760, for `duration` seconds, or until the effect is
    /// [stopped](crate::VfxWorld::stop) where `duration` is 0.
    Rate { per_second: f32, duration: f32 },
    /// `count` at once every `interval` seconds, `times` times, or until the effect is stopped where `times` is
    /// 0 (M6 N2): an ember's pulse. The first fires as the emitter starts; at most 245,760 a second.
    Repeat { count: u32, interval: f32, times: u32 },
    /// `per_meter` along the way the effect is [moved](crate::VfxWorld::set_placement), spread evenly along
    /// it, until the effect is stopped (M6 N2): dust behind a running character, none while it stands. At most
    /// 1,000 a meter. A move of more than 3 m in one step is a jump, a teleport or a respawn, and fires none.
    PerMeter { per_meter: f32 },
}

/// Where in the effect's space its particles are born. Fixed in the world from then on.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Source {
    /// At the effect's position.
    #[default]
    Point,
    /// Anywhere within a ball of this radius.
    Sphere(f32),
    /// Anywhere on a level disc of this radius: dust at the feet.
    Disc(f32),
    /// On a level band `width` across, centred on a circle of `radius` (M6 N8a): a shock's ring of dust.
    Ring { radius: f32, width: f32 },
    /// Anywhere within a cone `length` long up the effect's +Y from its apex at the effect, opening `angle`
    /// degrees from its axis, under 90 (M6 N8a): a fountain's spray.
    Cone { angle: f32, length: f32 },
    /// Anywhere within a box of these half extents (M6 N8a): motes filling a room.
    Box([f32; 3]),
    /// On a line this long along the effect's X, centred on it (M6 N8a): a wall of embers.
    Line(f32),
}

/// Which path an emitter's particles take (M6 N8a).
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum Sim {
    /// Simulated on the CPU a step at a time, within its world's budget: what every module can do.
    #[default]
    Cpu,
    /// Each particle a closed-form function of its instance's seed and age, drawn by the GPU with no state
    /// kept (`sapphire_look::vfx::stateless`): many cheap particles, at a closed set of modules. A spawn along a
    /// move, a vortex, an attractor, a speed limit and a ground need state, and are refused.
    Stateless,
}

impl Sim {
    fn is_cpu(&self) -> bool {
        *self == Self::Cpu
    }
}

/// How an emitter's particles move.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    /// Meters per second at birth.
    pub speed: Range,
    /// The direction they leave in, in the effect's space (normalized at spawn). The shipped hit
    /// spark leaves along +Y, so a spawn's rotation turns that away from the surface struck.
    #[serde(default = "up")]
    pub direction: [f32; 3],
    /// How far from `direction` they may leave, degrees: 180 is any way at all.
    #[serde(default)]
    pub spread: f32,
    /// Meters per second² downward along the world's -Y; negative rises.
    #[serde(default)]
    pub gravity: f32,
    /// The share of their speed they lose per second, as `e^(-drag t)`.
    #[serde(default)]
    pub drag: f32,
}

fn up() -> [f32; 3] {
    [0.0, 1.0, 0.0]
}

impl Default for Motion {
    fn default() -> Self {
        Self { speed: (0.0, 0.0), direction: up(), spread: 0.0, gravity: 0.0, drag: 0.0 }
    }
}

/// How an emitter's quads turn.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Facing {
    /// Toward the camera, turning at `spin` radians per second, each from a random angle.
    Camera { spin: Range },
    /// Lengthwise along their velocity: half their length is their size plus `stretch` seconds of
    /// their speed.
    Velocity { stretch: f32 },
    /// Toward the camera and upright on screen, the quad's length up it, never turning: a shape whose
    /// way up says something, as a cue mark's does (M4 A5). It takes no random numbers.
    Upright,
}

impl Default for Facing {
    fn default() -> Self {
        Self::Camera { spin: (0.0, 0.0) }
    }
}

/// A quad's shape, by the generated map's layers ([`VfxShape`]).
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum Shape {
    #[default]
    SoftDot,
    Streak,
    Star,
    Ring,
    Chevron,
    Diamond,
    /// A leaf (M6 G5).
    Leaf,
}

impl From<Shape> for VfxShape {
    fn from(shape: Shape) -> Self {
        match shape {
            Shape::SoftDot => Self::SoftDot,
            Shape::Streak => Self::Streak,
            Shape::Star => Self::Star,
            Shape::Ring => Self::Ring,
            Shape::Chevron => Self::Chevron,
            Shape::Diamond => Self::Diamond,
            Shape::Leaf => Self::Leaf,
        }
    }
}

/// Where a quad's light comes from ([`VfxLight`]).
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum Light {
    #[default]
    Emissive,
    Lit,
    /// Lit, its key light in painted bands with a rim where the light is behind it (M6 N5, [`VfxLight::Banded`]).
    Banded,
}

impl From<Light> for VfxLight {
    fn from(light: Light) -> Self {
        match light {
            Light::Emissive => Self::Emissive,
            Light::Lit => Self::Lit,
            Light::Banded => Self::Banded,
        }
    }
}

/// How long an emitter holds each drawing of its look (M6 N5, [`EmitterDesc::step`]): one, two or three frames of a
/// drawing clock of [`DRAWINGS_PER_SECOND`](sapphire_look::DRAWINGS_PER_SECOND), as hand-drawn effects are timed.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum Stepping {
    Ones,
    Twos,
    Threes,
}

impl Stepping {
    /// How many frames of the drawing clock each drawing holds.
    #[must_use]
    pub const fn frames(self) -> u32 {
        match self {
            Self::Ones => 1,
            Self::Twos => 2,
            Self::Threes => 3,
        }
    }
}

/// The most stretches a beam is cut into (M6 N6, [`Render::Beam`]).
pub const MAX_BEAM_SEGMENTS: u32 = 64;

/// The most a beam's points stray from its straight line, in meters (M6 N6): past this it's a typo.
pub const MAX_BEAM_JITTER: f32 = 8.0;

/// The most points an emitter's strips draw at once (M6 N6): Mobile-Low's cap on a frame's ribbon points
/// ([`VfxBudget::MOBILE_LOW`](crate::VfxBudget::MOBILE_LOW)), so every tier can draw any one emitter's strips whole.
pub const MAX_STRIP_POINTS: u32 = 384;

/// The most mesh particles an emitter keeps alive at once (M6 N7): Mobile-Low's cap on a frame's
/// ([`VfxBudget::MOBILE_LOW`](crate::VfxBudget::MOBILE_LOW)), so every tier can draw any one emitter's whole.
pub const MAX_EMITTER_MESH_PARTICLES: u32 = 48;

/// The longest step the bounds on particles alive assume (M6 N7): the simulation's fixed tick
/// (`sapphire_time::TICK_SECONDS`, which a test holds this to). Births land at the ends of steps, so those within a
/// window cover up to a step more of spawn time; an owner's clock run faster than the world's steps further.
pub(crate) const BOUND_STEP: f64 = 1.0 / 60.0;

/// How far over its quotient a repeat's count of intervals in a window is taken, relative (M6 N7). The world counts in
/// f32: a value written in decimals rounds (17/60 s, say), a particle's age summed a tick at a time outlives its life
/// by more than a step past about three minutes, and a repeat's countdown rounds by up to half an ulp of its interval a
/// step, so runs early, by about a step an interval past a minute. A search of that arithmetic at steps of the fixed
/// tick, under [`MOST_ROOMED_LIFE`] and [`MOST_COUNTED_INTERVAL`], found no interval and life written to two or three
/// decimals that keeps more alive than this margin's bound. Searched, not proved: past what was searched (other values,
/// a sub-emitter's chain, or an owner's clock slowed over most of a long life, whose shorter steps round more) a repeat
/// can keep a burst more for a step, which the world's guard drops whole.
pub(crate) const BOUND_MARGIN: f64 = 1e-4;

/// The longest a mesh, strip or bend emitter's particles live, in seconds, and those of a mesh sub-emitter's parents and
/// theirs (M6 N7): the lives `BOUND_MARGIN` was searched to, at steps of the fixed tick. Near five minutes a
/// particle's age, summed a tick at a time in f32, outlives its life by nearly three steps, past what the margin
/// covers; a document refuses longer, by `render`. A slowed clock's shorter steps round more, so held over most of a
/// long life they can keep a burst more within it, which the world's guard drops whole.
pub const MOST_ROOMED_LIFE: f32 = 240.0;

/// The longest interval of a mesh, strip or bend emitter's `Repeat`, in seconds, and of a mesh sub-emitter's parents' and
/// theirs (M6 N7): the intervals `BOUND_MARGIN` was searched to, at steps of the fixed tick. A repeat's countdown
/// rounds by up to half an ulp of its interval a step, which past about a minute adds up to a step an interval, past
/// what the margin covers; a document refuses longer, by `render`. A slowed clock's shorter steps round more often an
/// interval, so held over most of a long life they can keep a burst more within it, which the world's guard drops
/// whole.
pub const MOST_COUNTED_INTERVAL: f32 = 60.0;

/// How an emitter's particles draw (M6 N6): as quads, the default, joined into strips through the ribbons' path, or
/// as meshes (M6 N7). A strip is light, as a trail is, or in banded light (M6 N6b): its emitter's `light` is emissive
/// or banded, never lit, and it shows no `sheet` or `shape`.
#[derive(Reflect, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Render {
    /// Each particle a quad, as `shape`, `facing`, `light` and `sheet` say.
    #[default]
    Sprite,
    /// The emitter's live particles joined in the order they were born, one strip an effect playing, facing the
    /// camera along its length: a stream, a swirl, a tracer. Its half width at a particle is that particle's size
    /// (its `size` curve and `size_scale`) times `width` there, along the strip from its newest particle (0) to its
    /// oldest (1), so a ribbon can taper to its tail whatever its particles' ages. `uv` says what its curves are read
    /// by along it.
    Ribbon {
        #[serde(default = "one")]
        width: Curve<f32>,
        #[serde(default)]
        uv: RibbonUv,
    },
    /// Each particle a strip from where it is to `to`, cut into `segments` stretches, its points but the ends strayed
    /// across the line by up to `jitter` meters by N2's noise, on the effect's clock (on its drawings', under `step`,
    /// so an arc holds each drawing), from a seed of the particle's own: a lightning arc, a tether. Its width, color
    /// and opacity are its particle's, by its age; a burst of one with a long life is a steady tether, a repeat of
    /// short lives an arc that strikes again.
    Beam {
        to: BeamEnd,
        segments: u32,
        #[serde(default)]
        jitter: f32,
    },
    /// Each particle a generated `shape` (M6 N7): an effect mesh's, or a small solid for debris (`Shard`, `Petal`,
    /// `Chip`), drawn as wide as its quad would be (the shape's metre at twice its size), in its colour and opacity,
    /// turning as `align` says at `spin` radians a second, each particle's from the range. Unlit, as a mesh layer
    /// is, unless its emitter's `light` is `Banded`. Its particles draw from random numbers of their own, so adding
    /// a mesh emitter to an effect moves none of its other particles. It shows no `sheet` or `shape`.
    Mesh {
        shape: MeshShape,
        #[serde(default, skip_serializing_if = "is_still")]
        spin: Range,
        #[serde(default, skip_serializing_if = "MeshAlign::is_tumble")]
        align: MeshAlign,
    },
    /// Each particle a round quad facing the camera that bends the picture behind it rather than adding light (M6
    /// N13): a heat haze's shimmer, a puff of pressure pushing the picture outward. How much at each point is a soft
    /// dot's coverage, its particle's size and `alpha`, and how far and which way the bend's, its `strength` over
    /// the particle's life (a share of the frame's height, at most [`MAX_BEND`]); a shimmer reads
    /// the noise pattern rising through the quad as its particle ages. It shows no colour, sheet or shape, and draws
    /// in the bends' pass, under the tier's cap on them (`VfxBudget::max_sprite_bends`), so Mobile-Low draws none.
    Bend(Distortion),
}

/// How a mesh particle turns (M6 N7, [`Render::Mesh`]).
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum MeshAlign {
    /// From a turn of its own, about an axis of its own: debris, petals.
    #[default]
    Tumble,
    /// Its +Y along its velocity, rolling about it: a shard flying point first.
    Velocity,
}

/// Whether a mesh's spin is none, which it writes by leaving it out.
fn is_still(spin: &Range) -> bool {
    *spin == (0.0, 0.0)
}

impl MeshAlign {
    fn is_tumble(&self) -> bool {
        *self == Self::Tumble
    }
}

impl Render {
    fn is_sprite(&self) -> bool {
        *self == Self::Sprite
    }

    /// Whether its particles bend the picture rather than draw (M6 N13).
    #[must_use]
    pub fn is_bend(&self) -> bool {
        matches!(self, Self::Bend(_))
    }

    /// Whether it joins its particles into strips (M6 N6), which draw through the ribbons' path, not as quads.
    #[must_use]
    pub fn is_strip(&self) -> bool {
        matches!(self, Self::Ribbon { .. } | Self::Beam { .. })
    }

    /// Whether its particles draw as meshes (M6 N7), through the effect meshes' family, not as quads or strips.
    #[must_use]
    pub fn is_mesh(&self) -> bool {
        matches!(self, Self::Mesh { .. })
    }
}

/// What a ribbon's look is read by along it (M6 N6, [`Render::Ribbon`]). A ribbon draws its cross-section, a bright
/// core in a glow, not a texture, so its "coordinates" along the strip are what its emitter's `size`, `color` and
/// `alpha` curves are read by.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum RibbonUv {
    /// Once from the strip's head (0) to its tail (1), however many particles it joins: a streak that keeps its shape.
    Stretch,
    /// Again every this many meters along it from its head: beads of light down a stream.
    Tile(f32),
    /// Each point by its own particle's age, as its quad would be: a stream that fades as its particles do.
    #[default]
    Segment,
}

/// Where a beam ends (M6 N6, [`Render::Beam`]).
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum BeamEnd {
    /// The point its effect's owner sets ([`Placement::target`](crate::Placement::target)): a cue fills it with the
    /// blow's other end. An effect with none draws no beam.
    Target,
    /// A point in the effect's space, which follows it where it's placed: an arc between two fixed points.
    Local([f32; 3]),
}

/// The farthest an effect's light reaches, in meters (M6 N13, [`EffectLight::radius`]): a local light lights the
/// clusters it reaches, so past this a light is a typo, not a glow.
pub const MAX_EFFECT_LIGHT_RADIUS: f32 = 16.0;

/// The brightest an effect's light is (M6 N13, [`EffectLight::intensity`]), as the frame's local lights count it.
pub const MAX_EFFECT_LIGHT_INTENSITY: f32 = 64.0;

/// A light an emitter casts on the world round it (M6 N13): a fireball's glow on the ground and the fighters' faces,
/// a strike's flash on the walls. It stands at the centre of the emitter's live particles, as a frame draws them, so
/// it follows a burst where it flies, and lives while they do: an emitter with no live particle casts none. Its
/// brightness is `intensity` times `over_life`, read at its particles' mean share of their lives lived, so a burst's
/// light fades as its particles do, and a steady stream's holds. It joins the frame's local lights, under the
/// tier's cap on the lights effects cast (`VfxBudget::max_lights`, both worlds' together), which keeps the
/// brightest and nearest. Presentation alone: nothing simulated reads it.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectLight {
    /// Linear color.
    pub color: [f32; 3],
    /// As the frame's local lights take it, at most [`MAX_EFFECT_LIGHT_INTENSITY`].
    pub intensity: f32,
    /// Meters at which it has faded to nothing, above 0 and at most [`MAX_EFFECT_LIGHT_RADIUS`].
    pub radius: f32,
    /// What `intensity` is multiplied by over its particles' life: 0 is all of them just born, 1 all of them dying.
    #[serde(default = "one")]
    pub over_life: Curve<f32>,
}

impl EffectLight {
    fn problem(&self) -> Result<(), Problem> {
        let field = "point_light";
        require(
            self.color.iter().all(|value| value.is_finite() && *value >= 0.0),
            field,
            "a light's color can't be negative",
        )?;
        require(
            self.intensity.is_finite() && (0.0..=MAX_EFFECT_LIGHT_INTENSITY).contains(&self.intensity),
            field,
            "a light's intensity must be 0 to 64",
        )?;
        require(
            self.radius.is_finite() && self.radius > 0.0 && self.radius <= MAX_EFFECT_LIGHT_RADIUS,
            field,
            "a light's radius must be above 0 and at most 16",
        )?;
        curve_ok(&self.over_life, field)?;
        require(self.over_life.never_negative(), field, "a light's `over_life` can't be negative")
    }
}

/// Over how many meters a quad fades into the surface behind it, where nothing else says.
const DEFAULT_SOFT: f32 = 0.02;

pub(crate) fn default_soft() -> f32 {
    DEFAULT_SOFT
}

pub(crate) fn one() -> Curve<f32> {
    Curve(vec![(0.0, 1.0)])
}

pub(crate) fn one_share() -> f32 {
    1.0
}

pub(crate) fn yes() -> bool {
    true
}

pub(crate) fn is_yes(value: &bool) -> bool {
    *value
}

/// Whether a flag left off by default is off: written only where it's on.
fn is_no(value: &bool) -> bool {
    !*value
}

/// Whether a factor left at 1 by default is 1: written only where it isn't.
fn is_one(value: &f32) -> bool {
    *value == 1.0
}

/// An emitter: its modules (when, from where, how they move, how they look) and its curves over a
/// particle's life.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmitterDesc {
    pub name: String,
    pub spawn: Spawn,
    /// Seconds on the owner's clock before it starts.
    #[serde(default)]
    pub delay: f32,
    #[serde(default)]
    pub source: Source,
    /// How long each particle lives, seconds.
    pub lifetime: Range,
    #[serde(default)]
    pub motion: Motion,
    #[serde(default)]
    pub shape: Shape,
    #[serde(default)]
    pub facing: Facing,
    #[serde(default)]
    pub light: Light,
    /// Whether its particles' look is held on a drawing clock (M6 N5): their sheet's frame, size, color, opacity and
    /// turn change only as a drawing turns, on its effect's clock (so a hitstop holds them), while they move
    /// smoothly, so a held drawing still travels. Left out where its look changes every frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Stepping>,
    /// 1 is pure light over what's behind, 0 a surface that covers it (`VfxSprite::additive`).
    #[serde(default = "one_share")]
    pub additive: f32,
    /// Over how many meters it fades into the surface behind it.
    #[serde(default = "default_soft")]
    pub soft: f32,
    /// A random factor on each particle's size.
    #[serde(default = "same_size")]
    pub size_scale: Range,
    /// Half its width in meters, over its life.
    pub size: Curve<f32>,
    /// Linear color over its life (relative to the display if emissive; an albedo if lit).
    /// A bend uses no color and can omit this curve.
    #[serde(default = "Curve::empty")]
    pub color: Curve<[f32; 3]>,
    /// Whether its effect's tint ([`VfxWorld::set_tint`](crate::VfxWorld::set_tint)) reaches its colour (M6 N15): a
    /// fighter's element on the coloured layers of a blow. Off for what keeps its own, a star's white core or the
    /// ground's dust. Written only where it's off.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub tinted: bool,
    /// Its opacity over its life.
    #[serde(default = "one")]
    pub alpha: Curve<f32>,
    /// What its opacity is multiplied by far from the eye (M6 line 51), a stateless emitter's alone: 1, as left out,
    /// the same at every distance; else from 1 at its `far_line`'s first distance to this at its second and past, by
    /// each particle's distance from the eye, so a haze that must stay faint near reads from across a zone, alike on
    /// every tier. 0 to 16, and its opacity times it at most 1. Above 1 only for an effect its world keeps in sight
    /// ([`VfxWorld::keep_in_sight`](crate::VfxWorld::keep_in_sight)): any other stops at its tier's stop line (M6
    /// N10, from its bound's nearest point), so its peak would land where it stops, or past. Written only where it
    /// isn't 1.
    #[serde(default = "one_share", skip_serializing_if = "is_one")]
    pub far_alpha: f32,
    /// Where its far opacity grows (M6 line 51): from and to, meters from the eye, its own and the same on every
    /// tier, as N10's levels by distance trade cost, not look. A stateless emitter's alone, needed with a `far_alpha`
    /// other than 1 and inert with 1 (so the effects pane can turn it on before the opacity moves); 0 or more, and
    /// growing. Left out where it has none; one beside a `far_alpha` of 1 is written but changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far_line: Option<[f32; 2]>,
    /// What else moves its particles as they live, at most [`MAX_FORCES`], in order (M6 N2): after gravity,
    /// before drag. Left out of a document that has none, as an effect's `meshes` are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forces: Vec<Force>,
    /// The ground its particles meet, if they do (M6 N2): a level plane at the owner's ground, after they
    /// move. Left out where they fall through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collide: Option<Ground>,
    /// Which path its particles take (M6 N8a): the CPU's, left out, or the stateless one.
    #[serde(default, skip_serializing_if = "Sim::is_cpu")]
    pub sim: Sim,
    /// A stateless emitter's wrap box (M6 N8a): half extents of a box about a centre its instance follows (the
    /// camera, for ambient motes), which its particles wrap into and fade at the sides of. Left out where they
    /// stay where they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<[f32; 3]>,
    /// The painted sheet its quads show (M6 N4a), by the ID of its source (a `.sheet.ron`): a flipbook whose
    /// frames turn as the sheet says, in place of `shape`, through its library's effects atlas (N4b,
    /// [`VfxWorld::set_sheets`](crate::VfxWorld::set_sheets)); its `color` lights the sheet's grey in bands, and its
    /// `alpha` erodes it rather than fading it. Its quads show `shape` while no atlas holds it. Left out where its
    /// quads show `shape`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<AssetId>,
    /// What its particles start as they're born, die or first meet its ground (M6 N3, [`ParticleEvent`]): another
    /// emitter of its effect, a sub-emitter, fires its burst where each one is, at most [`MAX_EVENTS`]. Left out
    /// where it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<ParticleEvent>,
    /// How its particles draw (M6 N6): as quads, left out, joined into a ribbon or beams through the ribbons' path,
    /// or as meshes (M6 N7). A strip or a mesh takes no painted sheet and no light but its own or banded (M6 N6b).
    #[serde(default, skip_serializing_if = "Render::is_sprite")]
    pub render: Render,
    /// The light it casts on the world round it while its particles live (M6 N13). Left out where it casts none,
    /// and refused on a stateless emitter, whose particles the CPU never holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_light: Option<EffectLight>,
}

fn same_size() -> Range {
    (1.0, 1.0)
}

/// A trail's crisp bright band across the strip (`VfxRibbonPoint::core`).
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrailCore {
    /// Where its middle sits across the strip: 0 at the base socket, 1 at the tip.
    pub position: f32,
    /// Half its width, as a share of the strip's.
    pub half_width: f32,
    /// Its color over a point's age.
    pub color: Curve<[f32; 3]>,
}

/// A sword trail: a strip between two sockets' paths, sampled by the caller
/// ([`VfxWorld::sample_trail`](crate::VfxWorld::sample_trail)), smoothed through the samples, whose
/// look follows each point's age.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrailDesc {
    /// Seconds on the owner's clock a point lasts.
    pub lifetime: f32,
    /// The samples it keeps, at most [`MAX_TRAIL_SAMPLES`]. A full trail overwrites its oldest.
    pub max_samples: u32,
    /// The strip's width over a point's age, as a share of the sockets' distance, narrowing toward
    /// `anchor`.
    #[serde(default = "one")]
    pub width: Curve<f32>,
    /// What the strip narrows toward: 0 the base socket, 1 the tip.
    #[serde(default = "one_share")]
    pub anchor: f32,
    /// The glow's color over a point's age.
    pub color: Curve<[f32; 3]>,
    /// The strip's opacity over a point's age. Must end at 0, or the tail pops as points retire.
    pub alpha: Curve<f32>,
    pub core: TrailCore,
    /// How far the glow reaches from the core, as a share of the strip's width.
    pub glow_reach: f32,
    /// As an emitter's.
    #[serde(default = "one_share")]
    pub additive: f32,
    /// As an emitter's.
    #[serde(default = "default_soft")]
    pub soft: f32,
    /// Seconds from the effect's start over which the strip grows from nothing, in width and
    /// opacity, so a swing's first stretch ends in a point, not the blade's straight edge, while
    /// its age hasn't faded it yet. 0 starts it whole.
    #[serde(default)]
    pub start_fade: f32,
    /// Holds each drawing of how far its points have aged, as an emitter's `step` holds its look (M6 W27): the strip
    /// still follows the blade on every frame, and is eaten from its tail a drawing at a time, so a short cut's is
    /// whole from its first frame, held, and gone in a drawing or two. `None` ages it smoothly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Stepping>,
}

impl TrailDesc {
    /// The age of the strip its points are read at, `age` seconds into the effect: the drawing's, where it's stepped.
    pub(crate) fn shown_age(&self, age: f32) -> f32 {
        self.step.map_or(age, |step| sapphire_look::drawing_time(age, step.frames()))
    }
}

/// A named effect: what a spawn plays.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub name: String,
    #[serde(default)]
    pub emitters: Vec<EmitterDesc>,
    #[serde(default)]
    pub trail: Option<TrailDesc>,
    /// A cue mark (M4 A5): its random numbers come from a stream marks share apart from every other
    /// effect's, so a mark added to a cue moves no spark of the effects spawned after it.
    #[serde(default)]
    pub mark: bool,
    /// Its mesh layers (M5 L5), at most [`MAX_MESH_LAYERS`]: drawn where its sprites are, in the order
    /// written. Left out of a document that has none, so a library without them writes as it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meshes: Vec<MeshLayerDesc>,
    /// Its ground decals (M5 L7), at most [`MAX_DECAL_LAYERS`]: flat on the ground where it plays, drawn in the
    /// main pass over the world. Left out of a document that has none, as `meshes` are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decals: Vec<DecalLayerDesc>,
    /// Whether a zone's placement of it draws its stateless emitters thinned on Mobile-Low however near (M6 N16,
    /// after M6 Z3's review): a ground mist whose row asks fewer sheets there, which the tier's thin line alone leaves
    /// whole within reach. Off unless written, and left out of a document where it's off, so a library without it
    /// writes as it did.
    #[serde(default, skip_serializing_if = "is_no")]
    pub thinned_on_mobile_low: bool,
}

impl Effect {
    /// Whether it plays until it's [stopped](crate::VfxWorld::stop): a trail records until then, and a
    /// rate with no duration emits. Only what keeps its [handle](crate::EffectHandle) can start one,
    /// or it holds its place in the budget for good.
    #[must_use]
    pub fn is_endless(&self) -> bool {
        // A mesh layer or a decal has a lifetime: it never makes an effect endless.
        self.trail.is_some()
            || self.emitters.iter().any(|emitter| match emitter.spawn {
                Spawn::Burst { .. } => false,
                Spawn::Rate { duration, .. } => duration <= 0.0,
                Spawn::Repeat { times, .. } => times == 0,
                Spawn::PerMeter { .. } => true,
            })
    }

    /// Whether it's ground decals and nothing else (M5 L7), as a telegraph is: what it draws follows from its place,
    /// its strike and its age, so it holds no particle or trail that a budget's change would take.
    pub(crate) fn is_ground_decals_alone(&self) -> bool {
        !self.decals.is_empty() && self.emitters.is_empty() && self.meshes.is_empty() && self.trail.is_none()
    }

    /// The most of its particles that bend the picture at once (M6 N13): its bending emitters'
    /// [most alive](EmitterDesc::most_alive), summed, saturating. What it holds of the cap on particles' bends
    /// while it plays, so it never asks for more; a bend can't spawn along a move, nor be a sub-emitter, so a valid
    /// library's count is always bounded.
    #[must_use]
    pub fn most_bending(&self) -> u64 {
        self.emitters
            .iter()
            .filter(|emitter| emitter.render.is_bend())
            .map(|emitter| emitter.most_alive().unwrap_or(u64::MAX))
            .fold(0, u64::saturating_add)
    }
}

/// An effect of an [`EffectLibrary`], by its place in the library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EffectId(pub u16);

/// A library that isn't valid.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum EffectLibraryError {
    #[error("there are no effects")]
    Empty,
    #[error("effect {0}: a name can't be empty")]
    EmptyName(usize),
    #[error("effect `{0}` appears twice")]
    DuplicateName(String),
    #[error("more effects than an effect ID can name")]
    TooMany,
    #[error("effect `{0}`: it has no emitter, trail, mesh layer or decal")]
    Nothing(String),
    #[error("effect `{0}`: it has more than {MAX_EMITTERS} emitters")]
    TooManyEmitters(String),
    #[error("effect `{0}`: it has more than {MAX_MESH_LAYERS} mesh layers")]
    TooManyMeshLayers(String),
    #[error("effect `{0}`: it has more than {MAX_DECAL_LAYERS} decal layers")]
    TooManyDecalLayers(String),
    /// A field of an emitter, a trail, a mesh layer or a decal: `part` says which, and `at` where it is in the
    /// document (`effects[0].emitters[1]`), which the message leads with in the documents' convention (M6 T6), so a
    /// problem lands on its field.
    #[error("`{at}.{field}`: effect `{effect}`, {part}: `{field}` {problem}")]
    Invalid { effect: String, part: String, at: String, field: &'static str, problem: &'static str },
}

/// Named effects (an `EffectLibrary` document, schema 5).
///
/// A library has at least one effect, its names are distinct and not empty, and every emitter and
/// trail is valid: it is valid however it was made, deserialization included.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[type_path = "sapphire::vfx"]
#[serde(try_from = "UncheckedLibrary")]
pub struct EffectLibrary {
    effects: Vec<Effect>,
}

impl Versioned for EffectLibrary {
    /// 1: M2 E2. 2: M5 L5's mesh layers. 3: M5 L7's ground decals. 4: M5 L6's distortion, a mesh layer's
    /// `distortion`, and its `color` left out where it only bends the picture. 5: M6 N1, libraries cooked as
    /// their own asset kind; what M6's effects add after it (forces, events, painted sheets, stateless
    /// emitters, world effects) joins as fields an effect without them leaves out, written only where they
    /// aren't their defaults. An effect without any of them needn't say, so an older document decodes as it
    /// is, every value to the bit, and writes back as it was but for its version (`testdata/`).
    const VERSION: u32 = 5;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            1..=4 => data.decode().map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 1 }),
        }
    }
}

/// A library as written, before [`EffectLibrary::new`] checks it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedLibrary {
    effects: Vec<Effect>,
}

impl TryFrom<UncheckedLibrary> for EffectLibrary {
    type Error = EffectLibraryError;

    fn try_from(library: UncheckedLibrary) -> Result<Self, EffectLibraryError> {
        Self::new(library.effects)
    }
}

impl EffectLibrary {
    /// A library of `effects`, checked.
    pub fn new(effects: Vec<Effect>) -> Result<Self, EffectLibraryError> {
        if effects.is_empty() {
            return Err(EffectLibraryError::Empty);
        }
        if effects.len() > usize::from(u16::MAX) + 1 {
            return Err(EffectLibraryError::TooMany);
        }
        let mut names = BTreeSet::new();
        for (index, effect) in effects.iter().enumerate() {
            if effect.name.is_empty() {
                return Err(EffectLibraryError::EmptyName(index));
            }
            if !names.insert(effect.name.as_str()) {
                return Err(EffectLibraryError::DuplicateName(effect.name.clone()));
            }
            if effect.emitters.is_empty()
                && effect.trail.is_none()
                && effect.meshes.is_empty()
                && effect.decals.is_empty()
            {
                return Err(EffectLibraryError::Nothing(effect.name.clone()));
            }
            if effect.emitters.len() > MAX_EMITTERS {
                return Err(EffectLibraryError::TooManyEmitters(effect.name.clone()));
            }
            if effect.meshes.len() > MAX_MESH_LAYERS {
                return Err(EffectLibraryError::TooManyMeshLayers(effect.name.clone()));
            }
            if effect.decals.len() > MAX_DECAL_LAYERS {
                return Err(EffectLibraryError::TooManyDecalLayers(effect.name.clone()));
            }
            for (layer_index, layer) in effect.decals.iter().enumerate() {
                layer.problem().map_err(|(field, problem)| EffectLibraryError::Invalid {
                    effect: effect.name.clone(),
                    part: if layer.name.is_empty() {
                        format!("decal layer {layer_index}")
                    } else {
                        format!("decal layer `{}`", layer.name)
                    },
                    at: format!("effects[{index}].decals[{layer_index}]"),
                    field,
                    problem,
                })?;
            }
            for (layer_index, layer) in effect.meshes.iter().enumerate() {
                layer.problem().map_err(|(field, problem)| EffectLibraryError::Invalid {
                    effect: effect.name.clone(),
                    part: if layer.name.is_empty() {
                        format!("mesh layer {layer_index}")
                    } else {
                        format!("mesh layer `{}`", layer.name)
                    },
                    at: format!("effects[{index}].meshes[{layer_index}]"),
                    field,
                    problem,
                })?;
            }
            let emitter_error = |emitter_index: usize, (field, problem): Problem| {
                let name = &effect.emitters[emitter_index].name;
                EffectLibraryError::Invalid {
                    effect: effect.name.clone(),
                    part: if name.is_empty() {
                        format!("emitter {emitter_index}")
                    } else {
                        format!("emitter `{name}`")
                    },
                    at: format!("effects[{index}].emitters[{emitter_index}]"),
                    field,
                    problem,
                }
            };
            for (emitter_index, emitter) in effect.emitters.iter().enumerate() {
                emitter.problem().map_err(|problem| emitter_error(emitter_index, problem))?;
            }
            // The events among them (M6 N3), once each is valid on its own.
            effect_problem(effect)
                .map_err(|(emitter_index, problem)| emitter_error(emitter_index, problem))?;
            if let Some(trail) = &effect.trail {
                trail.problem().map_err(|(field, problem)| EffectLibraryError::Invalid {
                    effect: effect.name.clone(),
                    part: "the trail".to_owned(),
                    at: format!("effects[{index}].trail"),
                    field,
                    problem,
                })?;
            }
        }
        Ok(Self { effects })
    }

    /// Sapphire's sample effects (`default_effects.ron` beside this crate's manifest), compiled in:
    /// `hit_spark`, `sword_trail` and `dust_puff`, and what a fight's cues play (M2 E3): `cut_spark`,
    /// `break_ring`, `heavy_spark` and `finish_burst`, and what a fight's blades leave: `blade_trail` and
    /// `warrior_trail`; and effect meshes (M5 L5): the skill's `skill_arc`, and `shock_ring`, `ember_dome` and
    /// `burst_card` for `--vfx`; and ground decals (M5 L7): a wind-up's `telegraph_ground` and a heavy landing's
    /// `scorch_mark`; and forces and the ground (M6 N2), for `--vfx forces`: `ember_drift`, `spark_bounce` and
    /// `charge_gather`; and events and sub-emitters (M6 N3), for `--vfx events`: `spark_burst` and `debris_splash`;
    /// and the weather's lightning (M6 W8b): `lightning_bolt`, which the world's effects spawn where a strike falls;
    /// and strips (M6 N6), for `--vfx ribbon-beam`: `energy_ribbon`, a swirl joined into a ribbon, and `arc_beam`, a
    /// lightning arc to the point its owner sets; a character's breath in the cold (M6 Y7): `breath` and the
    /// fainter `breath_faint`, which the world's effects spawn at a mouth; a swimmer's splashes (M6 W5), which the
    /// stage spawns among the world's effects: `swim_splash_enter`, `swim_splash_dive`, `swim_splash_leave` and
    /// `swim_splash_stroke`; and a light an emitter casts (M6 N13), for `--vfx light`: `fireball_glow`; and
    /// particles that bend the picture, for `--vfx sprite-bend`: `heat_haze`.
    /// Their colors and curves are starting points for art direction.
    pub fn default_effects() -> Self {
        Self::from_ron(DEFAULT_EFFECTS).expect("the shipped effects are checked by this module's tests")
    }

    /// Reads a library document, upgrading older schema versions and checking it. A bad field fails
    /// here, named ([`EffectLibraryError::Invalid`]), with the document's line and column.
    pub fn from_ron(text: &str) -> Result<Self, DocumentError> {
        sapphire_serialize::from_ron(text)
    }

    pub fn to_ron(&self) -> Result<String, DocumentError> {
        sapphire_serialize::to_ron(self)
    }

    /// The effect called `name`.
    pub fn find(&self, name: &str) -> Option<EffectId> {
        self.effects.iter().position(|effect| effect.name == name).map(|index| EffectId(index as u16))
    }

    /// The effect `id` names, if this library has one.
    pub fn effect(&self, id: EffectId) -> Option<&Effect> {
        self.effects.get(usize::from(id.0))
    }

    /// Whether any of its effects has a mesh layer that draws light, or an emitter whose particles draw as meshes (M6
    /// N7): what a scene declares so the renderer builds the mesh family ahead (M5 L5), and builds none of it
    /// otherwise. A layer that only bends the picture (M5 L6) isn't one.
    #[must_use]
    pub fn has_meshes(&self) -> bool {
        self.effects.iter().flat_map(|effect| &effect.meshes).any(MeshLayerDesc::has_color)
            || self.emitters().any(|emitter| emitter.render.is_mesh())
    }

    /// Whether any of its emitters draws mesh particles in banded light (M6 N7): what a scene declares so the renderer
    /// builds the mesh family's banded variant ahead, and builds none of it otherwise.
    #[must_use]
    pub fn has_banded_meshes(&self) -> bool {
        self.emitters().any(|emitter| emitter.render.is_mesh() && emitter.light == Light::Banded)
    }

    fn emitters(&self) -> impl Iterator<Item = &EmitterDesc> {
        self.effects.iter().flat_map(|effect| &effect.emitters)
    }

    /// Whether any of its effects has a mesh layer or an emitter that bends the picture (M5 L6, M6 N13): what a scene
    /// declares so the renderer builds the distortion's pipelines ahead, and builds none of them otherwise.
    #[must_use]
    pub fn has_distortion(&self) -> bool {
        self.effects.iter().any(|effect| {
            effect.meshes.iter().any(|layer| layer.distortion.is_some())
                || effect.emitters.iter().any(|emitter| emitter.render.is_bend())
        })
    }

    /// Whether any of its effects has a ground decal: what a scene declares so the renderer builds the decal
    /// family ahead (M5 L7), and builds none of it otherwise.
    #[must_use]
    pub fn has_decals(&self) -> bool {
        self.effects.iter().any(|effect| !effect.decals.is_empty())
    }

    /// Its effects' names, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.effects.iter().map(|effect| effect.name.as_str())
    }

    /// Its effects, in order: what an [`EffectId`] counts.
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }

    /// The painted sheets its emitters name (M6 N4a), sorted, each once: what its cook depends on, and its
    /// effects atlas holds.
    #[must_use]
    pub fn sheets(&self) -> Vec<AssetId> {
        let sheets: BTreeSet<AssetId> = self
            .effects
            .iter()
            .flat_map(|effect| &effect.emitters)
            .filter_map(|emitter| emitter.sheet)
            .collect();
        sheets.into_iter().collect()
    }

    /// Whether any of its emitters names a painted sheet (M6 N4a): what a scene declares so the renderer builds the
    /// sprites' textured variant ahead (M6 N4b), and builds none of it otherwise.
    #[must_use]
    pub fn has_sheets(&self) -> bool {
        self.effects.iter().flat_map(|effect| &effect.emitters).any(|emitter| emitter.sheet.is_some())
    }

    /// Whether any of its emitters takes the stateless path (M6 N8a): what a scene declares so the renderer builds
    /// the stateless particles' pipeline ahead (M6 N8b), and with [`Self::has_sheets`] its sheet variant; none of it
    /// otherwise.
    #[must_use]
    pub fn has_stateless(&self) -> bool {
        self.effects.iter().flat_map(|effect| &effect.emitters).any(EmitterDesc::is_stateless)
    }

    /// Names `sheet` on emitter `emitter` of effect `effect`, or none, saying whether it has one there: a sheet
    /// changes only what its quads show, so the library stays valid. A strip (M6 N6) or a bend (M6 N13) shows none,
    /// so it refuses one. What a tool laying sheets over a library calls (the sandbox's `--effect-sheets on`, M6
    /// N4b); a world playing the library takes it again by [`VfxWorld::set_library`](crate::VfxWorld::set_library).
    pub fn set_sheet(&mut self, effect: EffectId, emitter: usize, sheet: Option<AssetId>) -> bool {
        let Some(emitter) =
            self.effects.get_mut(usize::from(effect.0)).and_then(|effect| effect.emitters.get_mut(emitter))
        else {
            return false;
        };
        // A strip or a mesh shows no sheet (M6 N6, N7), nor does a bend (M6 N13).
        if sheet.is_some()
            && (emitter.render.is_strip() || emitter.render.is_mesh() || emitter.render.is_bend())
        {
            return false;
        }
        emitter.sheet = sheet;
        true
    }

    /// Gives emitter `emitter` of effect `effect` `light` and `step` (M6 N5), saying whether it took them: as
    /// [`Self::set_sheet`], they change only how its quads look, so the library stays valid. A stateless emitter
    /// takes neither banded light nor a step (its draw has neither), so it refuses them, as a document would; a strip
    /// (M6 N6) or a mesh (M6 N7) takes a step and no light but its own or banded (M6 N6b), and a bend (M6 N13) a step
    /// and no light but its own. What a tool laying the look's terms over a library calls (the sandbox's
    /// `--effect-terms on`, the stage's `banded-dust`).
    pub fn set_look(
        &mut self,
        effect: EffectId,
        emitter: usize,
        light: Light,
        step: Option<Stepping>,
    ) -> bool {
        let Some(emitter) =
            self.effects.get_mut(usize::from(effect.0)).and_then(|effect| effect.emitters.get_mut(emitter))
        else {
            return false;
        };
        if emitter.is_stateless() && (light == Light::Banded || step.is_some()) {
            return false;
        }
        // A strip (M6 N6) or a mesh (M6 N7) is light or banded (M6 N6b), never lit; a bend (M6 N13) takes no light
        // but its own.
        if ((emitter.render.is_strip() || emitter.render.is_mesh()) && light == Light::Lit)
            || (emitter.render.is_bend() && light != Light::Emissive)
        {
            return false;
        }
        emitter.light = light;
        emitter.step = step;
        true
    }

    /// Whether any of its emitters' quads take banded light (M6 N5): what a scene declares so the renderer builds the
    /// sprites' banded variant ahead, and builds none of it otherwise. A banded mesh emitter's are
    /// [`Self::has_banded_meshes`], and a banded strip's [`Self::has_banded_strips`].
    #[must_use]
    pub fn has_banded(&self) -> bool {
        self.emitters().any(|emitter| {
            emitter.light == Light::Banded && !emitter.render.is_mesh() && !emitter.render.is_strip()
        })
    }

    /// Whether any of its emitters draws strips in banded light (M6 N6b): what a scene declares so the renderer builds
    /// the banded variant's ribbon path ahead, and builds none of it otherwise.
    #[must_use]
    pub fn has_banded_strips(&self) -> bool {
        self.emitters().any(|emitter| emitter.light == Light::Banded && emitter.render.is_strip())
    }

    /// Whether any of its emitters casts a light (M6 N13): a world whose library has none passes over none of its
    /// particles for them.
    #[must_use]
    pub fn has_lights(&self) -> bool {
        self.effects.iter().flat_map(|effect| &effect.emitters).any(|emitter| emitter.point_light.is_some())
    }
}

/// Whether both ends are finite and in order.
fn range_ok((low, high): Range) -> bool {
    low.is_finite() && high.is_finite() && low <= high
}

pub(crate) fn share_ok(value: f32) -> bool {
    (0.0..=1.0).contains(&value)
}

pub(crate) type Problem = (&'static str, &'static str);

/// Fails with `field`'s name when `ok` doesn't hold.
pub(crate) fn require(ok: bool, field: &'static str, problem: &'static str) -> Result<(), Problem> {
    if ok { Ok(()) } else { Err((field, problem)) }
}

/// Fails with `field`'s name if the curve isn't valid.
pub(crate) fn curve_ok<T: crate::curve::CurveValue>(
    curve: &Curve<T>,
    field: &'static str,
) -> Result<(), Problem> {
    curve.problem().map_or(Ok(()), |problem| Err((field, problem)))
}

impl EmitterDesc {
    /// Whether it has forces or a ground (M6 N2): what a step resolves for it, and its particles run through. A
    /// stateless emitter's are its closed form's, never a step's.
    pub(crate) fn is_moved(&self) -> bool {
        !self.is_stateless() && (!self.forces.is_empty() || self.collide.is_some())
    }

    /// Whether its particles take the stateless path (M6 N8a), which a [`VfxWorld`](crate::VfxWorld) never
    /// simulates.
    #[must_use]
    pub fn is_stateless(&self) -> bool {
        self.sim == Sim::Stateless
    }

    /// Its stateless form, as the GPU and the CPU reference read it (M6 N8a), if it is stateless: its own
    /// fields resolved, the forces it may have as the closed form's wind and noise terms. Allocates nothing.
    #[must_use]
    pub fn stateless(&self) -> Option<StatelessEmitter> {
        if !self.is_stateless() {
            return None;
        }
        let spawn = self.stateless_spawn()?;
        let mut wind = 0.0;
        let mut noise = None;
        for force in &self.forces {
            match *force {
                Force::Wind { response } => wind = response,
                Force::Noise { strength, frequency, octaves, drift } => {
                    noise = Some(StatelessNoise { strength, frequency, octaves: u32::from(octaves), drift });
                }
                // A check refuses them on a stateless emitter.
                Force::Vortex { .. } | Force::Attract { .. } | Force::LimitSpeed { .. } => {}
            }
        }
        let facing = match self.facing {
            Facing::Camera { spin } => StatelessFacing::Camera { spin },
            Facing::Velocity { stretch } => StatelessFacing::Velocity { stretch },
            Facing::Upright => StatelessFacing::Upright,
        };
        // A curve holds at most `MAX_KEYS` keys, which the stateless form holds inline: nothing allocates.
        let mut size = [(0.0, 0.0); MAX_KEYS];
        let mut alpha = [(0.0, 0.0); MAX_KEYS];
        let mut color = [(0.0, [0.0; 3]); MAX_KEYS];
        let motion = &self.motion;
        Some(StatelessEmitter::new(&StatelessParams {
            spawn,
            delay: self.delay,
            lifetime: self.lifetime,
            source: self.source.stateless(),
            speed: motion.speed,
            direction: Vec3::from(motion.direction),
            spread: motion.spread,
            gravity: motion.gravity,
            drag: motion.drag,
            wind,
            noise,
            facing,
            size_scale: self.size_scale,
            size: copy_keys(&self.size, &mut size),
            alpha: copy_keys(&self.alpha, &mut alpha),
            color: copy_keys(&self.color, &mut color),
            wrap: self.wrap.map(Vec3::from),
            shape: self.shape.into(),
            light: self.light.into(),
            additive: self.additive,
            soft: self.soft,
            far_alpha: self.far_alpha,
            far_line: self.far_line,
        }))
    }

    /// Its spawn as the stateless form's, if it has one: a spawn along a move hasn't.
    fn stateless_spawn(&self) -> Option<StatelessSpawn> {
        match self.spawn {
            Spawn::Burst { count } => Some(StatelessSpawn::Burst { count }),
            Spawn::Rate { per_second, duration } => Some(StatelessSpawn::Rate { per_second, duration }),
            Spawn::Repeat { count, interval, times } => {
                Some(StatelessSpawn::Repeat { count, interval, times })
            }
            Spawn::PerMeter { .. } => None,
        }
    }

    /// What a stateless emitter can't do (M6 N8a): what needs a particle's state, and more particles alive at
    /// once than its slots hold.
    fn stateless_problem(&self) -> Result<(), Problem> {
        let spawn =
            self.stateless_spawn().ok_or(("spawn", "a stateless emitter can't spawn along a move"))?;
        require(
            spawn.slots(self.lifetime.1) <= u64::from(MAX_STATELESS_SLOTS),
            "spawn",
            "a stateless emitter keeps at most 4096 particles alive at once",
        )?;
        let winds = self.forces.iter().filter(|force| matches!(force, Force::Wind { .. })).count();
        let noises = self.forces.iter().filter(|force| force.is_noise()).count();
        require(
            winds <= 1 && noises <= 1 && winds + noises == self.forces.len(),
            "forces",
            "a stateless emitter takes at most a wind and a noise",
        )?;
        require(self.collide.is_none(), "collide", "a stateless emitter can't meet the ground")?;
        // The stateless draw has no banded variant and no drawing clock (M6 N5's terms are the sprites' alone).
        require(self.light != Light::Banded, "light", "a stateless emitter takes no banded light")?;
        require(self.step.is_none(), "step", "a stateless emitter can't step its look")?;
        if let Some(half) = self.wrap {
            require(
                half.into_iter().all(|value| value.is_finite() && value > 0.0),
                "wrap",
                "a wrap's half extents must be above 0",
            )?;
        }
        Ok(())
    }

    fn problem(&self) -> Result<(), Problem> {
        match self.spawn {
            Spawn::Burst { count } => {
                require(count >= 1, "spawn", "a burst must fire at least one")?;
                require(count <= MAX_BURST, "spawn", "a burst fires at most 4096")?;
            }
            Spawn::Rate { per_second, duration } => {
                require(per_second.is_finite() && per_second > 0.0, "spawn", "a rate must be above 0")?;
                require(per_second <= MAX_RATE, "spawn", "a rate fires at most 245760 a second")?;
                require(duration.is_finite() && duration >= 0.0, "spawn", "a duration can't be negative")?;
            }
            Spawn::Repeat { count, interval, .. } => {
                require(count >= 1, "spawn", "a repeat must fire at least one")?;
                require(count <= MAX_BURST, "spawn", "a repeat fires at most 4096 at once")?;
                require(interval.is_finite() && interval > 0.0, "spawn", "an interval must be above 0")?;
                require(
                    count as f32 / interval <= MAX_RATE,
                    "spawn",
                    "a repeat fires at most 245760 a second",
                )?;
            }
            Spawn::PerMeter { per_meter } => {
                require(per_meter.is_finite() && per_meter > 0.0, "spawn", "a rate a meter must be above 0")?;
                require(per_meter <= MAX_PER_METER, "spawn", "a rate a meter is at most 1000")?;
            }
        }
        require(self.delay.is_finite() && self.delay >= 0.0, "delay", "can't be negative")?;
        let size_ok = |value: f32| value.is_finite() && value >= 0.0;
        match self.source {
            Source::Point => {}
            Source::Sphere(radius) | Source::Disc(radius) => {
                require(size_ok(radius), "source", "a radius can't be negative")?;
            }
            Source::Ring { radius, width } => {
                require(
                    size_ok(radius) && size_ok(width),
                    "source",
                    "a ring's radius and width can't be negative",
                )?;
            }
            Source::Cone { angle, length } => {
                require(
                    (0.0..90.0).contains(&angle),
                    "source",
                    "a cone's angle must be 0 to under 90 degrees",
                )?;
                require(size_ok(length), "source", "a cone's length can't be negative")?;
            }
            Source::Box(half) => {
                require(half.into_iter().all(size_ok), "source", "a box's half extents can't be negative")?;
            }
            Source::Line(length) => require(size_ok(length), "source", "a line's length can't be negative")?,
        }
        require(range_ok(self.lifetime), "lifetime", "must be (low, high), finite and in order")?;
        require(self.lifetime.0 > 0.0, "lifetime", "must be above 0")?;
        self.motion.problem()?;
        match self.facing {
            Facing::Camera { spin } => {
                require(range_ok(spin), "facing", "`spin` must be (low, high), finite and in order")?;
            }
            Facing::Velocity { stretch } => {
                require(stretch.is_finite() && stretch >= 0.0, "facing", "`stretch` can't be negative")?;
            }
            Facing::Upright => {}
        }
        require(share_ok(self.additive), "additive", "must be 0 to 1")?;
        require(self.soft.is_finite() && self.soft > 0.0, "soft", "must be above 0")?;
        require(range_ok(self.size_scale), "size_scale", "must be (low, high), finite and in order")?;
        require(self.size_scale.0 >= 0.0, "size_scale", "can't be negative")?;
        curve_ok(&self.size, "size")?;
        require(self.size.never_negative(), "size", "can't be negative")?;
        if !self.render.is_bend() || !self.color.0.is_empty() {
            curve_ok(&self.color, "color")?;
            require(self.color.never_negative(), "color", "can't be negative")?;
        }
        curve_ok(&self.alpha, "alpha")?;
        require(self.alpha.never_negative() && self.alpha.at_most_one(), "alpha", "must be 0 to 1")?;
        require(
            self.far_alpha.is_finite() && (0.0..=MAX_FAR_ALPHA).contains(&self.far_alpha),
            "far_alpha",
            "must be 0 to 16",
        )?;
        require(
            self.alpha.0.iter().all(|&(_, alpha)| alpha * self.far_alpha <= 1.0),
            "far_alpha",
            "its opacity times `far_alpha` must be at most 1",
        )?;
        require(
            is_one(&self.far_alpha) || self.is_stateless(),
            "far_alpha",
            "only a stateless emitter's opacity grows with distance",
        )?;
        require(
            is_one(&self.far_alpha) || self.far_line.is_some(),
            "far_line",
            "a `far_alpha` other than 1 needs its far line",
        )?;
        require(
            self.far_line.is_none() || self.is_stateless(),
            "far_line",
            "only a stateless emitter's opacity grows with distance",
        )?;
        require(
            self.far_line.is_none_or(|[from, to]| {
                let rate = (to - from).recip();
                from.is_finite() && from >= 0.0 && rate.is_finite() && rate > 0.0
            }),
            "far_line",
            "must be (from, to), meters from the eye, 0 or more and growing",
        )?;
        require(self.forces.len() <= MAX_FORCES, "forces", "an emitter has at most 6")?;
        for force in &self.forces {
            force.problem()?;
        }
        if let Some(ground) = &self.collide {
            ground.problem()?;
        }
        if self.is_stateless() {
            self.stateless_problem()?;
        } else {
            require(self.wrap.is_none(), "wrap", "only a stateless emitter wraps")?;
        }
        require(self.events.len() <= MAX_EVENTS, "events", "an emitter has at most 3")?;
        require(
            self.events.is_empty() || !self.is_stateless(),
            "events",
            "a stateless emitter's particles fire no events",
        )?;
        for event in &self.events {
            event.problem(self.collide.is_some())?;
        }
        if self.render.is_strip() {
            self.strip_problem()?;
        }
        if let Render::Mesh { spin, .. } = self.render {
            self.mesh_problem(spin)?;
        }
        if let Render::Bend(distortion) = &self.render {
            curve_ok(&distortion.strength, "render")?;
            require(
                distortion.strength.0.iter().all(|&(_, strength)| (0.0..=MAX_BEND).contains(&strength)),
                "render",
                "a bend's `strength` must be 0 to 0.1 of the frame's height",
            )?;
            require(!self.is_stateless(), "sim", "a stateless emitter draws quads, never bends")?;
            require(self.light == Light::Emissive, "light", "a bend is no light: it takes none")?;
            require(self.sheet.is_none(), "sheet", "a bend shows no painted sheet")?;
            // The cap on bends holds an effect's places by its most alive, which a move can't bound.
            require(
                !matches!(self.spawn, Spawn::PerMeter { .. }),
                "spawn",
                "a bend's particles can't be counted along a move",
            )?;
            require(self.lifetime.1 <= MOST_ROOMED_LIFE, "render", "a bend's particles live at most 240 s")?;
            require(self.counted_interval_ok(), "render", "a bend repeats at most every 60 s")?;
        }
        if let Some(light) = &self.point_light {
            light.problem()?;
            require(!self.is_stateless(), "point_light", "a stateless emitter's particles cast no light")?;
        }
        Ok(())
    }

    /// What a mesh emitter can't do (M6 N7): be stateless, take a lit quad's light or a sheet, spawn along a move
    /// (whose particles can't be counted), live past [`MOST_ROOMED_LIFE`] or repeat past [`MOST_COUNTED_INTERVAL`], or
    /// keep more alive at once than [`MAX_EMITTER_MESH_PARTICLES`].
    fn mesh_problem(&self, spin: Range) -> Result<(), Problem> {
        require(range_ok(spin), "render", "a mesh's `spin` must be (low, high), finite and in order")?;
        require(!self.is_stateless(), "sim", "a stateless emitter draws quads, never meshes")?;
        require(self.light != Light::Lit, "light", "a mesh is unlit or banded: `Lit` is a quad's")?;
        require(self.sheet.is_none(), "sheet", "a mesh shows no painted sheet")?;
        require(
            !matches!(self.spawn, Spawn::PerMeter { .. }),
            "spawn",
            "a mesh emitter's particles can't be counted along a move",
        )?;
        require(
            self.lifetime.1 <= MOST_ROOMED_LIFE,
            "render",
            "a mesh emitter's particles live at most 240 s, as far as their count was searched",
        )?;
        require(
            self.counted_interval_ok(),
            "render",
            "a mesh emitter repeats at most every 60 s, as far as its count was searched",
        )?;
        require(
            self.most_alive().is_some_and(|alive| alive <= u64::from(MAX_EMITTER_MESH_PARTICLES)),
            "render",
            "an emitter keeps at most 48 mesh particles alive at once: fewer, or shorter lives",
        )
    }

    /// What a strip can't do (M6 N6): be stateless, be lit (it is light, or banded, M6 N6b), show a sheet, spawn along
    /// a move (whose points can't be counted), live past [`MOST_ROOMED_LIFE`] or repeat past [`MOST_COUNTED_INTERVAL`]
    /// (M6 N7), or draw more points at once than [`MAX_STRIP_POINTS`].
    fn strip_problem(&self) -> Result<(), Problem> {
        match &self.render {
            Render::Sprite | Render::Mesh { .. } | Render::Bend(_) => {}
            Render::Ribbon { width, uv } => {
                curve_ok(width, "render")?;
                require(width.never_negative(), "render", "a ribbon's `width` can't be negative")?;
                if let RibbonUv::Tile(length) = *uv {
                    require(length.is_finite() && length > 0.0, "render", "a ribbon's tile must be above 0")?;
                }
            }
            Render::Beam { to, segments, jitter } => {
                require((1..=MAX_BEAM_SEGMENTS).contains(segments), "render", "a beam has 1 to 64 segments")?;
                require(
                    jitter.is_finite() && (0.0..=MAX_BEAM_JITTER).contains(jitter),
                    "render",
                    "a beam's `jitter` must be 0 to 8",
                )?;
                if let BeamEnd::Local(point) = to {
                    require(
                        point.iter().all(|value| value.is_finite()),
                        "render",
                        "a beam's end must be finite",
                    )?;
                }
            }
        }
        require(!self.is_stateless(), "sim", "a stateless emitter draws quads, never strips")?;
        require(self.light != Light::Lit, "light", "a strip is light or banded, never lit")?;
        require(self.sheet.is_none(), "sheet", "a strip shows no painted sheet")?;
        require(
            !matches!(self.spawn, Spawn::PerMeter { .. }),
            "spawn",
            "a strip's points can't be counted along a move",
        )?;
        require(
            self.lifetime.1 <= MOST_ROOMED_LIFE,
            "render",
            "a strip emitter's particles live at most 240 s, as far as their count was searched",
        )?;
        require(
            self.counted_interval_ok(),
            "render",
            "a strip emitter repeats at most every 60 s, as far as its count was searched",
        )?;
        require(
            self.strip_points().is_some_and(|points| points <= u64::from(MAX_STRIP_POINTS)),
            "render",
            "an emitter's strips draw at most 384 points at once: fewer particles alive, or fewer segments",
        )
    }

    /// The most particles its spawn keeps alive at once (M6 N6), its longest life's worth and a step's (M6 N7,
    /// `births_within`), saturating: `None` for a spawn along a move. A sub-emitter's count is its burst's,
    /// an event's worth.
    #[must_use]
    pub fn most_alive(&self) -> Option<u64> {
        self.births_within(f64::from(self.lifetime.1))
    }

    /// The most particles its spawn births on the steps ending within any `window` seconds (M6 N7), saturating: a
    /// burst's count, a rate's whole window and a step ([`BOUND_STEP`]) and one more, at most its `duration`'s and
    /// one more, or a repeat's bursts that fit in the window and a step, their quotient taken [`BOUND_MARGIN`] over
    /// against f32's rounding and drift, as far as that was searched at the fixed tick (lives to
    /// [`MOST_ROOMED_LIFE`], intervals to [`MOST_COUNTED_INTERVAL`]). A step births what its whole span owed, so the
    /// births on the steps within a window were owed over up to a step more. `None` for a spawn along a move. What
    /// [`Self::most_alive`] is, over a particle's longest life, and what a sub-emitter's parents' bound is made of.
    #[must_use]
    pub(crate) fn births_within(&self, window: f64) -> Option<u64> {
        let span = window + BOUND_STEP;
        Some(match self.spawn {
            Spawn::Burst { count } => u64::from(count),
            // One more than the span's worth: the owed fraction carried in can make a whole birth.
            Spawn::Rate { per_second, duration } => {
                let owed = |seconds: f64| ((f64::from(per_second) * seconds).ceil() as u64).saturating_add(1);
                if duration > 0.0 { owed(span).min(owed(f64::from(duration))) } else { owed(span) }
            }
            // The quotient a margin over: f32's rounding and drift mustn't make a window that holds a whole number
            // of intervals, or just under, floor one short.
            Spawn::Repeat { count, interval, times } => {
                let bursts =
                    (((span / f64::from(interval)) * (1.0 + BOUND_MARGIN)).floor() as u64).saturating_add(1);
                u64::from(count).saturating_mul(if times == 0 {
                    bursts
                } else {
                    bursts.min(u64::from(times))
                })
            }
            Spawn::PerMeter { .. } => return None,
        })
    }

    /// Whether its spawn repeats no further apart than [`MOST_COUNTED_INTERVAL`] (M6 N7): what a counted emitter
    /// (a mesh's or a strip's) and a mesh sub-emitter's parents and theirs keep to.
    pub(crate) fn counted_interval_ok(&self) -> bool {
        !matches!(self.spawn, Spawn::Repeat { interval, .. } if interval > MOST_COUNTED_INTERVAL)
    }

    /// The most points its strips draw at once (M6 N6), from the most particles its spawn keeps alive
    /// ([`Self::most_alive`]): one a ribbon's particle, a beam's segments and one more each, saturating. `None` for a
    /// spawn along a move.
    #[must_use]
    pub fn strip_points(&self) -> Option<u64> {
        let alive = self.most_alive()?;
        let each = match self.render {
            Render::Sprite | Render::Mesh { .. } | Render::Bend(_) => 0,
            Render::Ribbon { .. } => 1,
            Render::Beam { segments, .. } => u64::from(segments) + 1,
        };
        Some(alive.saturating_mul(each))
    }
}

impl Source {
    /// The stateless form's (M6 N8a).
    fn stateless(self) -> StatelessSource {
        match self {
            Self::Point => StatelessSource::Point,
            Self::Sphere(radius) => StatelessSource::Sphere { radius },
            Self::Disc(radius) => StatelessSource::Disc { radius },
            Self::Ring { radius, width } => StatelessSource::Ring { radius, width },
            Self::Cone { angle, length } => StatelessSource::Cone { angle, length },
            Self::Box(half) => StatelessSource::Box { half: Vec3::from(half) },
            Self::Line(length) => StatelessSource::Line { length },
        }
    }
}

// A stateless emitter holds every key a curve may have, so none is left out on the way.
const _: () = assert!(MAX_KEYS == STATELESS_KEYS, "a stateless emitter's curves hold a document's");

/// A curve's keys copied into `keys`, which holds as many as a curve may: the slice they fill.
fn copy_keys<'a, T: Copy>(curve: &Curve<T>, keys: &'a mut [(f32, T); MAX_KEYS]) -> &'a [(f32, T)] {
    let count = curve.0.len().min(MAX_KEYS);
    keys[..count].copy_from_slice(&curve.0[..count]);
    &keys[..count]
}

impl Motion {
    fn problem(&self) -> Result<(), Problem> {
        require(range_ok(self.speed), "motion.speed", "must be (low, high), finite and in order")?;
        require(self.speed.0 >= 0.0, "motion.speed", "can't be negative")?;
        let direction = Vec3::from(self.direction);
        require(
            direction.is_finite() && direction.length_squared() > 1e-8,
            "motion.direction",
            "must be finite and not zero",
        )?;
        require((0.0..=180.0).contains(&self.spread), "motion.spread", "must be 0 to 180 degrees")?;
        require(self.gravity.is_finite(), "motion.gravity", "must be finite")?;
        require(self.drag.is_finite() && self.drag >= 0.0, "motion.drag", "can't be negative")?;
        Ok(())
    }
}

impl TrailDesc {
    fn problem(&self) -> Result<(), Problem> {
        require(self.lifetime.is_finite() && self.lifetime > 0.0, "lifetime", "must be above 0")?;
        require(
            (2..=MAX_TRAIL_SAMPLES as u32).contains(&self.max_samples),
            "max_samples",
            "must be 2 to 64",
        )?;
        curve_ok(&self.width, "width")?;
        require(self.width.never_negative(), "width", "can't be negative")?;
        require(share_ok(self.anchor), "anchor", "must be 0 to 1")?;
        curve_ok(&self.color, "color")?;
        require(self.color.never_negative(), "color", "can't be negative")?;
        curve_ok(&self.alpha, "alpha")?;
        require(self.alpha.never_negative() && self.alpha.at_most_one(), "alpha", "must be 0 to 1")?;
        require(
            self.alpha.0.last().is_some_and(|(_, value)| *value == 0.0),
            "alpha",
            "must end at 0, or the tail pops as points retire",
        )?;
        require(share_ok(self.core.position), "core.position", "must be 0 to 1")?;
        require(share_ok(self.core.half_width), "core.half_width", "must be 0 to 1")?;
        curve_ok(&self.core.color, "core.color")?;
        require(self.core.color.never_negative(), "core.color", "can't be negative")?;
        require(self.glow_reach.is_finite() && self.glow_reach > 0.0, "glow_reach", "must be above 0")?;
        require(self.start_fade.is_finite() && self.start_fade >= 0.0, "start_fade", "must be 0 or more")?;
        require(share_ok(self.additive), "additive", "must be 0 to 1")?;
        require(self.soft.is_finite() && self.soft > 0.0, "soft", "must be above 0")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{EventTrigger, MAX_EVENT_DEPTH};
    use crate::mesh::Bend;

    fn emitter() -> EmitterDesc {
        EmitterDesc {
            name: "sparks".to_owned(),
            spawn: Spawn::Burst { count: 4 },
            delay: 0.0,
            source: Source::Point,
            lifetime: (0.1, 0.2),
            motion: Motion::default(),
            shape: Shape::Streak,
            facing: Facing::Velocity { stretch: 0.01 },
            light: Light::Emissive,
            step: None,
            tinted: true,
            additive: 1.0,
            soft: 0.02,
            size_scale: (1.0, 1.0),
            size: Curve(vec![(0.0, 0.05)]),
            color: Curve(vec![(0.0, [1.0, 1.0, 1.0])]),
            alpha: Curve(vec![(0.0, 1.0), (1.0, 0.0)]),
            far_alpha: 1.0,
            far_line: None,
            forces: Vec::new(),
            collide: None,
            sim: Sim::Cpu,
            wrap: None,
            sheet: None,
            events: Vec::new(),
            render: Render::Sprite,
            point_light: None,
        }
    }

    fn trail() -> TrailDesc {
        TrailDesc {
            lifetime: 0.2,
            max_samples: 48,
            width: Curve(vec![(0.0, 1.0)]),
            anchor: 1.0,
            color: Curve(vec![(0.0, [0.2, 0.5, 1.0])]),
            alpha: Curve(vec![(0.0, 1.0), (1.0, 0.0)]),
            core: TrailCore { position: 0.9, half_width: 0.05, color: Curve(vec![(0.0, [4.0, 4.0, 4.0])]) },
            glow_reach: 0.8,
            start_fade: 0.0,
            step: None,
            additive: 0.8,
            soft: 0.02,
        }
    }

    fn library_of(emitter: EmitterDesc) -> Result<EffectLibrary, EffectLibraryError> {
        EffectLibrary::new(vec![Effect {
            name: "hit".to_owned(),
            emitters: vec![emitter],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        }])
    }

    /// The field an edit of a valid emitter makes the library name, with the emitter's name.
    fn emitter_error(edit: impl FnOnce(&mut EmitterDesc)) -> &'static str {
        let mut bad = emitter();
        edit(&mut bad);
        match library_of(bad) {
            Err(EffectLibraryError::Invalid { effect, part, field, .. }) => {
                assert_eq!(effect, "hit");
                assert_eq!(part, "emitter `sparks`");
                field
            }
            other => panic!("expected an invalid emitter, got {other:?}"),
        }
    }

    fn trail_error(edit: impl FnOnce(&mut TrailDesc)) -> &'static str {
        let mut bad = trail();
        edit(&mut bad);
        let effect = Effect {
            name: "swing".to_owned(),
            emitters: Vec::new(),
            trail: Some(bad),
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        match EffectLibrary::new(vec![effect]) {
            Err(EffectLibraryError::Invalid { effect, part, field, .. }) => {
                assert_eq!(effect, "swing");
                assert_eq!(part, "the trail");
                field
            }
            other => panic!("expected an invalid trail, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_names_keep_row_validation_precedence() {
        let first = Effect {
            name: "same".to_owned(),
            emitters: vec![emitter()],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        let mut duplicate = first.clone();
        duplicate.emitters.clear();
        duplicate.trail = None;
        assert!(matches!(EffectLibrary::new(vec![first.clone(), duplicate]),
            Err(EffectLibraryError::DuplicateName(name)) if name == "same"));
        let mut invalid = first;
        invalid.emitters.clear();
        invalid.trail = None;
        assert!(matches!(EffectLibrary::new(vec![invalid.clone(), invalid]),
            Err(EffectLibraryError::Nothing(name)) if name == "same"));
    }

    #[test]
    fn the_shipped_effects_are_valid_and_named() {
        let library = EffectLibrary::default_effects();
        let names: Vec<&str> = library.names().collect();
        // The older effects, then the preset library's (M6 N11), which `presets` lists.
        let older = [
            "hit_spark",
            "sword_trail",
            "dust_puff",
            "cut_spark",
            "break_ring",
            "heavy_spark",
            "finish_burst",
            "blade_trail",
            "warrior_trail",
            "telegraph_mark",
            "dodge_glint",
            "phase_mark",
            "skill_arc",
            "shock_ring",
            "ember_dome",
            "burst_card",
            "telegraph_ground",
            "scorch_mark",
            "ember_drift",
            "spark_bounce",
            "charge_gather",
            "spark_burst",
            "debris_splash",
            "lightning_bolt",
            "drift_motes",
            "shore_mist",
            "energy_ribbon",
            "arc_beam",
            "river_spray",
            "fall_mist",
            "ambient_pollen",
            "ambient_fireflies",
            "ambient_cave_dust",
            "ambient_diamond_dust",
            "ambient_embers",
            "ambient_shrine_sparks",
            "breath",
            "breath_faint",
            "ice_shards",
            "petal_burst",
            "swim_splash_enter",
            "swim_splash_dive",
            "swim_splash_leave",
            "swim_splash_stroke",
            "fireball_glow",
            "heat_haze",
            "falling_leaf",
            "petal",
        ];
        let presets = crate::presets::PRESETS.map(|(name, _)| name);
        assert_eq!(names, [older.as_slice(), presets.as_slice()].concat());
        let haze = library.find("heat_haze").and_then(|id| library.effect(id)).expect("its bend");
        assert!(haze.emitters.iter().all(|emitter| emitter.render.is_bend()));
        // Admission holds an effect's places whole, so one past a tier's cap never bends there: every shipped
        // bending effect fits Mobile-High's, the smallest cap that draws any.
        let cap = u64::from(crate::VfxBudget::MOBILE_HIGH.max_sprite_bends);
        for effect in
            library.effects().iter().filter(|effect| effect.emitters.iter().any(|e| e.render.is_bend()))
        {
            assert!(
                effect.most_bending() <= cap,
                "{} holds {} places of {cap}",
                effect.name,
                effect.most_bending()
            );
        }
        let glow = library.find("fireball_glow").and_then(|id| library.effect(id)).expect("its light");
        assert!(glow.emitters.iter().any(|emitter| emitter.point_light.is_some()) && library.has_lights());
        let trail = library.find("sword_trail").and_then(|id| library.effect(id)).expect("its trail");
        assert!(trail.trail.is_some());
        assert!(library.find("nothing").is_none());
    }

    #[test]
    fn a_library_round_trips_through_its_document() {
        let library = EffectLibrary::default_effects();
        let text = library.to_ron().expect("written");
        assert_eq!(EffectLibrary::from_ron(&text).expect("read"), library);
    }

    #[test]
    fn every_bad_emitter_field_is_named() {
        assert_eq!(emitter_error(|e| e.spawn = Spawn::Burst { count: 0 }), "spawn");
        assert_eq!(emitter_error(|e| e.spawn = Spawn::Burst { count: 5000 }), "spawn");
        let rate = Spawn::Rate { per_second: 0.0, duration: 1.0 };
        assert_eq!(emitter_error(|e| e.spawn = rate), "spawn");
        let rate = Spawn::Rate { per_second: 1.0, duration: -1.0 };
        assert_eq!(emitter_error(|e| e.spawn = rate), "spawn");
        let rate = Spawn::Rate { per_second: 1e12, duration: 0.0 };
        assert_eq!(emitter_error(|e| e.spawn = rate), "spawn");
        let rate = Spawn::Rate { per_second: MAX_RATE, duration: 0.0 };
        assert!(library_of(EmitterDesc { spawn: rate, ..emitter() }).is_ok(), "the most it may hold");
        assert_eq!(emitter_error(|e| e.delay = -1.0), "delay");
        assert_eq!(emitter_error(|e| e.source = Source::Sphere(-1.0)), "source");
        assert_eq!(emitter_error(|e| e.source = Source::Disc(f32::NAN)), "source");
        assert_eq!(emitter_error(|e| e.lifetime = (0.0, 1.0)), "lifetime");
        assert_eq!(emitter_error(|e| e.lifetime = (2.0, 1.0)), "lifetime");
        assert_eq!(emitter_error(|e| e.lifetime = (1.0, f32::INFINITY)), "lifetime");
        assert_eq!(emitter_error(|e| e.motion.speed = (-1.0, 1.0)), "motion.speed");
        assert_eq!(emitter_error(|e| e.motion.direction = [0.0; 3]), "motion.direction");
        assert_eq!(emitter_error(|e| e.motion.spread = 200.0), "motion.spread");
        assert_eq!(emitter_error(|e| e.motion.gravity = f32::NAN), "motion.gravity");
        assert_eq!(emitter_error(|e| e.motion.drag = -1.0), "motion.drag");
        let spin = Facing::Camera { spin: (2.0, 1.0) };
        assert_eq!(emitter_error(|e| e.facing = spin), "facing");
        let stretch = Facing::Velocity { stretch: -1.0 };
        assert_eq!(emitter_error(|e| e.facing = stretch), "facing");
        assert_eq!(emitter_error(|e| e.additive = 1.5), "additive");
        assert_eq!(emitter_error(|e| e.soft = 0.0), "soft");
        assert_eq!(emitter_error(|e| e.size_scale = (-1.0, 1.0)), "size_scale");
        assert_eq!(emitter_error(|e| e.size = Curve(vec![])), "size");
        assert_eq!(emitter_error(|e| e.size = Curve(vec![(0.0, -1.0)])), "size");
        assert_eq!(emitter_error(|e| e.color = Curve(vec![(2.0, [1.0; 3])])), "color");
        assert_eq!(emitter_error(|e| e.color = Curve(vec![(0.0, [-1.0; 3])])), "color");
        assert_eq!(emitter_error(|e| e.alpha = Curve(vec![(0.0, 2.0)])), "alpha");
    }

    /// M6 N2's spawns, forces and ground: each bad value names its field, and the edges hold.
    #[test]
    fn every_bad_force_spawn_and_ground_is_named() {
        let repeat = |count, interval| Spawn::Repeat { count, interval, times: 3 };
        assert_eq!(emitter_error(|e| e.spawn = repeat(0, 0.1)), "spawn");
        assert_eq!(emitter_error(|e| e.spawn = repeat(5000, 0.1)), "spawn");
        assert_eq!(emitter_error(|e| e.spawn = repeat(4, 0.0)), "spawn");
        assert_eq!(emitter_error(|e| e.spawn = repeat(4096, 0.01)), "spawn");
        assert!(library_of(EmitterDesc { spawn: repeat(4096, 1.0), ..emitter() }).is_ok());
        assert_eq!(emitter_error(|e| e.spawn = Spawn::PerMeter { per_meter: 0.0 }), "spawn");
        assert_eq!(emitter_error(|e| e.spawn = Spawn::PerMeter { per_meter: 1001.0 }), "spawn");
        assert_eq!(emitter_error(|e| e.spawn = Spawn::PerMeter { per_meter: f32::NAN }), "spawn");
        let bad = [
            Force::Wind { response: -1.0 },
            Force::Noise { strength: f32::NAN, frequency: 1.0, octaves: 1, drift: 0.0 },
            Force::Noise { strength: 1.0, frequency: 0.0, octaves: 1, drift: 0.0 },
            Force::Noise { strength: 1.0, frequency: 1.0, octaves: 0, drift: 0.0 },
            Force::Noise { strength: 1.0, frequency: 1.0, octaves: 3, drift: 0.0 },
            Force::Noise { strength: 1.0, frequency: 1.0, octaves: 1, drift: -1.0 },
            Force::Vortex { axis: [0.0; 3], strength: 1.0, pull: 0.0 },
            Force::Vortex { axis: [0.0, 1.0, 0.0], strength: f32::INFINITY, pull: 0.0 },
            Force::Attract { point: [f32::NAN, 0.0, 0.0], strength: 1.0, kill_radius: 0.0 },
            Force::Attract { point: [0.0; 3], strength: 1.0, kill_radius: -0.1 },
            Force::LimitSpeed { max: 0.0 },
        ];
        for force in bad {
            assert_eq!(emitter_error(|e| e.forces = vec![force]), "forces", "{force:?}");
        }
        let wind = Force::Wind { response: 1.0 };
        assert_eq!(emitter_error(|e| e.forces = vec![wind; MAX_FORCES + 1]), "forces");
        assert!(library_of(EmitterDesc { forces: vec![wind; MAX_FORCES], ..emitter() }).is_ok());
        let ground = |bounce, friction| Some(Ground { bounce, friction, dies: false, fade: 0.0 });
        assert_eq!(emitter_error(|e| e.collide = ground(1.5, 0.0)), "collide.bounce");
        assert_eq!(emitter_error(|e| e.collide = ground(0.5, -0.1)), "collide.friction");
        assert!(library_of(EmitterDesc { collide: ground(1.0, 1.0), ..emitter() }).is_ok());
        // M6 G5: a fade on the ground is 0 or more seconds.
        let fading = |fade| Some(Ground { bounce: 0.0, friction: 1.0, dies: false, fade });
        for fade in [-1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(emitter_error(|e| e.collide = fading(fade)), "collide.fade", "{fade}");
        }
        assert!(library_of(EmitterDesc { collide: fading(0.6), ..emitter() }).is_ok());
    }

    /// What N2 adds is written only where an emitter has it, and reads back as it was.
    #[test]
    fn forces_and_a_ground_write_only_where_an_emitter_has_them() {
        let plain = library_of(emitter()).expect("valid").to_ron().expect("written");
        assert!(!plain.contains("forces") && !plain.contains("collide"), "{plain}");
        let moved = EmitterDesc {
            spawn: Spawn::Repeat { count: 3, interval: 0.25, times: 0 },
            forces: vec![
                Force::Noise { strength: 2.0, frequency: 1.5, octaves: 2, drift: 0.5 },
                Force::Vortex { axis: [0.0, 1.0, 0.0], strength: 3.0, pull: 1.0 },
                Force::LimitSpeed { max: 4.0 },
            ],
            collide: Some(Ground { bounce: 0.4, friction: 0.2, dies: false, fade: 0.0 }),
            ..emitter()
        };
        let library = library_of(moved).expect("valid");
        let text = library.to_ron().expect("written");
        assert!(text.contains("forces") && text.contains("collide"), "{text}");
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), library);
    }

    /// M6 N8a's sources take their sizes, and a stateless emitter takes only what its closed form can do:
    /// each refusal names its field.
    #[test]
    fn a_stateless_emitter_takes_only_its_closed_set() {
        let bad_sources = [
            Source::Ring { radius: -1.0, width: 0.1 },
            Source::Ring { radius: 1.0, width: f32::NAN },
            Source::Cone { angle: 90.0, length: 1.0 },
            Source::Cone { angle: 30.0, length: -1.0 },
            Source::Box([1.0, -0.5, 1.0]),
            Source::Line(f32::INFINITY),
        ];
        for source in bad_sources {
            assert_eq!(emitter_error(|e| e.source = source), "source", "{source:?}");
        }
        let stateless = || EmitterDesc { sim: Sim::Stateless, ..emitter() };
        let error = |edit: fn(&mut EmitterDesc)| {
            emitter_error(|e| {
                *e = stateless();
                edit(e);
            })
        };
        assert!(library_of(stateless()).is_ok());
        assert_eq!(error(|e| e.spawn = Spawn::PerMeter { per_meter: 4.0 }), "spawn");
        // 4096 alive at once at most: a rate of 2048 a second living two seconds fills it.
        let too_many = |e: &mut EmitterDesc| {
            e.spawn = Spawn::Rate { per_second: 2049.0, duration: 0.0 };
            e.lifetime = (1.0, 2.0);
        };
        assert_eq!(error(too_many), "spawn");
        assert!(
            library_of(EmitterDesc {
                spawn: Spawn::Rate { per_second: 2048.0, duration: 0.0 },
                lifetime: (1.0, 2.0),
                ..stateless()
            })
            .is_ok()
        );
        assert_eq!(error(|e| e.spawn = Spawn::Repeat { count: 1500, interval: 0.05, times: 0 }), "spawn");
        assert_eq!(error(|e| e.forces = vec![Force::LimitSpeed { max: 2.0 }]), "forces");
        assert_eq!(
            error(|e| e.forces = vec![Force::Vortex { axis: [0.0, 1.0, 0.0], strength: 1.0, pull: 0.0 }]),
            "forces"
        );
        assert_eq!(error(|e| e.forces = vec![Force::Wind { response: 1.0 }; 2]), "forces");
        assert_eq!(
            error(|e| e.collide = Some(Ground { bounce: 0.0, friction: 0.0, dies: true, fade: 0.0 })),
            "collide"
        );
        assert_eq!(error(|e| e.light = Light::Banded), "light");
        assert_eq!(error(|e| e.step = Some(Stepping::Twos)), "step");
        assert!(
            library_of(EmitterDesc { light: Light::Lit, ..stateless() }).is_ok(),
            "lit draws on the stateless path"
        );
        assert_eq!(error(|e| e.wrap = Some([4.0, 0.0, 4.0])), "wrap");
        assert_eq!(
            emitter_error(|e| e.wrap = Some([4.0, 2.0, 4.0])),
            "wrap",
            "only a stateless emitter wraps"
        );
        let full = EmitterDesc {
            forces: vec![
                Force::Noise { strength: 1.0, frequency: 0.5, octaves: 2, drift: 0.2 },
                Force::Wind { response: 2.0 },
            ],
            wrap: Some([8.0, 3.0, 8.0]),
            source: Source::Box([8.0, 3.0, 8.0]),
            ..stateless()
        };
        assert!(library_of(full).is_ok());
    }

    /// A far opacity (M6 line 51) is a stateless emitter's, finite, 0 to 16, and its opacity times it at most 1, along
    /// a far line of its own, 0 or more and growing, which a stateless emitter alone has, inert at a far opacity of
    /// 1; both are written only where they're set, read back as they were, and reach the stateless form.
    #[test]
    fn a_far_opacity_is_a_stateless_emitters_along_its_own_line() {
        let faint = || EmitterDesc {
            sim: Sim::Stateless,
            spawn: Spawn::Rate { per_second: 2.0, duration: 0.0 },
            alpha: Curve(vec![(0.0, 0.0), (0.3, 0.1), (1.0, 0.0)]),
            ..emitter()
        };
        let far = |far_alpha| EmitterDesc { far_alpha, far_line: Some([20.0, 40.0]), ..faint() };
        let library = library_of(far(8.0)).expect("valid");
        let text = library.to_ron().expect("written");
        assert!(text.contains("far_alpha: 8.0") && text.contains("far_line: Some((20.0, 40.0))"), "{text}");
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), library);
        let resolved = library.effects[0].emitters[0].stateless().expect("stateless");
        let (near, halfway, beyond) =
            (resolved.far_alpha(10.0), resolved.far_alpha(30.0), resolved.far_alpha(50.0));
        assert!(
            near == 1.0 && halfway == 4.5 && beyond == 8.0,
            "{near} near, {halfway} halfway, {beyond} beyond"
        );
        for plain in [faint(), emitter()] {
            let text = library_of(plain).expect("valid").to_ron().expect("written");
            assert!(!text.contains("far_"), "written only where it isn't 1: {text}");
        }
        let error = |far_alpha| emitter_error(|e| *e = far(far_alpha));
        for far_alpha in [f32::NAN, f32::INFINITY, -1.0, 16.5] {
            assert_eq!(error(far_alpha), "far_alpha", "{far_alpha}");
        }
        assert_eq!(error(10.5), "far_alpha", "0.1 × 10.5 is past 1");
        assert!(library_of(far(0.0)).is_ok(), "fading out far");
        assert!(library_of(far(10.0)).is_ok(), "0.1 × 10 is 1");
        let cpu = EmitterDesc { sim: Sim::Cpu, ..far(4.0) };
        assert_eq!(emitter_error(|e| *e = cpu.clone()), "far_alpha", "only a stateless emitter's");
        let line = |far_line| emitter_error(|e| *e = EmitterDesc { far_line, ..far(4.0) });
        assert_eq!(line(None), "far_line", "a far opacity needs its line");
        let inert = library_of(EmitterDesc { far_line: Some([20.0, 40.0]), ..faint() }).expect("a line at 1");
        let inert = inert.effects[0].emitters[0].stateless().expect("stateless");
        assert_eq!([10.0, 30.0, 50.0].map(|distance| inert.far_alpha(distance)), [1.0; 3], "inert at 1");
        let cpu_line = EmitterDesc { sim: Sim::Cpu, far_line: Some([20.0, 40.0]), ..faint() };
        assert_eq!(emitter_error(|e| *e = cpu_line.clone()), "far_line", "a stateless emitter's alone");
        let tiny = f32::from_bits(1);
        for bad in
            [[f32::NAN, 40.0], [-1.0, 40.0], [20.0, f32::INFINITY], [40.0, 20.0], [20.0, 20.0], [0.0, tiny]]
        {
            assert_eq!(line(Some(bad)), "far_line", "{bad:?}");
        }
        assert!(
            library_of(EmitterDesc { far_line: Some([0.0, 0.5]), ..far(4.0) }).is_ok(),
            "from the eye on"
        );
    }

    /// What N8a adds is written only where an emitter has it, and reads back as it was.
    #[test]
    fn a_stateless_emitter_writes_only_what_it_has() {
        let plain = library_of(emitter()).expect("valid").to_ron().expect("written");
        assert!(!plain.contains("sim") && !plain.contains("wrap"), "{plain}");
        let stateless = EmitterDesc {
            sim: Sim::Stateless,
            spawn: Spawn::Rate { per_second: 40.0, duration: 0.0 },
            source: Source::Cone { angle: 20.0, length: 1.5 },
            wrap: Some([6.0, 2.0, 6.0]),
            ..emitter()
        };
        let library = library_of(stateless).expect("valid");
        let text = library.to_ron().expect("written");
        assert!(
            text.contains("sim: Stateless") && text.contains("wrap:") && text.contains("Cone("),
            "{text}"
        );
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), library);
        for source in
            [Source::Ring { radius: 2.0, width: 0.5 }, Source::Box([1.0, 2.0, 3.0]), Source::Line(4.0)]
        {
            let library = library_of(EmitterDesc { source, ..emitter() }).expect("valid");
            assert_eq!(EffectLibrary::from_ron(&library.to_ron().expect("written")).expect("reads"), library);
        }
    }

    /// What N4a adds is written only where an emitter names a sheet, reads back as it was, and the library lists
    /// its sheets sorted, each once, whichever emitters name them.
    #[test]
    fn a_sheet_writes_only_where_an_emitter_names_one() {
        let plain = library_of(emitter()).expect("valid");
        assert!(!plain.to_ron().expect("written").contains("sheet"));
        assert!(plain.sheets().is_empty());
        let [smoke, spark] = ["7c4b0a9e-3f1d-4c2a-9b8e-5d6f7a8b9c0d", "1d2e3f40-5a6b-4c7d-8e9f-a0b1c2d3e4f5"]
            .map(|text| text.parse::<AssetId>().expect("an ID"));
        let named =
            |name: &str, sheet| EmitterDesc { name: name.to_owned(), sheet: Some(sheet), ..emitter() };
        let effect = |name: &str, emitters| Effect {
            name: name.to_owned(),
            emitters,
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        let library = EffectLibrary::new(vec![
            effect("puff", vec![named("a", smoke), emitter(), named("b", spark)]),
            effect("again", vec![named("c", smoke)]),
        ])
        .expect("valid");
        let text = library.to_ron().expect("written");
        assert!(text.contains(r#"sheet: Some("7c4b0a9e-3f1d-4c2a-9b8e-5d6f7a8b9c0d")"#), "{text}");
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), library);
        assert_eq!(library.sheets(), [spark, smoke], "sorted, each once");
    }

    /// M6 N5: an emitter's stepping and banded light are written where set and read back, and left out where not, so
    /// a library without them is the text it was; laying them changes nothing else.
    #[test]
    fn stepping_and_banded_light_round_trip_and_are_left_out_where_unset() {
        let plain = library_of(emitter()).expect("valid");
        let text = plain.to_ron().expect("written");
        assert!(!text.contains("step") && !text.contains("Banded"), "{text}");
        assert!(!plain.has_banded());
        let mut laid = plain.clone();
        assert!(laid.set_look(EffectId(0), 0, Light::Banded, Some(Stepping::Twos)));
        assert!(!laid.set_look(EffectId(0), 1, Light::Banded, None), "no second emitter");
        let mut motes = library_of(EmitterDesc { sim: Sim::Stateless, ..emitter() }).expect("valid");
        let before = motes.clone();
        assert!(!motes.set_look(EffectId(0), 0, Light::Banded, None), "a stateless emitter has no bands");
        assert!(!motes.set_look(EffectId(0), 0, Light::Lit, Some(Stepping::Twos)), "nor a drawing clock");
        assert_eq!(motes, before, "a refused look changes nothing");
        let text = laid.to_ron().expect("written");
        assert!(text.contains("light: Banded") && text.contains("step: Some(Twos)"), "{text}");
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), laid);
        assert!(laid.has_banded());
        assert!(laid.set_look(EffectId(0), 0, Light::Emissive, None));
        assert_eq!(laid, plain);
        assert_eq!([Stepping::Ones, Stepping::Twos, Stepping::Threes].map(Stepping::frames), [1, 2, 3]);
    }

    fn ribbon(uv: RibbonUv) -> Render {
        Render::Ribbon { width: Curve(vec![(0.0, 1.0), (1.0, 0.25)]), uv }
    }

    fn beam(segments: u32, jitter: f32) -> Render {
        Render::Beam { to: BeamEnd::Target, segments, jitter }
    }

    /// M6 N6: a ribbon and a beam take only what a strip can draw, and each refusal names its field: the render
    /// mode's own fields, a stateless emitter, a lit one (M6 N6b: banded light is a strip's), a sheet, a spawn along a
    /// move, and more points at once than Mobile-Low's cap.
    #[test]
    fn a_strip_takes_only_what_it_can_draw_and_each_refusal_is_named() {
        let strip = |render| EmitterDesc { render, ..emitter() };
        for render in
            [ribbon(RibbonUv::Segment), ribbon(RibbonUv::Stretch), ribbon(RibbonUv::Tile(0.5)), beam(16, 0.2)]
        {
            assert!(library_of(strip(render.clone())).is_ok(), "{render:?}");
            let banded = EmitterDesc { light: Light::Banded, ..strip(render.clone()) };
            assert!(library_of(banded).is_ok(), "banded {render:?}");
        }
        let local = |point| Render::Beam { to: BeamEnd::Local(point), segments: 4, jitter: 0.0 };
        assert!(library_of(strip(local([0.0, 1.0, 2.0]))).is_ok());
        let bad_renders = [
            ribbon(RibbonUv::Tile(0.0)),
            ribbon(RibbonUv::Tile(f32::NAN)),
            Render::Ribbon { width: Curve(vec![(0.0, -1.0)]), uv: RibbonUv::Segment },
            Render::Ribbon { width: Curve(Vec::new()), uv: RibbonUv::Segment },
            beam(0, 0.0),
            beam(MAX_BEAM_SEGMENTS + 1, 0.0),
            beam(4, -0.1),
            beam(4, MAX_BEAM_JITTER + 0.1),
            beam(4, f32::NAN),
            local([f32::INFINITY, 0.0, 0.0]),
        ];
        for render in bad_renders {
            assert_eq!(emitter_error(|bad| bad.render = render.clone()), "render", "{render:?}");
        }
        let as_ribbon = |bad: &mut EmitterDesc| bad.render = ribbon(RibbonUv::Segment);
        assert_eq!(
            emitter_error(|bad| {
                as_ribbon(bad);
                bad.light = Light::Lit;
            }),
            "light"
        );
        assert_eq!(
            emitter_error(|bad| {
                as_ribbon(bad);
                bad.sheet = Some(AssetId::from_bytes([3; 16]));
            }),
            "sheet"
        );
        assert_eq!(
            emitter_error(|bad| {
                as_ribbon(bad);
                bad.sim = Sim::Stateless;
            }),
            "sim"
        );
        assert_eq!(
            emitter_error(|bad| {
                as_ribbon(bad);
                bad.spawn = Spawn::PerMeter { per_meter: 4.0 };
            }),
            "spawn"
        );
        // The most points at once: a ribbon's particle each, a beam's segments and one more each.
        let burst = |count, render| EmitterDesc { spawn: Spawn::Burst { count }, render, ..emitter() };
        assert!(library_of(burst(MAX_STRIP_POINTS, ribbon(RibbonUv::Segment))).is_ok());
        assert!(library_of(burst(22, beam(16, 0.0))).is_ok(), "22 × 17 = 374");
        // M6 N7: lives up to four minutes and repeats up to a minute apart, as far as the bounds were searched.
        let lasting = |life| EmitterDesc { lifetime: (1.0, life), ..burst(8, ribbon(RibbonUv::Segment)) };
        assert!(library_of(lasting(MOST_ROOMED_LIFE)).is_ok());
        assert_eq!(
            emitter_error(|bad| *bad = lasting(MOST_ROOMED_LIFE.next_up())),
            "render",
            "past four minutes"
        );
        let spaced = |interval| EmitterDesc {
            spawn: Spawn::Repeat { count: 8, interval, times: 0 },
            ..burst(8, ribbon(RibbonUv::Segment))
        };
        assert!(library_of(spaced(MOST_COUNTED_INTERVAL)).is_ok());
        assert_eq!(
            emitter_error(|bad| *bad = spaced(MOST_COUNTED_INTERVAL.next_up())),
            "render",
            "past a minute apart"
        );
        for render in [ribbon(RibbonUv::Segment), beam(16, 0.0)] {
            let count = if render == beam(16, 0.0) { 23 } else { MAX_STRIP_POINTS + 1 };
            assert_eq!(
                emitter_error(|bad| {
                    bad.spawn = Spawn::Burst { count };
                    bad.render = render;
                }),
                "render"
            );
        }
        let rate = EmitterDesc {
            spawn: Spawn::Rate { per_second: 100.0, duration: 0.0 },
            lifetime: (0.1, 0.25),
            render: ribbon(RibbonUv::Segment),
            ..emitter()
        };
        assert_eq!(rate.strip_points(), Some(28), "the longest life's worth and a step's, and one more");
        let repeat = EmitterDesc {
            spawn: Spawn::Repeat { count: 2, interval: 0.125, times: 0 },
            lifetime: (0.25, 0.25),
            render: beam(16, 0.0),
            ..emitter()
        };
        assert_eq!(repeat.strip_points(), Some(3 * 2 * 17), "three bursts alive, two beams each");
        // A finite life too long to count saturates, never overflows: refused, not passed by a wrap to 0.
        for long in
            [EmitterDesc { lifetime: (0.5, 1e20), ..rate }, EmitterDesc { lifetime: (0.5, 1e20), ..repeat }]
        {
            assert_eq!(long.strip_points(), Some(u64::MAX), "{:?}", long.spawn);
            assert_eq!(emitter_error(|bad| *bad = long.clone()), "render", "{:?}", long.spawn);
        }
        let shipped = EffectLibrary::default_effects();
        for name in ["energy_ribbon", "arc_beam"] {
            let effect = shipped.find(name).and_then(|id| shipped.effect(id)).expect("a shipped strip");
            assert!(effect.emitters.iter().any(|emitter| emitter.render.is_strip()), "{name}");
        }
    }

    /// M6 N6: an emitter writes `render` only where it draws strips, so a library of quads writes as it did, and a
    /// strip round-trips; a strip refuses a sheet or lit light laid over it, as its document would, and takes a step
    /// and banded light (M6 N6b), which it writes and reads back.
    #[test]
    fn a_render_mode_writes_only_where_an_emitter_draws_strips() {
        let plain = library_of(emitter()).expect("valid");
        assert!(!plain.to_ron().expect("written").contains("render"));
        for render in [ribbon(RibbonUv::Tile(0.5)), beam(8, 0.3)] {
            let mut strip = library_of(EmitterDesc { render, ..emitter() }).expect("valid");
            let text = strip.to_ron().expect("written");
            assert!(text.contains("render: "), "{text}");
            assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), strip);
            let before = strip.clone();
            assert!(!strip.set_sheet(EffectId(0), 0, Some(AssetId::from_bytes([3; 16]))));
            assert!(!strip.set_look(EffectId(0), 0, Light::Lit, None));
            assert_eq!(strip, before, "a refused term changes nothing");
            assert!(!strip.has_banded() && !strip.has_banded_strips());
            assert!(strip.set_look(EffectId(0), 0, Light::Banded, Some(Stepping::Twos)));
            assert!(strip.has_banded_strips() && !strip.has_banded(), "a banded strip's is its own variant");
            let text = strip.to_ron().expect("written");
            assert!(text.contains("light: Banded"), "{text}");
            assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), strip);
            assert!(strip.set_look(EffectId(0), 0, Light::Emissive, Some(Stepping::Twos)));
        }
        // A bend takes no light but its own, banded none either (M6 N13).
        let bend = Render::Bend(Distortion { bend: Bend::Shimmer, strength: Curve(vec![(0.0, 0.01)]) });
        let mut bending = library_of(EmitterDesc { render: bend.clone(), ..emitter() }).expect("valid");
        for light in [Light::Banded, Light::Lit] {
            assert!(!bending.set_look(EffectId(0), 0, light, None), "{light:?}");
            assert_eq!(
                emitter_error(|bad| {
                    bad.render = bend.clone();
                    bad.light = light;
                }),
                "light"
            );
        }
    }

    fn shards(align: MeshAlign) -> Render {
        Render::Mesh { shape: MeshShape::Shard, spin: (2.0, 6.0), align }
    }

    /// M6 N7: a mesh emitter takes only what a mesh particle can draw, and each refusal names its field: its spin,
    /// a stateless emitter, a lit quad's light, a sheet, a spawn along a move, and more alive at once than
    /// Mobile-Low's cap. It takes banded light and a step.
    #[test]
    fn a_mesh_emitter_takes_only_what_it_can_draw_and_each_refusal_is_named() {
        let mesh = |render, light| EmitterDesc { render, light, ..emitter() };
        let shapes = [
            MeshShape::SlashArc,
            MeshShape::Ring,
            MeshShape::Column,
            MeshShape::Dome,
            MeshShape::Card,
            MeshShape::Bolt,
            MeshShape::Shard,
            MeshShape::Petal,
            MeshShape::Chip,
        ];
        assert_eq!(shapes.len(), sapphire_look::VfxMeshShape::ALL.len(), "every shape a mesh draws");
        for shape in shapes {
            for align in [MeshAlign::Tumble, MeshAlign::Velocity] {
                for light in [Light::Emissive, Light::Banded] {
                    let render = Render::Mesh { shape, spin: (0.0, 0.0), align };
                    assert!(library_of(mesh(render, light)).is_ok(), "{shape:?} {align:?} {light:?}");
                }
            }
        }
        for spin in [(2.0, 1.0), (f32::NAN, 1.0), (0.0, f32::INFINITY)] {
            let render = Render::Mesh { shape: MeshShape::Chip, spin, align: MeshAlign::Tumble };
            assert_eq!(emitter_error(|bad| bad.render = render), "render", "{spin:?}");
        }
        type Edit = fn(&mut EmitterDesc);
        let as_mesh = |bad: &mut EmitterDesc| bad.render = shards(MeshAlign::Tumble);
        let refusals: [(&str, Edit); 4] = [
            ("light", |bad| bad.light = Light::Lit),
            ("sheet", |bad| bad.sheet = Some(AssetId::from_bytes([3; 16]))),
            ("sim", |bad| bad.sim = Sim::Stateless),
            ("spawn", |bad| bad.spawn = Spawn::PerMeter { per_meter: 4.0 }),
        ];
        for (field, edit) in refusals {
            assert_eq!(
                emitter_error(|bad| {
                    as_mesh(bad);
                    edit(bad);
                }),
                field
            );
        }
        let burst = |count| EmitterDesc {
            spawn: Spawn::Burst { count },
            render: shards(MeshAlign::Tumble),
            ..emitter()
        };
        assert!(library_of(burst(MAX_EMITTER_MESH_PARTICLES)).is_ok());
        assert_eq!(
            emitter_error(|bad| *bad = burst(MAX_EMITTER_MESH_PARTICLES + 1)),
            "render",
            "past Mobile-Low's cap"
        );
        // Lives up to four minutes and repeats up to a minute apart, as far as the bounds were searched.
        let lasting = |life| EmitterDesc { lifetime: (1.0, life), ..burst(24) };
        assert!(library_of(lasting(MOST_ROOMED_LIFE)).is_ok());
        assert_eq!(
            emitter_error(|bad| *bad = lasting(MOST_ROOMED_LIFE.next_up())),
            "render",
            "past four minutes"
        );
        let spaced =
            |interval| EmitterDesc { spawn: Spawn::Repeat { count: 24, interval, times: 0 }, ..burst(24) };
        assert!(library_of(spaced(MOST_COUNTED_INTERVAL)).is_ok());
        assert_eq!(
            emitter_error(|bad| *bad = spaced(MOST_COUNTED_INTERVAL.next_up())),
            "render",
            "past a minute apart"
        );
        let endless = EmitterDesc {
            spawn: Spawn::Rate { per_second: 40.0, duration: 0.0 },
            lifetime: (2.0, 2.0),
            render: shards(MeshAlign::Velocity),
            ..emitter()
        };
        assert!(library_of(endless.clone()).is_err(), "82 alive at once, with a step's births");
        assert!(library_of(EmitterDesc { lifetime: (0.9, 1.15), ..endless }).is_ok(), "48 at most");
    }

    /// M6 N7: an emitter of mesh particles writes its shape, and its spin and turn where set, reads back as it was
    /// (a library without one writes as it did, the N6 test above), takes a banded look but no sheet or lit look,
    /// and is what a scene declares: the mesh family, and its banded variant only when banded.
    #[test]
    fn a_mesh_emitter_round_trips_and_declares_its_family() {
        let plain = library_of(emitter()).expect("valid");
        assert!(!plain.has_meshes() && !plain.has_banded_meshes());
        let still = Render::Mesh { shape: MeshShape::Petal, spin: (0.0, 0.0), align: MeshAlign::Tumble };
        let still = library_of(EmitterDesc { render: still, ..emitter() }).expect("valid");
        let text = still.to_ron().expect("written");
        assert!(text.contains("shape: Petal") && !text.contains("align"), "{text}");
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), still);
        let mut mesh =
            library_of(EmitterDesc { render: shards(MeshAlign::Velocity), ..emitter() }).expect("valid");
        let text = mesh.to_ron().expect("written");
        assert!(text.contains("render: Mesh(") && text.contains("align: Velocity"), "{text}");
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), mesh);
        assert!(mesh.has_meshes() && !mesh.has_banded_meshes() && !mesh.has_banded());
        let before = mesh.clone();
        assert!(!mesh.set_sheet(EffectId(0), 0, Some(AssetId::from_bytes([3; 16]))));
        assert!(!mesh.set_look(EffectId(0), 0, Light::Lit, None));
        assert_eq!(mesh, before, "a refused term changes nothing");
        assert!(mesh.set_look(EffectId(0), 0, Light::Banded, Some(Stepping::Twos)));
        assert!(mesh.has_banded_meshes() && !mesh.has_banded(), "a banded mesh isn't a banded quad");
    }

    /// An emitter called `name` whose particles fire `events`, each `(trigger, sub-emitter)`.
    fn firing(name: &str, events: &[(EventTrigger, &str)]) -> EmitterDesc {
        let events = events.iter().map(|&(on, emitter)| ParticleEvent {
            on,
            emitter: emitter.to_owned(),
            inherit: 0.5,
        });
        EmitterDesc { name: name.to_owned(), events: events.collect(), ..emitter() }
    }

    /// The emitter and the field an effect of `emitters` makes the library name.
    fn events_error(emitters: Vec<EmitterDesc>) -> (String, &'static str) {
        let effect = Effect {
            name: "hit".to_owned(),
            emitters,
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        match EffectLibrary::new(vec![effect]) {
            Err(EffectLibraryError::Invalid { part, field, .. }) => (part, field),
            other => panic!("expected an invalid emitter, got {other:?}"),
        }
    }

    /// M6 N3's closed set: an event fires only from a CPU emitter, a collision's only where it has a ground, at most
    /// three an emitter with a share of velocity from 0 to 1, naming a burst of its own effect with no delay on the
    /// CPU; events never lead back where they started nor chain past two. Each refusal names its emitter and field.
    #[test]
    fn events_take_only_their_closed_set_and_each_refusal_is_named() {
        use EventTrigger::{Birth, Collide, Death};
        let part = |name: &str| format!("emitter `{name}`");
        let sub = |name: &str| firing(name, &[]);
        let ok = |emitters: Vec<EmitterDesc>| {
            EffectLibrary::new(vec![Effect {
                name: "hit".to_owned(),
                emitters,
                trail: None,
                mark: false,
                meshes: Vec::new(),
                decals: Vec::new(),
                thinned_on_mobile_low: false,
            }])
            .is_ok()
        };
        assert!(ok(vec![firing("sparks", &[(Death, "embers"), (Birth, "embers")]), sub("embers")]));
        assert!(ok(vec![sub("")]));
        assert_eq!(events_error(vec![firing("sparks", &[(Death, "")]), sub("")]).1, "events");
        assert_eq!(events_error(vec![firing("sparks", &[(Death, "ashes")])]), (part("sparks"), "events"));
        let stateless = EmitterDesc { sim: Sim::Stateless, ..firing("sparks", &[(Death, "embers")]) };
        assert_eq!(events_error(vec![stateless, sub("embers")]), (part("sparks"), "events"));
        assert_eq!(
            events_error(vec![firing("sparks", &[(Collide, "embers")]), sub("embers")]),
            (part("sparks"), "events"),
            "a collision needs a ground"
        );
        let grounded = EmitterDesc {
            collide: Some(Ground { bounce: 0.5, friction: 0.0, dies: false, fade: 0.0 }),
            ..firing("sparks", &[(Collide, "embers")])
        };
        assert!(ok(vec![grounded, sub("embers")]));
        for inherit in [-0.1, 1.5, f32::NAN] {
            let mut bad = firing("sparks", &[(Death, "embers")]);
            bad.events[0].inherit = inherit;
            assert_eq!(events_error(vec![bad, sub("embers")]), (part("sparks"), "events"), "{inherit}");
        }
        let four = firing("sparks", &[(Death, "embers"); MAX_EVENTS + 1]);
        assert_eq!(events_error(vec![four, sub("embers")]), (part("sparks"), "events"));
        assert!(ok(vec![firing("sparks", &[(Death, "embers"); MAX_EVENTS]), sub("embers")]));
        // The sub-emitter's own fields.
        let rate = EmitterDesc { spawn: Spawn::Rate { per_second: 10.0, duration: 1.0 }, ..sub("embers") };
        assert_eq!(
            events_error(vec![firing("sparks", &[(Death, "embers")]), rate]),
            (part("embers"), "spawn")
        );
        // M6 N6: a sub-emitter draws quads.
        let strip = EmitterDesc { render: ribbon(RibbonUv::Segment), ..sub("embers") };
        assert_eq!(
            events_error(vec![firing("sparks", &[(Death, "embers")]), strip]),
            (part("embers"), "render")
        );
        // M6 N7: a mesh sub-emitter keeps at most Mobile-Low's cap alive, its burst for each event its parents can
        // fire within its longest life. Under a burst that's every parent: 40 sparks each firing ten chips keep 400,
        // four keep 40, and four firing at birth and at death 80.
        let chips = EmitterDesc {
            spawn: Spawn::Burst { count: 10 },
            render: Render::Mesh { shape: MeshShape::Chip, spin: (1.0, 2.0), align: MeshAlign::Tumble },
            ..sub("chips")
        };
        let sparks = |count, events: &[(EventTrigger, &str)]| EmitterDesc {
            spawn: Spawn::Burst { count },
            ..firing("sparks", events)
        };
        assert_eq!(
            events_error(vec![sparks(40, &[(Death, "chips")]), chips.clone()]),
            (part("chips"), "render")
        );
        assert!(ok(vec![sparks(4, &[(Death, "chips")]), chips.clone()]));
        assert_eq!(
            events_error(vec![sparks(4, &[(Birth, "chips"), (Death, "chips")]), chips.clone()]),
            (part("chips"), "render")
        );
        // A parent that keeps spawning fires all through a chip's life. Ten sparks a second living up to 0.5 s keep 7
        // alive (a step's births more), but a chip alive now was fired within the last 3 s and a step, by a spark
        // born within 0.5 s and a step before that, of 37: ten chips each keep 370, refused, and one each 37. A pulse
        // of four sparks every quarter second fires 60 in that time.
        let long_chips =
            |count| EmitterDesc { spawn: Spawn::Burst { count }, lifetime: (2.0, 3.0), ..chips.clone() };
        let brief =
            |spawn| EmitterDesc { spawn, lifetime: (0.25, 0.5), ..firing("sparks", &[(Death, "chips")]) };
        let rate = brief(Spawn::Rate { per_second: 10.0, duration: 0.0 });
        assert_eq!(rate.most_alive(), Some(7));
        assert_eq!(events_error(vec![rate.clone(), long_chips(10)]), (part("chips"), "render"));
        assert!(ok(vec![rate, long_chips(1)]));
        let pulse = brief(Spawn::Repeat { count: 4, interval: 0.25, times: 0 });
        assert_eq!(events_error(vec![pulse, long_chips(1)]), (part("chips"), "render"));
        // Up a chain the window grows by each parent's life and a step: four sparks a second living 0.5 s, each
        // firing three embers that live 0.5 s and fire a chip living 3 s. A chip alive now came from a spark born
        // within about 4 s, of 18: 54 chips, refused; two embers each, 36.
        let chain = |embers| {
            vec![
                EmitterDesc {
                    spawn: Spawn::Rate { per_second: 4.0, duration: 0.0 },
                    lifetime: (0.5, 0.5),
                    ..firing("sparks", &[(Death, "embers")])
                },
                EmitterDesc {
                    spawn: Spawn::Burst { count: embers },
                    lifetime: (0.5, 0.5),
                    ..firing("embers", &[(Death, "chips")])
                },
                EmitterDesc { lifetime: (3.0, 3.0), ..long_chips(1) },
            ]
        };
        assert_eq!(events_error(chain(3)), (part("chips"), "render"));
        assert!(ok(chain(2)));
        // Births land at the ends of steps, so a step's more spawn time is alive than a life's (three, at 60 Hz): a
        // pulse of 30 every half second living 0.49 s keeps 60 alive on the step its first gap is short; one of 48
        // every 0.21 s living 0.205 s keeps 96 on every other burst; 600 a second living 0.07 s keep 50. A pulse of 24
        // every half second keeps 48 at most, which passes.
        let pulse = |count, interval, life| EmitterDesc {
            spawn: Spawn::Repeat { count, interval, times: 0 },
            lifetime: (life, life),
            render: chips.render.clone(),
            ..firing("ice", &[])
        };
        let rate = EmitterDesc {
            spawn: Spawn::Rate { per_second: 600.0, duration: 0.0 },
            lifetime: (0.07, 0.07),
            ..pulse(1, 1.0, 0.07)
        };
        for (desc, most) in [(pulse(30, 0.5, 0.49), 60), (pulse(48, 0.21, 0.205), 96), (rate, 50)] {
            assert!(
                desc.most_alive().is_some_and(|bound| bound >= most),
                "{:?}: {:?}",
                desc.spawn,
                desc.most_alive()
            );
            assert_eq!(events_error(vec![desc]), (part("ice"), "render"));
        }
        assert!(ok(vec![pulse(24, 0.5, 0.49)]));
        // A window that holds a whole number of intervals in f32's rounding holds them all: 16 every 17 ticks living
        // 50 keep 64 alive four bursts in, which a quotient floored a hair short bounded at 48.
        let edge = pulse(16, 17.0 / 60.0, 50.0 / 60.0);
        assert!(edge.most_alive().is_some_and(|bound| bound >= 64), "{:?}", edge.most_alive());
        assert_eq!(events_error(vec![edge]), (part("ice"), "render"));
        // And f32's drift: six every 4.75 s living 33.233 s keep eight bursts alive for a step, the countdown early
        // and the ages late, which a margin of 1e-6 counted as seven (42). The margin counts eight, at the cap.
        let drift = pulse(6, 4.75, 33.233);
        assert_eq!(drift.most_alive(), Some(48));
        assert!(ok(vec![drift]));
        // A mesh sub-emitter's parents keep to the same, as far as its bound was searched.
        let lasting = |life| EmitterDesc { lifetime: (1.0, life), ..firing("sparks", &[(Death, "chips")]) };
        assert!(ok(vec![lasting(MOST_ROOMED_LIFE), long_chips(1)]));
        assert_eq!(
            events_error(vec![lasting(MOST_ROOMED_LIFE.next_up()), long_chips(1)]),
            (part("chips"), "render")
        );
        let spaced = |interval| EmitterDesc {
            spawn: Spawn::Repeat { count: 4, interval, times: 0 },
            ..firing("sparks", &[(Death, "chips")])
        };
        assert!(ok(vec![spaced(MOST_COUNTED_INTERVAL), long_chips(1)]));
        assert_eq!(
            events_error(vec![spaced(MOST_COUNTED_INTERVAL.next_up()), long_chips(1)]),
            (part("chips"), "render")
        );
        // And theirs: a spark's parent past either limit leaves the chips uncounted too.
        let grand = |life| EmitterDesc { lifetime: (1.0, life), ..firing("embers", &[(Death, "sparks")]) };
        let middle =
            EmitterDesc { spawn: Spawn::Burst { count: 1 }, ..firing("sparks", &[(Death, "chips")]) };
        assert!(ok(vec![grand(MOST_ROOMED_LIFE), middle.clone(), long_chips(1)]));
        assert_eq!(
            events_error(vec![grand(MOST_ROOMED_LIFE.next_up()), middle, long_chips(1)]),
            (part("chips"), "render")
        );
        // A rate that runs for a while is a short burst: 320 a second for 0.125 s, living 3 s, births 41 at most.
        let brief =
            EmitterDesc { spawn: Spawn::Rate { per_second: 320.0, duration: 0.125 }, ..pulse(1, 1.0, 3.0) };
        assert_eq!(brief.most_alive(), Some(41));
        assert!(ok(vec![brief]));
        // An effect's mesh emitters keep at most the cap together, so a tier draws any one effect's whole: two of
        // 24 pass, and two of 25 are refused at the second.
        let shards = |name, count| EmitterDesc {
            spawn: Spawn::Burst { count },
            render: chips.render.clone(),
            ..firing(name, &[])
        };
        assert!(ok(vec![shards("ice", 24), shards("glass", 24)]));
        assert_eq!(events_error(vec![shards("ice", 25), shards("glass", 25)]), (part("glass"), "render"));
        let late = EmitterDesc { delay: 0.1, ..sub("embers") };
        assert_eq!(
            events_error(vec![firing("sparks", &[(Death, "embers")]), late]),
            (part("embers"), "delay")
        );
        let gpu = EmitterDesc { sim: Sim::Stateless, ..sub("embers") };
        assert_eq!(events_error(vec![firing("sparks", &[(Death, "embers")]), gpu]), (part("embers"), "sim"));
        // Cycles, one emitter's and two's, and a chain past the cap.
        assert_eq!(events_error(vec![firing("sparks", &[(Death, "sparks")])]), (part("sparks"), "events"));
        let (a, b) = (firing("a", &[(Death, "b")]), firing("b", &[(Birth, "a")]));
        assert_eq!(events_error(vec![sub("root"), a.clone(), b.clone()]), (part("a"), "events"));
        let into_the_loop = firing("root", &[(Death, "a")]);
        assert_eq!(events_error(vec![into_the_loop, a, b]), (part("a"), "events"), "named where it loops");
        let twins = vec![firing("sparks", &[(Death, "embers")]), sub("embers"), sub("embers")];
        assert_eq!(events_error(twins), (part("embers"), "name"));
        let chain = |length: usize| {
            let names: Vec<String> = (0..=length).map(|link| format!("e{link}")).collect();
            (0..=length)
                .map(|link| match names.get(link + 1) {
                    Some(next) => firing(&names[link], &[(Death, next.as_str())]),
                    None => sub(&names[link]),
                })
                .collect::<Vec<_>>()
        };
        assert!(ok(chain(MAX_EVENT_DEPTH)));
        assert_eq!(events_error(chain(MAX_EVENT_DEPTH + 1)), (part("e0"), "events"));
    }

    /// What N3 adds is written only where an emitter has events, and reads back as it was.
    #[test]
    fn events_write_only_where_an_emitter_has_them() {
        let plain = library_of(emitter()).expect("valid").to_ron().expect("written");
        assert!(!plain.contains("events"), "{plain}");
        let effect = Effect {
            name: "hit".to_owned(),
            emitters: vec![firing("sparks", &[(EventTrigger::Death, "embers")]), firing("embers", &[])],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        let library = EffectLibrary::new(vec![effect]).expect("valid");
        let text = library.to_ron().expect("written");
        assert!(text.contains("on: Death") && text.contains(r#"emitter: "embers""#), "{text}");
        assert_eq!(EffectLibrary::from_ron(&text).expect("reads"), library);
    }

    /// A stateless emitter's form holds the document's curves: at any particle's life its size, opacity and
    /// color are what the document's curves give there, to the bit.
    #[test]
    fn the_stateless_form_holds_the_documents_curves_to_the_bit() {
        use glam::Quat;
        use sapphire_look::vfx::stateless::StatelessInstance;
        let keys: Vec<f32> = vec![0.0, 0.05, 0.2, 0.2, 0.45, 0.7, 0.9, 1.0];
        let emitter = EmitterDesc {
            sim: Sim::Stateless,
            spawn: Spawn::Rate { per_second: 60.0, duration: 0.0 },
            lifetime: (0.5, 1.5),
            size_scale: (1.0, 1.0),
            size: Curve(keys.iter().enumerate().map(|(i, &t)| (t, 0.01 + 0.07 * i as f32)).collect()),
            alpha: Curve(keys.iter().enumerate().map(|(i, &t)| (t, (i % 3) as f32 / 2.0)).collect()),
            color: Curve(
                keys.iter().enumerate().map(|(i, &t)| (t, [i as f32, 0.3, 2.0 - 0.2 * i as f32])).collect(),
            ),
            ..emitter()
        };
        library_of(emitter.clone()).expect("valid");
        assert!(self::emitter().stateless().is_none(), "a CPU emitter has no stateless form");
        let form = emitter.stateless().expect("stateless");
        assert_eq!(form.slots(), 90);
        let mut compared = 0;
        for age in [0.0, 0.4, 1.3, 2.9, 8.25] {
            let instance = StatelessInstance::new(Vec3::new(1.0, 2.0, 3.0), Quat::IDENTITY, age, 9, 0);
            for index in 0..form.slots() {
                let particle = form.particle(&instance, index);
                if !particle.alive {
                    continue;
                }
                let life = particle.life;
                assert_eq!(particle.half_width, emitter.size.sample(life), "{life}");
                assert_eq!(particle.alpha, emitter.alpha.sample(life), "{life}");
                assert_eq!(particle.color.to_array(), emitter.color.sample(life), "{life}");
                compared += 1;
            }
        }
        assert!(compared > 200, "{compared}");
    }

    #[test]
    fn every_bad_trail_field_is_named() {
        assert_eq!(trail_error(|t| t.lifetime = 0.0), "lifetime");
        assert_eq!(trail_error(|t| t.max_samples = 1), "max_samples");
        assert_eq!(trail_error(|t| t.max_samples = 65), "max_samples");
        assert_eq!(trail_error(|t| t.width = Curve(vec![(0.0, -1.0)])), "width");
        assert_eq!(trail_error(|t| t.anchor = 2.0), "anchor");
        assert_eq!(trail_error(|t| t.color = Curve(vec![])), "color");
        assert_eq!(trail_error(|t| t.alpha = Curve(vec![(0.0, 1.0)])), "alpha");
        assert_eq!(trail_error(|t| t.core.position = -0.1), "core.position");
        assert_eq!(trail_error(|t| t.core.half_width = 2.0), "core.half_width");
        assert_eq!(trail_error(|t| t.core.color = Curve(vec![(0.0, [-1.0; 3])])), "core.color");
        assert_eq!(trail_error(|t| t.glow_reach = 0.0), "glow_reach");
        assert_eq!(trail_error(|t| t.start_fade = -1.0), "start_fade");
        assert_eq!(trail_error(|t| t.additive = -0.1), "additive");
        assert_eq!(trail_error(|t| t.soft = f32::NAN), "soft");
    }

    #[test]
    fn libraries_must_hold_named_distinct_effects() {
        assert_eq!(EffectLibrary::new(vec![]), Err(EffectLibraryError::Empty));
        let effect = |name: &str| Effect {
            name: name.to_owned(),
            emitters: vec![emitter()],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        assert_eq!(EffectLibrary::new(vec![effect("")]), Err(EffectLibraryError::EmptyName(0)));
        assert_eq!(
            EffectLibrary::new(vec![effect("a"), effect("a")]),
            Err(EffectLibraryError::DuplicateName("a".to_owned()))
        );
        let nothing = Effect {
            name: "a".to_owned(),
            emitters: vec![],
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        };
        assert_eq!(EffectLibrary::new(vec![nothing]), Err(EffectLibraryError::Nothing("a".to_owned())));
        let many = Effect { emitters: vec![emitter(); MAX_EMITTERS + 1], ..effect("a") };
        assert_eq!(EffectLibrary::new(vec![many]), Err(EffectLibraryError::TooManyEmitters("a".to_owned())));
    }

    /// A document's error names the field and where it is.
    #[test]
    fn a_documents_bad_field_is_named_in_its_error() {
        let text = r#"(
            type: "sapphire::vfx::EffectLibrary",
            version: 1,
            data: (
                effects: [
                    (
                        name: "hit",
                        emitters: [
                            (
                                name: "sparks",
                                spawn: Burst(count: 4),
                                lifetime: (0.5, 0.1),
                                size: [(0.0, 0.05)],
                                color: [(0.0, (1.0, 1.0, 1.0))],
                            ),
                        ],
                    ),
                ],
            ),
        )"#;
        let error = EffectLibrary::from_ron(text).expect_err("a backward lifetime").to_string();
        assert!(error.contains("`lifetime`") && error.contains("sparks"), "{error}");
    }

    #[test]
    fn a_documents_unknown_field_is_named() {
        let text = r#"(
            type: "sapphire::vfx::EffectLibrary",
            version: 1,
            data: (effects: [(name: "a", emiters: [])]),
        )"#;
        let error = EffectLibrary::from_ron(text).expect_err("a misspelled field").to_string();
        assert!(error.contains("emiters"), "{error}");
    }

    #[test]
    fn fields_left_out_take_their_defaults() {
        let text = r#"(
            type: "sapphire::vfx::EffectLibrary",
            version: 1,
            data: (
                effects: [
                    (
                        name: "hit",
                        emitters: [
                            (
                                name: "dots",
                                spawn: Rate(per_second: 10.0, duration: 0.0),
                                lifetime: (1.0, 1.0),
                                size: [(0.0, 0.05)],
                                color: [(0.0, (1.0, 1.0, 1.0))],
                            ),
                        ],
                    ),
                ],
            ),
        )"#;
        let color = "color: [(0.0, (1.0, 1.0, 1.0))],";
        assert!(EffectLibrary::from_ron(&text.replace(color, "")).is_err());
        let bend = text.replace(color, "render: Bend((bend: Shimmer, strength: [(0.0, 0.01)])),");
        let bends = EffectLibrary::from_ron(&bend).unwrap();
        assert!(bends.effects()[0].emitters[0].color.0.is_empty());
        let beam = text.replace(color, &format!("{color} render: Beam(to: Target, segments: 3),"));
        EffectLibrary::from_ron(&beam).unwrap();
        let typo = beam.replace("segments: 3", "segments: 3, jittr: 0.1");
        assert!(EffectLibrary::from_ron(&typo).unwrap_err().to_string().contains("jittr"));
        let library = EffectLibrary::from_ron(text).expect("valid");
        let emitter = &library.effect(EffectId(0)).expect("an effect").emitters[0];
        assert_eq!(emitter.additive, 1.0);
        assert_eq!(emitter.alpha, Curve(vec![(0.0, 1.0)]));
        assert_eq!(emitter.size_scale, (1.0, 1.0));
        assert_eq!(emitter.source, Source::Point);
        assert_eq!(emitter.motion, Motion::default());
    }

    /// Libraries as each older version wrote them, with what that version brought: emitters and a trail at 1,
    /// a mesh layer at 2, a ground decal at 3 and distortion at 4 (the shipped `hit_spark`, `sword_trail`,
    /// `dust_puff`, `skill_arc`, `telegraph_ground` and `scorch_mark`). They stand for libraries on disk: never
    /// write them again.
    const OLDER: [(u32, &str); 4] = [
        (1, include_str!("../testdata/v1.effects.ron")),
        (2, include_str!("../testdata/v2.effects.ron")),
        (3, include_str!("../testdata/v3.effects.ron")),
        (4, include_str!("../testdata/v4.effects.ron")),
    ];

    /// A library is one by its name: the compiled-in one, the fixtures and a game's in any case, never a file
    /// that only ends `_effects.ron`, as the world's screen effects do.
    #[test]
    fn a_library_is_one_by_its_name() {
        for name in [DEFAULT_LIBRARY_FILE, "v1.effects.ron", "combat.effects.ron", "COMBAT.EFFECTS.RON"] {
            assert!(is_library_file(name), "{name}");
        }
        for name in
            ["default_screen_effects.ron", "my_effects.ron", "effects.ron", "default_effects.ron.meta"]
        {
            assert!(!is_library_file(name), "{name}");
        }
    }

    /// A library at 1 to 4 reads under 5 and writes back exactly as it was but for its version. A float is
    /// written as the shortest text that reads back to its bits, `-0.0` included, so matching text holds every
    /// value to the bit, and nothing 5 adds is written for a library that doesn't use it.
    #[test]
    fn every_older_version_reads_to_the_bit_and_writes_back_but_for_its_version() {
        for (version, text) in OLDER {
            let library =
                EffectLibrary::from_ron(text).unwrap_or_else(|error| panic!("version {version}: {error}"));
            let written = library.to_ron().expect("written");
            let as_five = text.replacen(&format!("version: {version},"), "version: 5,", 1);
            assert_eq!(written, as_five, "version {version} wrote back otherwise");
            assert_eq!(EffectLibrary::from_ron(&written).expect("reads back"), library, "version {version}");
        }
    }

    /// The shipped library is a version 5 document, since M6 N2's forces: it reads, and its body under every
    /// version's header reads to the same library to the bit (their writes match), while a version past this
    /// build's, or 0, is refused.
    #[test]
    fn the_shipped_library_reads_the_same_under_every_versions_header() {
        let header = "    version: 5,\n";
        assert!(DEFAULT_EFFECTS.contains(header), "the shipped library is at version 5");
        let written = EffectLibrary::default_effects().to_ron().expect("written");
        for version in 1..=EffectLibrary::VERSION {
            let text = DEFAULT_EFFECTS.replacen(header, &format!("    version: {version},\n"), 1);
            let library =
                EffectLibrary::from_ron(&text).unwrap_or_else(|error| panic!("version {version}: {error}"));
            assert_eq!(library.to_ron().expect("written"), written, "version {version}");
        }
        for version in [0, EffectLibrary::VERSION + 1] {
            let text = DEFAULT_EFFECTS.replacen(header, &format!("    version: {version},\n"), 1);
            assert!(EffectLibrary::from_ron(&text).is_err(), "version {version} read");
        }
    }
}
