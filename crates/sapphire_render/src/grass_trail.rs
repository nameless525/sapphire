//! Grass that reacts (M6 W15b; spec §5.12 "Grass", m6-plan §3 "Foliage as a field"): the one interaction
//! buffer, where characters' bodies and blasts part, flatten and cut the field's plants, which spring back and
//! regrow.
//!
//! # The buffer
//!
//! A square of [`GrassTrailSettings::texels`] texels a side over [`GrassTrailSettings::extent`] metres (256 over
//! 32 m on the desktops, 12.5 cm a texel; 128 over 32 m on Mobile-High), laid toroidally about the main view's
//! eye: its first texel's cell ([`origin`]) snaps to whole texels, so the trail never swims as the camera moves,
//! and a texel holds the cell its index wraps to inside the square ([`cell_of`]). An `Rgba8Unorm` trail, each
//! texel in whole units of 1/255:
//!
//! - **R, G:** the bend across the ground, x and z, signed about [`REST_BEND`] (128): which way the plants there
//!   lean and how far, as a share of [`TRAIL_LEAN`](self) per metre of their height (`grass_trail.wgsl`);
//! - **B:** the flatten, how far they lie down under a body;
//! - **A:** the cut: a dash's lane or a landing's patch, lying flat as the flatten does, regrowing slowly.
//!
//! What a texel holds is its age: each frame every channel relaxes toward rest by a whole number of units, the
//! bend back over [`BEND_SECONDS`], the flatten over [`FLATTEN_SECONDS`] and the cut over [`CUT_SECONDS`] (20 s),
//! each count the clock's whole units crossed since the last frame ([`relax_units`]), so the rates hold at any
//! frame rate and the trail is a pure function of the bodies and the clock.
//!
//! # A frame
//!
//! One pass, `grass trail`, before the shadows: one full-screen draw (the **refill**) reads last frame's buffer
//! into the other of the buffer's two textures, which take turns (M6 V8c; until then the buffer was copied aside
//! each frame and drawn over), starts each texel the camera's move brought in at rest (its
//! cell under this frame's origin isn't the cell it held: [`brought_in`]), relaxes the rest, and writes the
//! frame's pushes over it: each body's and each blast's ([`TrailUniforms`]), kept where they push harder than
//! what's there (the stronger bend, the higher flatten and cut). So there is one buffer, one origin and one
//! refill, which V8a's press channel joins ("For V8a" below).
//!
//! - **Bodies:** each character's capsule ([`CharacterBody`]) near the ground, nearest the camera first, at most
//!   [`MAX_TRAIL_BODIES`]: its footprint, swept from last frame's place to this one's (so a dash's lane is whole at
//!   any frame rate), flattens the plants under it and bends those about it away from it and along its way. Its
//!   speed is read from last frame's place, so the stage adds nothing for it: a body in the air (as the stage says,
//!   or, where it doesn't, rising or falling past [`AIRBORNE_SPEED`]) or away from the terrain under its feet writes
//!   nothing, a dash (past [`DASH_SPEED`] across the ground) cuts a lane, and a body that was falling past
//!   [`LANDING_SPEED`] and isn't any more has just landed, and cuts a patch [`LANDING_SPREAD`] times its radius.
//! - **Blasts:** each of the frame's wind volumes that blows outward ([`WindVolume::burst`]'s, `radial` above 0)
//!   writes a ring flattening and bending the plants away from its centre while it lives, the stronger the faster
//!   it blows (a full push at [`BLAST_FULL_SPEED`]), on top of the local air that already sways them.
//!
//! Foliage's vertex stages read it (`foliage.wgsl`, `FOLIAGE_TRAIL`), an entity's (a zone's placed clumps
//! and bushes) and the field's alike: each plant at its root, every pass that displaces it (the main pass, the scene
//! prepass, whose velocity reads last frame's buffer at last frame's origin, or this frame's on the buffer's
//! first, and the casters), after the wind and before the field's grass ring shrinks it. A plant outside the
//! buffer reads rest, exactly (the read rounds to whole units). The push fades over the plant's height
//! (`TRAIL_HEIGHT`), so bushes and grass bend and a tree's crown stands.
//!
//! # Lost frames
//!
//! A frame is planned in `prepare` and may never run (a lost surface, `--draw-every`, a capture streaming
//! textures). [`TrailFrames`] keeps what the last frame that ran left (its time, origin and bodies), and the
//! renderer's `settle_last_frame` drops a lost frame's ([`TrailFrames::frame_lost`]), so the next frame carries on
//! from the buffer as that frame left it. The textures are made at rest.
//!
//! # Tiers
//!
//! [`GrassTrailSettings`], `tiers.ron`'s `grass_trail`: the buffer on the desktops and Mobile-High; Mobile-Low has
//! none and pushes near plants from the [`GrassTrailSettings::near_bodies`] nearest bodies (4) in the uniform
//! block alone, in the same vertex stages (`FOLIAGE_TRAIL` 2): no pass, no target, no pipeline of its own. Off
//! ([`GrassTrailSettings::OFF`], the sandbox's `--grass-trail off`) the field's pipelines are built as before.
//!
//! # Pipelines
//!
//! The refill's one pipeline is built with the field's, and foliage's pipelines (an entity's and the field's) with
//! the trail's constant, from a load that declares the inventory's `grass-trail` entry (a zone with a foliage
//! document: its grass and its bushes) or kinds of the field that hold grass
//! ([`FieldKind::ring_grass`](crate::FieldKind)). The renderer keeps the read from then on: kinds without grass
//! never turn it off, so nothing is built again within a load.
//!
//! # Deep snow's press
//!
//! A channel of this buffer (M6 V8a, the [`snow_press`](crate::snow_press) module): a square over the same extent
//! about the same eye, made where a load declares a cover (512² on the desktops, 256² on Mobile-High, none on
//! Mobile-Low), addressed by this module's [`origin`], [`cell_of`] and [`brought_in`] at its own texels, and written
//! from the same frame's bodies, as [`TrailFrames`] reads them. Since M6 V8c it lives in the trenches' storage
//! buffer, two texels a word, refilled in place by one compute dispatch in this pass after the trail's draw, with
//! its own fill (snowfall fills it back); foliage binds none of it.
//!
//! # Counters (R9)
//!
//! [`GrassTrailStats`] in `RenderStats::grass_trail`: the bodies and blasts written this frame, the refills
//! drawn, the texels the camera's move brought in, and the buffer's bytes (the memory ledger's `grass trail`).

use std::collections::HashSet;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};
use sapphire_look::{WindField, WindVolume};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::bounds::Sphere;
use crate::characters::{BodyKey, body_key};
use crate::mesh_pool::MeshRecord;
use crate::snow_press::{PressInputs, SnowPress, SnowPressStats};
use crate::terrain::TerrainFrame;
use crate::{CharacterBody, Footing};

/// The foliage shader's constant: 0 off, 1 the buffer, 2 the nearest bodies alone ([`TrailRead`]).
pub(crate) const TRAIL_CONSTANT: &str = "FOLIAGE_TRAIL";
/// The trail's pass, before the shadows: its refill, and deep snow's press's (M6 V8a).
pub const PASS: &str = "grass trail";
/// The trail's format: bend x and z, flatten, cut.
pub const TRAIL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The most bodies a frame writes (`grass_trail.wgsl`'s `TRAIL_MAX_BODIES`).
pub const MAX_TRAIL_BODIES: usize = 8;
/// The most blasts a frame writes (`grass_trail.wgsl`'s `TRAIL_MAX_BLASTS`).
pub const MAX_TRAIL_BLASTS: usize = 4;
/// A bend's rest, in units: 128 is no lean (`grass_trail.wgsl`'s `TRAIL_REST`).
pub const REST_BEND: u8 = 128;
/// Seconds a whole bend takes to spring back.
pub const BEND_SECONDS: f64 = 1.0;
/// Seconds a whole flatten takes to stand back up.
pub const FLATTEN_SECONDS: f64 = 1.5;
/// Seconds cut grass takes to regrow (m6-plan §3, "Foliage as a field").
pub const CUT_SECONDS: f64 = 20.0;
/// Metres a second up or down past which a body nobody says stands on anything is in the air and writes nothing.
pub const AIRBORNE_SPEED: f32 = 2.5;
/// Metres a second down past which a body that then stops falling has just landed.
pub const LANDING_SPEED: f32 = 4.0;
/// A landing's patch, in the body's radii.
pub const LANDING_SPREAD: f32 = 3.0;
/// Metres a second across the ground past which a body dashes, cutting a lane.
pub const DASH_SPEED: f32 = 8.0;
/// A standing body's push, and a running one's (at [`RUN_SPEED`] and past): a share of a full bend and flatten.
pub const STANDING_PUSH: f32 = 0.6;
pub const RUN_SPEED: f32 = 6.0;
/// Metres a second of outward air at which a blast pushes fully.
pub const BLAST_FULL_SPEED: f32 = 10.0;
/// The longest step between two frames that still reads a body's speed: past it (a hitch, a cut, the first
/// frame) every body stands still.
const LONGEST_STEP: f64 = 0.25;
/// How far a body may have moved since last frame and still be the same body, in metres.
const SAME_BODY: f32 = 1.5;
/// A bend's whole range either side of rest, in units (`grass_trail.wgsl`'s `TRAIL_BEND_UNITS`).
pub(crate) const TRAIL_BEND_UNITS: f32 = 127.0;
/// How far past a body's radius it bends the plants about it, in metres (`TRAIL_REACH`).
pub(crate) const TRAIL_REACH: f32 = 0.6;
/// How far a whole bend leans a plant's vertex sideways, a metre of its height over its root (`TRAIL_LEAN`), and the
/// share of its height a plant lying flat loses (`TRAIL_LIE`).
pub(crate) const TRAIL_LEAN: f32 = 0.9;
pub(crate) const TRAIL_LIE: f32 = 0.8;
/// The heights over the root over which the push fades out, in metres (`TRAIL_HEIGHT`): nothing at or over the second
/// moves at all.
pub(crate) const TRAIL_HEIGHT: [f32; 2] = [1.2, 2.2];
/// The most a vertex's height over its root times its share of a push comes to, in metres (M6 W28e): `h · (1 -
/// smoothstep(TRAIL_HEIGHT, h))` peaks at about 1.2686, 1.337 m up.
pub(crate) const TRAIL_PEAK: f32 = 1.27;

/// The farthest a frame's trail moves a plant's vertex across the ground, in metres, the vertex at most `height`
/// metres over its root (M6 W28e, the field's listing boxes): `grass_trail.wgsl`'s `trail_moved` leans it along its
/// bend (a bend reads at most √2 · 128 / 127 long, a texel at either end of both axes; a body's or a blast's, 1) by
/// [`TRAIL_LEAN`] of its height, and lays what lying down takes off its height ([`TRAIL_LIE`] of it) along the same
/// way, both by its share of the push, its weight (at most 1) fading over `TRAIL_HEIGHT`, whose product with the
/// height is at most [`TRAIL_PEAK`]. It never moves a vertex up, nor below the lower of it and its root.
pub(crate) fn trail_shift(height: f32) -> f32 {
    let bend = std::f32::consts::SQRT_2 * f32::from(REST_BEND) / TRAIL_BEND_UNITS;
    (bend * TRAIL_LEAN + TRAIL_LIE) * height.clamp(0.0, TRAIL_PEAK)
}

/// The farthest a frame's trail moves a plant's vertex at all, in metres, the vertex at most `height` metres over its
/// root (M6 S1g, a cull sphere's growth): across the ground by at most [`trail_shift`], and down by what lying down
/// takes off its height (at most [`TRAIL_LIE`] of [`TRAIL_PEAK`]) and by the droop, which is never more than what it
/// moves across; and never down by more than its height, since it never goes below its root, nor by more than the
/// push's top (`TRAIL_HEIGHT`'s second), over which nothing moves. So a tree grows by about 3.44 m, a bush under
/// [`TRAIL_PEAK`] by about 2.31 times its height. A flatten or a cut with no bend only lowers it, which is why the
/// trail's whole stirred ground grows a sphere, not the bent ground alone.
pub(crate) fn trail_travel(height: f32) -> f32 {
    let across = trail_shift(height);
    let down = (across + TRAIL_LIE * height.clamp(0.0, TRAIL_PEAK)).min(height.clamp(0.0, TRAIL_HEIGHT[1]));
    (across * across + down * down).sqrt()
}

/// How far grass's trail may carry an entity's foliage mesh `record` rooted at `root` past `sphere`, a sphere holding
/// every point of its plant after the wind (M6 S1g): [`trail_travel`] of the height of the sphere's top over the root
/// where `stirred` (the frame's [`GrassTrail::stirred`]) holds the root, 0 elsewhere and for every other mesh: the
/// bound on the push, so a sphere grown by it holds every vertex the push carries. The main view's culling and the
/// shadow casters' grow its sphere by it, as the field's listing boxes grow by [`trail_shift`], so neither leaves out
/// a vertex the push carries past the sphere.
pub(crate) fn trail_margin(
    record: &MeshRecord,
    stirred: Option<&TrailArea>,
    sphere: &Sphere,
    root: Vec3,
) -> f32 {
    let at = Vec2::new(root.x, root.z);
    if record.foliage.is_none() || !stirred.is_some_and(|area| area.meets(at, at)) {
        return 0.0;
    }
    trail_travel(sphere.center.y + sphere.radius - root.y)
}

/// Where a frame's trail can push a plant (M6 W28e, the field's listing boxes): rectangles of ground (x and z, least
/// then most) holding every root the frame's `trail_read` or `trail_written` reads a bend at, any bound not finite
/// standing for everywhere. Only a bend moves a vertex across the ground (`trail_moved`'s sideways term is the bend's
/// and its direction's; the flatten and the cut only lower it), so a root outside them all stands exactly as without
/// the trail. [`TrailFrames`] keeps them ([`TrailFrames::area`]): with the buffer, the ground its bodies and blasts
/// bent while its bend relaxes back ([`BEND_SECONDS`]), inside its square; on Mobile-Low, the frame's footprints.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TrailArea {
    rects: Vec<[f32; 4]>,
    /// Their union, which a rectangle that misses misses them all by.
    bounds: [f32; 4],
}

impl TrailArea {
    /// Nowhere.
    pub(crate) const NONE: Self = Self { rects: Vec::new(), bounds: [0.0; 4] };

    /// Nowhere, keeping the allocation.
    fn clear(&mut self) {
        self.rects.clear();
    }

    /// `bent`'s rectangles.
    fn fill(&mut self, bent: &[Bent]) {
        self.rects.clear();
        self.rects.extend(bent.iter().map(|bent| bent.rect));
        self.bounds = self.rects.iter().copied().reduce(union).unwrap_or_default();
    }

    /// Both `a`'s rectangles and `b`'s (M6 S1g, [`GrassTrail::stirred`]).
    fn join(&mut self, a: &TrailArea, b: &TrailArea) {
        self.rects.clear();
        self.rects.extend_from_slice(&a.rects);
        self.rects.extend_from_slice(&b.rects);
        self.bounds = self.rects.iter().copied().reduce(union).unwrap_or_default();
    }

    /// Whether it is nowhere.
    pub(crate) fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    /// The ground rectangles `rects` (x and z, least then most), for tests.
    #[cfg(test)]
    pub(crate) fn of(rects: &[[f32; 4]]) -> Self {
        let mut area = Self::NONE;
        area.rects.extend_from_slice(rects);
        area.bounds = area.rects.iter().copied().reduce(union).unwrap_or_default();
        area
    }

    /// Whether the ground rectangle from `min` to `max` (x and z) meets it.
    pub(crate) fn meets(&self, min: Vec2, max: Vec2) -> bool {
        let hit = |[x0, z0, x1, z1]: [f32; 4]| min.x <= x1 && max.x >= x0 && min.y <= z1 && max.y >= z0;
        !(min.is_finite() && max.is_finite())
            || (!self.rects.is_empty() && hit(self.bounds) && self.rects.iter().any(|&rect| hit(rect)))
    }
}

/// Spans of presentation time a second within which the ground a frame bends merges with what the frames before it
/// in the span bent ([`TrailFrames`], M6 W28e): a walker's footprints, frame after frame, are a rectangle a span.
const BENT_SPANS: f64 = 8.0;
/// The most rectangles a span keeps apart: past them, each new one merges into the one it grows least.
const BENT_PER_SPAN: usize = MAX_TRAIL_BODIES + MAX_TRAIL_BLASTS;
/// Metres past a footprint's or a ring's edge a bent rectangle reaches, against the shader's rounding.
const BENT_SLACK: f32 = 0.05;

/// Ground a frame bent (M6 W28e): a rectangle (x and z, least then most), the presentation time of the latest frame
/// that bent it, which its bend relaxes from, and the span of time it merges frames within ([`BENT_SPANS`]); and
/// whether some write in it cut (M6 S1g), which regrows over [`CUT_SECONDS`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bent {
    rect: [f32; 4],
    time: f64,
    span: f64,
    cut: bool,
}

impl Bent {
    /// Whether what its writes left still moves a plant at presentation time `time` (M6 S1g): its bend, its flatten
    /// or, where one cut, its cut not yet relaxed back to rest. A write is at most a whole bend ([`REST_BEND`] − 1
    /// units) and a whole flatten and cut (255), and the units each relaxes by from its time on are the clock's alone
    /// ([`relax_units`]), whatever later writes do (each keeps the harder push).
    fn stirs(&self, time: f64) -> bool {
        let rested =
            |units: u8, seconds| relax_units(self.time, time, f64::from(units), seconds) >= u32::from(units);
        !(rested(REST_BEND - 1, BEND_SECONDS)
            && rested(u8::MAX, FLATTEN_SECONDS)
            && (!self.cut || rested(u8::MAX, CUT_SECONDS)))
    }
}

/// The least rectangle holding both.
fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// What of `rect` lies in `square`, if any.
fn clip(rect: [f32; 4], square: [f32; 4]) -> Option<[f32; 4]> {
    let [x0, z0, x1, z1] =
        [rect[0].max(square[0]), rect[1].max(square[1]), rect[2].min(square[2]), rect[3].min(square[3])];
    (x0 <= x1 && z0 <= z1).then_some([x0, z0, x1, z1])
}

/// Adds ground `rect` that a frame at presentation time `time` bends, in span `span`, to `bent`, cutting it where
/// `cut` says: within the buffer's `square` where there is one (all of it for a rectangle not finite, which on
/// Mobile-Low is everywhere); merged into the span's rectangle it grows least where that grows it by no more than its
/// own area, or where the span holds [`BENT_PER_SPAN`] already.
fn bend(bent: &mut Vec<Bent>, rect: [f32; 4], square: Option<[f32; 4]>, (time, span): (f64, f64), cut: bool) {
    let finite = rect.iter().all(|bound| bound.is_finite());
    let rect = match square {
        Some(square) if !finite => square,
        Some(square) => match clip(rect, square) {
            Some(rect) => rect,
            None => return,
        },
        None if !finite => [f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY],
        None => rect,
    };
    let area = |[x0, z0, x1, z1]: [f32; 4]| (x1 - x0) * (z1 - z0);
    let (mut held, mut least) = (0, None::<(usize, f32)>);
    for (index, kept) in bent.iter().enumerate().filter(|(_, kept)| kept.span == span) {
        held += 1;
        let growth = area(union(kept.rect, rect)) - area(kept.rect);
        if least.is_none_or(|(_, least)| growth < least) {
            least = Some((index, growth));
        }
    }
    match least {
        Some((index, growth)) if growth <= area(rect) || held >= BENT_PER_SPAN => {
            let kept = &mut bent[index];
            (kept.rect, kept.time, kept.cut) = (union(kept.rect, rect), kept.time.max(time), kept.cut || cut);
        }
        _ => bent.push(Bent { rect, time, span, cut }),
    }
}

/// The ground `body` bends this frame, its footprint swept over `sweep` seconds from where it was out to where it
/// bends nothing (`grass_trail.wgsl`'s `trail_body`: `near` is 0 past its radius and [`TRAIL_REACH`]), `slack` metres
/// wider each side.
fn footprint(body: &TrailBody, sweep: f32, slack: f32) -> [f32; 4] {
    let base = Vec2::new(body.base[0], body.base[2]);
    let was = base - Vec2::new(body.motion[0], body.motion[1]) * sweep;
    let reach = body.base[3] + TRAIL_REACH + slack;
    let (low, high) = (base.min(was) - reach, base.max(was) + reach);
    [low.x, low.y, high.x, high.y]
}

/// The ground `blast` bends this frame, its ring (`trail_blast`: 0 past its radius), `slack` metres wider each side.
fn ring(blast: &[f32; 4], slack: f32) -> [f32; 4] {
    let reach = blast[2].abs() + slack;
    [blast[0] - reach, blast[1] - reach, blast[0] + reach, blast[1] + reach]
}

/// What the foliage field's vertex stages read for the trail on a tier ([`GrassTrailSettings::read`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum TrailRead {
    /// Nothing: the field's pipelines are the shader as it was without the trail.
    #[default]
    Off,
    /// The interaction buffer.
    Buffer,
    /// No buffer: the nearest bodies, from the uniform block (Mobile-Low).
    Bodies,
}

impl TrailRead {
    /// The pipeline constant `FOLIAGE_TRAIL`, or none off.
    pub(crate) fn constant(self) -> Option<(&'static str, f64)> {
        match self {
            Self::Off => None,
            Self::Buffer => Some((TRAIL_CONSTANT, 1.0)),
            Self::Bodies => Some((TRAIL_CONSTANT, 2.0)),
        }
    }
}

/// The interaction buffer on a tier (`tiers.ron`'s `grass_trail`, see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct GrassTrailSettings {
    /// Texels a side of the buffer, a power of two from 16 to 1024; 0 for none.
    pub texels: u32,
    /// Metres a side the buffer covers, at least 32.
    pub extent: u32,
    /// Without a buffer, how many of the nearest bodies the vertex stage pushes plants from, at most
    /// [`MAX_TRAIL_BODIES`]; 0 for none.
    pub near_bodies: u32,
}

impl Default for GrassTrailSettings {
    /// The desktops': 256 texels over 32 m.
    fn default() -> Self {
        Self { texels: 256, extent: 32, near_bodies: 0 }
    }
}

impl GrassTrailSettings {
    /// No trail: the sandbox's `--grass-trail off`.
    pub const OFF: Self = Self { texels: 0, extent: 32, near_bodies: 0 };

    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if self.texels != 0 && !(self.texels.is_power_of_two() && (16..=1024).contains(&self.texels)) {
            return Err(("grass_trail.texels", "must be 0 or a power of two from 16 to 1024"));
        }
        if self.extent < 32 {
            return Err(("grass_trail.extent", "must be at least 32 metres"));
        }
        if self.near_bodies as usize > MAX_TRAIL_BODIES {
            return Err(("grass_trail.near_bodies", "must be within 0..=8"));
        }
        Ok(())
    }

    /// What the field's vertex stages read.
    pub(crate) fn read(&self) -> TrailRead {
        if self.texels > 0 {
            TrailRead::Buffer
        } else if self.near_bodies > 0 {
            TrailRead::Bodies
        } else {
            TrailRead::Off
        }
    }

    /// Metres a texel.
    pub fn texel_metres(&self) -> f32 {
        self.extent as f32 / self.texels.max(1) as f32
    }

    /// The buffer's bytes: its two textures, this frame's trail and last frame's.
    pub fn bytes(&self) -> u64 {
        2 * 4 * u64::from(self.texels) * u64::from(self.texels)
    }
}

/// The trail's counters (R9) for a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GrassTrailStats {
    /// Bodies written into the trail this frame (on Mobile-Low, the bodies the vertex stage pushes from).
    pub body_writes: u32,
    /// Blasts written this frame.
    pub blast_writes: u32,
    /// Refill passes drawn: 1 on a frame that draws the buffer.
    pub refills: u32,
    /// Texels the camera's move brought in, started at rest: every texel on a frame that starts the buffer over.
    pub texels_brought_in: u32,
    /// 1 on a frame that started the buffer over, every texel at rest: its first, and the first after a zone's
    /// change ([`Renderer::reset_interaction_buffer`](crate::Renderer::reset_interaction_buffer)), a tier's or a
    /// frame that couldn't draw it (M6 V8a).
    pub started: u32,
    /// The buffer's bytes, both targets; 0 without one.
    pub bytes: u64,
    /// Pipelines built: the refill's.
    pub pipelines: u32,
    /// Deep snow's press, this buffer's channel (M6 V8a).
    pub press: SnowPressStats,
}

/// The buffer's first cell, in texels of the ground's grid, for an eye at `eye`: the eye's cell less half the
/// square, so the square stands about it, snapped to whole texels.
pub fn origin(eye: Vec3, settings: &GrassTrailSettings) -> [i32; 2] {
    let size = settings.texel_metres();
    // Keep both the far edge and trail_cell's texel - origin representable in shader i32.
    let n = settings.texels as i32;
    [eye.x, eye.z].map(|at| {
        let cell = (at / size).floor() as i32;
        cell.saturating_sub(n / 2).clamp(i32::MIN + n, i32::MAX - n)
    })
}

/// The cell texel `texel` of a square of `texels` a side holds with its first cell at `origin`: the one cell
/// congruent to it, modulo the side, within the square (`grass_trail.wgsl`'s `trail_cell`).
/// The square must be enabled (`texels > 0`).
pub fn cell_of(texel: [u32; 2], origin: [i32; 2], texels: u32) -> [i32; 2] {
    let n = i64::from(texels);
    std::array::from_fn(|axis| {
        let first = i64::from(origin[axis]);
        (first + (i64::from(texel[axis]) - first).rem_euclid(n)) as i32
    })
}

/// The texel holding `cell`, if the square with its first cell at `origin` holds it (`trail_texel`).
pub fn texel_of(cell: [i32; 2], origin: [i32; 2], texels: u32) -> Option<[u32; 2]> {
    let n = texels as i32;
    let inside = (0..2).all(|axis| cell[axis] >= origin[axis] && cell[axis].abs_diff(origin[axis]) < texels);
    inside.then(|| std::array::from_fn(|axis| cell[axis].rem_euclid(n) as u32))
}

/// Whether the refill starts `texel` at rest as the square's first cell moves from `then` to `now`: the cell
/// it holds changed, which the camera's move brought in.
pub fn brought_in(texel: [u32; 2], then: [i32; 2], now: [i32; 2], texels: u32) -> bool {
    cell_of(texel, then, texels) != cell_of(texel, now, texels)
}

/// How many texels a move of the first cell from `then` to `now` brings in: the cells now in the square and
/// not then, every texel for a move of a side or more.
pub fn texels_brought_in(then: [i32; 2], now: [i32; 2], texels: u32) -> u32 {
    let n = i64::from(texels);
    let kept: [i64; 2] = std::array::from_fn(|axis| (n - i64::from(now[axis].abs_diff(then[axis]))).max(0));
    (n * n - kept[0] * kept[1]) as u32
}

/// The whole units a channel relaxes by from presentation time `then` to `now`, in seconds, at `units` per
/// `seconds`: the clock's whole units crossed, so the sum over any frames is the units of the whole span.
pub fn relax_units(then: f64, now: f64, units: f64, seconds: f64) -> u32 {
    let rate = units / seconds;
    ((now * rate).floor() - (then * rate).floor()).max(0.0) as u32
}

/// A body's write, as the refill reads it (`grass_trail.wgsl`'s `TrailBody`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct TrailBody {
    /// Its ground point (x, z) and height (y), its capsule's base, and its radius (w).
    pub base: [f32; 4],
    /// Its velocity across the ground (x, z, metres a second), its push (0 to 1) and its cut (0 to 1).
    pub motion: [f32; 4],
}

/// The trail's uniform block (`grass_trail.wgsl`'s `GrassTrailUniforms`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TrailUniforms {
    /// The square's first cell this frame (x, z) and last frame's (z, w).
    pub origin: [i32; 4],
    /// Metres a texel, and the seconds since the last frame, over which a moving body's footprint is swept from
    /// where it was (0 on a first frame or after a hitch); then 1 where every read of the buffer loads its texel,
    /// inside the square or not, as before M6 W28e, 0 where only a read inside it does (`GrassTrail::set_loads_all`,
    /// the same pushes either way); the fourth unused.
    pub grid: [f32; 4],
    /// Texels a side, bodies, blasts, and 1 where every texel starts at rest (the buffer's first frame).
    pub counts: [u32; 4],
    /// The units the bend, the flatten and the cut relax by this frame; the fourth unused.
    pub relax: [u32; 4],
    pub bodies: [TrailBody; MAX_TRAIL_BODIES],
    /// Each blast's centre (x, z), radius and push (0 to 1).
    pub blasts: [[f32; 4]; MAX_TRAIL_BLASTS],
}

const _: () = assert!(size_of::<TrailUniforms>() == 384, "grass_trail.wgsl's GrassTrailUniforms");

impl Default for TrailUniforms {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// A body as last frame wrote it, for its speed.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    base: Vec3,
    /// Whether it was falling past [`LANDING_SPEED`] and hasn't landed yet.
    falling: bool,
}

/// One node in a balanced k-d tree over the last frame's positions. Keep the
/// original indices for ties, and partition the scratch array in place.
#[derive(Clone, Copy, Debug)]
struct Prior {
    index: usize,
    axis: usize,
}

/// Small groups fit in a single linear scan. Split crowds along the widest axis
/// (often all the feet are at the same height).
const LEAF: usize = 16;

fn index_prior(nodes: &mut [Prior], seen: &[Seen]) {
    if nodes.len() <= LEAF {
        return;
    }
    let mut low = Vec3::splat(f32::INFINITY);
    let mut high = Vec3::splat(f32::NEG_INFINITY);
    for node in nodes.iter() {
        let base = seen[node.index].base;
        low = low.min(base);
        high = high.max(base);
    }
    let span = high - low;
    let axis = if span.x >= span.y && span.x >= span.z {
        0
    } else if span.y >= span.z {
        1
    } else {
        2
    };
    let (left, middle, right) = nodes.select_nth_unstable_by(nodes.len() / 2, |a, b| {
        seen[a.index].base[axis].total_cmp(&seen[b.index].base[axis])
    });
    middle.axis = axis;
    index_prior(left, seen);
    index_prior(right, seen);
}

/// The nearest previous position within SAME_BODY, ties in last frame's order.
struct Nearest {
    base: Vec3,
    best: (f32, usize),
    #[cfg(test)]
    visits: usize,
}

impl Nearest {
    fn new(base: Vec3) -> Self {
        Self {
            base,
            best: (f32::INFINITY, usize::MAX),
            #[cfg(test)]
            visits: 0,
        }
    }

    fn consider(&mut self, node: Prior, seen: &[Seen]) {
        #[cfg(test)]
        {
            self.visits += 1;
        }
        let squared = self.base.distance_squared(seen[node.index].base);
        if (squared, node.index) < self.best && squared.sqrt() <= SAME_BODY {
            self.best = (squared, node.index);
        }
    }

    fn search(&mut self, nodes: &[Prior], seen: &[Seen]) {
        if nodes.len() <= LEAF {
            for &node in nodes {
                self.consider(node, seen);
            }
            return;
        }
        let (left, rest) = nodes.split_at(nodes.len() / 2);
        let (middle, right) = rest.split_first().expect("non-leaf");
        self.consider(*middle, seen);
        let delta = self.base[middle.axis] - seen[middle.index].base[middle.axis];
        let (near, far) = if delta < 0.0 { (left, right) } else { (right, left) };
        self.search(near, seen);
        // Include equality: the other side can have an earlier body just as close.
        if delta.abs() <= SAME_BODY && delta * delta <= self.best.0 {
            self.search(far, seen);
        }
    }
}

/// What a frame leaves the next: its time, its square's first cell, its bodies, the ground its buffer holds bent (M6
/// W28e), and the ground where it moves a plant at all (M6 S1g).
#[derive(Clone, Debug, Default)]
struct Left {
    time: Option<f64>,
    origin: Option<[i32; 2]>,
    seen: Vec<Seen>,
    bent: Vec<Bent>,
    stirred: Vec<Bent>,
}

impl Left {
    /// None: the next frame starts the buffer over. Keeps the lists' allocations.
    fn clear(&mut self) {
        self.time = None;
        self.origin = None;
        self.seen.clear();
        self.bent.clear();
        self.stirred.clear();
    }
}

/// The trail's frames on the CPU: what each writes, from the packet's bodies, wind and clock alone.
///
/// Each frame reads what the last frame that ran left (`ran`), and leaves its own aside (`made`), taken as the
/// one that ran once [`Self::frame_ran`] says so or the next frame is made, unless [`Self::frame_lost`] said it
/// never ran: a frame prepared and dropped (a lost surface, `--draw-every`, a capture streaming textures) leaves
/// no trace, and the next one carries on from the buffer as the last frame that ran left it. Allocation-free once
/// the bodies' lists have grown to the frame's bodies, and the bent ground's rectangles to the most kept over
/// `BEND_SECONDS`.
///
/// **Where the buffer is bent (M6 W28e, `TrailFrames::area`).** Each frame also leaves the ground its buffer holds a bend
/// on, which the field's listing boxes grow by the trail's push over (`TrailArea`): what the last frame that ran
/// left, less what has relaxed back to rest and what this frame's square no longer holds, and this frame's
/// footprints and rings. A texel's bend is the one some frame wrote, less every unit the frames since relaxed it,
/// and those units are the clock's alone ([`relax_units`]: from that frame's presentation time to this one's, over
/// the frames that ran, lost ones in between or not), so ground whose last write is [`BEND_SECONDS`]' 127 units
/// behind holds none: a paused clock relaxes nothing and keeps it all, a clock running back starts the buffer over
/// with nothing bent, a jump ahead relaxes it all. A texel whose cell the square stops holding starts at rest when it
/// holds a cell again ([`brought_in`]), so each frame clips what it keeps to its own square, a cell wider each side:
/// a scroll drops what falls out, a teleport of the eye all of it. A rectangle is the ground whose cells' centres
/// (where the refill writes) the write reaches, a cell wider each side (a root reads its cell, its position over a
/// texel's metres rounded down).
///
/// **Where it moves a plant at all (M6 S1g, `TrailFrames::stirred`).** The same ground kept until each channel its
/// writes left has relaxed back to rest, not the bend alone: the flatten over [`FLATTEN_SECONDS`] and, where a write
/// cut, the cut over [`CUT_SECONDS`]. Lying down only lowers a plant, which moves no listing box, but it moves its
/// shadow: the shadow plan keeps the fresh cascades' maps by this.
#[derive(Clone, Debug, Default)]
pub struct TrailFrames {
    ran: Left,
    made: Left,
    /// Whether `made` is a frame not yet known lost.
    pending: bool,
    /// Scratch: the frame's bodies, each once, nearest the eye first.
    distinct: Vec<CharacterBody>,
    keys: HashSet<BodyKey>,
    prior: Vec<Prior>,
}

/// What one frame writes ([`TrailFrames::frame`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailFrame {
    pub uniforms: TrailUniforms,
    /// Texels the move brought in (every texel on a first frame).
    pub brought_in: u32,
    /// The time of the last frame that ran, which this one relaxes from: none on a first frame.
    pub then: Option<f64>,
    /// The height of what each written body stands on, in the uniforms' order.
    pub grounds: [f32; MAX_TRAIL_BODIES],
}

/// How far a body's feet may be from what it stands on and still touch it, in metres: a step's clearance, for
/// animation and sampled slopes.
const CONTACT: f32 = 0.25;

/// The lowest point of `body`'s capsule: the stage places the lower sphere's centre one radius over the feet.
fn foot(body: &CharacterBody) -> f32 {
    body.base.y - body.radius
}

/// Whether `body` stands on the terrain as it's drawn, or there is none to say.
fn on_terrain(body: &CharacterBody, terrain: Option<&TerrainFrame>) -> bool {
    terrain.is_none_or(|terrain| {
        let ground = terrain.ground_at(body.base.x, body.base.z);
        ground.is_some_and(|height| (foot(body) - height).abs() <= CONTACT)
    })
}

/// Whether `body` lies the plants down under it: it stands on the ground they grow from, the terrain where there is
/// one, not on a bridge over it.
fn presses_grass(body: &CharacterBody, terrain: Option<&TerrainFrame>) -> bool {
    match body.footing {
        Footing::Air => false,
        Footing::On(height) => (foot(body) - height).abs() <= CONTACT && on_terrain(body, terrain),
        Footing::Unknown => on_terrain(body, terrain),
    }
}

/// Whether `body` presses the snow it stands in, whatever that lies on.
pub(crate) fn presses_snow(body: &CharacterBody, terrain: Option<&TerrainFrame>) -> bool {
    match body.footing {
        Footing::Air => false,
        Footing::On(height) => (foot(body) - height).abs() <= CONTACT,
        Footing::Unknown => on_terrain(body, terrain),
    }
}

impl TrailFrames {
    /// The frame at presentation time `time` with the main view's eye at `eye`: its origin, its relax and its
    /// writes from `bodies` (each character's capsule, any order, repeats allowed) and `wind`'s outward volumes,
    /// for a tier's `settings`. With no buffer (Mobile-Low) only the nearest [`GrassTrailSettings::near_bodies`]
    /// bodies are kept, and no blast.
    pub fn frame<'b>(
        &mut self,
        settings: &GrassTrailSettings,
        time: f64,
        eye: Vec3,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        wind: &WindField,
    ) -> TrailFrame {
        self.frame_on(settings, time, eye, bodies, wind, None)
    }

    /// As [`Self::frame`], checking the capsule's contact with the terrain where available.
    pub fn frame_on<'b>(
        &mut self,
        settings: &GrassTrailSettings,
        time: f64,
        eye: Vec3,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        wind: &WindField,
        terrain: Option<&TerrainFrame>,
    ) -> TrailFrame {
        self.frame_where(settings, time, eye, bodies, wind, |body| presses_grass(body, terrain))
    }

    /// As [`Self::frame`], writing the bodies `presses` says touch what the square is of.
    pub(crate) fn frame_where<'b>(
        &mut self,
        settings: &GrassTrailSettings,
        time: f64,
        eye: Vec3,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        wind: &WindField,
        presses: impl Fn(&CharacterBody) -> bool,
    ) -> TrailFrame {
        self.frame_ran();
        let mut uniforms = TrailUniforms::default();
        let now = origin(eye, settings);
        let (last_time, last_origin) = (self.ran.time, self.ran.origin);
        let first = last_origin.is_none() || last_time.is_none_or(|then| time < then);
        let then = if first { now } else { last_origin.unwrap_or(now) };
        uniforms.origin = [now[0], now[1], then[0], then[1]];
        let step = last_time.map_or(0.0, |then| time - then);
        let moving = step > 0.0 && step <= LONGEST_STEP;
        // The seconds since the last frame, over which a moving body's footprint is swept from where it was.
        uniforms.grid = [settings.texel_metres(), if moving { step as f32 } else { 0.0 }, 0.0, 0.0];
        if let Some(then) = last_time.filter(|_| !first) {
            let bend = f64::from(REST_BEND - 1);
            // The shader subtracts signed units. A full recovery never needs more than
            // the maximum displacement of each channel, even after a long suspension.
            uniforms.relax = [
                relax_units(then, time, bend, BEND_SECONDS).min(u32::from(REST_BEND)),
                relax_units(then, time, 255.0, FLATTEN_SECONDS).min(255),
                relax_units(then, time, 255.0, CUT_SECONDS).min(255),
                0,
            ];
        }
        let buffer = settings.texels > 0;
        let cap =
            if buffer { MAX_TRAIL_BODIES } else { (settings.near_bodies as usize).min(MAX_TRAIL_BODIES) };
        // Each body once, nearest the eye first, ties by place, so the order is the bodies' alone.
        let distinct = &mut self.distinct;
        distinct.clear();
        self.keys.clear();
        for body in bodies.into_iter().filter(|body| body.is_valid() && body.radius > 0.0) {
            if self.keys.insert(body_key(body)) {
                distinct.push(*body);
            }
        }
        // Unstable, which doesn't allocate: no two bodies left compare equal on what's compared.
        distinct.sort_unstable_by(|a, b| {
            let (da, db) = (a.base.distance_squared(eye), b.base.distance_squared(eye));
            let place = |body: &CharacterBody| [body.base.to_array(), body.top.to_array(), [body.radius; 3]];
            da.total_cmp(&db).then_with(|| {
                let (pa, pb) = (place(a), place(b));
                pa.as_flattened()
                    .iter()
                    .zip(pb.as_flattened())
                    .map(|(x, y)| x.total_cmp(y))
                    .find(|order| order.is_ne())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        });
        let (ran, made) = (&self.ran, &mut self.made);
        self.prior.clear();
        if moving {
            // Matching depends only on the base. Consecutive bodies at one point
            // always choose the first, even when their radii or roles differ.
            for (index, last) in ran.seen.iter().enumerate() {
                if index == 0 || last.base != ran.seen[index - 1].base {
                    self.prior.push(Prior { index, axis: 0 });
                }
            }
            index_prior(&mut self.prior, &ran.seen);
        }
        made.seen.clear();
        let mut written = 0;
        let mut grounds = [0.0; MAX_TRAIL_BODIES];
        for body in distinct.iter() {
            let mut nearest = Nearest::new(body.base);
            nearest.search(&self.prior, &ran.seen);
            let last = ran.seen.get(nearest.best.1);
            let velocity = last.map_or(Vec3::ZERO, |last| (body.base - last.base) / step as f32);
            let falling = last.is_some_and(|last| last.falling);
            // One said to stand on something walks up or down it, however fast: its fall is over, but for the frames
            // it's still drawn coming down.
            let grounded = matches!(body.footing, Footing::On(_));
            let rate = velocity.y;
            made.seen.push(Seen {
                base: body.base,
                falling: if grounded { falling && rate < -AIRBORNE_SPEED } else { rate < -LANDING_SPEED },
            });
            if written == cap || (rate.abs() > AIRBORNE_SPEED && !grounded) {
                continue;
            }
            // Airborne bodies stay in the motion history above, so the first contact after a fall still lands.
            // A figure standing for a picture far below the world isn't on this ground.
            if !presses(body) || (body.base.y - eye.y).abs() > settings.extent as f32 {
                continue;
            }
            let across = Vec2::new(velocity.x, velocity.z);
            let speed = across.length();
            let landed = falling && moving;
            if let Some(seen) = made.seen.last_mut().filter(|_| landed) {
                seen.falling = false;
            }
            let dash = speed >= DASH_SPEED;
            let push = if landed || dash {
                1.0
            } else {
                STANDING_PUSH + (1.0 - STANDING_PUSH) * (speed / RUN_SPEED).min(1.0)
            };
            let radius = body.radius * if landed { LANDING_SPREAD } else { 1.0 };
            let cut = if landed || dash { 1.0 } else { 0.0 };
            uniforms.bodies[written] = TrailBody {
                base: [body.base.x, body.base.y, body.base.z, radius],
                motion: [across.x, across.y, push, cut],
            };
            grounds[written] = match body.footing {
                Footing::On(height) => height,
                Footing::Unknown | Footing::Air => foot(body),
            };
            written += 1;
        }
        let mut blasts = 0;
        if buffer {
            // A blast's ring that misses the square writes nothing in it.
            let reach = 0.5 * (settings.texels as f32) * settings.texel_metres();
            let meets = |volume: &&WindVolume| {
                let off = (volume.center - eye).abs();
                off.x.max(off.z) < reach + volume.radius
            };
            for volume in wind.volumes().iter().filter(|volume| is_blast(volume)).filter(meets) {
                if blasts == MAX_TRAIL_BLASTS {
                    break;
                }
                let push = (volume.radial / BLAST_FULL_SPEED).min(1.0);
                uniforms.blasts[blasts] = [volume.center.x, volume.center.z, volume.radius, push];
                blasts += 1;
            }
        }
        uniforms.counts = [settings.texels, written as u32, blasts as u32, u32::from(first)];
        // The ground the buffer holds bent once the refill has run (M6 W28e): the last frame's, less what has relaxed
        // to rest or left the square, and this frame's writes. Without the buffer, this frame's footprints alone.
        made.bent.clear();
        made.stirred.clear();
        let size = settings.texel_metres();
        let square = buffer.then(|| {
            let (low, high) = (Vec2::new(now[0] as f32, now[1] as f32) - 1.0, settings.texels as f32 + 2.0);
            [low.x * size, low.y * size, (low.x + high) * size, (low.y + high) * size]
        });
        if let Some(square) = square.filter(|_| !first) {
            let rest = u32::from(REST_BEND - 1);
            for bent in &ran.bent {
                let rested = relax_units(bent.time, time, f64::from(rest), BEND_SECONDS) >= rest;
                if let Some(rect) = clip(bent.rect, square).filter(|_| !rested) {
                    made.bent.push(Bent { rect, ..*bent });
                }
            }
            for stirred in ran.stirred.iter().filter(|stirred| stirred.stirs(time)) {
                if let Some(rect) = clip(stirred.rect, square) {
                    made.stirred.push(Bent { rect, ..*stirred });
                }
            }
        }
        // A body's flatten and cut lie within its footprint (`trail_body`'s `under` is 0 past 1.1 of its radius), and
        // a blast's flatten within its ring.
        let (span, slack) = ((time * BENT_SPANS).floor(), BENT_SLACK + if buffer { size } else { 0.0 });
        for body in &uniforms.bodies[..written] {
            let (rect, cut) = (footprint(body, uniforms.grid[1], slack), body.motion[3] > 0.0);
            bend(&mut made.bent, rect, square, (time, span), cut);
            bend(&mut made.stirred, rect, square, (time, span), cut);
        }
        for blast in &uniforms.blasts[..blasts] {
            bend(&mut made.bent, ring(blast, slack), square, (time, span), false);
            bend(&mut made.stirred, ring(blast, slack), square, (time, span), false);
        }
        let brought_in = if first {
            settings.texels * settings.texels
        } else {
            texels_brought_in(then, now, settings.texels)
        };
        made.time = Some(time);
        made.origin = Some(now);
        self.pending = true;
        TrailFrame { uniforms, brought_in, then: last_time.filter(|_| !first), grounds }
    }

    /// The last frame made ran: the next carries on from it, though a later frame that makes none (a held one) is
    /// lost.
    pub fn frame_ran(&mut self) {
        if std::mem::take(&mut self.pending) {
            std::mem::swap(&mut self.ran, &mut self.made);
        }
    }

    /// The last frame made never ran: the next carries on from the one before it. Nothing if it's known to have run.
    pub fn frame_lost(&mut self) {
        self.pending = false;
    }

    /// Starts over: the next frame clears the buffer and reads every body as standing.
    pub fn reset(&mut self) {
        self.ran.clear();
        self.made.clear();
        self.pending = false;
    }

    /// Where the frame last made leaves a plant's root reading a bend (M6 W28e, [`TrailArea`]), into `area`: read
    /// after [`Self::frame`], before the next.
    pub(crate) fn area(&self, area: &mut TrailArea) {
        area.fill(&self.made.bent);
    }

    /// Where the frame last made leaves the trail moving a plant at all (M6 S1g): its bend, its flatten or its cut not
    /// yet at rest, into `area`. Read after [`Self::frame`], before the next.
    pub(crate) fn stirred(&self, area: &mut TrailArea) {
        area.fill(&self.made.stirred);
    }
}

/// Whether `volume` is a blast the trail writes: it blows outward from its centre, and nothing else.
fn is_blast(volume: &WindVolume) -> bool {
    volume.radial > 0.0
        && volume.velocity == Vec3::ZERO
        && volume.swirl == Vec3::ZERO
        && volume.radial.is_finite()
        && volume.radius.is_finite()
        && volume.radius > 0.0
        && volume.center.is_finite()
}

/// The trail's GPU side: the buffer's two textures, the uniform block, the refill's pipeline and groups.
pub(crate) struct GrassTrail {
    settings: GrassTrailSettings,
    frames: TrailFrames,
    uniforms: wgpu::Buffer,
    /// The buffer's two textures, which take turns (M6 V8c): [`Self::current`]'s is the trail the field reads, the
    /// other last frame's, which the refill reads and the prepass's velocity reads. A 1 × 1 stand-in each while there
    /// is no buffer, at rest.
    views: [wgpu::TextureView; 2],
    /// Which of [`Self::views`] holds this frame's trail.
    current: usize,
    /// Whether the last frame prepared turned [`Self::current`], which a frame that never ran turns back.
    turned: bool,
    /// Turned when the textures are made again, so the field's groups are made again.
    generation: u64,
    refill_layout: wgpu::BindGroupLayout,
    /// The refill's group for each [`Self::current`]: it reads the other texture.
    refill_groups: [wgpu::BindGroup; 2],
    pipeline: Option<wgpu::RenderPipeline>,
    /// This frame's: the uniforms written, and whether the buffer is drawn.
    frame: TrailUniforms,
    draws: bool,
    /// Every read of the buffer loads its texel, inside the square or not, as before M6 W28e
    /// ([`TrailUniforms::grid`]'s third, [`crate::FieldVertex::trail`] off).
    loads_all: bool,
    /// Where this frame's trail can push a plant (M6 W28e, [`TrailFrames::area`]).
    area: TrailArea,
    /// Where the trail moves a plant at all (M6 S1g, [`TrailFrames::stirred`]): as the last frame that ran left it,
    /// as this frame leaves it ([`Self::stirred_pending`] while it isn't known to have run), and the two together.
    stirred_ran: TrailArea,
    stirred_made: TrailArea,
    stirred: TrailArea,
    stirred_pending: bool,
    stats: GrassTrailStats,
    /// Deep snow's press (M6 V8a), drawn in the same pass.
    press: SnowPress,
}

impl std::fmt::Debug for GrassTrail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("GrassTrail").field("stats", &self.stats).finish_non_exhaustive()
    }
}

/// The refill's group 2 (`grass_trail.wgsl`): the uniforms (7) and last frame's trail (8), as the field's group
/// binds them beside the trail (6).
pub(crate) fn refill_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entries =
        [uniform_entry(wgpu::ShaderStages::FRAGMENT), texture_entry(8, wgpu::ShaderStages::FRAGMENT)];
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("grass trail"),
        entries: &entries,
    })
}

/// Foliage's group 2 entries for the trail (vertex stages), the field's and foliage's scene group alike: the
/// trail (6), the uniforms (7), last frame's trail (8).
pub(crate) fn group_entries() -> [wgpu::BindGroupLayoutEntry; 3] {
    let vertex = wgpu::ShaderStages::VERTEX;
    [texture_entry(6, vertex), uniform_entry(vertex), texture_entry(8, vertex)]
}

fn uniform_entry(visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 7,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: std::num::NonZeroU64::new(size_of::<TrailUniforms>() as u64),
        },
        count: None,
    }
}

fn texture_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// What the field's groups bind of the trail: a group for each of the buffer's two textures holding this frame's
/// trail ([`GrassTrail::current`]), made together and chosen each frame (M6 V8c).
pub(crate) struct TrailBindings<'a> {
    pub views: &'a [wgpu::TextureView; 2],
    pub uniforms: &'a wgpu::Buffer,
    /// Turned when the trail's textures are made again.
    pub generation: u64,
}

impl TrailBindings<'_> {
    /// Group 2's entries for the trail (6 to 8) on a frame whose trail is in texture `current`.
    pub(crate) fn entries(&self, current: usize) -> [wgpu::BindGroupEntry<'_>; 3] {
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        [
            texture(6, &self.views[current]),
            wgpu::BindGroupEntry { binding: 7, resource: self.uniforms.as_entire_binding() },
            texture(8, &self.views[1 - current]),
        ]
    }

    /// Group 2's entries for the trail (6 to 8) with `rest`, uniforms at rest, in its uniforms' place (M6 S1f, a
    /// balanced refit's second half): a square of no texels and no bodies, which every read takes as none.
    pub(crate) fn entries_at_rest<'b>(&'b self, rest: &'b wgpu::Buffer) -> [wgpu::BindGroupEntry<'b>; 3] {
        let [trail, _, previous] = self.entries(0);
        [trail, wgpu::BindGroupEntry { binding: 7, resource: rest.as_entire_binding() }, previous]
    }
}

impl GrassTrail {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout) -> Self {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("grass trail"),
            size: size_of::<TrailUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniforms, 0, bytemuck::bytes_of(&TrailUniforms::default()));
        let views = [stand_in(device, queue), stand_in(device, queue)].map(|texture| view_of(&texture));
        let refill_groups = refill_groups(device, layout, &uniforms, &views);
        Self {
            settings: GrassTrailSettings::OFF,
            frames: TrailFrames::default(),
            uniforms,
            views,
            current: 0,
            turned: false,
            generation: 0,
            refill_layout: layout.clone(),
            refill_groups,
            pipeline: None,
            frame: TrailUniforms::default(),
            draws: false,
            loads_all: false,
            area: TrailArea::NONE,
            stirred_ran: TrailArea::NONE,
            stirred_made: TrailArea::NONE,
            stirred: TrailArea::NONE,
            stirred_pending: false,
            stats: GrassTrailStats::default(),
            press: SnowPress::new(device, queue),
        }
    }

    /// What the field's group binds.
    pub(crate) fn bindings(&self) -> TrailBindings<'_> {
        TrailBindings { views: &self.views, uniforms: &self.uniforms, generation: self.generation }
    }

    /// Which of the buffer's two textures holds this frame's trail (M6 V8c): the field's group made for it is the
    /// frame's.
    pub(crate) fn current(&self) -> usize {
        self.current
    }

    /// Deep snow's press (M6 V8a).
    pub(crate) fn press(&self) -> &SnowPress {
        &self.press
    }

    pub(crate) fn press_mut(&mut self) -> &mut SnowPress {
        &mut self.press
    }

    /// The press's frame (M6 V8a), after the trail's ([`Self::prepare`]), from the same frame's eye and bodies.
    pub(crate) fn prepare_press<'b>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &PressInputs,
        eye: Option<Vec3>,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        terrain: Option<&TerrainFrame>,
    ) {
        self.press.prepare(device, queue, inputs, eye, bodies, terrain);
        self.stats.press = self.press.stats();
    }

    /// Whether the refill's pipeline is built.
    pub(crate) fn has_pipeline(&self) -> bool {
        self.pipeline.is_some()
    }

    /// Takes the refill's pipeline.
    pub(crate) fn set_pipeline(&mut self, pipeline: Option<wgpu::RenderPipeline>) {
        self.pipeline = pipeline;
    }

    /// Takes the refill's pipeline out, for a tier change's swap.
    pub(crate) fn take_pipeline(&mut self) -> Option<wgpu::RenderPipeline> {
        self.pipeline.take()
    }

    /// The frame's trail, for a tier's `settings` read as `read` (what the field's pipelines were built with):
    /// with a buffer and its pipeline, the textures fitted and the writes laid out for [`Self::record`]; with
    /// the nearest bodies alone, their writes for the vertex stage; otherwise nothing, and the next frame that
    /// draws starts over. With no main view (`eye` none, a skipped frame) nothing is written either, but the next
    /// frame that draws carries on from the last one that ran.
    #[expect(clippy::too_many_arguments, reason = "the packet's parts the trail reads")]
    pub(crate) fn prepare<'b>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        settings: &GrassTrailSettings,
        read: TrailRead,
        time: f64,
        eye: Option<Vec3>,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        wind: &WindField,
        terrain: Option<&TerrainFrame>,
    ) {
        profiling::scope!("GrassTrail::prepare");
        let buffer = read == TrailRead::Buffer && self.pipeline.is_some();
        let bodies_only = read == TrailRead::Bodies;
        self.draws = false;
        self.turned = false;
        self.stirred_pending = true;
        // A disabled tier releases the buffer even when there is no camera. A missing camera
        // alone keeps the current allocation until a frame can draw again.
        let wanted = if buffer { *settings } else { GrassTrailSettings { texels: 0, ..*settings } };
        if wanted != self.settings && (wanted.texels == 0 || eye.is_some()) {
            self.settings = wanted;
            self.frames.reset();
            self.fit(device, queue);
        }
        let Some(eye) = eye.filter(|_| buffer || bodies_only) else {
            if !(buffer || bodies_only) {
                self.frames.reset();
            }
            self.area.clear();
            self.stirred_made.clear();
            self.stirred.join(&self.stirred_ran, &self.stirred_made);
            // Whatever reads the trail reads rest: a square of no texels and no bodies.
            let rest = self.loading(TrailUniforms::default());
            if self.frame != rest {
                self.frame = rest;
                queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.frame));
            }
            self.stats =
                GrassTrailStats { pipelines: u32::from(self.pipeline.is_some()), ..self.stats_bytes() };
            return;
        };
        let frame = self.frames.frame_on(&self.settings, time, eye, bodies, wind, terrain);
        self.frames.area(&mut self.area);
        self.frames.stirred(&mut self.stirred_made);
        self.stirred.join(&self.stirred_ran, &self.stirred_made);
        self.frame = self.loading(frame.uniforms);
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.frame));
        self.draws = buffer;
        if buffer {
            // The refill writes the other texture from this one, which becomes last frame's.
            self.current = 1 - self.current;
            self.turned = true;
        }
        self.stats = GrassTrailStats {
            body_writes: frame.uniforms.counts[1],
            blast_writes: frame.uniforms.counts[2],
            refills: u32::from(buffer),
            texels_brought_in: if buffer { frame.brought_in } else { 0 },
            started: if buffer { frame.uniforms.counts[3] } else { 0 },
            bytes: self.settings.bytes(),
            pipelines: u32::from(self.pipeline.is_some()),
            press: self.press.stats(),
        };
    }

    /// `uniforms`, loading every read's texel or only those inside the square, as [`Self::set_loads_all`] last said.
    fn loading(&self, mut uniforms: TrailUniforms) -> TrailUniforms {
        uniforms.grid[2] = if self.loads_all { 1.0 } else { 0.0 };
        uniforms
    }

    /// Whether every read of the buffer loads its texel, inside the square or not, as before M6 W28e
    /// ([`crate::FieldVertex::trail`] off): the same pushes either way. Written into this frame's uniforms if it
    /// changed, after [`Self::prepare`].
    pub(crate) fn set_loads_all(&mut self, queue: &wgpu::Queue, all: bool) {
        if std::mem::replace(&mut self.loads_all, all) != all {
            self.frame = self.loading(self.frame);
            queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.frame));
        }
    }

    /// Where this frame's trail can push a plant (M6 W28e): its buffer's bent ground, or its nearest bodies'
    /// footprints, as [`Self::prepare`] left them.
    pub(crate) fn area(&self) -> &TrailArea {
        &self.area
    }

    /// Where the trail moves a plant rooted there at all (M6 S1g, [`TrailFrames::stirred`]), this frame or as the last
    /// frame that ran left it, after [`Self::prepare`]: outside it, the plants stand this frame as that frame drew
    /// them, at rest. Whatever starts the buffer over (a zone's change, new textures) or draws none of it (a skipped
    /// frame) keeps what the last frame that ran left, which its texels held until this frame.
    pub(crate) fn stirred(&self) -> &TrailArea {
        &self.stirred
    }

    /// The ground, x and z least then most, outside which this frame's trail moves no plant rooted there at all, its
    /// flatten and its cut as well as its bend (M6 S1f, a balanced refit's split): its buffer's square grown by a cell
    /// (`trail_read` reads none outside it), everywhere where its bodies or blasts write the push straight
    /// (Mobile-Low's `trail_written`), or `None` where it moves none.
    pub(crate) fn reach(&self) -> Option<[f32; 4]> {
        let [texels, bodies, blasts, _] = self.frame.counts;
        if texels == 0 {
            return (bodies + blasts > 0).then_some([
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::INFINITY,
            ]);
        }
        let cell = self.frame.grid[0];
        let [x, z] = [self.frame.origin[0], self.frame.origin[1]].map(|first| first as f32 * cell);
        let side = texels as f32 * cell;
        Some([x - cell, z - cell, x + side + cell, z + side + cell])
    }

    /// The last frame prepared never ran (the renderer's `settle_last_frame`): the next frame
    /// carries on from the buffer as the last one that ran left it.
    pub(crate) fn frame_lost(&mut self) {
        self.frames.frame_lost();
        self.press.frame_lost();
        self.stirred_pending = false;
        // Its refill never ran: the texture it would have written isn't this frame's trail.
        if std::mem::take(&mut self.turned) {
            self.current = 1 - self.current;
        }
    }

    /// The last frame prepared ran: the next carries on from it, deep snow's trenches keep what it pressed (M6 V8b),
    /// its refill's texture is the trail, whatever a later frame that prepares none does, and where it moves a plant is
    /// the last frame that ran's (M6 S1g, [`Self::stirred`]).
    pub(crate) fn frame_ran(&mut self) {
        self.frames.frame_ran();
        self.press.frame_ran();
        self.turned = false;
        if std::mem::take(&mut self.stirred_pending) {
            std::mem::swap(&mut self.stirred_ran, &mut self.stirred_made);
        }
    }

    /// Starts over at a zone's load (its field's kinds set or cleared, or the renderer's
    /// [`reset_interaction_buffer`](crate::Renderer::reset_interaction_buffer) on any zone's change): the next
    /// frame clears the buffer, deep snow's press with it, and reads every body as standing, so a trip that lands
    /// near where the last zone's eye was keeps none of its lanes, cuts or trenches.
    pub(crate) fn reset(&mut self) {
        self.frames.reset();
        self.press.reset();
    }

    fn stats_bytes(&self) -> GrassTrailStats {
        GrassTrailStats {
            bytes: self.settings.bytes(),
            press: self.press.stats(),
            ..GrassTrailStats::default()
        }
    }

    /// Makes the textures for [`Self::settings`]: the buffer's two, or the stand-ins, every texel at rest, so a
    /// first frame that never runs leaves nothing for the next to read but rest.
    fn fit(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let texels = self.settings.texels;
        let textures = if texels == 0 {
            [stand_in(device, queue), stand_in(device, queue)]
        } else {
            let rest = [REST_BEND, REST_BEND, 0, 0].repeat((texels * texels) as usize);
            let made = |label| {
                let texture = target(device, texels, label);
                write_square(queue, &texture, texels, &rest);
                texture
            };
            [made("grass trail"), made("grass trail other")]
        };
        self.views = textures.map(|texture| view_of(&texture));
        self.refill_groups = refill_groups(device, &self.refill_layout, &self.uniforms, &self.views);
        self.generation += 1;
    }

    /// Whether this frame draws the buffer or the press ([`Self::record`]).
    pub(crate) fn draws(&self) -> bool {
        self.draws || self.press.draws()
    }

    /// The frame's pass: the trail's (the refill into this frame's texture from last frame's), then the
    /// press's dispatch (M6 V8a, V8c). Where both run, the two are timed as one, the start's timestamp on the first
    /// and the end's on the second.
    pub(crate) fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        labels: bool,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        fn compute(writes: wgpu::RenderPassTimestampWrites<'_>) -> wgpu::ComputePassTimestampWrites<'_> {
            wgpu::ComputePassTimestampWrites {
                query_set: writes.query_set,
                beginning_of_pass_write_index: writes.beginning_of_pass_write_index,
                end_of_pass_write_index: writes.end_of_pass_write_index,
            }
        }
        let (trail, press) = match timestamps {
            Some(writes) if self.draws && self.press.draws() => {
                let end =
                    wgpu::RenderPassTimestampWrites { beginning_of_pass_write_index: None, ..writes.clone() };
                (Some(wgpu::RenderPassTimestampWrites { end_of_pass_write_index: None, ..writes }), Some(end))
            }
            Some(writes) if self.draws => (Some(writes), None),
            writes => (None, writes),
        };
        let press = press.map(compute);
        self.record_trail(encoder, labels, trail);
        self.press.record(encoder, labels, press);
    }

    fn record_trail(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        labels: bool,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(pipeline) = self.pipeline.as_ref().filter(|_| self.draws) else { return };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: labels.then_some(PASS),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.views[self.current],
                depth_slice: None,
                resolve_target: None,
                // Every texel is written.
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamps,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(2, &self.refill_groups[self.current], &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn stats(&self) -> GrassTrailStats {
        self.stats
    }
}

/// The refill's groups, for each of `views` holding this frame's trail: each reads the other.
fn refill_groups(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    views: &[wgpu::TextureView; 2],
) -> [wgpu::BindGroup; 2] {
    [1, 0].map(|last: usize| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grass trail"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 7, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&views[last]),
                },
            ],
        })
    })
}

fn view_of(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// One of the buffer's two textures, `texels` a side.
fn target(device: &wgpu::Device, texels: u32, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: texels, height: texels, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TRAIL_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// A 1 × 1 trail at rest, which the field binds while there is no buffer.
fn stand_in(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Texture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("grass trail stand-in"),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TRAIL_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    write_square(queue, &texture, 1, &[REST_BEND, REST_BEND, 0, 0]);
    texture
}

/// Writes `texels` (RGBA8, row by row) over the whole of `texture`, `side` a side.
fn write_square(queue: &wgpu::Queue, texture: &wgpu::Texture, side: u32, texels: &[u8]) {
    queue.write_texture(
        texture.as_image_copy(),
        texels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * side), rows_per_image: None },
        wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESKTOP: GrassTrailSettings = GrassTrailSettings { texels: 256, extent: 32, near_bodies: 0 };

    #[test]
    fn the_refill_clears_exactly_the_texels_a_move_brings_in() {
        // A CPU twin of the toroidal square: for moves along each axis and both, the texels whose cell changed
        // are those a cell newly inside the square lands on, and their count is the cells gained.
        let n = 16;
        let start = [-5, 9];
        for (dx, dz) in [(0, 0), (1, 0), (0, -1), (3, 2), (-4, 7), (15, -1), (16, 0), (40, -33)] {
            let now = [start[0] + dx, start[1] + dz];
            let mut cleared = 0;
            for x in 0..n {
                for z in 0..n {
                    let texel = [x, z];
                    let cell = cell_of(texel, now, n);
                    // The texel's cell under the new origin is inside the new square...
                    assert!((0..2).all(|a| (now[a]..now[a] + n as i32).contains(&cell[a])), "{cell:?}");
                    // ...and it is brought in exactly where the old square didn't hold that cell.
                    let held = texel_of(cell, start, n).is_some();
                    assert_eq!(brought_in(texel, start, now, n), !held, "{texel:?} after ({dx}, {dz})");
                    cleared += u32::from(!held);
                }
            }
            assert_eq!(cleared, texels_brought_in(start, now, n), "({dx}, {dz})");
        }
        assert_eq!(texels_brought_in(start, start, n), 0, "no move brings in nothing");
        assert_eq!(texels_brought_in(start, [start[0] + 1, start[1]], n), 16, "a column");
        assert_eq!(texels_brought_in(start, [start[0] + 99, start[1]], n), 256, "everything");
    }

    #[test]
    fn extreme_eye_moves_refill_and_long_clock_jumps_relax_every_channel() {
        let n = DESKTOP.texels;
        let a = origin(Vec3::splat(-f32::MAX), &DESKTOP);
        let b = origin(Vec3::splat(f32::MAX), &DESKTOP);
        assert_eq!(texels_brought_in(a, b, n), n * n);
        assert_eq!(texels_brought_in(b, a, n), n * n);
        assert_eq!(texels_brought_in(a, [a[0] + 1, a[1]], n), n);
        for first in [a, b] {
            for texel in [[0, 0], [n - 1, n - 1]] {
                assert_eq!(texel_of(cell_of(texel, first, n), first, n), Some(texel));
            }
        }
        let mut frames = TrailFrames::default();
        frames.frame(&DESKTOP, 0.0, Vec3::ZERO, &[], &WindField::CALM);
        let jump = frames.frame(&DESKTOP, 40_000_000.0, Vec3::ZERO, &[], &WindField::CALM);
        assert_eq!(jump.uniforms.relax, [128, 255, 255, 0]);
    }

    #[test]
    fn the_origin_snaps_to_whole_texels_and_a_plant_off_the_square_reads_rest() {
        // 12.5 cm texels: an eye moving within a texel leaves the origin where it was, so the trail never swims.
        let at = origin(Vec3::new(10.01, 3.0, -4.99), &DESKTOP);
        assert_eq!(at, [80 - 128, -40 - 128]);
        assert_eq!(origin(Vec3::new(10.12, 0.0, -4.88), &DESKTOP), at);
        assert_ne!(origin(Vec3::new(10.13, 0.0, -4.88), &DESKTOP), at);
        // The eye's own cell is inside, the square's corners are, and a step past either edge isn't.
        assert!(texel_of([80, -40], at, 256).is_some());
        assert!(texel_of(at, at, 256).is_some());
        assert!(texel_of([at[0] + 255, at[1] + 255], at, 256).is_some());
        assert_eq!(texel_of([at[0] - 1, at[1]], at, 256), None);
        assert_eq!(texel_of([at[0], at[1] + 256], at, 256), None);
        // Every texel holds the one cell that maps back to it.
        for texel in [[0, 0], [255, 0], [17, 200]] {
            assert_eq!(texel_of(cell_of(texel, at, 256), at, 256), Some(texel));
        }
    }

    #[test]
    fn a_cut_regrows_over_20_seconds_and_a_bend_springs_back_over_one() {
        // At 60 frames a second, and at an uneven 47 to 71, the units summed over the span are its whole units.
        for steps in [[1.0 / 60.0; 2], [1.0 / 47.0, 1.0 / 71.0]] {
            let mut frames = TrailFrames::default();
            let still = |frames: &mut TrailFrames, time| {
                frames.frame(&DESKTOP, time, Vec3::ZERO, &[], &WindField::CALM).uniforms.relax
            };
            let mut time = 100.0;
            still(&mut frames, time);
            let mut total = [0u32; 3];
            let mut at_one = None;
            let mut frame = 0;
            while time < 120.0 {
                time += steps[frame % 2];
                frame += 1;
                let relax = still(&mut frames, time);
                for channel in 0..3 {
                    total[channel] += relax[channel];
                }
                if time >= 101.0 && at_one.is_none() {
                    at_one = Some(total);
                }
            }
            let at_one = at_one.expect("a second passed");
            // The bend's 127 units are back within a frame of a second; the flatten's 255 in a second and a half.
            assert!((126..=129).contains(&at_one[0]), "{at_one:?}");
            assert!((168..=172).contains(&at_one[1]), "{at_one:?}");
            // The cut regrows 255 units over 20 s: under it a frame early, all of it by then.
            assert!((254..=256).contains(&total[2]), "{total:?}");
            assert!(at_one[2] <= 13, "a second regrows a twentieth: {at_one:?}");
        }
        // The units are the clock's alone, wherever the frames fall.
        assert_eq!(relax_units(0.0, 20.0, 255.0, CUT_SECONDS), 255);
        assert_eq!(relax_units(3.0, 3.0, 255.0, CUT_SECONDS), 0);
        assert_eq!(relax_units(5.0, 4.0, 255.0, CUT_SECONDS), 0, "time running back relaxes nothing");
    }

    fn body(x: f32, y: f32, z: f32) -> CharacterBody {
        let base = Vec3::new(x, y, z);
        CharacterBody::capsule(base, base + Vec3::Y * 1.4, 0.3)
    }

    #[test]
    fn previous_positions_match_the_linear_scan_without_scanning_the_crowd() {
        let visits = |count: usize| {
            let seen: Vec<_> = (0..count)
                .map(|i| Seen {
                    base: Vec3::new((i % 32) as f32, (i % 3) as f32, (i / 32) as f32),
                    falling: false,
                })
                .collect();
            let mut prior: Vec<_> = (0..count).map(|index| Prior { index, axis: 0 }).collect();
            index_prior(&mut prior, &seen);
            let mut visits = 0;
            // Include exact ties across partitions and points outside the search radius.
            for (index, last) in seen.iter().enumerate() {
                let dy = if index % 17 == 0 { 5.0 } else { 0.0 };
                let base = last.base + Vec3::new(0.5, dy, 0.5);
                let expected = seen
                    .iter()
                    .filter(|last| last.base.distance(base) <= SAME_BODY)
                    .min_by(|a, b| a.base.distance_squared(base).total_cmp(&b.base.distance_squared(base)));
                let mut nearest = Nearest::new(base);
                nearest.search(&prior, &seen);
                assert_eq!(seen.get(nearest.best.1), expected);
                visits += nearest.visits;
            }
            visits
        };
        let small = visits(512);
        let large = visits(1024);
        assert!(large < small * 3 && large < 1024 * 128, "{small} to {large}");
    }

    #[test]
    fn duplicate_parts_and_tied_previous_positions_preserve_the_first_motion() {
        let mut trail = TrailFrames::default();
        let mut previous = vec![body(-0.5, 0.0, 0.0), body(0.5, 0.0, 0.0)];
        previous.extend((0..100).map(|i| body(i as f32 + 5.0, 0.0, 0.0)));
        trail.frame(&DESKTOP, 1.0, Vec3::ZERO, &previous, &WindField::CALM);
        let bodies = [body(-0.0, 0.0, 0.0), body(0.0, 0.0, 0.0)];
        let frame = trail.frame(&DESKTOP, 1.125, Vec3::ZERO, &bodies, &WindField::CALM);
        assert_eq!(frame.uniforms.counts[1], 1);
        assert_eq!(frame.uniforms.bodies[0].base[0].to_bits(), (-0.0f32).to_bits());
        assert_eq!(frame.uniforms.bodies[0].motion[0], 4.0);
    }

    #[test]
    fn writes_are_a_pure_function_of_the_bodies_and_the_clock() {
        let mut wind = WindField::CALM;
        wind.push(WindVolume::burst(Vec3::new(3.0, 0.0, 1.0), 4.0, 6.0));
        wind.push(WindVolume::directional(Vec3::ZERO, 5.0, Vec3::X));
        let run = || {
            let mut frames = TrailFrames::default();
            let mut out = Vec::new();
            for step in 0..90u32 {
                let t = 7.0 + f64::from(step) / 60.0;
                let s = step as f32 / 60.0;
                // One walks, one stands, one is listed twice (two instances of one character).
                let bodies = [body(s * 3.0, 0.0, 0.0), body(-2.0, 0.0, 1.0), body(-2.0, 0.0, 1.0)];
                out.push(frames.frame(&DESKTOP, t, Vec3::new(s, 1.6, -3.0), &bodies, &wind));
            }
            out
        };
        let (a, b) = (run(), run());
        assert_eq!(a, b);
        let last = a.last().expect("frames").uniforms;
        assert_eq!(last.counts[1], 2, "each character once");
        assert_eq!(last.counts[2], 1, "the burst is a blast; the draught isn't");
        // The walker, at 3 m/s, pushes harder than the one standing, and neither cuts.
        let walker = last.bodies.iter().find(|b| b.base[0] > 0.0).expect("the walker");
        let stander = last.bodies.iter().find(|b| b.base[0] < 0.0).expect("the stander");
        assert!(walker.motion[2] > stander.motion[2] && stander.motion[2] == STANDING_PUSH, "{last:?}");
        assert!((walker.motion[0] - 3.0).abs() < 1e-3, "{walker:?}");
        assert_eq!((walker.motion[3], stander.motion[3]), (0.0, 0.0));
        assert_eq!(a[0].brought_in, 256 * 256, "the first frame starts every texel at rest");
        assert_eq!(a[0].uniforms.counts[3], 1);
        assert_eq!(a[1].uniforms.counts[3], 0);
        // A blast whose ring misses the square writes nothing: 16 m to the square's edge, 4 m of ring.
        let mut frames = TrailFrames::default();
        let mut far = WindField::CALM;
        far.push(WindVolume::burst(Vec3::new(19.9, 0.0, 0.0), 4.0, 6.0));
        far.push(WindVolume::burst(Vec3::new(0.0, 0.0, -20.1), 4.0, 6.0));
        let frame = frames.frame(&DESKTOP, 7.0, Vec3::ZERO, &[], &far);
        assert_eq!(
            frame.uniforms.counts[2], 1,
            "the ring reaching the square writes, the one past it doesn't"
        );
    }

    #[test]
    fn a_dash_and_a_landing_cut_and_the_air_writes_nothing() {
        let mut frames = TrailFrames::default();
        let eye = Vec3::new(0.0, 2.0, -4.0);
        let frame = |frames: &mut TrailFrames, t: f64, at: CharacterBody| {
            frames.frame(&DESKTOP, t, eye, &[at], &WindField::CALM).uniforms
        };
        // Falling from 3 m at 6 m/s: nothing written while in the air.
        frame(&mut frames, 0.0, body(0.0, 3.0, 0.0));
        let falling = frame(&mut frames, 0.1, body(0.0, 2.4, 0.0));
        assert_eq!(falling.counts[1], 0, "{falling:?}");
        // On the ground: it has just landed, a patch three radii wide, cut.
        let landed = frame(&mut frames, 0.2, body(0.0, 2.4, 0.0));
        assert_eq!(landed.counts[1], 1);
        assert_eq!(landed.bodies[0].base[3], 0.3 * LANDING_SPREAD);
        assert_eq!((landed.bodies[0].motion[2], landed.bodies[0].motion[3]), (1.0, 1.0));
        // Standing after that: an ordinary footprint.
        let standing = frame(&mut frames, 0.3, body(0.0, 2.4, 0.0));
        assert_eq!((standing.bodies[0].base[3], standing.bodies[0].motion[3]), (0.3, 0.0));
        // A dash at 10 m/s cuts a lane.
        let dashed = frame(&mut frames, 0.4, body(1.0, 2.4, 0.0));
        assert_eq!(dashed.bodies[0].motion[3], 1.0, "{dashed:?}");
        // A hitch past a quarter second reads everyone as standing.
        let hitched = frame(&mut frames, 1.4, body(5.0, 2.4, 0.0));
        assert_eq!(hitched.bodies[0].motion, [0.0, 0.0, STANDING_PUSH, 0.0]);
    }

    /// Someone the stage says stands on something is on it however fast a slope takes them up or down: running a steep
    /// one lays the plants down all the way and lands nowhere, and a fall onto one lands once.
    #[test]
    fn a_run_up_or_down_a_steep_slope_is_not_a_jump_or_a_fall() {
        let on = |x: f32, foot: f32| body(x, foot + 0.3, 0.0).with_footing(Footing::On(foot));
        let write = |frames: &mut TrailFrames, step: u32, at: CharacterBody| {
            let eye = Vec3::new(0.0, 2.0, -4.0);
            let made = frames.frame(&DESKTOP, f64::from(step) / 60.0, eye, &[at], &WindField::CALM).uniforms;
            (made.counts[1] == 1).then_some(made.bodies[0].base[3])
        };
        // 6 m/s across the ground, up and down 30 and 45 degrees: 3.5 and 6 m/s of climb.
        for rise in [0.58, -0.58, 1.0, -1.0] {
            let mut frames = TrailFrames::default();
            for step in 0..20 {
                let x = 0.1 * step as f32;
                assert_eq!(write(&mut frames, step, on(x, rise * x)), Some(0.3), "{rise}, step {step}");
            }
        }
        // Falling at 9 m/s, drawn a little over the ground on the first frame it stands there, then down the slope.
        let mut frames = TrailFrames::default();
        for (step, y) in [0.45, 0.3, 0.15].into_iter().enumerate() {
            let fall = body(0.0, y + 0.3, 0.0).with_footing(Footing::Air);
            assert_eq!(write(&mut frames, step as u32, fall), None, "step {step}");
        }
        let landing = write(&mut frames, 3, body(0.0, 0.35, 0.0).with_footing(Footing::On(0.0)));
        assert_eq!(landing, Some(0.3 * LANDING_SPREAD));
        for step in 4..12 {
            let x = 0.1 * (step - 3) as f32;
            assert_eq!(write(&mut frames, step, on(x, -x)), Some(0.3), "step {step}");
        }
    }

    /// A held frame makes none, so its loss leaves the frame before it, known to have run, as what the next carries
    /// on from.
    #[test]
    fn a_held_frame_lost_keeps_the_frame_before_it() {
        let run = |held: u32| {
            let mut frames = TrailFrames::default();
            let frame = |frames: &mut TrailFrames, step: u32| {
                let x = 0.5 * step as f32;
                let (time, eye) = (f64::from(step) / 30.0, Vec3::new(x, 1.6, -3.0));
                frames.frame(&DESKTOP, time, eye, &[body(x, 0.0, 0.0)], &WindField::CALM)
            };
            for step in 0..2 {
                frame(&mut frames, step);
                frames.frame_ran();
            }
            for _ in 0..held {
                frames.frame_lost();
            }
            frame(&mut frames, 2)
        };
        assert_eq!(run(0).then, Some(1.0 / 30.0));
        assert_eq!(run(2), run(0));
    }

    #[test]
    fn a_lost_frame_leaves_no_trace_and_the_next_carries_on_from_the_last_that_ran() {
        // A walker crossing the square while the eye follows: frame 3 is made and lost. Every frame after it
        // writes what a run that never made it writes, its origin, relax, speeds and sweep from frame 2's.
        let walker = |step: u32| body(0.05 * step as f32, 0.0, 0.0);
        let eye = |step: u32| Vec3::new(0.05 * step as f32, 1.6, -3.0);
        let run = |lose: Option<u32>| {
            let mut frames = TrailFrames::default();
            let mut out = Vec::new();
            for step in 0..8u32 {
                let made = frames.frame(
                    &DESKTOP,
                    f64::from(step) / 30.0,
                    eye(step),
                    &[walker(step)],
                    &WindField::CALM,
                );
                if Some(step) == lose {
                    frames.frame_lost();
                } else {
                    out.push((step, made));
                }
            }
            out
        };
        let (lost, whole) = (run(Some(3)), run(None));
        let never: Vec<_> = {
            let mut frames = TrailFrames::default();
            (0..8u32)
                .filter(|&step| step != 3)
                .map(|step| {
                    (
                        step,
                        frames.frame(
                            &DESKTOP,
                            f64::from(step) / 30.0,
                            eye(step),
                            &[walker(step)],
                            &WindField::CALM,
                        ),
                    )
                })
                .collect()
        };
        assert_eq!(lost, never);
        assert_ne!(lost, whole.iter().filter(|(step, _)| *step != 3).copied().collect::<Vec<_>>());
        let after = lost.iter().find(|(step, _)| *step == 4).expect("frame 4").1.uniforms;
        assert_eq!(after.origin[2..], whole[2].1.uniforms.origin[..2], "from frame 2's origin");
        assert!((after.grid[1] - 2.0 / 30.0).abs() < 1e-6, "swept over two frames' step: {:?}", after.grid);
        assert!((after.bodies[0].motion[0] - 1.5).abs() < 1e-3, "{:?}", after.bodies[0]);
        // A lost first frame leaves the next the first: every texel starts at rest.
        let mut frames = TrailFrames::default();
        frames.frame(&DESKTOP, 1.0, Vec3::ZERO, &[], &WindField::CALM);
        frames.frame_lost();
        let next = frames.frame(&DESKTOP, 1.1, Vec3::ZERO, &[], &WindField::CALM);
        assert_eq!((next.uniforms.counts[3], next.brought_in), (1, 256 * 256));
    }

    #[test]
    fn a_frame_after_the_first_allocates_nothing() {
        // The bodies' lists are scratch, kept and swapped: their allocations stay where they were.
        let mut frames = TrailFrames::default();
        let bodies: Vec<CharacterBody> = (0..5).map(|i| body(i as f32, 0.0, 0.0)).collect();
        frames.frame(&DESKTOP, 0.0, Vec3::ZERO, &bodies, &WindField::CALM);
        frames.frame(&DESKTOP, 1.0 / 60.0, Vec3::ZERO, &bodies, &WindField::CALM);
        let held = |frames: &TrailFrames| {
            let mut pointers = [
                frames.distinct.as_ptr() as usize,
                frames.ran.seen.as_ptr() as usize,
                frames.made.seen.as_ptr() as usize,
            ];
            pointers[1..].sort_unstable();
            pointers
        };
        let before = held(&frames);
        for step in 2..20u32 {
            frames.frame(&DESKTOP, f64::from(step) / 60.0, Vec3::ZERO, &bodies, &WindField::CALM);
        }
        assert_eq!(held(&frames), before);
    }

    #[test]
    fn mobile_low_keeps_its_nearest_bodies_and_no_blast() {
        let phone = GrassTrailSettings { texels: 0, extent: 32, near_bodies: 4 };
        let mut wind = WindField::CALM;
        wind.push(WindVolume::burst(Vec3::ZERO, 4.0, 6.0));
        let bodies: Vec<CharacterBody> = (0..7).map(|i| body(i as f32 * 2.0, 0.0, 0.0)).collect();
        let uniforms =
            TrailFrames::default().frame(&phone, 1.0, Vec3::new(13.0, 1.0, 0.0), &bodies, &wind).uniforms;
        assert_eq!(&uniforms.counts[1..3], &[4, 0]);
        let kept: Vec<f32> = uniforms.bodies[..4].iter().map(|b| b.base[0]).collect();
        assert_eq!(kept, [12.0, 10.0, 8.0, 6.0], "nearest the eye first");
        assert_eq!(phone.read(), TrailRead::Bodies);
        assert_eq!(GrassTrailSettings::OFF.read(), TrailRead::Off);
        assert_eq!(DESKTOP.read(), TrailRead::Buffer);
    }

    #[test]
    fn settings_validate_and_size_the_buffer() {
        assert!(DESKTOP.validate().is_ok());
        assert_eq!(DESKTOP.bytes(), 512 * 1024, "two RGBA8 targets of 256²");
        assert_eq!(DESKTOP.texel_metres(), 0.125);
        let bad = GrassTrailSettings { texels: 300, ..DESKTOP };
        assert_eq!(
            bad.validate(),
            Err(("grass_trail.texels", "must be 0 or a power of two from 16 to 1024"))
        );
        let small = GrassTrailSettings { extent: 16, ..DESKTOP };
        assert!(small.validate().is_err());
        let many = GrassTrailSettings { near_bodies: 9, ..GrassTrailSettings::OFF };
        assert!(many.validate().is_err());
        assert_eq!(GrassTrailSettings::OFF.bytes(), 0);
    }

    /// `grass_trail.wgsl`'s `smoothstep` and `trail_direction`, for the twins below.
    fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
        let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    fn direction(v: Vec2) -> Vec2 {
        let length_squared = v.dot(v);
        if length_squared > 1e-12 { v / length_squared.max(1e-12).sqrt() } else { Vec2::ZERO }
    }

    /// `trail_body` on the CPU: what `body` writes at `p`, its footprint swept over `step` seconds.
    fn body_push(body: &TrailBody, step: f32, p: Vec2) -> glam::Vec4 {
        let swept = Vec2::new(body.motion[0], body.motion[1]) * step;
        let was = Vec2::new(body.base[0], body.base[2]) - swept;
        let along = ((p - was).dot(swept) / swept.dot(swept).max(1e-12)).clamp(0.0, 1.0);
        let away = p - (was + swept * along);
        let (distance, radius, push) = (away.length(), body.base[3], body.motion[2]);
        let near = 1.0 - smoothstep(0.5 * radius, radius + TRAIL_REACH, distance);
        let under = 1.0 - smoothstep(0.6 * radius, 1.1 * radius, distance);
        let way = Vec2::new(body.motion[0], body.motion[1]);
        let way = way / way.length().max(1.0);
        let lean = direction(away) + way * 0.5;
        let bend = lean / lean.length().max(1.0) * (near * push);
        glam::Vec4::new(bend.x, bend.y, under * push, under * body.motion[3])
    }

    /// `trail_moved` on the CPU.
    fn moved(world: Vec3, root: Vec3, weight: f32, push: glam::Vec4) -> Vec3 {
        if push == glam::Vec4::ZERO {
            return world;
        }
        let height = (world.y - root.y).max(0.0);
        let share = weight * (1.0 - smoothstep(TRAIL_HEIGHT[0], TRAIL_HEIGHT[1], height));
        let bend = Vec2::new(push.x, push.y) * share;
        let down = push.z.max(push.w) * share;
        let lowered = height * (1.0 - TRAIL_LIE * down);
        let sideways = bend * (height * TRAIL_LEAN) + direction(bend) * (height - lowered);
        let across = sideways.dot(sideways);
        let droop = (across / (2.0 * height.max(0.1))).min(across.sqrt());
        let y = (world.y + (lowered - height) - droop).max(world.y.min(root.y));
        Vec3::new(world.x + sideways.x, y, world.z + sideways.y)
    }

    /// M6 W28e: the trail moves a vertex across the ground no farther than [`trail_shift`] of its height over its
    /// root, never up and never below the lower of it and its root, over random pushes as the buffer and the bodies
    /// give them; and a vertex's height times its share of a push never passes [`TRAIL_PEAK`]. M6 S1g: nor moves it
    /// farther at all than [`trail_travel`] of its height, which a cull sphere grows by.
    #[test]
    fn the_trail_moves_a_vertex_within_its_shift() {
        let peak = (0..=6000).map(|step| step as f32 * 0.001).map(|h| h * (1.0 - smoothstep(1.2, 2.2, h)));
        let peak = peak.fold(0.0, f32::max);
        assert!(peak <= TRAIL_PEAK && peak > TRAIL_PEAK - 0.002, "{peak}");
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut unit = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let (mut moved_some, mut farthest) = (0, 0.0f32);
        for _ in 0..200_000 {
            let root = Vec3::new(unit() * 40.0 - 20.0, unit() * 4.0 - 2.0, unit() * 40.0 - 20.0);
            let height = unit() * 6.0 - 1.0;
            let world = root + Vec3::new(unit() * 2.0 - 1.0, height, unit() * 2.0 - 1.0);
            // A texel's units at either end of their range, or anywhere in it.
            let unit_of = |u: f32| {
                if u < 0.1 {
                    0.0
                } else if u > 0.9 {
                    255.0
                } else {
                    (u * 255.0).round()
                }
            };
            let (bx, bz, flat, cut) = (unit_of(unit()), unit_of(unit()), unit_of(unit()), unit_of(unit()));
            let rest = f32::from(REST_BEND);
            let push = glam::Vec4::new(
                (bx - rest) / TRAIL_BEND_UNITS,
                (bz - rest) / TRAIL_BEND_UNITS,
                flat / 255.0,
                cut / 255.0,
            );
            let weight = if unit() < 0.2 { 1.0 } else { unit() };
            let to = moved(world, root, weight, push);
            let across = Vec2::new(to.x - world.x, to.z - world.z).length();
            let bound = trail_shift(height.max(0.0)) * 1.0001 + 1e-5;
            assert!(across <= bound, "{across} past {bound}: {world} over {root}, {push}, {weight}");
            assert!(to.y <= world.y && to.y >= world.y.min(root.y), "{to} from {world} over {root}");
            let (moved_by, travel) = ((to - world).length(), trail_travel(height.max(0.0)) * 1.0001 + 1e-5);
            assert!(moved_by <= travel, "{moved_by} past {travel}: {world} over {root}, {push}, {weight}");
            farthest = farthest.max(moved_by / travel);
            moved_some += usize::from(across > 0.1);
        }
        assert!(moved_some > 10_000, "{moved_some}");
        // Not so loose a bound that it grows spheres for nothing: some vertex moves most of it.
        assert!(farthest > 0.6, "{farthest}");
    }

    /// `trail_blast` on the CPU.
    fn blast_push(blast: &[f32; 4], p: Vec2) -> glam::Vec4 {
        let away = p - Vec2::new(blast[0], blast[1]);
        let ring = blast[3] * (1.0 - smoothstep(0.6 * blast[2], blast[2], away.length()));
        let bend = direction(away) * ring;
        glam::Vec4::new(bend.x, bend.y, ring, 0.0)
    }

    /// `trail_written` on the CPU: the harder of every push the frame writes at `p`.
    fn written(uniforms: &TrailUniforms, p: Vec2) -> glam::Vec4 {
        let bodies = uniforms.bodies.iter().take(uniforms.counts[1] as usize);
        let pushes = bodies.map(|body| body_push(body, uniforms.grid[1], p)).chain(
            uniforms.blasts.iter().take(uniforms.counts[2] as usize).map(|blast| blast_push(blast, p)),
        );
        pushes.fold(glam::Vec4::ZERO, |a, b| {
            let bend = if b.truncate().truncate().length_squared() > a.truncate().truncate().length_squared()
            {
                b
            } else {
                a
            };
            glam::Vec4::new(bend.x, bend.y, a.z.max(b.z), a.w.max(b.w))
        })
    }

    /// The trail's buffer on the CPU (M6 W28e): `fs_grass_trail` twinned texel for texel, whole units and all, run
    /// on the frames that run; each one holds that every root whose cell's texel holds a bend lies in the frame's
    /// area ([`TrailFrames::area`]), and every root whose texel holds any push (a bend, a flatten or a cut) in the
    /// ground where it moves a plant (M6 S1g, [`TrailFrames::stirred`]), the cell's corners and middle.
    struct Twin {
        settings: GrassTrailSettings,
        frames: TrailFrames,
        units: Vec<[i32; 4]>,
        area: TrailArea,
        stirred: TrailArea,
    }

    impl Twin {
        /// 64 texels over 32 m: half a metre a texel.
        fn new() -> Self {
            let settings = GrassTrailSettings { texels: 64, extent: 32, near_bodies: 0 };
            let rest = [i32::from(REST_BEND), i32::from(REST_BEND), 0, 0];
            Self {
                settings,
                frames: TrailFrames::default(),
                units: vec![rest; 64 * 64],
                area: TrailArea::NONE,
                stirred: TrailArea::NONE,
            }
        }

        /// A frame at presentation time `time` with the eye at `eye`, prepared and run (`runs`) or lost: how many
        /// texels hold a bend after it.
        fn frame(
            &mut self,
            time: f64,
            eye: Vec3,
            bodies: &[CharacterBody],
            wind: &WindField,
            runs: bool,
        ) -> usize {
            let frame = self.frames.frame(&self.settings, time, eye, bodies, wind);
            self.frames.area(&mut self.area);
            self.frames.stirred(&mut self.stirred);
            if !runs {
                self.frames.frame_lost();
                return self.units.iter().filter(|units| units[..2] != [128, 128]).count();
            }
            let uniforms = frame.uniforms;
            let n = uniforms.counts[0];
            let (now, then) =
                ([uniforms.origin[0], uniforms.origin[1]], [uniforms.origin[2], uniforms.origin[3]]);
            let (size, relax) = (uniforms.grid[0], uniforms.relax.map(|units| units as i32));
            let rest = i32::from(REST_BEND);
            let mut bent = 0;
            for (index, held) in self.units.iter_mut().enumerate() {
                let texel = [index as u32 % n, index as u32 / n];
                let mut units = *held;
                if uniforms.counts[3] != 0 || brought_in(texel, then, now, n) {
                    units = [rest, rest, 0, 0];
                }
                for unit in &mut units[..2] {
                    let bend = *unit - rest;
                    *unit = rest + bend.signum() * (bend.abs() - relax[0]).max(0);
                }
                units[2] = (units[2] - relax[1]).max(0);
                units[3] = (units[3] - relax[2]).max(0);
                let cell = cell_of(texel, now, n);
                let middle = (Vec2::new(cell[0] as f32, cell[1] as f32) + 0.5) * size;
                let push = written(&uniforms, middle);
                let pushed = [
                    (push.x * TRAIL_BEND_UNITS + f32::from(REST_BEND)).round_ties_even() as i32,
                    (push.y * TRAIL_BEND_UNITS + f32::from(REST_BEND)).round_ties_even() as i32,
                    (push.z * 255.0).round_ties_even() as i32,
                    (push.w * 255.0).round_ties_even() as i32,
                ];
                let length = |units: [i32; 4]| (units[0] - rest).pow(2) + (units[1] - rest).pow(2);
                if length(pushed) > length(units) {
                    (units[0], units[1]) = (pushed[0], pushed[1]);
                }
                (units[2], units[3]) = (units[2].max(pushed[2]), units[3].max(pushed[3]));
                *held = units.map(|unit| unit.clamp(0, 255));
                let (low, high) = (middle - 0.499 * size, middle + 0.499 * size);
                let corners = [low, high, Vec2::new(low.x, high.y), Vec2::new(high.x, low.y), middle];
                if *held != [rest, rest, 0, 0] {
                    for at in corners {
                        assert!(
                            self.stirred.meets(at, at),
                            "{texel:?}'s cell {cell:?} pushed ({held:?}) at {at} outside the stirred ground"
                        );
                    }
                }
                if held[..2] != [rest, rest] {
                    bent += 1;
                    for at in corners {
                        assert!(
                            self.area.meets(at, at),
                            "{texel:?}'s cell {cell:?} bent at {at} outside the area"
                        );
                    }
                }
            }
            bent
        }

        /// Whether the frame's area holds ground point `at`.
        fn holds(&self, at: Vec2) -> bool {
            self.area.meets(at, at)
        }

        /// Whether the ground where the frame moves a plant holds `at` (M6 S1g).
        fn stirs(&self, at: Vec2) -> bool {
            self.stirred.meets(at, at)
        }

        /// How many texels hold any push.
        fn pushed(&self) -> usize {
            let rest = i32::from(REST_BEND);
            self.units.iter().filter(|units| **units != [rest, rest, 0, 0]).count()
        }
    }

    fn walker(x: f32, z: f32) -> CharacterBody {
        body(x, 0.0, z)
    }

    /// M6 W28e: Mobile-Low's nearest bodies push only inside the frame's area, their footprints swept over the frame
    /// out to where they bend nothing, and nowhere a body 2 m off.
    #[test]
    fn the_nearest_bodies_push_only_inside_the_area() {
        let phone = GrassTrailSettings { texels: 0, extent: 32, near_bodies: 8 };
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut unit = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let (mut pushed, mut checked) = (0, 0);
        let mut area = TrailArea::NONE;
        for _ in 0..500 {
            let mut frames = TrailFrames::default();
            let count = 1 + (unit() * 8.0) as usize % 8;
            let start: Vec<CharacterBody> = (0..count)
                .map(|_| {
                    let at = Vec3::new(unit() * 20.0 - 10.0, 0.0, unit() * 20.0 - 10.0);
                    CharacterBody::capsule(at, at + Vec3::Y * 1.4, 0.05 + unit() * 2.0)
                })
                .collect();
            let step = 0.01 + unit() * 0.1;
            let moved: Vec<CharacterBody> = start
                .iter()
                .map(|body| {
                    let way = Vec3::new(unit() - 0.5, 0.0, unit() - 0.5) * 2.0;
                    CharacterBody::capsule(body.base + way, body.top + way, body.radius)
                })
                .collect();
            frames.frame(&phone, 1.0, Vec3::ZERO, &start, &WindField::CALM);
            let uniforms =
                frames.frame(&phone, 1.0 + f64::from(step), Vec3::ZERO, &moved, &WindField::CALM).uniforms;
            frames.area(&mut area);
            for _ in 0..200 {
                let p = Vec2::new(unit() * 30.0 - 15.0, unit() * 30.0 - 15.0);
                if written(&uniforms, p).truncate().truncate() != Vec2::ZERO {
                    pushed += 1;
                    assert!(area.meets(p, p), "{p} pushed outside {area:?}");
                }
                checked += 1;
            }
        }
        assert!(pushed > 5_000 && pushed < checked, "{pushed} of {checked}");
        let mut frames = TrailFrames::default();
        frames.frame(&phone, 1.0, Vec3::ZERO, &[walker(0.0, 0.0)], &WindField::CALM);
        frames.area(&mut area);
        assert!(area.meets(Vec2::new(0.85, 0.0), Vec2::new(0.85, 0.0)), "within its radius and reach");
        assert!(!area.meets(Vec2::new(2.0, 0.0), Vec2::new(2.0, 0.0)), "2 m off");
        // A body whose place isn't finite is left out; a rectangle that isn't, is met.
        let lost = CharacterBody::capsule(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::Y, 0.3);
        frames.frame(&phone, 2.0, Vec3::ZERO, &[lost], &WindField::CALM);
        frames.area(&mut area);
        assert!(!area.meets(Vec2::splat(-1e4), Vec2::splat(1e4)), "nowhere");
        assert!(area.meets(Vec2::splat(f32::NAN), Vec2::ZERO), "a box not finite: met");
    }

    /// M6 W28e, the buffer's scroll: a walker crossing the square with the eye after it bends the ground behind it,
    /// which the area holds while its bend relaxes back, clipped to the square as it scrolls, and lets go a second
    /// and a span after: its lane two seconds back, and ground the square left, are outside it. Another body
    /// standing still keeps its footprint in it all along, and a run of frames keeps a few rectangles a span.
    #[test]
    fn the_bent_ground_follows_the_walker_as_the_square_scrolls() {
        let mut twin = Twin::new();
        let (mut most_bent, mut most_rects) = (0, 0);
        for step in 0..=240u32 {
            let (time, x) = (5.0 + f64::from(step) / 60.0, -12.0 + 0.05 * step as f32);
            let bodies = [walker(x, 0.0), walker(x + 6.0, 3.0)];
            let bent = twin.frame(time, Vec3::new(x, 1.6, -3.0), &bodies, &WindField::CALM, true);
            (most_bent, most_rects) = (most_bent.max(bent), most_rects.max(twin.area.rects.len()));
        }
        assert!(most_bent > 20, "{most_bent} texels bent");
        assert!(most_rects <= 2 * (BENT_SPANS as usize + 2), "{most_rects} rectangles");
        // At x = 0 now (12 m walked over 4 s at 3 m/s): the lane 6 m back, 2 s ago, has relaxed.
        assert!(
            twin.holds(Vec2::new(-0.5, 0.0)) && twin.holds(Vec2::new(-2.0, 0.0)),
            "the last second's lane"
        );
        assert!(!twin.holds(Vec2::new(-6.0, 0.0)), "two seconds back");
        assert!(!twin.holds(Vec2::new(0.0, 6.0)) && !twin.holds(Vec2::new(-30.0, 0.0)), "where nothing bent");
    }

    /// M6 S1g: the ground where the trail moves a plant at all holds what a body left until each channel is back at
    /// rest, not the bend alone. A walker's path is let go of by the bent area a second after it passed, and by the
    /// stirred ground once its flatten has stood back up, half a second later; a dash's lane, cut, is held until the
    /// cut regrows, twenty seconds on. On Mobile-Low, with no buffer, it is the frame's footprints alone, as the bent
    /// area is. (The twin holds every pushed texel's cell inside it, every frame.)
    #[test]
    fn the_stirred_ground_holds_the_flatten_and_the_cut_till_they_rest() {
        let eye = Vec3::new(0.0, 1.6, -3.0);
        let path = Vec2::ZERO;
        // A walker at 3 m/s from x = -6, over x = 0 at 12 s, on to x = 6 and standing there.
        let mut twin = Twin::new();
        let walk = |twin: &mut Twin, step: u32| {
            let time = 10.0 + f64::from(step) / 60.0;
            let x = (-6.0 + 0.05 * step as f32).min(6.0);
            twin.frame(time, eye, &[walker(x, 0.0)], &WindField::CALM, true);
        };
        for step in 0..=120 {
            walk(&mut twin, step);
        }
        assert!(twin.holds(path) && twin.stirs(path), "under the walker");
        // Its last push reaches x = 0 within half a second and a span: bent until a second after that, stirred until
        // its flatten has stood back up (1.5 s).
        for step in 121..=225 {
            walk(&mut twin, step);
        }
        assert!(!twin.holds(path) && twin.stirs(path), "at 13.75 s: no bend, the flatten standing back up");
        for step in 226..=255 {
            walk(&mut twin, step);
        }
        assert!(!twin.stirs(path), "at 14.25 s: at rest");
        assert!(twin.stirs(Vec2::new(6.0, 0.0)), "where it stands");

        // A dash at 10 m/s from x = -6 cuts a lane, then stands at x = 6.
        let mut twin = Twin::new();
        let lane = Vec2::new(0.0, 4.0);
        let dash = |twin: &mut Twin, time: f64, x: f32| {
            twin.frame(time, eye, &[walker(x.min(6.0), 4.0)], &WindField::CALM, true);
        };
        for step in 0..=72 {
            dash(&mut twin, 20.0 + f64::from(step) / 60.0, -6.0 + 10.0 * step as f32 / 60.0);
        }
        let units = |twin: &Twin| {
            twin.units
                [texel_of([0, 8], origin(eye, &twin.settings), 64).map_or(0, |[x, z]| (z * 64 + x) as usize)]
        };
        assert!(units(&twin)[3] > 0, "the lane is cut: {:?}", units(&twin));
        for tenth in 1..=50 {
            dash(&mut twin, 21.2 + f64::from(tenth) / 10.0, 6.0);
        }
        assert!(!twin.holds(lane) && twin.stirs(lane), "five seconds on: no bend, the cut regrowing");
        assert!(units(&twin)[3] > 0, "still cut: {:?}", units(&twin));
        for tenth in 51..=200 {
            dash(&mut twin, 21.2 + f64::from(tenth) / 10.0, 6.0);
        }
        assert_eq!(units(&twin), [128, 128, 0, 0], "regrown");
        assert!(!twin.stirs(lane), "twenty seconds on: at rest");
        assert!(twin.pushed() > 0 && twin.stirs(Vec2::new(6.0, 4.0)), "where it stands");

        // Mobile-Low: the frame's footprints alone, whatever the frames before wrote.
        let phone = GrassTrailSettings { texels: 0, extent: 32, near_bodies: 4 };
        let (mut frames, mut area, mut stirred) = (TrailFrames::default(), TrailArea::NONE, TrailArea::NONE);
        frames.frame(&phone, 1.0, eye, &[walker(0.0, 0.0)], &WindField::CALM);
        frames.stirred(&mut stirred);
        assert!(stirred.meets(path, path));
        frames.frame(&phone, 1.0 + 1.0 / 60.0, eye, &[walker(5.0, 0.0)], &WindField::CALM);
        frames.area(&mut area);
        frames.stirred(&mut stirred);
        assert_eq!(stirred, area);
        assert!(!stirred.meets(path, path) && stirred.meets(Vec2::new(5.0, 0.0), Vec2::new(5.0, 0.0)));
    }

    /// M6 W28e, a teleport: an eye that jumps past the square starts every texel at rest, and the area lets go of
    /// everything behind it; a body that jumps within the square leaves its old footprint bent, which the area
    /// holds until it relaxes.
    #[test]
    fn a_teleport_drops_what_the_square_leaves_and_keeps_what_it_holds() {
        let mut twin = Twin::new();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        for step in 0..30u32 {
            twin.frame(f64::from(step) / 60.0, eye, &[walker(0.0, 0.0)], &WindField::CALM, true);
        }
        // The body jumps 6 m within the square: both footprints bent.
        twin.frame(0.5, eye, &[walker(6.0, 0.0)], &WindField::CALM, true);
        assert!(twin.holds(Vec2::ZERO) && twin.holds(Vec2::new(6.0, 0.0)));
        for step in 31..100u32 {
            twin.frame(f64::from(step) / 60.0, eye, &[walker(6.0, 0.0)], &WindField::CALM, true);
        }
        assert!(!twin.holds(Vec2::ZERO) && twin.holds(Vec2::new(6.0, 0.0)), "the old footprint relaxed");
        // The eye and the body jump 100 m: the old square's ground is outside.
        let far = Vec3::new(100.0, 1.6, -3.0);
        twin.frame(100.0 / 60.0, far, &[walker(100.0, 0.0)], &WindField::CALM, true);
        assert!(!twin.holds(Vec2::new(6.0, 0.0)) && twin.holds(Vec2::new(100.0, 0.0)), "{:?}", twin.area);
        // Back within a second: the texels it left started at rest, and stay so.
        twin.frame(101.0 / 60.0, eye, &[walker(-4.0, 0.0)], &WindField::CALM, true);
        assert!(!twin.holds(Vec2::new(6.0, 0.0)) && twin.holds(Vec2::new(-4.0, 0.0)));
    }

    /// M6 W28e, a blast: its ring bends the ground about it while it blows, which the area holds until the bend
    /// relaxes back, and not after.
    #[test]
    fn a_blasts_ring_is_bent_ground_until_it_relaxes() {
        let mut twin = Twin::new();
        let mut wind = WindField::CALM;
        wind.push(WindVolume::burst(Vec3::new(5.0, 0.0, 2.0), 4.0, 10.0));
        let eye = Vec3::new(0.0, 1.6, -3.0);
        for step in 0..12u32 {
            twin.frame(f64::from(step) / 60.0, eye, &[], &wind, true);
        }
        assert!(twin.holds(Vec2::new(8.5, 2.0)) && twin.holds(Vec2::new(5.0, -1.5)), "its ring");
        let mut bent = 0;
        for step in 12..90u32 {
            bent = twin.frame(f64::from(step) / 60.0, eye, &[], &WindField::CALM, true);
        }
        assert_eq!(bent, 0);
        assert!(!twin.holds(Vec2::new(8.5, 2.0)), "relaxed");
    }

    /// M6 W28e, the clock: a paused clock relaxes nothing, so the area keeps the ground bent however many frames
    /// pass; running again, it lets go a second after; a clock running back starts the buffer over with only that
    /// frame's writes; a jump ahead relaxes everything before it; and a lost frame's square never moved the buffer,
    /// so its eye's jump away and back drops nothing.
    #[test]
    fn the_presentation_clock_and_lost_frames_keep_the_area_a_bound() {
        let mut twin = Twin::new();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        let lane = |twin: &mut Twin, from: f64, steps: u32| {
            for step in 0..steps {
                let x = -6.0 + 0.05 * step as f32;
                twin.frame(from + f64::from(step) / 60.0, eye, &[walker(x, 0.0)], &WindField::CALM, true);
            }
        };
        lane(&mut twin, 10.0, 60);
        // Paused at 11 s for 600 frames, the walker standing at 0: nothing relaxes.
        for _ in 0..600 {
            twin.frame(11.0, eye, &[walker(-3.0, 0.0)], &WindField::CALM, true);
        }
        assert!(twin.holds(Vec2::new(-5.5, 0.0)), "the lane's start, kept while paused");
        // Running again: a second and a frame later it has relaxed.
        for step in 1..=62u32 {
            twin.frame(11.0 + f64::from(step) / 60.0, eye, &[walker(-3.0, 0.0)], &WindField::CALM, true);
        }
        assert!(!twin.holds(Vec2::new(-5.5, 0.0)) && twin.holds(Vec2::new(-3.0, 0.0)));
        // A clock running back: the buffer starts over, the frame's footprint alone.
        twin.frame(3.0, eye, &[walker(4.0, 0.0)], &WindField::CALM, true);
        assert!(!twin.holds(Vec2::new(-3.0, 0.0)) && twin.holds(Vec2::new(4.0, 0.0)));
        // A jump ahead: everything before it relaxed.
        lane(&mut twin, 3.1, 30);
        twin.frame(9.0, eye, &[walker(5.0, 0.0)], &WindField::CALM, true);
        assert!(!twin.holds(Vec2::new(-5.5, 0.0)) && twin.holds(Vec2::new(5.0, 0.0)));
        // A lost frame whose eye jumped 100 m, then back: the buffer never moved, and its lane is still bent.
        lane(&mut twin, 20.0, 30);
        let away = Vec3::new(100.0, 1.6, -3.0);
        twin.frame(20.5, away, &[walker(100.0, 0.0)], &WindField::CALM, false);
        let bent = twin.frame(20.5 + 1.0 / 60.0, eye, &[walker(-4.5, 0.0)], &WindField::CALM, true);
        assert!(bent > 0 && twin.holds(Vec2::new(-5.5, 0.0)), "the lane, kept across the lost frame");
        assert!(!twin.holds(Vec2::new(100.0, 0.0)), "the lost frame's write never ran");
    }

    /// M6 W28e: random walks, eyes, jumps, blasts, pauses, clocks running back and lost frames, each frame that
    /// runs held by the twin: every bent texel's cell inside the area.
    #[test]
    fn the_area_holds_every_bent_texel_whatever_the_frames() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut unit = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut twin = Twin::new();
        let (mut time, mut eye) = (50.0f64, Vec3::new(0.0, 1.6, 0.0));
        let mut bodies: Vec<CharacterBody> = (0..4).map(|i| walker(i as f32 * 3.0, 1.0)).collect();
        let mut most = 0;
        for _ in 0..300 {
            let roll = unit();
            time += if roll < 0.05 {
                0.0
            } else if roll < 0.07 {
                -1.0
            } else if roll < 0.09 {
                1.5
            } else {
                f64::from(unit()) * 0.05
            };
            eye += Vec3::new(unit() - 0.5, 0.0, unit() - 0.5) * if unit() < 0.03 { 80.0 } else { 0.6 };
            for body in &mut bodies {
                let way = Vec3::new(unit() - 0.5, 0.0, unit() - 0.5) * if unit() < 0.05 { 12.0 } else { 0.5 };
                *body = CharacterBody::capsule(body.base + way, body.top + way, 0.2 + unit() * 0.8);
            }
            let mut wind = WindField::CALM;
            if unit() < 0.2 {
                let at = eye + Vec3::new(unit() - 0.5, 0.0, unit() - 0.5) * 30.0;
                wind.push(WindVolume::burst(at, 1.0 + unit() * 5.0, unit() * 12.0));
            }
            let near: Vec<CharacterBody> = bodies
                .iter()
                .map(|body| CharacterBody::capsule(body.base + eye, body.top + eye, body.radius))
                .collect();
            most = most.max(twin.frame(time, eye, &near, &wind, unit() > 0.1));
        }
        assert!(most > 100, "{most}");
    }
}
