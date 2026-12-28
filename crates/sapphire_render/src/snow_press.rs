//! Deep snow's press (M6 V8a; spec §5.12 "Snow, sand and ice", m6-plan §3 "Snow, sand and ice"): a channel of
//! grass's one interaction buffer ([`grass_trail`](crate::grass_trail)) where characters' bodies press trenches
//! into the snow, which falling snow fills back.
//!
//! # The press
//!
//! A square of [`SnowPressSettings::texels`] a side over the trail's extent ([`GrassTrailSettings::extent`], 32 m),
//! about the same eye and by the same rule: its first texel's cell is the trail's
//! [`origin`](crate::grass_trail::origin) at its own texels, a texel holds the cell [`cell_of`] wraps it to, and the
//! refill starts at rest each texel [`brought_in`](crate::grass_trail::brought_in) says the camera's move brought in.
//! 512 over 32 m on the desktops (6.25 cm a texel), 256 on Mobile-High, none on Mobile-Low (spec §3.4). A texel holds
//! how far bodies have pressed the snow there, in whole units of 1/65535: 0 is untouched snow (rest), 65535 pressed
//! to the ground. What snow lies there and how deep is the cover's ([`Weather::snow`](sapphire_look::Weather::snow)):
//! the press is a share of it.
//!
//! Beside each texel's press is the height of the surface it was pressed on ([`press_height`]), so a bridge's snow and
//! the ground's under it don't show each other's: a reader takes a texel only on the surface at that height
//! ([`same_surface`]). A place holds one surface's press at a time, the last one pressed there: who crosses a bridge
//! takes the trench straight under it.
//!
//! It lives in the trenches' storage buffer (`trenches::TrenchBuffer`, M6 V8b), which the cover reads: after the
//! buffer's header, two texels a word, row by row, the first in the low half (M6 V8c; until then an `R16Unorm`
//! texture and last frame's copy, with the texels copied into the buffer after each refill), then their heights in the
//! same order.
//!
//! # A frame
//!
//! Dispatched in the trail's pass, `grass trail` ([`PASS`](crate::grass_trail::PASS)), after the trail's draw: one
//! compute dispatch of its own (`snow_press.wgsl`; its texels never match the trail's, 512 against 256) takes each
//! word of the buffer in place, since a texel's next value reads only its own last one, so nothing is copied. It
//! starts the texels the move brought in at rest, fills the rest back by the frame's whole units of snowfall, and
//! keeps each body's press where it presses deeper than what's there. It takes every word of the square on every
//! tier, or under the rectangle's arm only the words of its rectangle ([`refill_rect`], M6 V8d), every one that can
//! change.
//!
//! - **Bodies:** the trail's, the same frame's (`TrailUniforms::bodies`, nearest the eye first, at most
//!   [`MAX_TRAIL_BODIES`], each with its speed read from last frame's place), but whatever they stand on, a bridge
//!   as well as the terrain: a body in the air presses nothing, and each other one's footprint, swept from where it
//!   stood the frame before as the trail's flatten is, presses as deep as its push (the trail's: a standing body's
//!   [`STANDING_PUSH`](crate::grass_trail::STANDING_PUSH), more as it runs) times its girth over
//!   [`FULL_PRESS_RADIUS`], the only weight the packet carries: a person standing presses under half the snow, running
//!   three quarters, a heavy body or a landing (three radii) all of it.
//! - **Snowfall:** the frame's falling snow ([`snowfall`], the precipitation's snow layers' density) fills a
//!   pressed texel back, the whole press over [`FILL_SECONDS`] under the heaviest snow (as V7's prints fill), in
//!   whole units of the clock ([`relax_units`]), so the fill holds at any frame rate; nothing fills it while no
//!   snow falls.
//!
//! A frame that presses nothing, fills nothing and brings nothing in dispatches nothing: the press stays as it was.
//!
//! # The refill's rectangle (M6 V8d)
//!
//! A texel at rest that no body reaches stays at rest: snowfall takes nothing off 0, and a texel the move brings in
//! starts at rest, which it already is. So the refill takes only the texels that can change
//! ([`PressRefill::Rect`]): those the buffer holds pressed and those the frame's bodies press. Both lie inside the
//! trenches' bounds ([`TrenchMarks::bounds`], which the cover's readers already trust to return rest past them
//! without a read): the bounds the last frame that ran left, which hold every texel pressed before this frame (on
//! the cells of last frame's square, so the texels the move brings in that held a press are among them), and this
//! frame's, which hold what its bodies press. The rectangle is the cells both cover, a whole side where they span
//! one, laid on the square's texels with its wrap (so it is up to four rectangles of the square, one dispatch), and
//! every texel it leaves out would have been written with the value it holds. A frame that starts the press over
//! takes the whole square, as does [`PressRefill::Whole`], the frame before V8d. The rectangle is the arm
//! (`--press-refill rect`): its timed probes saved nothing beyond the spread on two valid rounds, so its kill line
//! (line 78) put every press tier back on the whole square.
//!
//! # Lost frames
//!
//! As the trail's: [`PressFrames`] keeps what the last frame that ran left (through a [`TrailFrames`] of its
//! own), and the renderer's `settle_last_frame` drops a lost frame's pushes and fill ([`PressFrames::frame_lost`]).
//! A lost frame's dispatch never ran, so the buffer holds what the refill before it left, and so do the trenches'
//! bounds, which give the lost frame's back (`TrenchMarks::frame_lost`) before the next frame's rectangle is
//! laid.
//!
//! # Where it is made
//!
//! Its one pipeline is built where a load declares a cover (the inventory's `cover_surfaces`, V5's
//! `WeatherSystem::may_cover`) by that load's warm-up, on every tier (so a rise from Mobile-Low builds it at the
//! tier change), and carried through tier changes and shader edits: from then on the renderer keeps it, so no
//! later zone waits on a build. Its buffer and its dispatch are the zone's: only while the zone on stage may lay a
//! cover (the stage's `may_cover`, its plan's or a tool's weather, which it gives the renderer at the zone's change
//! and each frame: `Renderer::reset_interaction_buffer` and `Renderer::declare_cover`), on a tier with texels. A
//! zone without a cover holds no press and dispatches nothing. Off ([`SnowPressSettings::OFF`], `--snow-press off`)
//! nothing is made.
//!
//! # Who reads it
//!
//! The weather's cover draws it as trenches (M6 V8b, the [`trenches`] module): the environment's and terrain's cover
//! pipelines and the footprints' stamps, from the buffer in the world's frame group. A reader finds a texel as the
//! refill does: the cell `floor(p / grid.x)` inside the square from `origin.xy`, at texel `cell mod counts.x`; a
//! square of no texels (the stand-in's header) reads no press. Foliage reads none of it (its group 2 bound the
//! texture at 9 and its uniforms at 10 for a reader that never came, until M6 V8c).
//!
//! # Counters (R9)
//!
//! [`SnowPressStats`], in [`GrassTrailStats::press`](crate::GrassTrailStats): the bodies pressed, the texels the
//! refill wrote and the refills dispatched this frame, the texels brought in, the trenches in view, the bytes (the
//! memory ledger's `snow press`) and its pipeline.

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_look::{PrecipitationKind, WindField};
use sapphire_math::Frustum;
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::CharacterBody;
use crate::cover_surfaces::lattice::LatticeWindow;
use crate::grass_trail::{
    GrassTrailSettings, MAX_TRAIL_BODIES, TrailBody, TrailFrames, cell_of, presses_snow, relax_units,
};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::precipitation::PrecipitationFrame;
use crate::shaders::{self, Program, ShaderSources};
use crate::terrain::TerrainFrame;
use crate::trenches::{self, TrenchBuffer, TrenchMarks};

/// A texel pressed to the ground, in units.
pub const PRESS_UNITS: u16 = u16::MAX;
/// Seconds the heaviest snowfall takes to fill a whole press back (V7's prints fill over the same).
pub const FILL_SECONDS: f64 = 12.0;
/// A body's radius, in metres, at which its push presses the snow to the ground: the weight its girth stands for.
pub const FULL_PRESS_RADIUS: f32 = 0.4;
/// Steps a metre of the heights beside the press (`trench.wgsl`'s and `snow_press.wgsl`'s `PRESS_HEIGHT_STEPS`).
pub const HEIGHT_STEPS: f32 = 128.0;
/// How far a surface may be over or under the height a texel was pressed at and still show the press, in metres
/// (`PRESS_SAME_SURFACE` in steps): past what a landing's reach climbs on a slope, under what a bridge clears.
pub const SAME_SURFACE: f32 = 1.5;
/// The refill's label, inside the trail's pass.
const LABEL: &str = "snow press";
/// The refill's workgroup: a word (two texels side by side) an invocation (`snow_press.wgsl`'s `cs_snow_press`).
const WORKGROUP: u32 = 8;

/// Deep snow's press on a tier (`tiers.ron`'s `snow_press`, see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct SnowPressSettings {
    /// Texels a side of the press over the trail's extent, a power of two from 128 to 1024; 0 for none.
    pub texels: u32,
    /// Further reads of the press a trench's pixel takes along the sight (M6 V8b, the
    /// [`trenches`] module), so a trench hides its near wall: up to 4, 0 for none.
    pub relief: u32,
    /// What a frame's refill takes (M6 V8d): its rectangle, or the whole square. The press is the same either way.
    pub refill: PressRefill,
}

impl Default for SnowPressSettings {
    /// The desktops': 512 texels, trenches with 4 reads of relief, and the refill over the whole square (the
    /// rectangle's kill line, line 78).
    fn default() -> Self {
        Self { texels: 512, relief: 4, refill: PressRefill::Whole }
    }
}

/// What a frame's refill of the press takes (M6 V8d, [`SnowPressSettings::refill`]). Both leave every texel the same,
/// bit for bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum PressRefill {
    /// The texels that can change ([`refill_rect`]): those the buffer holds pressed and those the frame's bodies
    /// press, and the whole square on a frame that starts it over. The sandbox's `--press-refill rect`, an arm: no
    /// tier's since its kill line (line 78).
    Rect,
    /// Every texel of the square on every frame that refills it, as before V8d: every press tier's again since the
    /// rectangle's kill line (line 78), and the sandbox's `--press-refill whole`.
    #[default]
    Whole,
}

impl SnowPressSettings {
    /// No press: the sandbox's `--snow-press off`, and Mobile-Low.
    pub const OFF: Self = Self { texels: 0, relief: 0, refill: PressRefill::Whole };

    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if self.texels != 0 && !(self.texels.is_power_of_two() && (128..=1024).contains(&self.texels)) {
            return Err(("snow_press.texels", "must be 0 or a power of two from 128 to 1024"));
        }
        if self.relief > 4 {
            return Err(("snow_press.relief", "must be 4 at most"));
        }
        Ok(())
    }

    /// The square it lays over `trail`'s extent, about the same eye: the grid the trail's
    /// [`origin`](crate::grass_trail::origin) and [`PressFrames::frame`] address it by.
    pub fn grid(&self, trail: &GrassTrailSettings) -> GrassTrailSettings {
        GrassTrailSettings { texels: self.texels, extent: trail.extent, near_bodies: 0 }
    }

    /// The press's bytes: the trenches' buffer it lives in (M6 V8b, V8c), its header and its texels (the cover
    /// patches' window after them is the cover's, M6 V5e).
    pub fn bytes(&self) -> u64 {
        TrenchBuffer::bytes(self.texels, false)
    }

    /// The cover pipelines' trenches constant (M6 V8b): the most reads of the press a pixel takes. None on a tier
    /// without a press, whose pipelines are the shaders as they were before trenches.
    pub(crate) fn trench_constant(&self) -> Option<(&'static str, f64)> {
        (self.texels > 0).then(|| (trenches::CONSTANT, f64::from(1 + self.relief)))
    }
}

/// The press's counters (R9) for a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnowPressStats {
    /// Bodies pressed this frame.
    pub bodies: u32,
    /// Texels the refill wrote this frame: its rectangle's (M6 V8d), every texel of the press on a frame that
    /// starts it over or under [`PressRefill::Whole`].
    pub texels: u32,
    /// Refills dispatched: 1 on a frame that refills the press (none where its rectangle holds no texel).
    pub refills: u32,
    /// Texels the camera's move brought in, started at rest.
    pub texels_brought_in: u32,
    /// 1 on a frame that started the press over, every texel at rest: its first, and the first after a zone's
    /// change ([`Renderer::reset_interaction_buffer`](crate::Renderer::reset_interaction_buffer)), a tier's or a
    /// frame that couldn't draw it.
    pub started: u32,
    /// Square metres of ground with a trench in them that the main view looks at (M6 V8b), while the weather's snow
    /// lies: counted on the CPU from the bodies that pressed them, whatever stands before them or over them.
    pub trenches: u32,
    /// The press's bytes, the trenches' buffer it lives in; 0 without one.
    pub bytes: u64,
    /// Pipelines built: the refill's.
    pub pipelines: u32,
    /// The cover patches' lattice cells hashed into their window this frame (M6 V5e,
    /// [`cover_surfaces::lattice`](crate::cover_surfaces::lattice)): every one of its 16,384 as it first takes the
    /// camera, 128 a row or column it steps into, none while it holds or where there is none.
    pub lattice_cells: u32,
    /// The window's bytes in the trenches' buffer, after the press's: 262,144 where it is held, else 0.
    pub lattice_bytes: u64,
}

/// How much snow falls this frame, 0 to 1: the precipitation's snow layers' density, summed.
pub fn snowfall(precipitation: &PrecipitationFrame) -> f32 {
    let snow = precipitation.layers.iter().flatten().filter(|layer| layer.kind == PrecipitationKind::Snow);
    let density: f32 = snow.map(crate::precipitation::density).sum();
    density.min(1.0)
}

/// The press's uniform block (`snow_press.wgsl`'s `SnowPressUniforms`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct PressUniforms {
    /// The square's first cell this frame (x, z) and last frame's (z, w).
    pub origin: [i32; 4],
    /// Metres a texel, and the seconds a moving body's footprint is swept over (0 on a first frame or after a
    /// hitch); the rest unused.
    pub grid: [f32; 4],
    /// Texels a side, bodies, and 1 where every texel starts at rest (the press's first frame); the fourth unused.
    pub counts: [u32; 4],
    /// The units snowfall fills back this frame; the rest unused.
    pub fill: [u32; 4],
    /// The words the refill takes (M6 V8d, [`refill_rect`]): the first word and row, then how many of each, the
    /// square's wrap carrying them on past its edge.
    pub rect: [u32; 4],
    /// Each body's place on what it stands on and its radius, and its velocity across the ground and how deep it
    /// presses (0 to 1): `motion` is `[x, z, depth, 0]`.
    pub bodies: [TrailBody; MAX_TRAIL_BODIES],
}

const _: () = assert!(size_of::<PressUniforms>() == 336, "snow_press.wgsl's SnowPressUniforms");

impl Default for PressUniforms {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// What one frame writes ([`PressFrames::frame`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressFrame {
    pub uniforms: PressUniforms,
    /// Texels the move brought in (every texel on a first frame).
    pub brought_in: u32,
}

impl PressFrame {
    /// Whether the refill changes anything: a body presses, snow fills, the move brings texels in, or the press
    /// starts over. A frame that doesn't dispatches nothing.
    pub fn writes(&self) -> bool {
        let counts = self.uniforms.counts;
        counts[1] > 0 || counts[2] != 0 || self.uniforms.fill[0] > 0 || self.brought_in > 0
    }

    /// The texels its refill writes: its rectangle's ([`PressUniforms::rect`]), none on a frame that writes nothing.
    pub fn texels(&self) -> u32 {
        if self.writes() { 2 * self.uniforms.rect[2] * self.uniforms.rect[3] } else { 0 }
    }
}

/// Every word of a square of `texels` a side, as [`PressUniforms::rect`] holds them.
fn whole(texels: u32) -> [u32; 4] {
    [0, 0, texels / 2, texels]
}

/// The words a frame's refill must take ([`PressRefill::Rect`], M6 V8d), as [`PressUniforms::rect`] holds them: every
/// texel that can change. `held` bounds what the buffer holds pressed as the last frame that ran left it, on the cells
/// of that frame's square (`uniforms.origin`'s last), and `pressed` what is pressed once this frame has run, on this
/// frame's: the trenches' bounds ([`TrenchMarks::bounds`], world min x, min z, max x, max z) before and after the
/// frame. A texel whose cell's centre lies in neither held rest and stays at rest, the move's brought-in texels among
/// them. The cells both hold, each axis a whole side where they span one, laid on the square's texels from the first
/// cell's, so a rectangle that crosses the wrap carries on from the square's other edge and none is taken twice; a
/// rectangle of no words where nothing is pressed. The whole square on a frame that starts the press over, whose
/// texels the bounds don't know.
pub fn refill_rect(uniforms: &PressUniforms, held: [f32; 4], pressed: [f32; 4]) -> [u32; 4] {
    let n = uniforms.counts[0];
    if uniforms.counts[2] != 0 {
        return whole(n);
    }
    let size = f64::from(uniforms.grid[0]);
    // The cells of the square whose first cell is `first` with their centres in `bounds`, each axis's first and last:
    // a cell's centre at or past a bound's metre lies in a cell at or past that metre's.
    let cells = |bounds: [f32; 4], first: [i32; 2]| {
        let mut cells = [[0_i64; 2]; 2];
        for (axis, cells) in cells.iter_mut().enumerate() {
            let (low, high) = (bounds[axis], bounds[axis + 2]);
            let start = i64::from(first[axis]);
            let low = ((f64::from(low) / size).floor() as i64).max(start);
            let high = ((f64::from(high) / size).floor() as i64).min(start + i64::from(n) - 1);
            if bounds[axis] > bounds[axis + 2] || low > high {
                return None;
            }
            *cells = [low, high];
        }
        Some(cells)
    };
    let held = cells(held, [uniforms.origin[2], uniforms.origin[3]]);
    let pressed = cells(pressed, [uniforms.origin[0], uniforms.origin[1]]);
    let cells = match (held, pressed) {
        (Some(held), Some(pressed)) => Some(std::array::from_fn(|axis| {
            [held[axis][0].min(pressed[axis][0]), held[axis][1].max(pressed[axis][1])]
        })),
        (held, pressed) => held.or(pressed),
    };
    let Some([columns, rows]) = cells else { return [0; 4] };
    // Each axis's first texel and how many, a whole side where the cells span one, so no texel is taken twice.
    let span = |[low, high]: [i64; 2]| {
        let count = high - low + 1;
        if count >= i64::from(n) { (0, n) } else { (low.rem_euclid(i64::from(n)) as u32, count as u32) }
    };
    let ((x, across), (z, down)) = (span(columns), span(rows));
    // The words from the one holding the first texel to the one holding the last, two texels side by side.
    let words = (x + across - 1) / 2 - x / 2 + 1;
    [x / 2, z, words.min(n / 2), down]
}

/// The press's frames on the CPU: what each writes, from the packet's bodies, snowfall and clock alone. Its
/// origin, its bodies and their speeds, and its lost frames are the trail's ([`TrailFrames`], at the press's own
/// texels and with no blasts), its fill and depths its own.
#[derive(Clone, Debug, Default)]
pub struct PressFrames {
    frames: TrailFrames,
}

impl PressFrames {
    /// The frame at presentation time `time` with the main view's eye at `eye`, on the press's `grid`
    /// ([`SnowPressSettings::grid`]), with `bodies` (each character's capsule, any order, repeats allowed) and
    /// `snowfall` (0 to 1) falling, its refill over the whole square ([`refill_rect`] narrows it).
    pub fn frame<'b>(
        &mut self,
        grid: &GrassTrailSettings,
        time: f64,
        eye: Vec3,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        snowfall: f32,
    ) -> PressFrame {
        self.frame_on(grid, time, eye, bodies, snowfall, None)
    }

    /// As [`Self::frame`], checking the capsule's contact with the terrain where nobody said what it stands on.
    pub fn frame_on<'b>(
        &mut self,
        grid: &GrassTrailSettings,
        time: f64,
        eye: Vec3,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        snowfall: f32,
        terrain: Option<&TerrainFrame>,
    ) -> PressFrame {
        let trail = self
            .frames
            .frame_where(grid, time, eye, bodies, &WindField::CALM, |body| presses_snow(body, terrain));
        let from = trail.uniforms;
        let falling = if snowfall > 0.0 { f64::from(snowfall.min(1.0)) } else { 0.0 };
        let fill = trail.then.map_or(0, |then| {
            relax_units(then, time, f64::from(PRESS_UNITS) * falling, FILL_SECONDS)
                .min(u32::from(PRESS_UNITS))
        });
        let mut uniforms = PressUniforms {
            origin: from.origin,
            grid: from.grid,
            counts: [from.counts[0], from.counts[1], from.counts[3], 0],
            fill: [fill, 0, 0, 0],
            rect: whole(from.counts[0]),
            ..PressUniforms::default()
        };
        let written = from.bodies.iter().zip(trail.grounds).take(from.counts[1] as usize);
        for (press, (body, ground)) in uniforms.bodies.iter_mut().zip(written) {
            let [x, _, z, radius] = body.base;
            let depth = (body.motion[2] * radius / FULL_PRESS_RADIUS).min(1.0);
            *press = TrailBody {
                base: [x, ground, z, radius],
                motion: [body.motion[0], body.motion[1], depth, 0.0],
            };
        }
        PressFrame { uniforms, brought_in: trail.brought_in }
    }

    /// The last frame made ran: the next carries on from it, though a later frame that makes none is lost.
    pub fn frame_ran(&mut self) {
        self.frames.frame_ran();
    }

    /// The last frame made never ran: the next carries on from the one before it.
    pub fn frame_lost(&mut self) {
        self.frames.frame_lost();
    }

    /// Starts over: the next frame clears the press and reads every body as standing.
    pub fn reset(&mut self) {
        self.frames.reset();
    }
}

/// WGSL's `smoothstep`.
fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How deep `body` presses at ground point `p` (`snow_press.wgsl`'s `press_body`).
fn press_body(body: &TrailBody, p: [f32; 2], sweep: f32) -> f32 {
    let swept = [body.motion[0] * sweep, body.motion[1] * sweep];
    let was = [body.base[0] - swept[0], body.base[2] - swept[1]];
    let off = [p[0] - was[0], p[1] - was[1]];
    let length_squared = swept[0] * swept[0] + swept[1] * swept[1];
    let along = ((off[0] * swept[0] + off[1] * swept[1]) / length_squared.max(1e-12)).clamp(0.0, 1.0);
    let away = [off[0] - swept[0] * along, off[1] - swept[1] * along];
    let distance = (away[0] * away[0] + away[1] * away[1]).sqrt();
    let radius = body.base[3];
    (1.0 - smoothstep(0.25 * radius, 1.1 * radius, distance)) * body.motion[2]
}

/// A texel of the press: how far the snow is pressed there, in units, and the height of the surface it was pressed on
/// ([`press_height`]), 0 at rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PressTexel {
    pub units: u16,
    pub height: u16,
}

/// World height `y` as a texel holds it: whole steps ([`HEIGHT_STEPS`]), wrapped every 512 m.
pub fn press_height(y: f32) -> u16 {
    (y * HEIGHT_STEPS).floor() as i32 as u16
}

/// Whether two heights ([`press_height`]) are one surface's: within [`SAME_SURFACE`], across the wrap or not.
pub fn same_surface(a: u16, b: u16) -> bool {
    i32::from(a.wrapping_sub(b) as i16).abs() <= (SAME_SURFACE * HEIGHT_STEPS) as i32
}

/// What the refill writes at `texel`, which held `previous` last frame: the CPU twin of `cs_snow_press`, to
/// within a unit of the GPU's rounding.
pub fn press_texel(previous: PressTexel, texel: [u32; 2], uniforms: &PressUniforms) -> PressTexel {
    let n = uniforms.counts[0];
    if n == 0 {
        return PressTexel::default();
    }
    let now = cell_of(texel, [uniforms.origin[0], uniforms.origin[1]], n);
    let then = cell_of(texel, [uniforms.origin[2], uniforms.origin[3]], n);
    let kept = if uniforms.counts[2] != 0 || now != then { 0 } else { i64::from(previous.units) };
    let filled = (kept - i64::from(uniforms.fill[0])).clamp(0, i64::from(PRESS_UNITS)) as u16;
    let size = uniforms.grid[0];
    let p = [(now[0] as f32 + 0.5) * size, (now[1] as f32 + 0.5) * size];
    let bodies = (uniforms.counts[1] as usize).min(MAX_TRAIL_BODIES);
    let mut next = PressTexel { units: filled, height: if filled > 0 { previous.height } else { 0 } };
    // The deepest of the bodies on the first one's surface, the nearest the eye's.
    let mut pressed = PressTexel::default();
    for body in &uniforms.bodies[..bodies] {
        let units = (press_body(body, p, uniforms.grid[1]) * f32::from(PRESS_UNITS)).round() as u16;
        let height = press_height(body.base[1]);
        if units > pressed.units && (pressed.units == 0 || same_surface(height, pressed.height)) {
            pressed = PressTexel { units, height };
        }
    }
    // Over what's there where it's deeper, and over another surface's whatever that is.
    if pressed.units > 0 && (pressed.units >= next.units || !same_surface(pressed.height, next.height)) {
        next = pressed;
    }
    next
}

/// The refill's group 0 (`snow_press.wgsl`): its uniforms (0) and the trenches' buffer it refills in place (1).
fn refill_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(LABEL),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: compute,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(size_of::<PressUniforms>() as u64),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: compute,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(trenches::MIN_BYTES),
                },
                count: None,
            },
        ],
    })
}

/// Builds the refill's one pipeline on `layout` ([`SnowPress::pipeline_layout`]).
pub(crate) fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    sources: &ShaderSources,
    builds: &PipelineBuilds,
) -> wgpu::ComputePipeline {
    let module = shaders::module(device, Program::SnowPress, sources);
    builds.compute(
        device,
        PipelineFamily::Mesh,
        &wgpu::ComputePipelineDescriptor {
            label: Some(LABEL),
            layout: Some(layout),
            module: &module,
            entry_point: Some("cs_snow_press"),
            compilation_options: Default::default(),
            cache: builds.cache(),
        },
    )
}

/// What the press's frame reads from the renderer's packet and settings.
pub(crate) struct PressInputs {
    pub settings: SnowPressSettings,
    /// The square it lays: [`SnowPressSettings::grid`] over the trail's.
    pub grid: GrassTrailSettings,
    /// A load declared it (a zone whose weather may lay a cover).
    pub declared: bool,
    /// The tier's cover reads its patches' lattice from the window (M6 V5e, `CoverLattice::Window`, on a tier that
    /// draws the cover): the buffer holds it wherever `declared`, with the press or alone.
    pub lattice: bool,
    /// Presentation time, in seconds.
    pub time: f64,
    /// How much snow falls, 0 to 1 ([`snowfall`]).
    pub snowfall: f32,
    /// What the main view looks at while the weather's snow lies (M6 V8b), to count the trenches in it.
    pub trenches_in: Option<Frustum>,
}

/// The press's GPU side: the trenches' buffer it lives in, the uniform block, the refill's pipeline and group.
pub(crate) struct SnowPress {
    /// The square allocated: no texels while there is no press.
    grid: GrassTrailSettings,
    frames: PressFrames,
    uniforms: wgpu::Buffer,
    /// What the uniforms hold, as last written (a lost frame's write lands too): rest while there is no press,
    /// and written again whenever the origin moves, so a reader never pairs the texels with another square.
    written: PressUniforms,
    /// The press, as the refill leaves it and the cover's pipelines read it (M6 V8b, V8c), and the ground it holds
    /// trenches in: a stand-in that holds no texels while there is no press.
    trenches: TrenchBuffer,
    marks: TrenchMarks,
    /// The trenches' header as last placed: the square, the bounds and the cover patches' window (M6 V5e).
    placed: Option<(PressUniforms, [f32; 4], [i32; 4])>,
    /// Turned when the buffer is made again, so the world's frame group is made again.
    generation: u64,
    refill_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    refill_group: wgpu::BindGroup,
    pipeline: Option<wgpu::ComputePipeline>,
    /// This frame's: whether the press is refilled.
    draws: bool,
    stats: SnowPressStats,
    /// The cover patches' lattice window in the buffer, after the press's texels (M6 V5e): where the zone may lay a
    /// cover and the tier reads it ([`PressInputs::lattice`]).
    lattice: Option<LatticeWindow>,
}

impl SnowPress {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(LABEL),
            size: size_of::<PressUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniforms, 0, bytemuck::bytes_of(&PressUniforms::default()));
        let refill_layout = refill_layout(device);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(LABEL),
            bind_group_layouts: &[Some(&refill_layout)],
            immediate_size: 0,
        });
        let trenches = TrenchBuffer::new(device, 0, false);
        let refill_group = refill_group(device, &refill_layout, &uniforms, &trenches);
        Self {
            grid: GrassTrailSettings { texels: 0, ..GrassTrailSettings::OFF },
            frames: PressFrames::default(),
            uniforms,
            written: PressUniforms::default(),
            trenches,
            marks: TrenchMarks::default(),
            placed: None,
            generation: 0,
            refill_layout,
            pipeline_layout,
            refill_group,
            pipeline: None,
            draws: false,
            stats: SnowPressStats::default(),
            lattice: None,
        }
    }

    /// What the world's frame group binds of it (M6 V8b).
    pub(crate) fn trenches(&self) -> &wgpu::Buffer {
        self.trenches.buffer()
    }

    /// Turned when the buffer is made again.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// The layout the refill's pipeline is built on.
    pub(crate) fn pipeline_layout(&self) -> &wgpu::PipelineLayout {
        &self.pipeline_layout
    }

    /// Whether the refill's pipeline is built.
    pub(crate) fn has_pipeline(&self) -> bool {
        self.pipeline.is_some()
    }

    /// Takes the refill's pipeline.
    pub(crate) fn set_pipeline(&mut self, pipeline: Option<wgpu::ComputePipeline>) {
        self.pipeline = pipeline;
    }

    /// Takes the refill's pipeline out, for a tier change's swap.
    pub(crate) fn take_pipeline(&mut self) -> Option<wgpu::ComputePipeline> {
        self.pipeline.take()
    }

    /// The frame's press: with a declaring load, the tier's texels and its pipeline, the buffer fitted and the
    /// writes laid out for [`Self::record`]; otherwise none, its buffer let go. With no main view (`eye` none, a
    /// skipped frame) nothing is refilled, and the next frame that refills carries on from the last one that ran.
    pub(crate) fn prepare<'b>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &PressInputs,
        eye: Option<Vec3>,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        terrain: Option<&TerrainFrame>,
    ) {
        profiling::scope!("SnowPress::prepare");
        let made = inputs.declared && inputs.settings.texels > 0 && self.pipeline.is_some();
        let grid = GrassTrailSettings { texels: if made { inputs.grid.texels } else { 0 }, ..inputs.grid };
        // The cover patches' window (M6 V5e), with the press or alone, wherever the zone may lay a cover.
        let lattice = inputs.declared && inputs.lattice;
        self.draws = false;
        if grid.texels != self.grid.texels || (made && grid != self.grid) || lattice != self.lattice.is_some()
        {
            self.grid = grid;
            self.frames.reset();
            self.fit(device, queue, lattice);
        }
        let lattice_cells = self.follow(queue, eye);
        let lattice_bytes = if self.lattice.is_some() { LatticeWindow::bytes() } else { 0 };
        let pipelines = u32::from(self.pipeline.is_some());
        let bytes = self.bytes();
        let Some(eye) = eye.filter(|_| self.grid.texels > 0) else {
            if self.grid.texels == 0 {
                self.frames.reset();
                self.marks.clear();
                // Whatever reads the press reads rest: a square of no texels.
                self.write(queue, PressUniforms::default());
            }
            self.place(queue);
            self.stats = SnowPressStats {
                bytes,
                pipelines,
                lattice_cells,
                lattice_bytes,
                ..SnowPressStats::default()
            };
            return;
        };
        // What the buffer holds pressed, as the last frame that ran left it (a lost frame's marks given back).
        let held = self.marks.bounds(self.grid.texel_metres());
        let mut frame = self.frames.frame_on(&self.grid, inputs.time, eye, bodies, inputs.snowfall, terrain);
        self.marks.frame(&frame.uniforms, &self.grid);
        if inputs.settings.refill == PressRefill::Rect {
            let pressed = self.marks.bounds(self.grid.texel_metres());
            frame.uniforms.rect = refill_rect(&frame.uniforms, held, pressed);
        }
        let texels = frame.texels();
        self.draws = texels > 0;
        if self.draws || frame.uniforms.origin != self.written.origin {
            self.write(queue, frame.uniforms);
        }
        self.place(queue);
        let draws = u32::from(self.draws);
        self.stats = SnowPressStats {
            bodies: frame.uniforms.counts[1],
            texels,
            refills: draws,
            texels_brought_in: frame.brought_in,
            started: draws * frame.uniforms.counts[2],
            trenches: inputs.trenches_in.map_or(0, |frustum| self.marks.in_view(&frustum)),
            bytes,
            pipelines,
            lattice_cells,
            lattice_bytes,
        };
    }

    /// Takes the cover patches' window to the eye at `eye` (M6 V5e), writing the slot rows it hashed: the cells hashed.
    /// The queue lands the writes before the next work submitted, whether this frame runs or not, so a lost frame
    /// leaves the buffer as the window says. No window, or no main view, writes nothing.
    fn follow(&mut self, queue: &wgpu::Queue, eye: Option<Vec3>) -> u32 {
        let (Some(window), Some(eye)) = (self.lattice.as_mut(), eye) else { return 0 };
        let (rows, cells) = window.follow(LatticeWindow::first_about(eye));
        for run in rows {
            self.trenches.write_lattice(queue, run, window);
        }
        cells
    }

    /// The last frame prepared never ran: the next carries on from the press as the last one that ran left it.
    pub(crate) fn frame_lost(&mut self) {
        self.frames.frame_lost();
        self.marks.frame_lost();
    }

    /// The last frame prepared ran: the next carries on from its press, and its trenches' marks are kept, whatever a
    /// later frame that prepared nothing does.
    pub(crate) fn frame_ran(&mut self) {
        self.frames.frame_ran();
        self.marks.frame_ran();
    }

    fn write(&mut self, queue: &wgpu::Queue, uniforms: PressUniforms) {
        if uniforms != self.written {
            queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
            self.written = uniforms;
        }
    }

    /// The trenches' header: where the square lies as last written, the bounds of what's pressed in it and where the
    /// cover patches' window lies (M6 V5e).
    fn place(&mut self, queue: &wgpu::Queue) {
        let word = TrenchBuffer::lattice_word(self.grid.texels);
        let lattice = self.lattice.as_ref().map_or([0; 4], |window| window.header(word));
        let placed = (self.written, self.marks.bounds(self.written.grid[0]), lattice);
        if Some(placed) != self.placed {
            self.trenches.place(queue, &placed.0, placed.1, placed.2);
            self.placed = Some(placed);
        }
    }

    /// Starts over at a zone's change: the next frame that refills sets every texel at rest, so no zone shows the
    /// last one's trenches.
    pub(crate) fn reset(&mut self) {
        self.frames.reset();
    }

    fn bytes(&self) -> u64 {
        TrenchBuffer::bytes(self.grid.texels, false)
    }

    /// Makes the buffer for the square, or the stand-in, every texel at rest, with room for the cover patches' window
    /// where `lattice` (M6 V5e), which the next frame fills whole.
    fn fit(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lattice: bool) {
        // A new buffer holds zeros, every texel at rest, and no square or window until the next frame places one: what
        // was written was the last buffer's, whose square may be bigger than this buffer holds.
        self.trenches = TrenchBuffer::new(device, self.grid.texels, lattice);
        self.lattice = lattice.then(LatticeWindow::new);
        self.trenches.place(queue, &PressUniforms::default(), trenches::NOWHERE, [0; 4]);
        self.placed = Some((PressUniforms::default(), trenches::NOWHERE, [0; 4]));
        self.written = PressUniforms::default();
        self.refill_group = refill_group(device, &self.refill_layout, &self.uniforms, &self.trenches);
        self.generation += 1;
    }

    /// Whether this frame refills the press ([`Self::record`]).
    pub(crate) fn draws(&self) -> bool {
        self.draws
    }

    /// The press's part of the trail's pass: its refill over the words [`PressUniforms::rect`] holds (the whole
    /// square, or its rectangle under [`PressRefill::Rect`], M6 V8d), in place in the trenches' buffer.
    pub(crate) fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        labels: bool,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let Some(pipeline) = self.pipeline.as_ref().filter(|_| self.draws) else { return };
        let [_, _, words, rows] = self.written.rect;
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: labels.then_some(LABEL),
            timestamp_writes: timestamps,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.refill_group, &[]);
        pass.dispatch_workgroups(words.div_ceil(WORKGROUP), rows.div_ceil(WORKGROUP), 1);
    }

    pub(crate) fn stats(&self) -> SnowPressStats {
        self.stats
    }

    /// The press as the work submitted left it, texel by texel, row by row, and its side; none without a press.
    /// For tests.
    pub(crate) fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<(u32, Vec<PressTexel>)> {
        (self.grid.texels > 0).then(|| (self.grid.texels, self.trenches.read(device, queue)))
    }
}

impl std::fmt::Debug for SnowPress {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SnowPress").field("stats", &self.stats).finish_non_exhaustive()
    }
}

fn refill_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    trenches: &TrenchBuffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(LABEL),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: trenches.buffer().as_entire_binding() },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A coarse press for the twin's walks: 128 texels over 32 m, 25 cm a texel.
    const GRID: GrassTrailSettings = GrassTrailSettings { texels: 128, extent: 32, near_bodies: 0 };

    fn body(x: f32, z: f32) -> CharacterBody {
        let base = Vec3::new(x, 0.0, z);
        CharacterBody::capsule(base, base + Vec3::Y * 1.4, 0.3)
    }

    /// The press on the CPU: `frames` drawn in turn, each `(time, eye, bodies, snowfall, lost)`, a frame that
    /// writes nothing leaving it as it was.
    struct Twin {
        frames: PressFrames,
        texels: Vec<PressTexel>,
        drawn: u32,
    }

    impl Twin {
        fn new() -> Self {
            Self {
                frames: PressFrames::default(),
                texels: vec![PressTexel::default(); (GRID.texels * GRID.texels) as usize],
                drawn: 0,
            }
        }

        fn frame(&mut self, time: f64, eye: Vec3, bodies: &[CharacterBody], snowfall: f32, lost: bool) {
            let frame = self.frames.frame(&GRID, time, eye, bodies, snowfall);
            if lost {
                self.frames.frame_lost();
                return;
            }
            if !frame.writes() {
                return;
            }
            self.drawn += 1;
            let n = GRID.texels;
            let last = std::mem::take(&mut self.texels);
            self.texels =
                (0..n * n).map(|i| press_texel(last[i as usize], [i % n, i / n], &frame.uniforms)).collect();
        }

        /// The units at ground point (x, z), with the eye at `eye`.
        fn at(&self, eye: Vec3, x: f32, z: f32) -> u16 {
            let origin = crate::grass_trail::origin(eye, &GRID);
            let size = GRID.texel_metres();
            let cell = [(x / size).floor() as i32, (z / size).floor() as i32];
            let texel = crate::grass_trail::texel_of(cell, origin, GRID.texels).expect("inside the square");
            self.texels[(texel[1] * GRID.texels + texel[0]) as usize].units
        }
    }

    /// A walk east along z = 0 at 3 m/s, 60 frames a second, from x = -2 to 2, the eye standing still.
    fn walked() -> Twin {
        let mut twin = Twin::new();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        for step in 0..=80u32 {
            let x = -2.0 + 0.05 * step as f32;
            twin.frame(10.0 + f64::from(step) / 60.0, eye, &[body(x, 0.0)], 0.0, false);
        }
        twin
    }

    #[test]
    fn a_walk_presses_a_lane() {
        let twin = walked();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        // Along the lane, at 3 m/s: a push of 0.6 + 0.4 * 3 / 6 = 0.8, times 0.3 / 0.4 of the full press.
        let lane = (0.8 * 0.3 / FULL_PRESS_RADIUS * f32::from(PRESS_UNITS)) as u16;
        // The footprint softens from a quarter of its radius out, so the texel holding z = 0, whose centre is half a
        // texel off the lane's middle, holds the profile there.
        let off = 0.5 * GRID.texel_metres();
        let lane = (f32::from(lane) * (1.0 - smoothstep(0.25 * 0.3, 1.1 * 0.3, off))) as u16;
        for x in [-1.5, -0.5, 0.0, 0.7, 1.4] {
            let pressed = twin.at(eye, x, 0.0);
            assert!(pressed.abs_diff(lane) <= 2_000, "({x}, 0): {pressed} against {lane}");
        }
        // Beside it and before its start the snow is untouched.
        for (x, z) in [(0.0, 1.0), (0.0, -0.8), (-3.0, 0.0), (4.0, 0.0)] {
            assert_eq!(twin.at(eye, x, z), 0, "({x}, {z})");
        }
        // Standing still, a body presses less than walking, and more than nothing.
        let mut standing = Twin::new();
        standing.frame(1.0, eye, &[body(0.0, 0.0)], 0.0, false);
        standing.frame(1.0 + 1.0 / 60.0, eye, &[body(0.0, 0.0)], 0.0, false);
        let stood = standing.at(eye, 0.0, 0.0);
        assert!(stood > 0 && stood < lane, "{stood} against {lane}");
    }

    /// A frame prepared and lost leaves the press as if it had never been made: the walk with any one frame lost
    /// presses the same texels as the walk without that frame, with snow falling and the eye moving, and draws one
    /// frame fewer.
    #[test]
    fn a_lost_frame_changes_nothing() {
        let walk = |change: Option<(u32, bool)>| {
            let mut twin = Twin::new();
            for step in 0..=80u32 {
                let x = -2.0 + 0.05 * step as f32;
                let eye = Vec3::new(0.02 * step as f32, 1.6, -3.0);
                let lost = match change {
                    Some((at, lost)) if at == step => {
                        if !lost {
                            continue;
                        }
                        true
                    }
                    _ => false,
                };
                twin.frame(10.0 + f64::from(step) / 60.0, eye, &[body(x, 0.0)], 0.3, lost);
            }
            twin
        };
        for at in [0, 1, 17, 40, 79] {
            let lost = walk(Some((at, true)));
            let omitted = walk(Some((at, false)));
            assert!(lost.texels == omitted.texels, "frame {at} lost against left out");
            assert_eq!(lost.drawn, omitted.drawn, "frame {at}");
            assert_eq!(lost.drawn + 1, walk(None).drawn, "frame {at}");
        }
    }

    #[test]
    fn snowfall_fills_it_back_by_its_rate_at_any_frame_rate() {
        let eye = Vec3::new(0.0, 1.6, -3.0);
        // Half the heaviest snow fills a whole press back over 24 s: after 6 s a quarter of it, whatever the
        // frame rate, to the unit.
        let fill = |steps: [f64; 2], seconds: f64, snowfall: f32| {
            let mut twin = walked();
            let start = 10.0 + 80.0 / 60.0;
            let (mut time, mut frame) = (start, 0);
            while time < start + seconds - 1e-9 {
                time = (time + steps[frame % 2]).min(start + seconds);
                frame += 1;
                twin.frame(time, eye, &[], snowfall, false);
            }
            twin
        };
        let at_60 = fill([1.0 / 60.0; 2], 6.0, 0.5);
        let uneven = fill([1.0 / 47.0, 1.0 / 71.0], 6.0, 0.5);
        assert_eq!(at_60.texels, uneven.texels, "the fill holds at any frame rate");
        let before = walked().at(eye, 0.0, 0.0);
        let after = at_60.at(eye, 0.0, 0.0);
        let quarter = u16::MAX / 4;
        assert!((before - after).abs_diff(quarter) <= 1, "{before} to {after}");
        // All of it by 24 s; none while no snow falls, and nothing is drawn.
        assert!(fill([1.0 / 60.0; 2], 24.0, 0.5).texels.iter().all(|texel| texel.units == 0));
        let still = fill([1.0 / 60.0; 2], 6.0, 0.0);
        assert_eq!(still.texels, walked().texels);
        assert_eq!(still.drawn, walked().drawn, "a frame with no snow and no body dispatches nothing");
    }

    #[test]
    fn a_texel_the_camera_brought_in_starts_at_rest() {
        let mut twin = walked();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        assert!(twin.at(eye, -1.5, 0.0) > 0);
        // The eye moves 15 m east: the square now runs from x = -1 to 31, so the lane's west end leaves it, and the
        // texel that held -1.5 holds 30.5, brought in untouched; the rest of the lane is where it was.
        let moved = Vec3::new(15.0, 1.6, -3.0);
        let next = 10.0 + 81.0 / 60.0;
        twin.frame(next, moved, &[], 0.0, false);
        assert_eq!(twin.at(moved, 30.5, 0.0), 0);
        assert_eq!(
            twin.at(moved, 1.0, 0.0),
            walked().at(eye, 1.0, 0.0),
            "the lane inside both squares stays"
        );
        assert!(twin.at(moved, 1.0, 0.0) > 0);
        let still = twin.frames.frame(&GRID, next + 1.0 / 60.0, moved, &[], 0.0);
        assert_eq!(still.brought_in, 0, "a still eye brings nothing in");
        assert!(!still.writes());
    }

    /// A walk east on the ground, then one north over it on a bridge 3 m up: each surface shows its own trench and
    /// never the other's, but where the bridge crosses, which holds the bridge's alone. Another walk on the ground
    /// there takes it back, and the wrap of the heights parts neither.
    #[test]
    fn a_bridge_and_the_ground_under_it_show_their_own_trenches() {
        for ground in [0.0, 511.9, -300.0] {
            let bridge = ground + 3.0;
            let eye = Vec3::new(0.0, ground + 1.6, -3.0);
            let mut twin = Twin::new();
            let mut time = 10.0;
            let mut walk = |twin: &mut Twin, way: Vec3, height: f32| {
                // A second's rest, so no walk starts with the last one's speed.
                time += 1.0;
                for step in 0..=80u32 {
                    let at = way * (-2.0 + 0.05 * step as f32) + Vec3::Y * (height + 0.3);
                    let body = CharacterBody::capsule(at, at + Vec3::Y * 1.4, 0.3);
                    time += 1.0 / 60.0;
                    twin.frame(time, eye, &[body.with_footing(crate::Footing::On(height))], 0.0, false);
                }
            };
            let read = |twin: &Twin, x: f32, y: f32, z: f32| {
                let everywhere = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
                let uniforms = PressUniforms {
                    origin: [crate::grass_trail::origin(eye, &GRID); 2].as_flattened().try_into().unwrap(),
                    grid: [GRID.texel_metres(), 0.0, 0.0, 0.0],
                    counts: [GRID.texels, 0, 0, 0],
                    ..PressUniforms::default()
                };
                trenches::press_at(&twin.texels, &uniforms, everywhere, Vec3::new(x, y, z)).0
            };
            walk(&mut twin, Vec3::X, ground);
            assert!(read(&twin, 0.0, ground, 0.0) > 0.4, "{ground}");
            assert_eq!(read(&twin, 0.0, bridge, 0.0), 0.0, "{ground}: nobody walked the bridge");
            assert!(read(&twin, 0.0, ground + 0.8, 0.0) > 0.4, "{ground}: a slope's rise is the same ground");
            walk(&mut twin, Vec3::Z, bridge);
            for z in [-1.5, 0.0, 1.5] {
                assert!(read(&twin, 0.0, bridge, z) > 0.4, "{ground}, {z}: the bridge's trench");
                assert_eq!(read(&twin, 0.0, ground, z), 0.0, "{ground}, {z}: nothing of it on the ground");
            }
            assert!(read(&twin, 1.4, ground, 0.0) > 0.4, "{ground}: the ground's trench beside the bridge");
            assert_eq!(read(&twin, 1.4, bridge, 0.0), 0.0, "{ground}");
            walk(&mut twin, Vec3::X, ground);
            assert!(read(&twin, 0.0, ground, 0.0) > 0.4, "{ground}: walked again");
        }
    }

    /// Two bodies over one another in one frame: the nearest the eye's surface holds the place, whichever is listed
    /// first and however deep the other presses.
    #[test]
    fn the_nearest_bodys_surface_holds_the_place() {
        let on = |height: f32, radius: f32| {
            let base = Vec3::new(0.0, height + radius, 0.0);
            let footing = crate::Footing::On(height);
            CharacterBody::capsule(base, base + Vec3::Y, radius).with_footing(footing)
        };
        let (person, giant) = (on(3.0, 0.3), on(0.0, 0.8));
        for (eye, nearest) in [(4.6, 3.0), (-1.0, 0.0)] {
            for bodies in [[person, giant], [giant, person]] {
                let mut twin = Twin::new();
                twin.frame(1.0, Vec3::new(0.0, eye, 0.0), &bodies, 0.0, false);
                let under = twin.texels[0];
                assert!(under.units > 0);
                assert_eq!(under.height, press_height(nearest), "eye at {eye}: {under:?}");
            }
        }
    }

    /// The texels `rect` takes ([`PressUniforms::rect`]) in a square of `n` a side, as `cs_snow_press` walks them:
    /// each once at most, or the test fails.
    fn covered(rect: [u32; 4], n: u32) -> Vec<[u32; 2]> {
        let [first, top, words, rows] = rect;
        let mut taken = vec![false; (n * n) as usize];
        let mut texels = Vec::new();
        for row in 0..rows {
            for word in 0..words {
                let (x, z) = (2 * ((first + word) & (n / 2 - 1)), (top + row) & (n - 1));
                for texel in [[x, z], [x + 1, z]] {
                    let at = (texel[1] * n + texel[0]) as usize;
                    assert!(!std::mem::replace(&mut taken[at], true), "{texel:?} taken twice by {rect:?}");
                    texels.push(texel);
                }
            }
        }
        texels
    }

    /// `texels` refilled by `uniforms` over `rect` alone.
    fn refilled(texels: &[PressTexel], uniforms: &PressUniforms, rect: [u32; 4]) -> Vec<PressTexel> {
        let n = uniforms.counts[0];
        let mut next = texels.to_vec();
        for texel in covered(rect, n) {
            let at = (texel[1] * n + texel[0]) as usize;
            next[at] = press_texel(texels[at], texel, uniforms);
        }
        next
    }

    /// M6 V8d: the rectangle laid on the square's texels: nothing where nothing is pressed, the whole square on a
    /// frame that starts it over, a whole side where the cells span one, and across the wrap each texel once, every
    /// cell either bound holds among them.
    #[test]
    fn the_refills_rectangle_takes_each_texel_it_must_once() {
        let n = GRID.texels;
        let size = GRID.texel_metres();
        let mut uniforms = PressUniforms {
            origin: [-64, -64, -64, -64],
            grid: [size, 1.0 / 60.0, 0.0, 0.0],
            counts: [n, 0, 0, 0],
            ..PressUniforms::default()
        };
        assert_eq!(refill_rect(&uniforms, trenches::NOWHERE, trenches::NOWHERE), [0; 4]);
        uniforms.counts[2] = 1;
        assert_eq!(refill_rect(&uniforms, trenches::NOWHERE, trenches::NOWHERE), whole(n), "starting over");
        uniforms.counts[2] = 0;
        let everywhere = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
        assert_eq!(refill_rect(&uniforms, everywhere, trenches::NOWHERE), whole(n));
        // About x = 0, cell 0 is texel 0: a rectangle from x = -1 to 1.3 crosses the wrap. The cells from -4 to 5,
        // the words from texel 124's to texel 5's: 62 to 2, five words; the rows from z = 2 to 2.6, cells 8 to 10.
        let pressed = [-1.0, 2.0, 1.3, 2.6];
        let rect = refill_rect(&uniforms, trenches::NOWHERE, pressed);
        assert_eq!(rect, [62, 8, 5, 3]);
        let texels = covered(rect, n);
        for x in -4..=5 {
            for z in 8..=10 {
                let texel = crate::grass_trail::texel_of([x, z], [-64, -64], n).expect("in the square");
                assert!(texels.contains(&texel), "cell ({x}, {z})");
            }
        }
        // What the last frame held lies on its square's cells, what this frame presses on this one's. The eye moves
        // 10 cells east: a press held at x = -15.9 m (cells -64 and -63, which leave the square, so their texels 64
        // and 65 come in holding cells 64 and 65) is one word, texels 64 and 65, to start at rest; with what's
        // pressed at x = 18.1 m (cell 72) the cells run from -64 to 72, more than a side, so the whole side.
        uniforms.origin = [-54, -64, -64, -64];
        let held = [-15.9, 2.0, -15.6, 2.1];
        let far = [18.1, 2.0, 18.2, 2.1];
        assert_eq!(refill_rect(&uniforms, held, trenches::NOWHERE), [32, 8, 1, 1]);
        assert_eq!(refill_rect(&uniforms, trenches::NOWHERE, far), [36, 8, 1, 1], "cell 72 is texel 72");
        assert_eq!(refill_rect(&uniforms, held, far), [0, 8, n / 2, 1]);
        // Past both squares, nothing.
        assert_eq!(refill_rect(&uniforms, [40.0, 0.0, 41.0, 1.0], [-40.0, 0.0, -39.0, 1.0]), [0; 4]);
    }

    /// M6 V8d: the refill over its rectangle leaves the press as the refill over the whole square does, texel for
    /// texel, on every frame of a walk of two bodies with snow starting, stopping and starting again, the eye
    /// following one of them across the square's wrap and jumping half a square and a whole one, frames lost one and
    /// two in a row, two zone changes, a frame with no view and the clock running back; and it takes a small part of
    /// the square's texels.
    #[test]
    fn the_rectangle_refills_the_press_as_the_whole_square_does() {
        let n = GRID.texels;
        let size = GRID.texel_metres();
        let mut frames = PressFrames::default();
        let mut marks = TrenchMarks::default();
        let mut whole_press = vec![PressTexel::default(); (n * n) as usize];
        let mut press = whole_press.clone();
        let (mut whole_texels, mut texels, mut skipped, mut holding) = (0u64, 0u64, 0, 0);
        let mut time = 10.0;
        let mut jump = Vec3::ZERO;
        for step in 0..900u32 {
            time = if step == 720 { time - 2.0 } else { time + 1.0 / 60.0 };
            jump += match step {
                300 => Vec3::new(16.0, 0.0, 3.0),
                500 => Vec3::new(-41.0, 0.0, 37.0),
                _ => Vec3::ZERO,
            };
            let t = step as f32 / 60.0;
            let walker = Vec3::new(2.5 * t - 6.0, 0.0, 3.0 * (0.9 * t).sin()) + jump;
            let wanderer = Vec3::new(1.5 * (0.7 * t).cos(), 0.0, 1.4 * t - 4.0) + jump;
            let eye = walker + Vec3::new(0.0, 1.6, -4.0);
            let hop = if (400..430).contains(&step) { 0.05 * (step - 400) as f32 } else { 0.0 };
            let mut bodies = vec![body(walker.x, walker.z)];
            if !(560..640).contains(&step) {
                let at = wanderer + Vec3::Y * hop;
                bodies.push(CharacterBody::capsule(at, at + Vec3::Y * 1.4, 0.45));
            }
            if (180..260).contains(&step) || step >= 790 {
                bodies.clear();
            }
            let snowfall = match step {
                0..100 => 0.0,
                100..400 => 0.6,
                400..600 => 1.0,
                600..700 => 0.0,
                _ => 0.3,
            };
            if step == 650 || step == 800 {
                frames.reset();
            }
            if step == 760 {
                // No main view: nothing refilled, and the next frame carries on from the last.
                continue;
            }
            let held = marks.bounds(size);
            let frame = frames.frame(&GRID, time, eye, &bodies, snowfall);
            marks.frame(&frame.uniforms, &GRID);
            let rect = refill_rect(&frame.uniforms, held, marks.bounds(size));
            if [50, 51, 250, 301, 499, 651].contains(&step) {
                frames.frame_lost();
                marks.frame_lost();
                continue;
            }
            marks.frame_ran();
            if !frame.writes() {
                continue;
            }
            let narrowed = PressFrame { uniforms: PressUniforms { rect, ..frame.uniforms }, ..frame };
            whole_texels += u64::from(frame.texels());
            texels += u64::from(narrowed.texels());
            skipped += u32::from(narrowed.texels() == 0);
            whole_press = refilled(&whole_press, &frame.uniforms, frame.uniforms.rect);
            press = refilled(&press, &frame.uniforms, rect);
            assert!(press == whole_press, "step {step}: {rect:?}");
            holding += u32::from(press.iter().any(|texel| texel.units > 0));
        }
        eprintln!(
            "{texels} texels refilled against {whole_texels}, {skipped} frames that write taking none, {holding} \
             holding a press"
        );
        assert!(holding > 600, "{holding} frames holding a press");
        assert!(texels * 4 < whole_texels, "{texels} texels refilled against {whole_texels}");
        assert!(skipped > 90, "{skipped} frames that write took no texel: snow falling on nothing pressed");
    }

    #[test]
    fn heavier_and_faster_bodies_press_deeper_and_the_air_presses_nothing() {
        let eye = Vec3::ZERO;
        let mut frames = PressFrames::default();
        let big = |x: f32| CharacterBody::capsule(Vec3::new(x, 0.0, 2.0), Vec3::new(x, 2.0, 2.0), 0.8);
        frames.frame(&GRID, 0.0, eye, &[body(0.0, 0.0), big(3.0)], 0.0);
        let frame = frames.frame(&GRID, 0.1, eye, &[body(0.6, 0.0), big(3.0)], 0.0).uniforms;
        let depth =
            |x: f32| frame.bodies.iter().find(|b| (b.base[0] - x).abs() < 1e-3).expect("a body").motion[2];
        // The walker, at 6 m/s, pushes fully: 0.3 / 0.4 deep. The big body standing: 0.6 * 0.8 / 0.4, capped at 1.
        assert!((depth(0.6) - 0.75).abs() < 1e-5, "{frame:?}");
        assert_eq!(depth(3.0), 1.0);
        // Falling from 3 m presses nothing until it lands.
        let mut frames = PressFrames::default();
        let at = |y: f32| CharacterBody::capsule(Vec3::new(0.0, y, 0.0), Vec3::new(0.0, y + 1.4, 0.0), 0.3);
        frames.frame(&GRID, 0.0, eye, &[at(3.0)], 0.0);
        assert_eq!(frames.frame(&GRID, 0.1, eye, &[at(2.4)], 0.0).uniforms.counts[1], 0);
        let landed = frames.frame(&GRID, 0.2, eye, &[at(2.4)], 0.0).uniforms;
        assert_eq!((landed.counts[1], landed.bodies[0].motion[2]), (1, 1.0));
    }

    #[test]
    fn a_disabled_press_reads_rest() {
        let mut uniforms = PressUniforms::default();
        let held = PressTexel { units: 100, height: 7 };
        assert_eq!(press_texel(held, [3, 0], &uniforms), PressTexel::default());
        uniforms.counts[0] = 4;
        uniforms.origin = [-2; 4];
        uniforms.grid[0] = 1.0;
        assert_eq!(press_texel(held, [3, 0], &uniforms), held);
    }

    #[test]
    fn the_shaders_keep_the_heights_numbers() {
        for source in [include_str!("../shaders/snow_press.wgsl"), include_str!("../shaders/trench.wgsl")] {
            let steps = format!("const PRESS_HEIGHT_STEPS: f32 = {HEIGHT_STEPS:?};");
            let same = format!("const PRESS_SAME_SURFACE: u32 = {}u;", (SAME_SURFACE * HEIGHT_STEPS) as u32);
            assert!(source.contains(&steps) && source.contains(&same), "{steps} {same}");
        }
    }

    #[test]
    fn snowfall_is_the_snow_layers_density() {
        use sapphire_look::Precipitation;
        let mut frame = PrecipitationFrame::default();
        assert_eq!(snowfall(&frame), 0.0);
        let layer = |kind, density| Some(Precipitation { kind, density, size: 1.0, speed: 1.0 });
        frame.layers[0] = layer(PrecipitationKind::Rain, 0.8);
        assert_eq!(snowfall(&frame), 0.0, "rain fills nothing");
        for density in [f32::INFINITY, f32::NAN, -1.0] {
            frame.layers[1] = layer(PrecipitationKind::Snow, density);
            assert_eq!(snowfall(&frame), 0.0);
        }
        frame.layers[1] = layer(PrecipitationKind::Snow, 0.4);
        assert_eq!(snowfall(&frame), 0.4);
        frame.layers[0] = layer(PrecipitationKind::Snow, 0.9);
        assert_eq!(snowfall(&frame), 1.0);
    }

    #[test]
    fn settings_validate_and_size_the_press() {
        let desktop = SnowPressSettings::default();
        assert!(desktop.validate().is_ok());
        assert_eq!(
            desktop.bytes(),
            1024 * 1024 + 512,
            "the trenches' buffer: its header, then 512² texels of two bytes and their heights of two"
        );
        assert_eq!(SnowPressSettings { texels: 256, relief: 1, ..desktop }.bytes(), 256 * 1024 + 512);
        assert_eq!(SnowPressSettings::OFF.bytes(), 0);
        assert!(SnowPressSettings { texels: 300, ..desktop }.validate().is_err());
        assert!(SnowPressSettings { texels: 64, ..desktop }.validate().is_err(), "under the range");
        assert!(SnowPressSettings { relief: 5, ..desktop }.validate().is_err());
        assert_eq!(desktop.trench_constant(), Some((trenches::CONSTANT, 5.0)));
        assert_eq!(SnowPressSettings::OFF.trench_constant(), None);
        let grid = desktop.grid(&GrassTrailSettings::default());
        assert_eq!((grid.texels, grid.extent, grid.texel_metres()), (512, 32, 0.0625));
    }
}
