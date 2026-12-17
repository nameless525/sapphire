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
//! One pass, `grass trail`, before the shadows: the last frame's buffer is copied aside, then one full-screen
//! draw over the buffer (the **refill**) reads it, starts each texel the camera's move brought in at rest (its
//! cell under this frame's origin isn't the cell it held: [`brought_in`]), relaxes the rest, and writes the
//! frame's pushes over it: each body's and each blast's ([`TrailUniforms`]), kept where they push harder than
//! what's there (the stronger bend, the higher flatten and cut). So there is one buffer, one origin and one
//! refill, which V8a's press channel joins ("For V8a" below).
//!
//! - **Bodies:** each character's capsule ([`CharacterBody`]) near the ground, nearest the camera first, at most
//!   [`MAX_TRAIL_BODIES`]: its footprint, swept from last frame's place to this one's (so a dash's lane is whole at
//!   any frame rate), flattens the plants under it and bends those about it away from it and along its way. Its
//!   speed is read from last frame's place, so the stage adds nothing for it: a body in the
//!   air (rising or falling past [`AIRBORNE_SPEED`]) writes nothing, a dash (past [`DASH_SPEED`] across the
//!   ground) cuts a lane, and a body that was falling past [`LANDING_SPEED`] and isn't any more has just landed,
//!   and cuts a patch [`LANDING_SPREAD`] times its radius.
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
//! A channel of this buffer (M6 V8a, the [`snow_press`](crate::snow_press) module): an `R16Unorm` square over the
//! same extent about the same eye, made where a load declares a cover (512² on the desktops, 256² on Mobile-High,
//! none on Mobile-Low), addressed by this module's [`origin`], [`cell_of`] and [`brought_in`] at its own texels,
//! and written from the same frame's bodies, as [`TrailFrames`] reads them. Its refill is a second draw in this
//! pass, after the trail's, with its own fill (snowfall fills it back); its bindings follow the trail's in the
//! field's group 2 (the press at 9, its uniforms at 10).
//!
//! # Counters (R9)
//!
//! [`GrassTrailStats`] in `RenderStats::grass_trail`: the bodies and blasts written this frame, the refills
//! drawn, the texels the camera's move brought in, and the buffer's bytes (the memory ledger's `grass trail`).

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};
use sapphire_look::{WindField, WindVolume};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::CharacterBody;
use crate::snow_press::{PressBindings, PressInputs, SnowPress, SnowPressStats};

/// The foliage shader's constant: 0 off, 1 the buffer, 2 the nearest bodies alone ([`TrailRead`]).
pub(crate) const TRAIL_CONSTANT: &str = "FOLIAGE_TRAIL";
/// The trail's pass, before the shadows: its copy and refill.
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
/// Metres a second up or down past which a body is in the air and writes nothing.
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

    /// The buffer's bytes: the trail and last frame's copy.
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
    let half = (settings.texels / 2) as i32;
    [(eye.x / size).floor() as i32 - half, (eye.z / size).floor() as i32 - half]
}

/// The cell texel `texel` of a square of `texels` a side holds with its first cell at `origin`: the one cell
/// congruent to it, modulo the side, within the square (`grass_trail.wgsl`'s `trail_cell`).
pub fn cell_of(texel: [u32; 2], origin: [i32; 2], texels: u32) -> [i32; 2] {
    let n = texels as i32;
    std::array::from_fn(|axis| origin[axis] + (texel[axis] as i32 - origin[axis]).rem_euclid(n))
}

/// The texel holding `cell`, if the square with its first cell at `origin` holds it (`trail_texel`).
pub fn texel_of(cell: [i32; 2], origin: [i32; 2], texels: u32) -> Option<[u32; 2]> {
    let n = texels as i32;
    let inside = (0..2).all(|axis| (origin[axis]..origin[axis] + n).contains(&cell[axis]));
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
    let kept: [i64; 2] = std::array::from_fn(|axis| (n - i64::from(now[axis] - then[axis]).abs()).max(0));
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
    velocity: Vec3,
}

/// What a frame leaves the next: its time, its square's first cell and its bodies.
#[derive(Clone, Debug, Default)]
struct Left {
    time: Option<f64>,
    origin: Option<[i32; 2]>,
    seen: Vec<Seen>,
}

impl Left {
    /// None: the next frame starts the buffer over. Keeps the bodies' allocation.
    fn clear(&mut self) {
        self.time = None;
        self.origin = None;
        self.seen.clear();
    }
}

/// The trail's frames on the CPU: what each writes, from the packet's bodies, wind and clock alone.
///
/// Each frame reads what the last frame that ran left (`ran`), and leaves its own aside (`made`), taken as the
/// one that ran when the next frame is made, unless [`Self::frame_lost`] said it never ran: a frame prepared and
/// dropped (a lost surface, `--draw-every`, a capture streaming textures) leaves no trace, and the next one
/// carries on from the buffer as the last frame that ran left it. Allocation-free once the bodies' lists have
/// grown to the frame's bodies.
#[derive(Clone, Debug, Default)]
pub struct TrailFrames {
    ran: Left,
    made: Left,
    /// Whether `made` is a frame not yet known lost.
    pending: bool,
    /// Scratch: the frame's bodies, each once, nearest the eye first.
    distinct: Vec<CharacterBody>,
}

/// What one frame writes ([`TrailFrames::frame`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailFrame {
    pub uniforms: TrailUniforms,
    /// Texels the move brought in (every texel on a first frame).
    pub brought_in: u32,
    /// The time of the last frame that ran, which this one relaxes from: none on a first frame.
    pub then: Option<f64>,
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
        if std::mem::take(&mut self.pending) {
            std::mem::swap(&mut self.ran, &mut self.made);
        }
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
            uniforms.relax = [
                relax_units(then, time, bend, BEND_SECONDS),
                relax_units(then, time, 255.0, FLATTEN_SECONDS),
                relax_units(then, time, 255.0, CUT_SECONDS),
                0,
            ];
        }
        let buffer = settings.texels > 0;
        let cap =
            if buffer { MAX_TRAIL_BODIES } else { (settings.near_bodies as usize).min(MAX_TRAIL_BODIES) };
        // Each body once, nearest the eye first, ties by place, so the order is the bodies' alone.
        let distinct = &mut self.distinct;
        distinct.clear();
        for body in bodies.into_iter().filter(|body| body.is_valid() && body.radius > 0.0) {
            if !distinct.contains(body) {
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
        made.seen.clear();
        let mut written = 0;
        for body in distinct.iter() {
            let last =
                ran.seen.iter().filter(|last| last.base.distance(body.base) <= SAME_BODY).min_by(|a, b| {
                    a.base.distance_squared(body.base).total_cmp(&b.base.distance_squared(body.base))
                });
            let velocity = match last {
                Some(last) if moving => (body.base - last.base) / step as f32,
                _ => Vec3::ZERO,
            };
            let falling = last.is_some_and(|last| last.velocity.y < -LANDING_SPEED);
            made.seen.push(Seen { base: body.base, velocity });
            if written == cap || velocity.y.abs() > AIRBORNE_SPEED {
                continue;
            }
            let across = Vec2::new(velocity.x, velocity.z);
            let speed = across.length();
            let landed = falling && moving;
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
        let brought_in = if first {
            settings.texels * settings.texels
        } else {
            texels_brought_in(then, now, settings.texels)
        };
        made.time = Some(time);
        made.origin = Some(now);
        self.pending = true;
        TrailFrame { uniforms, brought_in, then: last_time.filter(|_| !first) }
    }

    /// The last frame made never ran: the next carries on from the one before it.
    pub fn frame_lost(&mut self) {
        self.pending = false;
    }

    /// Starts over: the next frame clears the buffer and reads every body as standing.
    pub fn reset(&mut self) {
        self.ran.clear();
        self.made.clear();
        self.pending = false;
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

/// The trail's GPU side: the buffer and last frame's copy, the uniform block, the refill's pipeline and group.
pub(crate) struct GrassTrail {
    settings: GrassTrailSettings,
    frames: TrailFrames,
    uniforms: wgpu::Buffer,
    /// The trail the field reads, and last frame's copy the refill reads and the prepass's velocity reads.
    /// A 1 × 1 stand-in each while there is no buffer, at rest.
    current: wgpu::Texture,
    previous: wgpu::Texture,
    current_view: wgpu::TextureView,
    previous_view: wgpu::TextureView,
    /// Turned when the textures are made again, so the field's group is made again.
    generation: u64,
    refill_layout: wgpu::BindGroupLayout,
    refill_group: wgpu::BindGroup,
    pipeline: Option<wgpu::RenderPipeline>,
    /// This frame's: the uniforms written, and whether the buffer is drawn.
    frame: TrailUniforms,
    draws: bool,
    /// Every read of the buffer loads its texel, inside the square or not, as before M6 W28e
    /// ([`TrailUniforms::grid`]'s third, [`crate::FieldVertex::trail`] off).
    loads_all: bool,
    stats: GrassTrailStats,
    /// Deep snow's press (M6 V8a), drawn in the same pass.
    press: SnowPress,
}

impl std::fmt::Debug for GrassTrail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("GrassTrail").field("stats", &self.stats).finish_non_exhaustive()
    }
}

/// The refill's group 2 (`grass_trail.wgsl`): the uniforms (7) and last frame's copy (8), as the field's group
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
/// trail (6), the uniforms (7), last frame's copy (8); then deep snow's press (M6 V8a,
/// [`snow_press::group_entries`](crate::snow_press::group_entries)): the press (9) and its uniforms (10).
pub(crate) fn group_entries() -> [wgpu::BindGroupLayoutEntry; 5] {
    let vertex = wgpu::ShaderStages::VERTEX;
    let [press, press_uniforms] = crate::snow_press::group_entries();
    [texture_entry(6, vertex), uniform_entry(vertex), texture_entry(8, vertex), press, press_uniforms]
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

/// What the field's group binds of the trail, and of the press after it (M6 V8a).
pub(crate) struct TrailBindings<'a> {
    pub current: &'a wgpu::TextureView,
    pub uniforms: &'a wgpu::Buffer,
    pub previous: &'a wgpu::TextureView,
    pub press: PressBindings<'a>,
    /// Turned when the trail's or the press's textures are made again.
    pub generation: u64,
}

impl TrailBindings<'_> {
    /// Group 2's entries for the trail (6 to 8) and the press (9 and 10).
    pub(crate) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 5] {
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        [
            texture(6, self.current),
            wgpu::BindGroupEntry { binding: 7, resource: self.uniforms.as_entire_binding() },
            texture(8, self.previous),
            texture(9, self.press.current),
            wgpu::BindGroupEntry { binding: 10, resource: self.press.uniforms.as_entire_binding() },
        ]
    }
}

impl GrassTrail {
    /// `press_renders`: whether the device renders deep snow's press's format as a target ([`SnowPress::new`]).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        press_renders: bool,
    ) -> Self {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("grass trail"),
            size: size_of::<TrailUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniforms, 0, bytemuck::bytes_of(&TrailUniforms::default()));
        let (current, previous) = (stand_in(device, queue), stand_in(device, queue));
        let current_view = current.create_view(&wgpu::TextureViewDescriptor::default());
        let previous_view = previous.create_view(&wgpu::TextureViewDescriptor::default());
        let refill_group = refill_group(device, layout, &uniforms, &previous_view);
        Self {
            settings: GrassTrailSettings::OFF,
            frames: TrailFrames::default(),
            uniforms,
            current,
            previous,
            current_view,
            previous_view,
            generation: 0,
            refill_layout: layout.clone(),
            refill_group,
            pipeline: None,
            frame: TrailUniforms::default(),
            draws: false,
            loads_all: false,
            stats: GrassTrailStats::default(),
            press: SnowPress::new(device, queue, press_renders),
        }
    }

    /// What the field's group binds.
    pub(crate) fn bindings(&self) -> TrailBindings<'_> {
        TrailBindings {
            current: &self.current_view,
            uniforms: &self.uniforms,
            previous: &self.previous_view,
            press: self.press.bindings(),
            // Both only turn, so their sum turns whenever either does.
            generation: self.generation + self.press.generation(),
        }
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
    ) {
        self.press.prepare(device, queue, inputs, eye, bodies);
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
    /// draws starts over.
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
    ) {
        profiling::scope!("GrassTrail::prepare");
        let buffer = read == TrailRead::Buffer && self.pipeline.is_some();
        let bodies_only = read == TrailRead::Bodies;
        self.draws = false;
        let Some(eye) = eye.filter(|_| buffer || bodies_only) else {
            self.frames.reset();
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
        let wanted = if buffer { *settings } else { GrassTrailSettings { texels: 0, ..*settings } };
        if wanted != self.settings {
            self.settings = wanted;
            self.frames.reset();
            self.fit(device, queue);
        }
        let frame = self.frames.frame(&self.settings, time, eye, bodies, wind);
        self.frame = self.loading(frame.uniforms);
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.frame));
        self.draws = buffer;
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

    /// The last frame prepared never ran (the renderer's `settle_last_frame`): the next frame
    /// carries on from the buffer as the last one that ran left it.
    pub(crate) fn frame_lost(&mut self) {
        self.frames.frame_lost();
        self.press.frame_lost();
    }

    /// The last frame prepared ran: deep snow's trenches keep what it pressed (M6 V8b).
    pub(crate) fn frame_ran(&mut self) {
        self.press.frame_ran();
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
        let (current, previous) = if texels == 0 {
            (stand_in(device, queue), stand_in(device, queue))
        } else {
            let rest = [REST_BEND, REST_BEND, 0, 0].repeat((texels * texels) as usize);
            let made = |label| {
                let texture = target(device, texels, label);
                write_square(queue, &texture, texels, &rest);
                texture
            };
            (made("grass trail"), made("grass trail previous"))
        };
        self.current_view = current.create_view(&wgpu::TextureViewDescriptor::default());
        self.previous_view = previous.create_view(&wgpu::TextureViewDescriptor::default());
        self.current = current;
        self.previous = previous;
        self.refill_group = refill_group(device, &self.refill_layout, &self.uniforms, &self.previous_view);
        self.generation += 1;
    }

    /// Whether this frame draws the buffer or the press ([`Self::record`]).
    pub(crate) fn draws(&self) -> bool {
        self.draws || self.press.draws()
    }

    /// The frame's pass: the trail's (last frame's buffer copied aside, then the refill over the buffer), then the
    /// press's (M6 V8a). Where both draw, the two are timed as one, the start's timestamp on the first and the
    /// end's on the second.
    pub(crate) fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        labels: bool,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let (trail, press) = match timestamps {
            Some(writes) if self.draws && self.press.draws() => {
                let end =
                    wgpu::RenderPassTimestampWrites { beginning_of_pass_write_index: None, ..writes.clone() };
                (Some(wgpu::RenderPassTimestampWrites { end_of_pass_write_index: None, ..writes }), Some(end))
            }
            Some(writes) if self.draws => (Some(writes), None),
            writes => (None, writes),
        };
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
        let texels = self.settings.texels;
        let size = wgpu::Extent3d { width: texels, height: texels, depth_or_array_layers: 1 };
        encoder.copy_texture_to_texture(self.current.as_image_copy(), self.previous.as_image_copy(), size);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: labels.then_some(PASS),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.current_view,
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
        pass.set_bind_group(2, &self.refill_group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn stats(&self) -> GrassTrailStats {
        self.stats
    }
}

fn refill_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    previous: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("grass trail"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 7, resource: uniforms.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(previous) },
        ],
    })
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
            | wgpu::TextureUsages::COPY_SRC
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
}
