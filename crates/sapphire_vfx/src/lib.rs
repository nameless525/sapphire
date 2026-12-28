//! Sapphire's effects simulation (M2 E2, spec §5.16, `docs/m2-plan.md` §3 "VFX v1"): hit sparks,
//! sword trails and dust as documents, spawned on owners and simulated on the CPU, each on its
//! owner's clock, resolved every frame into plain sprites and ribbon points the renderer draws.
//!
//! ```
//! use glam::Vec3;
//! use sapphire_look::VfxFrame;
//! use sapphire_vfx::{EffectLibrary, OwnerId, OwnerSteps, Placement, VfxBudget, VfxWorld};
//!
//! let library = EffectLibrary::default_effects();
//! let spark = library.find("hit_spark").expect("a shipped effect");
//! let mut world = VfxWorld::new(library, VfxBudget::DESKTOP_LOW, 7);
//!
//! // A hit lands on a victim, and hitstop holds its attacker's and its victim's clocks at 0: their
//! // effects freeze where they are, while everything else keeps moving.
//! let victim = OwnerId(2);
//! world.spawn(spark, victim, Placement::at(Vec3::new(0.0, 1.0, 0.0)));
//! world.advance(&OwnerSteps { world: 1.0 / 60.0, owners: &[(victim, 0.0)] });
//!
//! // Each frame: what the renderer draws, in `FramePacket::vfx`, `alpha` of the way from the step
//! // before the latest to the latest, as poses and transforms draw.
//! let mut frame = VfxFrame::default();
//! world.write_frame(&mut frame, 0.5);
//! ```
//!
//! # Owns
//!
//! - **Effect documents** ([`EffectLibrary`], schema 5): effects of emitters, each a set of modules
//!   (`spawn`, `source`, `motion`, `shape`, `facing`, `light`) and curves over a particle's life
//!   ([`Curve`]), at most one trail, up to four mesh layers (M5 L5, [`MeshLayerDesc`]: generated
//!   shapes with scrolling, erosion and flipbooks, any of which may bend the picture behind it instead of or as
//!   well as drawing light, M5 L6's [`Distortion`]) and up to two ground decals (M5 L7, [`DecalLayerDesc`]:
//!   signed distance shapes flat on the ground, a telegraph's fill timed to its actor's strike), and forces and
//!   a ground on an emitter's particles (M6 N2, [`Force`], [`Ground`]: wind, a curl of noise, a vortex, an
//!   attractor, a speed limit, a plane at the owner's feet), and stateless emitters (M6 N8a, [`Sim::Stateless`]:
//!   each particle a closed-form function of a seed and an age, resolved by [`EmitterDesc::stateless`] into
//!   `sapphire_look`'s CPU reference, which the renderer's include mirrors; a world here never simulates one), and
//!   a painted sheet an emitter names by its asset ID (M6 N4a, [`EmitterDesc::sheet`], drawn from N4b), and
//!   events (M6 N3, [`ParticleEvent`]: a particle born, dying or first meeting its ground starts a sub-emitter's
//!   burst where it is, from a stream of its own), checked whole so an author's mistake names its field. Versions 1 to 4 read to the bit (`testdata/`). A game's
//!   library (`<name>.effects.ron`) cooks as the `Effects` asset kind (M6 N1) and loads through the asset
//!   server, read and checked here as a document is; [`EffectLibrary::default_effects`] compiles in a hit spark,
//!   a sword trail, a dust puff and what a fight's cues play.
//! - **The simulation** ([`VfxWorld`]): CPU particles and trail samples, in pools sized from a
//!   [`VfxBudget`] when it starts, and a step's events, at most [`VfxBudget::max_events`]. Past a cap it counts
//!   what it dropped and keeps drawing, and it
//!   allocates nothing per frame once warmed (`tests/allocations.rs`). Its random numbers are
//!   seeded, so a golden image's particles land the same way in every run. Once told where the eye is
//!   ([`VfxWorld::set_eye`], M6 N10), an effect far from it thins and then stops its particles, by its budget's
//!   [`VfxLevels`], with hysteresis; effects on the party's own clocks never do ([`VfxWorld::set_party`]).
//! - **Clocks** (spec §4.5): every effect runs on one [`OwnerId`]'s clock, through a plain time step
//!   per owner the caller passes ([`OwnerSteps`]). Hitstop is an owner's step of 0, which freezes
//!   its particles, emitters and trail exactly where they are, while world effects keep running;
//!   slow motion is a smaller step. A frame reads each effect `alpha` of the way along its owner's
//!   last step ([`VfxWorld::write_frame`]), where poses draw, so an effect never leads the blow.
//! - **Sword trails** ([`VfxWorld::sample_trail`]): two sockets' samples, taken by the caller at
//!   sub-tick rate, smoothed by a centripetal Catmull-Rom spline through each socket's path (the
//!   `trail` module has why that one), the strip's width, color, opacity and bright core following
//!   each point's age.
//! - **Ribbons and beams** (M6 N6, [`Render`]): an emitter that draws strips rather than quads. A ribbon joins its
//!   emitter's live particles in the order they were born (a particle's serial), one strip an effect playing; a
//!   beam runs from each particle to its end ([`BeamEnd`]: a point in the effect's space, or the owner's target,
//!   [`Placement::target`]) in segments jittered by curl noise on the effect's clock, held on twos under `step`.
//!   Both write ribbon points, after the trails, under the same [`VfxBudget::max_ribbon_points`], their effects
//!   nearest the eye first: a ribbon or a beam draws whole or not at all, and what's left out is counted. Combat's
//!   world writes first and the world's after, each under its own cap (M6 W27, after M6 Z3's review).
//! - **Mesh particles** (M6 N7, [`Render::Mesh`]): an emitter whose particles each draw as a generated shape, an
//!   effect mesh's or a small solid's ([`MeshShape`]), at twice its size, tumbling about an axis of its own or
//!   pointing along its velocity ([`MeshAlign`]), unlit or banded. Its particles draw from streams of their own, so
//!   adding one moves no other particle, and write to [`VfxFrame::mesh_particles`](sapphire_look::VfxFrame) under
//!   [`VfxBudget::max_mesh_particles`]: an effect is admitted whole for its life by the most it keeps alive, the
//!   effects that started first first, and a refused one's are counted.
//! - **Effects' lights** (M6 N13, [`EffectLight`]): an emitter may cast a point light at its live particles' centre,
//!   its brightness on a curve over their mean share of life, while any lives. A frame's are capped by
//!   [`VfxBudget::max_lights`] on both worlds together (combat's first), the brightest and nearest to the eye kept,
//!   the rest counted; they reach the renderer as [`VfxFrame::lights`](sapphire_look::VfxFrame), which it lights
//!   the scene by as it does its own local lights.
//! - **Particles' bends** (M6 N13, [`Render::Bend`]): an emitter's particles may bend the picture behind them rather
//!   than draw, each a round quad facing the camera in [`VfxFrame::sprite_bends`](sapphire_look::VfxFrame), capped by
//!   [`VfxBudget::max_sprite_bends`] on both worlds together (none on Mobile-Low): an effect holds its most bending
//!   particles alive at once as its places, whole, until it ends or has none left to fire or draw, and one with no
//!   room waits, counted.
//!
//! # Does not own
//!
//! - **Drawing:** the renderer's `vfx` module and `vfx.wgsl`. The two share only the plain types in
//!   [`sapphire_look::vfx`], so there's no edge between them (rule R4).
//! - **What triggers effects:** gameplay's cues reach this crate through the app (E3). Effects read
//!   cues and never affect them: this is presentation, outside the simulation's checksum, and nothing
//!   here feeds back (R3).
//! - **The wind:** a plain [`WindSample`] the caller sets before each step ([`VfxWorld::set_wind`]); the
//!   wind field that fills it is weather's (M6 Y1).
//! - **The sockets:** plain points a caller passes, from a pose once animation has them (N2).
//! - **The clock:** rule R2. The caller reads owners' clocks; this crate reads none, so it can't time
//!   itself either: [`sapphire_look::VfxStats::simulation`] is the app's measure.
//!
//! # Later milestones
//!
//! GPU particles, distortion from sprites and ribbons, projected decals, and half-resolution smoke on
//! phones (spec §5.16); strips beyond what one emitter's particles draw. [`VfxWorld::set_library`] is the
//! hook a reload takes: live tuning's edited library, or a cooked one loaded again.

mod budget;
mod curve;
mod decal;
mod document;
mod events;
mod forces;
mod mesh;
pub mod presets;
mod rng;
mod trail;
mod wind;
mod world;

pub use budget::{VfxBudget, VfxLevel, VfxLevels};
pub use curve::{Curve, CurveValue, MAX_KEYS};
pub use decal::{DecalBlend, DecalLayerDesc, DecalShape, MAX_DECAL_LAYERS, MAX_DECAL_SIZE, on_ground};
pub use document::{
    BeamEnd, DEFAULT_LIBRARY_FILE, Effect, EffectId, EffectLibrary, EffectLibraryError, EffectLight,
    EmitterDesc, Facing, LIBRARY_SUFFIX, Light, MAX_BEAM_JITTER, MAX_BEAM_SEGMENTS,
    MAX_EFFECT_LIGHT_INTENSITY, MAX_EFFECT_LIGHT_RADIUS, MAX_EMITTER_MESH_PARTICLES, MAX_EMITTERS,
    MAX_FAR_ALPHA, MAX_STRIP_POINTS, MAX_TRAIL_SAMPLES, MOST_COUNTED_INTERVAL, MOST_ROOMED_LIFE, MeshAlign,
    Motion, Range, Render, RibbonUv, Shape, Sim, Source, Spawn, Stepping, TrailCore, TrailDesc,
    is_library_file,
};
pub use events::{EventTrigger, MAX_EVENT_DEPTH, MAX_EVENTS, ParticleEvent};
pub use forces::{Force, Ground, MAX_FORCES, MAX_NOISE_OCTAVES};
pub use mesh::{
    Bend, Distortion, Erosion, Flipbook, FrameTiming, MAX_BEND, MAX_MESH_LAYERS, MeshLayerDesc, MeshShape,
    Pattern,
};
pub use wind::WindSample;
pub use world::{EffectHandle, MAX_PARTY, OwnerId, OwnerSteps, Placement, VfxWorld};

#[cfg(test)]
mod tests;
