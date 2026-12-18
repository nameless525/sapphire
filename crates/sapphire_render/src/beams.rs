//! Light beams (M6 V10, spec §5.12 "Light beams"): a soft cone of light hanging in the air along a lamp's or a
//! window's light, the way a night zone in the reference games is drawn by its lamps.
//!
//! # What a beam is
//!
//! The packet's [`FramePacket::beams`](crate::FramePacket) lists the frame's beams, each a [`Beam`] the stage
//! resolved from a light marked with one (R4): where it starts, along what axis, how wide at its light and at what
//! half angle, how far it reaches, how soft its edge is, and its light, the light's colour × intensity as time of
//! day lights the lamp × the beam's strength. A beam whose light is out (a lamp by day) draws nothing.
//!
//! # Which draw
//!
//! A tier's cap ([`BeamSettings::cap`], `tiers.ron`: 8, 8, 4 and 2) is that many slots of view, not a count of
//! beams drawn. A frame keeps the beams in the main view that weigh most, their light's luminance over one plus the
//! square of their distance from the eye (the nearest and brightest first), each claiming its share inside the view
//! of a slot, so a walk past a row of lamps keeps those about it and the cap blinks none on or off, short of the cut
//! at 16 drawn (`choose`). Continuous isn't slow: in a fast turn a far beam's bound crosses the view's edge within a
//! frame (beyond about 150 m for the walk's lamps at 90°/s), and its share follows it.
//!
//! **Can't yet: three or more near a tie.** A beam's claim starts after the claims standing before it, which is
//! right for two near a tie (half and half) but not for three or more within a quarter of each other's weight:
//! exact ties wholly in view draw nothing at twice the cap and one more or beyond, and all whole at twice the cap
//! less one; near-ties fill anywhere between: at a cap of 2, three fill about three slots, five 0.2 to 1.3, seven
//! almost none. The case a player sees is a ring of lamps about the eye on Mobile-Low, five or so in view at one
//! distance: their beams fade, never blink. Widening a near-tie's claim
//! by the beams it ties with would give each of M tied the room left over M, at the cost of every near-tied beam
//! drawing; that is the possible follow-up.
//!
//! # How it draws
//!
//! **One instanced draw** of `beams.wgsl`, every kept beam an instance of one pipeline: a cone of 24 sides built
//! from the vertex index, capped at both ends, wide enough to hold the round cone. Each pixel of its hull marches
//! the eye's ray through the round cone in twelve steps, between where the ray enters and leaves it, found
//! analytically (never before the near plane), so a beam draws whole with the eye inside its hull or its cone;
//! after the resolve the hull draws its back faces alone, one a pixel, and in the main pass its front faces from
//! outside and its back faces from inside or near it, as its depth test would hide a back face behind anything in
//! the hull. That pass has no scene depth to end the march at: from inside, a surface in the hull loses the beam
//! along its pixels' whole ray, the part in front of it too; from outside, the light behind it is added over it;
//! and its pixels jump between the two as the eye crosses the margin. The light gathered is the beam's light × its
//! density (soft toward its edge by its softness and fading along its length) × the air's scatter, which the
//! frame's fog thickens where it is dense (its near layer's and its height layer's extinction at the march's middle,
//! and its fog volumes' mean over the march, never editing `fogged_pixel`), and dimmed by the fog in front. It adds
//! light, keeping scene color's alpha (post's character mask), so it blooms as a lantern's light does.
//!
//! **Under temporal AA, after the resolve,** beside the effects and the rain, never in the history, unjittered:
//! the renderer's one predicate for drawing there holds on a frame with beams. It tests the scene prepass's depth
//! by hand, and its march ends at the surface behind the pixel. **Without it** (the phones, `--aa msaa`), at the
//! end of the main pass after the rain, against its depth, its march to the cone's far side. Each renderer builds
//! the one of the two its antialiasing draws through, and only when a load declares beams (a zone that has them)
//! or a frame first has one: a zone without beams builds and draws nothing new.
//!
//! # Fog volumes (M6 V17)
//!
//! The frame's fog volumes in front of a beam dim it, as they dim what stands beside it, and those it crosses thicken
//! it. Beams walk the volumes themselves rather than through `fog_ray`, and **once a vertex, not once a pixel**
//! (M6 V17b): per pixel the walk cost more than V17's kill line on Desktop-High at 1440p, a pixel walking the 1.7
//! volumes its beam names on the valley's walk and its ray crossing 88% of them, so no early-out could pay for it.
//!
//! - **At the axis, ring by ring** (`beam_axis_volumes` in `beams.wgsl`): the hull has 9 rings, 8 segments along its
//!   length, and each vertex meets each volume once at its ring's middle on the beam's axis: their depth from the eye
//!   to that point (`fog_volume_path`'s to the bit at that point) and their density there. The hull carries both
//!   linearly between rings, so a pixel dims and thickens by the stretch of axis its face covers, an edge along the
//!   beam reading within a segment (half a metre on the nature zone's 4 m lamps); a pixel pays one interpolated pair
//!   and an exponential. Within a segment the blend is linear, so a volume thinner than a segment that falls between
//!   two rings is missed or caught in part; the count is fixed, so a segment is an eighth of the beam (2.5 m on a
//!   20 m beam). The depth runs from the eye to the axis rather than along the pixel's ray, so with the eye inside the
//!   beam a sideways pixel mixes two directions.
//! - **Only the volumes a beam names.** Each beam carries a bit for every drawn volume that reaches the hull of the eye
//!   and its cone (`named`); a beam with none skips the walk, and draws as without volumes, to the bit.
//! - **How much a tier takes** is [`BeamFogVolumes`](crate::BeamFogVolumes): off, dimmed alone, or thickened too.
//!   Every tier takes them in full.
//!
//! Darkness (M6 V3) takes the fog's light and no light through it, so a lantern's beam in a cave's dark reads as the
//! lantern does. The pipeline is built with the constants where a load declares volumes, otherwise again on the first
//! frame with one (`BeamDraw::set_fog`); without them it draws as it did. The same constants bring the water's fog
//! (`FOG_UNDER_WATER`), so a beam seen from under water dims as the world does.
//!
//! # Counters (R9)
//!
//! [`BeamStats`] in `RenderStats::beams`: the beams the packet offered, those drawn, whether they drew after the
//! resolve and the pipelines built. Their GPU time is [`PASS`] under temporal AA on a frame where they draw there
//! alone, and the shared pass's otherwise (`after_resolve`, M6 Y5c); in the main pass its time is the main pass's.

use std::sync::{Mutex, PoisonError};

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::bounds::Sphere;
use crate::counts::PassCounts;
use crate::fog::GpuFogVolumes;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};
use crate::view_cull::Frustum;

/// The pass in the frame graph, for GPU timings, under temporal AA on a frame where the beams alone draw after the
/// resolve; with other families they share a pass named for them all (M6 Y5c,
/// [`after_resolve::shared_pass`](crate::after_resolve::shared_pass)).
pub const PASS: &str = "beams";

/// The pipeline constant that has it draw after temporal AA's resolve.
const AFTER_RESOLVE_CONSTANT: &str = "BEAMS_AFTER_RESOLVE";

/// The largest cap on any tier, in slots of view; a frame can draw more beams than its cap (at most 16, `choose`).
pub const MAX_CAP: usize = 8;

/// A beam's vertices where its pipeline takes fog volumes (`beams.wgsl`'s `BEAM_VERTICES`): 24 sides of two triangles in
/// each of 8 segments along its length (M6 V17b: its volumes are taken at each ring), and two caps of 24.
const VERTICES: u32 = 1296;
/// A beam's vertices where its pipeline takes none: one segment, as it drew before M6 V17b. (Where it takes them, a
/// beam that names none also draws one segment, its other vertices folded to a point.)
const VERTICES_WITHOUT_VOLUMES: u32 = 288;

/// The widest half angle a beam draws at, radians: past it the cone reads as no beam.
pub const MAX_HALF_ANGLE: f32 = 1.4;

/// One beam of the frame (see the [module docs](self#what-a-beam-is)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beam {
    /// Where it starts, its light's position, world space.
    pub position: Vec3,
    /// Along what it reaches (need not be unit length).
    pub direction: Vec3,
    /// Its half angle, radians, above 0 and at most [`MAX_HALF_ANGLE`].
    pub half_angle: f32,
    /// How wide it is at its light, metres.
    pub radius: f32,
    /// How far it reaches, metres.
    pub length: f32,
    /// How far in from its edge it fades: 0 hard, 1 soft from its axis.
    pub softness: f32,
    /// Its light, linear RGB: its light's colour × intensity × its strength.
    pub light: Vec3,
}

impl Beam {
    /// Whether it can draw anything: finite, a direction, a cone, a length and some light.
    fn drawable(&self) -> bool {
        let finite = self.position.is_finite()
            && self.direction.is_finite()
            && self.light.is_finite()
            && [self.half_angle, self.radius, self.length, self.softness]
                .iter()
                .all(|value| value.is_finite());
        finite
            && self.direction != Vec3::ZERO
            && self.half_angle > 0.0
            && self.half_angle <= MAX_HALF_ANGLE
            && self.radius >= 0.0
            && self.length > 0.0
            && luminance(self.light) > 0.0
    }

    /// Keep the usual rounding for ordinary directions. Rescale when squaring a
    /// finite nonzero direction would overflow or underflow.
    fn axis(&self) -> Vec3 {
        self.direction
            .try_normalize()
            .unwrap_or_else(|| (self.direction / self.direction.abs().max_element()).normalize())
    }

    /// The sphere that holds its cone.
    fn bound(&self) -> Sphere {
        let axis = self.axis();
        let far = self.radius + self.length * self.half_angle.tan();
        let half = 0.5 * self.length;
        Sphere { center: self.position + axis * half, radius: (half * half + far * far).sqrt() }
    }

    /// What it weighs for a place in the frame (see the [module docs](self#which-draw)): its light's luminance
    /// over one plus the square of the distance from `eye` to its light.
    fn weight(&self, eye: Vec3) -> f32 {
        luminance(self.light) / (1.0 + self.position.distance_squared(eye))
    }
}

/// Rec. 709 luminance of linear RGB, negative channels as 0.
fn luminance(light: Vec3) -> f32 {
    light.max(Vec3::ZERO).dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// A tier's light beams (M6 V10, `tiers.ron`): its slots of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct BeamSettings {
    /// The beams' slots of view, at most [`MAX_CAP`]: each beam claims its share inside the view of one, so a
    /// frame draws about this many, more while beams straddle the view's edge or stand near a tie (at most 16). 0
    /// draws none.
    pub cap: u32,
}

impl Default for BeamSettings {
    /// Desktop-High's.
    fn default() -> Self {
        Self { cap: 8 }
    }
}

impl BeamSettings {
    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if self.cap as usize > MAX_CAP {
            return Err(("beams.cap", "must be within 0..=8"));
        }
        Ok(())
    }
}

/// The frame's beams (rule R9), in [`RenderStats::beams`](crate::RenderStats).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BeamStats {
    /// Beams the packet offered that could draw: lit, whole and in the main view.
    pub offered: u32,
    /// Beams drawn, one instanced draw: about the tier's cap, more while kept beams straddle the view's edge or
    /// beams near a tie share places (three tied at a cap of 2 draw three whole), fewer when many tie (`choose`), at
    /// most 16.
    pub drawn: u32,
    /// 1 on a frame they drew after temporal AA's resolve (in the one render pass there since M6 Y5c,
    /// `after_resolve`), 0 where the beams draw at the end of the main pass or none draw.
    pub passes: u32,
    /// Pipelines built for it: 0 until a load declares it or a frame first has a beam, then 1.
    pub pipelines: u32,
}

/// One beam as the draw reads it (WGSL `GpuBeam`, 64 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuBeam {
    apex: [f32; 4],
    axis: [f32; 4],
    cone: [f32; 4],
    color: [f32; 4],
}

impl GpuBeam {
    /// `beam`, with the fog volumes it walks, a bit each ([`named`]).
    fn new(beam: &Beam, volumes: u32) -> Self {
        let axis = beam.axis();
        let tan = beam.half_angle.tan();
        let radius = beam.radius.max(0.0);
        Self {
            apex: beam.position.extend(radius).to_array(),
            axis: axis.extend(beam.length).to_array(),
            cone: [tan, beam.softness.clamp(0.0, 1.0), radius / tan, 0.0],
            // A count the float holds exactly: at most `FOG_VOLUME_SLOTS` bits.
            color: beam.light.max(Vec3::ZERO).extend(volumes as f32).to_array(),
        }
    }
}

/// How much more a beam must weigh to stand wholly before another in the cap's order: a quarter. Nearer than that
/// the two share their places by the log of their weights' ratio, half and half at a tie, so two trading the cap's
/// last place (a walk along a row of lamps) cross-fade rather than blink.
pub(crate) const CAP_FADE: f32 = 0.25;

/// The most beams a frame draws, twice the largest cap: a cut, not a bound. Beyond the cap a frame draws what kept
/// beams' parts out of view leave room for, and beams near a tie share places (three tied at a cap of 2 draw three
/// whole); past this the lightest are cut, which steps a beam, perhaps one wholly in view. In strict order that
/// takes 17 less the cap beams straddling the view's edge; with near-ties as few as one (sixteen tied at a cap of 8
/// and one heavier straddler).
pub(crate) const DRAWN_ROOM: usize = 2 * MAX_CAP;

/// The beams [`choose`] holds room for: two zones' 32 each (`sapphire_zone`'s cap), as a trip offers both.
const KEPT_ROOM: usize = 64;

/// How far a beam whose weight's log is `heavier` stands before one whose is `lighter` in the cap's order, 0 to 1:
/// wholly once it weighs a quarter more ([`CAP_FADE`]), half at a tie, by the log of their ratio between; so
/// `ahead(a, b) + ahead(b, a)` is 1. A weight of 0 (a log of −∞) stands behind any other, and two of 0 tie (their
/// difference is NaN, as is two infinite weights'), never dividing by it.
fn ahead(heavier: f32, lighter: f32) -> f32 {
    let apart = heavier - lighter;
    if apart.is_nan() { 0.5 } else { (0.5 + apart / (2.0 * (1.0 + CAP_FADE).ln())).clamp(0.0, 1.0) }
}

/// One beam [`choose`] keeps: its share of its light, its bound's share inside the view
/// ([`Frustum::inside_share`]), its index in the packet, and its weight from the eye with the weight's log.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Kept {
    pub(crate) share: f32,
    pub(crate) inside: f32,
    pub(crate) index: usize,
    pub(crate) weight: f32,
    pub(crate) log_weight: f32,
}

impl Kept {
    fn new(index: usize, weight: f32, inside: f32) -> Self {
        Self { share: 0.0, inside, index, weight, log_weight: weight.ln() }
    }
}

/// The beams a frame draws from `beams`, into `kept`, heaviest first (ties by the packet's order): those that can
/// draw and that `frustum` doesn't exclude, with a share of their light; with their count offered.
///
/// The cap is `cap` slots of view. Each beam claims its share inside the view of a slot, in the order of its weight
/// from `eye` (luminance over one plus the squared distance), and draws whole while the slots the beams before it
/// claimed leave room for its claim, by the room left once they don't, and not once they run out. Beams within
/// [`CAP_FADE`] of each other's weight stand partly before each other ([`ahead`]), so a swap in the order is a
/// cross-fade, half and half at a tie. So every share is continuous in the eye, the view and the beams, and the
/// cap blinks no beam on or off, short of the cut at [`DRAWN_ROOM`]:
///
/// - a beam leaving the view gives up its slot as its bound crosses the edge, whatever it weighs, and the first one
///   the cap leaves out comes in by what it gives up (the walk's passing lamp outweighs the next beam about 450
///   times, and the next one comes in over the frames the passing one takes to cross);
/// - a beam entering the view takes its slot as it crosses, never reordering the others;
/// - two trading the last place cross-fade.
///
/// Continuous isn't slow: in a fast turn a far beam's bound crosses the edge within a frame, and its share with it.
/// Those drawn are about the cap: more while kept beams' parts out of view leave room, and under near-ties, which
/// fill the slots wrongly for three or more (the module's "Can't yet"); at most [`DRAWN_ROOM`], the lightest past it
/// cut; counted in [`BeamStats::drawn`]. Stateless: a frame is a function of its packet. A beam with nothing inside
/// isn't kept.
pub(crate) fn choose(beams: &[Beam], eye: Vec3, frustum: &Frustum, cap: usize, kept: &mut Vec<Kept>) -> u32 {
    kept.clear();
    kept.extend(beams.iter().enumerate().filter_map(|(index, beam)| {
        if !beam.drawable() {
            return None;
        }
        let bound = beam.bound();
        (!frustum.excludes(&bound)).then(|| Kept::new(index, beam.weight(eye), frustum.inside_share(&bound)))
    }));
    let offered = kept.len() as u32;
    share_out(kept, cap);
    keep_drawn(kept);
    offered
}

/// Keeps those of `kept` with a share, heaviest first (ties by the packet's order, so a frame is a function of its
/// packet), and cuts the lightest past [`DRAWN_ROOM`].
fn keep_drawn(kept: &mut Vec<Kept>) {
    kept.retain(|beam| beam.share > 0.0);
    kept.sort_unstable_by(|a, b| b.weight.total_cmp(&a.weight).then(a.index.cmp(&b.index)));
    kept.truncate(DRAWN_ROOM);
}

/// Gives each of `kept` its share of its light by its claim on `cap` slots: its share inside the view, after the
/// claims of those standing before it ([`ahead`]).
fn share_out(kept: &mut [Kept], cap: usize) {
    let cap = cap.min(MAX_CAP) as f32;
    for at in 0..kept.len() {
        let this = kept[at];
        if this.inside <= 0.0 {
            continue;
        }
        let before: f32 = kept
            .iter()
            .enumerate()
            .filter(|&(other, _)| other != at)
            .map(|(_, other)| other.inside * ahead(other.log_weight, this.log_weight))
            .sum();
        kept[at].share = ((cap - before) / this.inside).clamp(0.0, 1.0);
    }
}

/// The drawn fog `volumes` that may stand in front of `beam` or over it as seen from `eye` (M6 V17), a bit for each
/// slot: those that reach the hull of the eye and the sphere that holds its cone. Never leaves out one that does: in a
/// volume's own frame that hull lies within the sphere's radius of the segment from the eye to its middle, so a box
/// grown by the radius, and an ellipsoid grown by the radius's share of its least extent, miss the segment only where
/// the volume misses the hull.
pub(crate) fn named(volumes: &GpuFogVolumes, beam: &Beam, eye: Vec3) -> u32 {
    let bound = beam.bound();
    let reaches = |slot: &usize| {
        let volume = &volumes.volumes[*slot];
        let extents = Vec3::from_slice(&volume.extents[..3]);
        let [cos, sin, is_box, _] = volume.turn;
        let own = |point: Vec3| {
            let v = point - Vec3::from_slice(&volume.center[..3]);
            Vec3::new(cos * v.x - sin * v.z, v.y, sin * v.x + cos * v.z)
        };
        let (from, to) = (own(eye), own(bound.center));
        let grown = extents + bound.radius;
        if !segment_meets_box(from / grown, to / grown) {
            return false;
        }
        is_box > 0.5 || {
            // The segment's nearest point to the centre, where the ellipsoid is the unit sphere.
            let (from, to) = (from / extents, to / extents);
            let along = to - from;
            let at = (-from.dot(along) / along.length_squared().max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
            (from + along * at).length() <= 1.0 + bound.radius / extents.min_element()
        }
    };
    (0..volumes.count() as usize).filter(reaches).fold(0, |bits, slot| bits | 1 << slot)
}

/// Whether the segment between two points meets the cube from -1 to 1.
fn segment_meets_box(from: Vec3, to: Vec3) -> bool {
    let along = to - from;
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for axis in 0..3 {
        if along[axis].abs() < f32::MIN_POSITIVE {
            if from[axis].abs() > 1.0 {
                return false;
            }
            continue;
        }
        let (a, b) = ((-1.0 - from[axis]) / along[axis], (1.0 - from[axis]) / along[axis]);
        (enter, leave) = (enter.max(a.min(b)), leave.min(a.max(b)));
    }
    enter <= leave
}

/// The pass's pipeline and the beams' uniforms, made when a load declares beams or the first frame with one.
#[derive(Debug)]
pub(crate) struct BeamDraw {
    device: wgpu::Device,
    builds: PipelineBuilds,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::RenderPipeline,
    /// What its pipeline is built for, kept for a rebuild.
    key: PipelineKey,
    uniforms: wgpu::Buffer,
    /// The frame's beams: how many draw, and how many the packet offered.
    drawn: u32,
    offered: u32,
    /// What [`choose`] keeps, held so a frame allocates nothing: room for two zones' worth of beams during a trip.
    kept: Vec<Kept>,
    /// Those beams, each at its share of its light, until [`Self::write`].
    beams: Vec<Beam>,
    /// The group its draws last read and the depth view it was made with, made again only when that changes.
    bound: Mutex<Option<(Option<wgpu::TextureView>, wgpu::BindGroup)>>,
}

/// What the pass's one pipeline is built for (see the [module docs](self#how-it-draws)).
#[derive(Clone, Debug)]
pub(crate) struct PipelineKey {
    /// The main pass's sample count and depth format, which it draws against without temporal AA.
    pub target: (u32, wgpu::TextureFormat),
    /// Whether it draws after temporal AA's resolve.
    pub after_resolve: bool,
    /// The fog's constants, as [`beam_constants`](crate::fog::beam_constants) gives them (M6 V17).
    pub fog: Vec<(&'static str, f64)>,
}

impl BeamDraw {
    /// Builds its pipeline from `sources` on this thread, for `key`: after temporal AA's resolve if it says so, at the
    /// end of the main pass of its target's samples and depth otherwise. `frame_layout` and `view_layout` are the
    /// world's frame group's and the view's.
    pub(crate) fn new(
        device: &wgpu::Device,
        (frame_layout, view_layout): (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
        key: PipelineKey,
        sources: &ShaderSources,
        builds: &PipelineBuilds,
    ) -> Self {
        let after_resolve = key.after_resolve;
        let mut entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 8,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES),
            },
            count: None,
        }];
        if after_resolve {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: 11,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(PASS),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(PASS),
            bind_group_layouts: &[Some(frame_layout), Some(view_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = build_pipeline(device, &pipeline_layout, &key, sources, builds);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(PASS),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            device: device.clone(),
            builds: builds.clone(),
            layout,
            pipeline_layout,
            pipeline,
            key,
            uniforms,
            drawn: 0,
            offered: 0,
            kept: Vec::with_capacity(KEPT_ROOM),
            beams: Vec::with_capacity(DRAWN_ROOM),
            bound: Mutex::new(None),
        }
    }

    /// Takes the frame's beams: chooses those it draws, for [`Self::write`] to write.
    pub(crate) fn prepare(&mut self, beams: &[Beam], eye: Vec3, frustum: &Frustum, cap: u32) {
        profiling::scope!("BeamDraw::prepare");
        self.offered = choose(beams, eye, frustum, cap as usize, &mut self.kept);
        self.beams.clear();
        self.beams.extend(self.kept.iter().map(|kept| {
            let beam = beams[kept.index];
            Beam { light: beam.light * kept.share, ..beam }
        }));
        self.drawn = self.kept.len() as u32;
        if self.drawn == 0 {
            *self.bound.get_mut().unwrap_or_else(PoisonError::into_inner) = None;
        }
    }

    /// Writes the uniforms of the beams [`Self::prepare`] chose, each with those of the frame's drawn fog `volumes` it
    /// walks ([`named`]), once the frame has them; nothing on a frame that draws none.
    pub(crate) fn write(&self, queue: &wgpu::Queue, eye: Vec3, volumes: &GpuFogVolumes) {
        if self.drawn == 0 {
            return;
        }
        let mut gpu = [GpuBeam::default(); DRAWN_ROOM];
        for (slot, beam) in gpu.iter_mut().zip(&self.beams) {
            *slot = GpuBeam::new(beam, named(volumes, beam, eye));
        }
        queue.write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&gpu[..self.drawn as usize]));
    }

    /// Has the frame draw nothing.
    pub(crate) fn skip(&mut self) {
        (self.drawn, self.offered) = (0, 0);
        *self.bound.get_mut().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Where the lights of the beams this frame draws stand (each beam's `position`, its light's), with the share of
    /// its light each beam draws: the froxel grid leaves that share of those lights' air to their beams (M6 V14a,
    /// `froxels`' "One glow a lamp"), so a beam fading at the cap hands its light to the grid's halo as it fades.
    pub(crate) fn drawn_lights<'a>(&'a self, beams: &'a [Beam]) -> impl Iterator<Item = (Vec3, f32)> + 'a {
        let drawn = &self.kept[..self.drawn as usize];
        drawn.iter().filter_map(|kept| beams.get(kept.index).map(|beam| (beam.position, kept.share)))
    }

    /// Whether the frame has beams to draw.
    pub(crate) fn has_beams(&self) -> bool {
        self.drawn > 0
    }

    /// Whether it draws after temporal AA's resolve.
    pub(crate) fn after_resolve(&self) -> bool {
        self.key.after_resolve
    }

    /// The frame's counters.
    pub(crate) fn stats(&self) -> BeamStats {
        BeamStats {
            offered: self.offered,
            drawn: self.drawn,
            passes: u32::from(self.key.after_resolve && self.has_beams()),
            pipelines: 1,
        }
    }

    /// Its pipeline, to build from new sources (shader hot reload, off the frame thread: `shader_builds`), for
    /// [`Self::set_pipeline`] once every changed program built.
    pub(crate) fn rebuild(&self) -> Step<wgpu::RenderPipeline> {
        let (device, layout, builds) =
            (self.device.clone(), self.pipeline_layout.clone(), self.builds.clone());
        let key = self.key.clone();
        Box::new(move |sources, _| build_pipeline(&device, &layout, &key, sources, &builds))
    }

    /// A beam's vertices in its pipeline (M6 V17b): the rings along its length only where it takes fog volumes.
    fn vertices(&self) -> u32 {
        let volumes = self
            .key
            .fog
            .iter()
            .any(|&(name, level)| name == crate::fog::override_constant::BEAM_VOLUMES && level > 0.0);
        if volumes { VERTICES } else { VERTICES_WITHOUT_VOLUMES }
    }

    /// The fog's constants its pipeline takes (M6 V17).
    pub(crate) fn fog(&self) -> &[(&'static str, f64)] {
        &self.key.fog
    }

    /// Takes the fog's constants `fog` (M6 V17) and builds its pipeline again with them from `sources` on this thread,
    /// unless it has them.
    pub(crate) fn set_fog(&mut self, fog: Vec<(&'static str, f64)>, sources: &ShaderSources) {
        if self.key.fog != fog {
            self.key.fog = fog;
            self.pipeline = self.rebuild()(sources, &crate::shader_builds::Cancel::default());
        }
    }

    /// Takes in a pass a warm-up made for the same renderer, where this one was made before: its pipeline, where the
    /// load brought fog constants (M6 V17) this one's was built without.
    pub(crate) fn adopt(&mut self, warmed: Self) {
        if self.key.fog.iter().all(|constant| warmed.key.fog.contains(constant)) {
            (self.key, self.pipeline) = (warmed.key, warmed.pipeline);
        }
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: wgpu::RenderPipeline) {
        self.pipeline = pipeline;
    }

    /// The group its draws read: the beams and, after the resolve, the scene prepass's `depth`. Kept from the
    /// frame before while the depth's view is the same, made again when the transient pool hands out another.
    fn bind(&self, depth: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        let mut bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, group)) = bound.as_ref().filter(|(held, _)| held.as_ref() == depth) {
            return group.clone();
        }
        let mut entries =
            vec![wgpu::BindGroupEntry { binding: 8, resource: self.uniforms.as_entire_binding() }];
        if let Some(depth) = depth {
            entries.push(wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(depth),
            });
        }
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(PASS),
            layout: &self.layout,
            entries: &entries,
        });
        *bound = Some((depth.cloned(), group.clone()));
        group
    }

    /// Draws every beam into `pass`, groups 0 and 1 bound: one instanced call.
    fn draw_beams(&self, pass: &mut wgpu::RenderPass<'_>, group: &wgpu::BindGroup) -> PassCounts {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(2, group, &[]);
        let vertices = self.vertices();
        pass.draw(0..vertices, 0..self.drawn);
        PassCounts::call(self.drawn, u64::from(vertices / 3))
    }

    /// Draws at the end of the main pass, its view group bound as group 1: without temporal AA.
    pub(crate) fn draw_main(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) -> PassCounts {
        if self.key.after_resolve || !self.has_beams() {
            return PassCounts::default();
        }
        let group = self.bind(None);
        pass.set_bind_group(0, frame, &[]);
        self.draw_beams(pass, &group)
    }

    /// What draws it over temporal AA's frame, after the rain (the renderer's `after_resolve`): its group, made from
    /// the scene prepass's `depth` before the pass it draws in begins.
    pub(crate) fn bind_after(&self, depth: &wgpu::TextureView) -> BeamsAfter<'_> {
        BeamsAfter { draw: self, group: self.bind(Some(depth)) }
    }
}

/// What draws the beams over temporal AA's frame ([`BeamDraw::after_resolve`]).
#[derive(Debug)]
pub(crate) struct BeamsAfter<'a> {
    draw: &'a BeamDraw,
    group: wgpu::BindGroup,
}

impl BeamsAfter<'_> {
    /// Draws into `pass`, over what the rain drew. `frame` and `view` are groups 0 and 1.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        (frame, view): (&wgpu::BindGroup, &wgpu::BindGroup),
    ) -> PassCounts {
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, view, &[0]);
        self.draw.draw_beams(pass, &self.group)
    }
}

/// The beams' uniform buffer: [`DRAWN_ROOM`] of them.
const UNIFORM_BYTES: u64 = (size_of::<GpuBeam>() * DRAWN_ROOM) as u64;

/// What adds light over what's behind and keeps scene color's alpha (post's character mask).
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Builds the pass's one pipeline (see the [module docs](self#how-it-draws)).
fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    key: &PipelineKey,
    sources: &ShaderSources,
    builds: &PipelineBuilds,
) -> wgpu::RenderPipeline {
    let module = shaders::module(device, Program::Beams, sources);
    let ((samples, depth_format), after_resolve) = (key.target, key.after_resolve);
    let mut constants = vec![(AFTER_RESOLVE_CONSTANT, if after_resolve { 1.0 } else { 0.0 })];
    constants.extend_from_slice(&key.fog);
    let compilation_options =
        wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
    let depth_stencil = (!after_resolve).then(|| wgpu::DepthStencilState {
        format: depth_format,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        stencil: Default::default(),
        bias: Default::default(),
    });
    let samples = if after_resolve { 1 } else { samples };
    builds.render(
        device,
        PipelineFamily::Beams,
        &wgpu::RenderPipelineDescriptor {
            label: Some(PASS),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_beam"),
                compilation_options: compilation_options.clone(),
                buffers: &[],
            },
            // After the resolve its back faces alone, one a pixel; in the main pass both, `fs_beam` choosing
            // the front ones from outside the hull and the back ones from inside or near it.
            primitive: wgpu::PrimitiveState {
                cull_mode: after_resolve.then_some(wgpu::Face::Front),
                ..Default::default()
            },
            depth_stencil,
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if after_resolve { "fs_beam_resolved" } else { "fs_beam" }),
                compilation_options,
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_COLOR_FORMAT,
                    blend: Some(BLEND),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: builds.cache(),
        },
    )
}

#[cfg(test)]
mod tests {
    use glam::Mat4;

    use super::*;

    fn lamp(x: f32, brightness: f32) -> Beam {
        Beam {
            position: Vec3::new(x, 3.0, -10.0),
            direction: Vec3::NEG_Y,
            half_angle: 0.5,
            radius: 0.1,
            length: 2.5,
            softness: 0.6,
            light: Vec3::splat(brightness),
        }
    }

    /// Z3 2b (pillar 14): the beams' walk through the frame's fog volumes takes their depth from the eye to a point
    /// on the beam's axis (M6 V17b, `beam_axis_volumes`) as `fog_volume_path` does, equal to the bit, over random
    /// volumes, boxes and ellipsoids, turned and not, and random points: each case is two inputs, the eye and a
    /// start, then a direction and an end, the point lying halfway between.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_beams_depth_through_the_volumes_is_the_fogs_to_the_bit() {
        use crate::fog::{FOG_VOLUME_SLOTS, GpuFogVolume};
        use crate::gpu_types::FrameUniforms;
        use crate::shaders::{Program, ShaderSources, evaluate_on_gpu};

        let program = ShaderSources::compiled_in().program(Program::Beams);
        let wgsl = format!(
            "{program}
fn evaluate_volumes(eye: vec4<f32>, toward: vec4<f32>) -> vec4<f32> {{
    let count = frame.fog_volumes.count.x;
    let point = eye.xyz + toward.xyz * (0.5 * (eye.w + toward.w));
    let beams = beam_axis_volumes((1u << count) - 1u, eye.xyz, point);
    let to = point - eye.xyz;
    let distance = length(to);
    let dir = to / max(distance, 1e-4);
    var depth = 0.0;
    for (var i = 0u; i < count; i += 1u) {{
        depth += fog_volume_path(frame.fog_volumes.volumes[i], eye.xyz, dir, distance).depth;
    }}
    return vec4<f32>(beams.x, depth, 0.0, 0.0);
}}
"
        );
        let mut seed = 0x2545_f491_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let mut inputs = Vec::new();
        for _ in 0..256 {
            let eye = [next() * 40.0 - 20.0, next() * 10.0, next() * 40.0 - 20.0];
            let toward = Vec3::new(next() * 2.0 - 1.0, next() * 1.6 - 0.8, next() * 2.0 - 1.0).normalize();
            let start = next() * 10.0;
            inputs.push([eye[0], eye[1], eye[2], start]);
            inputs.push([toward.x, toward.y, toward.z, start + 1.0 + next() * 40.0]);
        }
        let mut differ = 0;
        for set in 0..6 {
            let mut volumes = GpuFogVolumes::default();
            let count = FOG_VOLUME_SLOTS.min(3 + set);
            volumes.count[0] = count as u32;
            for volume in &mut volumes.volumes[..count] {
                let yaw = if next() < 0.3 { 0.0 } else { next() * std::f32::consts::TAU };
                *volume = GpuFogVolume {
                    center: [next() * 30.0 - 15.0, next() * 6.0, next() * 30.0 - 15.0, 0.01 + next() * 0.1],
                    extents: [2.0 + next() * 12.0, 1.0 + next() * 5.0, 2.0 + next() * 12.0, next() * 3.0],
                    color: [0.6, 0.7, 0.8, if next() < 0.3 { 0.0 } else { next() * 0.5 }],
                    turn: [yaw.cos(), yaw.sin(), if next() < 0.5 { 1.0 } else { 0.0 }, 0.0],
                };
            }
            let frame = <FrameUniforms as Zeroable>::zeroed().with_fog_volumes(volumes);
            let results = evaluate_on_gpu(
                &wgsl,
                Some(bytemuck::bytes_of(&frame)),
                "evaluate_volumes(evaluate_inputs[id.x & ~1u], evaluate_inputs[id.x | 1u])",
                &inputs,
            );
            let mut reached = 0;
            for (case, result) in results.iter().step_by(2).enumerate() {
                reached += usize::from(result[1] > 0.0);
                if result[0].to_bits() != result[1].to_bits() {
                    differ += 1;
                    eprintln!(
                        "set {set} case {case}: the beams' {} against the fog's {}",
                        result[0], result[1]
                    );
                }
            }
            assert!(reached > 16, "set {set}: only {reached} rays reach a volume");
        }
        assert_eq!(differ, 0, "rays whose depth differs");
    }

    /// M6 V17b: the hull's rings take a beam's fog volumes along its length closely enough. Down a 4 m beam, at 256
    /// points, the value a pixel takes (each ring's depth and density at its middle on the axis, linear between rings)
    /// against the point's own walk (`fog_volume_path`'s depth to the bit at that point, and the volumes' density
    /// there): a box whose top face crosses the beam 3.2 m down, between two rings, from an eye outside it and one
    /// inside, and a 1 m ball wholly between the beam's ends, which both ends miss. The shader's 8 segments keep every
    /// gap inside its bound; 4 and 2 segments, the same walk with fewer rings, break at least one, so the bounds hold
    /// the rings' count and not only that a blend lies between its two ends.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_rings_take_a_beams_volumes_within_a_segment() {
        use crate::fog::GpuFogVolume;
        use crate::gpu_types::FrameUniforms;
        use crate::shaders::{Program, ShaderSources, evaluate_on_gpu};

        const SEGMENTS: &str = "const BEAM_SEGMENTS: u32 = 8u;";
        const STEPS: usize = 256;
        let source = ShaderSources::compiled_in()
            .program(Program::Beams)
            .replace("override BEAM_VOLUMES: u32 = 0u;", "override BEAM_VOLUMES: u32 = 2u;");
        assert!(source.contains(SEGMENTS), "the shader's segments are 8");
        let apex = [0.0, 6.0, 0.0, 4.0];
        let down = [0.0, -1.0, 0.0];
        // Each case's bounds on the gap from the point's own value: depth, then density, a share of the densest.
        let cases = [
            // A box from y -2.8 to 2.8, its top face 3.2 m down the beam, between two rings, soft over half a metre.
            (
                "box, eye outside",
                [0.0, 0.0, 0.0, 0.08],
                [10.0, 2.8, 10.0, 0.5],
                1.0,
                [8.0, 4.0, 5.0],
                [0.03, 0.27],
            ),
            (
                "box, eye inside",
                [0.0, 0.0, 0.0, 0.08],
                [10.0, 2.8, 10.0, 0.5],
                1.0,
                [0.5, 1.0, 0.5],
                [0.015, 0.27],
            ),
            // A ball of 1 m about the beam's middle, soft over 0.3 m.
            (
                "ball between the ends",
                [0.0, 4.0, 0.0, 0.08],
                [1.0, 1.0, 1.0, 0.3],
                0.0,
                [8.0, 4.0, 5.0],
                [0.012, 0.45],
            ),
        ];
        for segments in [8_u32, 4, 2] {
            let program = source.replace(SEGMENTS, &format!("const BEAM_SEGMENTS: u32 = {segments}u;"));
            let wgsl = format!(
                "{program}
fn evaluate_rings(eye: vec4<f32>, beam: vec4<f32>, at: vec4<f32>) -> vec4<f32> {{
    let named = (1u << frame.fog_volumes.count.x) - 1u;
    let segments = f32(BEAM_SEGMENTS);
    let ring = min(floor(at.w * segments), segments - 1.0);
    let near = beam_axis_volumes(named, eye.xyz, beam.xyz + at.xyz * (ring / segments * beam.w));
    let far = beam_axis_volumes(named, eye.xyz, beam.xyz + at.xyz * ((ring + 1.0) / segments * beam.w));
    let taken = mix(near, far, at.w * segments - ring);
    let own = beam_axis_volumes(named, eye.xyz, beam.xyz + at.xyz * (at.w * beam.w));
    return vec4<f32>(taken, own);
}}
"
            );
            let mut broken = Vec::new();
            for (name, center, extents, box_shape, eye, bound) in cases {
                let mut volumes = GpuFogVolumes::default();
                volumes.count[0] = 1;
                volumes.volumes[0] = GpuFogVolume {
                    center,
                    extents,
                    color: [0.6, 0.7, 0.8, 0.0],
                    turn: [1.0, 0.0, box_shape, 0.0],
                };
                let frame = <FrameUniforms as Zeroable>::zeroed().with_fog_volumes(volumes);
                let mut inputs = Vec::new();
                for step in 0..=STEPS {
                    inputs.push([eye[0], eye[1], eye[2], 0.0]);
                    inputs.push(apex);
                    inputs.push([down[0], down[1], down[2], step as f32 / STEPS as f32]);
                }
                let results = evaluate_on_gpu(
                    &wgsl,
                    Some(bytemuck::bytes_of(&frame)),
                    "evaluate_rings(evaluate_inputs[id.x - id.x % 3u], evaluate_inputs[id.x - id.x % 3u + 1u], \
                     evaluate_inputs[id.x - id.x % 3u + 2u])",
                    &inputs,
                );
                let points: Vec<[f32; 4]> = results.iter().step_by(3).copied().collect();
                let densest = points.iter().map(|p| p[3]).fold(0.0_f32, f32::max);
                assert!(densest > 0.05, "{name}: the beam meets the volume ({densest})");
                if name.starts_with("ball") {
                    assert!(points[0][3] == 0.0 && points[STEPS][3] == 0.0, "{name}: both ends miss it");
                }
                let gap = |value: usize| {
                    points.iter().map(|p| (p[value] - p[2 + value]).abs()).fold(0.0_f32, f32::max)
                };
                let (depth, density) = (gap(0), gap(1) / densest);
                eprintln!(
                    "{segments} segments, {name}: largest gap, depth {depth} m, density {density} of the densest"
                );
                if depth > bound[0] || density > bound[1] {
                    broken.push(format!(
                        "{name}: depth {depth} (bound {}), density {density} (bound {})",
                        bound[0], bound[1]
                    ));
                }
            }
            if segments == 8 {
                assert!(broken.is_empty(), "8 segments: {broken:?}");
            } else {
                assert!(
                    !broken.is_empty(),
                    "{segments} segments meet every bound, so the bounds don't hold the count"
                );
            }
        }
    }

    fn wide_view() -> Frustum {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.5, 1.0, 0.1);
        Frustum::new(proj * Mat4::IDENTITY, (100, 100), 0.0)
    }

    /// Every volume with any depth between the eye and a point of a beam's cone is named, over boxes, ellipsoids, yaws
    /// and eyes of every kind (M6 V17); and those well clear of the hull of the two aren't, so the naming saves what it
    /// is for.
    #[test]
    fn a_beam_names_every_volume_its_rays_reach_and_few_more() {
        use crate::Fog;
        use crate::fog::{FogVolume, FogVolumeSettings, FogVolumeShape, GpuFogVolumes};
        // A fixed sequence (SplitMix64), so a failure comes back.
        let mut state = 17_u64;
        let mut unit = || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) >> 40) as f32 / (1 << 24) as f32
        };
        let (mut reached, mut named_total, mut offered) = (0, 0, 0);
        for _ in 0..400 {
            let mut within = |half: f32| Vec3::new(unit(), unit(), unit()) * (2.0 * half) - half;
            let (eye, position) = (within(20.0), within(20.0));
            let direction = within(1.0) + Vec3::new(0.0, -0.01, 0.0);
            let places: [(Vec3, Vec3); 8] = std::array::from_fn(|_| (within(18.0), within(8.0).abs() + 0.5));
            let beam = Beam {
                position,
                direction,
                half_angle: 0.1 + unit(),
                radius: unit(),
                length: 0.5 + 8.0 * unit(),
                ..lamp(0.0, 1.0)
            };
            let volumes = places.map(|(center, extents)| FogVolume {
                center,
                shape: if unit() > 0.5 {
                    FogVolumeShape::Box { half_extents: extents }
                } else {
                    FogVolumeShape::Ellipsoid { radii: extents }
                },
                yaw: 6.0 * unit(),
                density: 0.1,
                color: None,
                falloff: 0.0,
                edge: 0.0,
                darkness: 0.0,
            });
            let drawn = FogVolumeSettings::default();
            let gpu = GpuFogVolumes::new((&volumes, &[]), &Fog::default(), drawn, [1.0; 3]);
            let bits = named(&gpu, &beam, eye);
            let (axis, across) = (direction.normalize(), direction.normalize().any_orthonormal_vector());
            let around = axis.cross(across);
            for (slot, volume) in volumes.iter().enumerate() {
                let mut depth = 0.0_f32;
                for _ in 0..60 {
                    let (along, out) = (unit() * beam.length, unit().sqrt());
                    let (sin, cos) = (6.3 * unit()).sin_cos();
                    let wide = (beam.radius + along * beam.half_angle.tan()) * out;
                    let point = position + axis * along + (across * cos + around * sin) * wide;
                    let ray = point - eye;
                    depth = depth.max(volume.depth(eye, ray.normalize(), ray.length()));
                }
                let is_named = bits & (1 << slot) != 0;
                assert!(is_named || depth == 0.0, "{volume:?} reaches {beam:?} from {eye}: {depth}");
                reached += u32::from(depth > 0.0);
                named_total += u32::from(is_named);
                offered += 1;
            }
        }
        assert!(reached > 200, "the sequence reaches some: {reached} of {offered}");
        assert!(named_total < 3 * reached, "{named_total} named for {reached} reached of {offered}");
    }

    /// The tier's cap keeps the nearest and brightest: weight is luminance over one plus the squared distance, and
    /// ties go by the packet's order, so a frame is a function of its packet.
    #[test]
    fn the_cap_keeps_the_nearest_and_brightest() {
        let frustum = wide_view();
        let at = |z: f32, brightness: f32| Beam { position: Vec3::new(0.0, 0.0, z), ..lamp(0.0, brightness) };
        // Weights 1/(1 + 9) = 0.1, 4/(1 + 81) ≈ 0.049, 8/(1 + 16) ≈ 0.47, 1/(1 + 9) = 0.1 again, and a bright one
        // out of the view, which isn't offered.
        let beams = [at(-3.0, 1.0), at(-9.0, 4.0), at(-4.0, 8.0), at(-3.0, 1.0), lamp(30.0, 50.0)];
        let mut kept = Vec::new();
        let offered = choose(&beams, Vec3::ZERO, &frustum, 3, &mut kept);
        assert_eq!(offered, 4, "the one out of the view isn't offered");
        let order: Vec<(f32, usize)> = kept.iter().map(|beam| (beam.share, beam.index)).collect();
        // The bright near one, then the dim nearest ones whole before the brighter far one, which is left out.
        assert_eq!(order, [(1.0, 2), (1.0, 0), (1.0, 3)]);
        // With a cap of 2 the two equal ones tie for the last place, and share it half and half: one more draws.
        choose(&beams, Vec3::ZERO, &frustum, 2, &mut kept);
        let order: Vec<(f32, usize)> = kept.iter().map(|beam| (beam.share, beam.index)).collect();
        assert_eq!(order, [(1.0, 2), (0.5, 0), (0.5, 3)]);
        choose(&beams, Vec3::ZERO, &frustum, 8, &mut kept);
        let order: Vec<(f32, usize)> = kept.iter().map(|beam| (beam.share, beam.index)).collect();
        assert_eq!(order, [(1.0, 2), (1.0, 0), (1.0, 3), (1.0, 1)], "none left out: all whole");
        assert_eq!(choose(&beams, Vec3::ZERO, &frustum, 0, &mut kept), 4);
        assert!(kept.is_empty(), "a cap of 0 draws none");
    }

    fn share_of(kept: &[Kept], index: usize) -> f32 {
        kept.iter().find(|beam| beam.index == index).map_or(0.0, |beam| beam.share)
    }

    /// Each beam's (share, share inside the view) for `beams` from `eye` in `frustum` at `cap`, by packet index.
    fn shares(beams: &[Beam], eye: Vec3, frustum: &Frustum, cap: usize) -> Vec<(f32, f32)> {
        let mut kept = Vec::new();
        choose(beams, eye, frustum, cap, &mut kept);
        let inside = |beam: &Beam| {
            let bound = beam.bound();
            if frustum.excludes(&bound) { 0.0 } else { frustum.inside_share(&bound) }
        };
        beams.iter().enumerate().map(|(index, beam)| (share_of(&kept, index), inside(beam))).collect()
    }

    /// How far inside a beam must be on both sides of a step for [`step`] to count it: a step anywhere above this is
    /// a fault (the review's search found none down to 1e-7), and f32's steepness near the clamp stays far under
    /// the bound here (about 2.4e-4).
    const IN_VIEW: f32 = 1e-3;

    /// The largest step in share, over beams more than [`IN_VIEW`] inside on both sides, between `from` and `to` of
    /// `at` (each beam's (share, share inside)), narrowed by halving every half still over `bound`, 40 times deep,
    /// so a fast but continuous change passes and a true step doesn't, wherever an end-to-end change shows it (a
    /// step cancelled within one interval, by a change the other way, passes unseen).
    fn step(at: &impl Fn(f64) -> Vec<(f32, f32)>, from: f64, to: f64, bound: f32) -> f32 {
        fn change(a: &[(f32, f32)], b: &[(f32, f32)]) -> f32 {
            a.iter()
                .zip(b)
                .filter(|&(&(_, before), &(_, after))| before > IN_VIEW && after > IN_VIEW)
                .map(|(&(before, _), &(after, _))| (after - before).abs())
                .fold(0.0_f32, f32::max)
        }
        fn narrow(
            at: &impl Fn(f64) -> Vec<(f32, f32)>,
            (low, high): (f64, f64),
            ends: [&[(f32, f32)]; 2],
            bound: f32,
            depth: u32,
        ) -> f32 {
            let [a, b] = ends;
            let worst = change(a, b);
            if worst <= bound || depth == 0 {
                return worst;
            }
            let middle = 0.5 * (low + high);
            let mid = at(middle);
            let left = narrow(at, (low, middle), [a, &mid], bound, depth - 1);
            let right = narrow(at, (middle, high), [&mid, b], bound, depth - 1);
            left.max(right)
        }
        narrow(at, (from, to), [&at(from), &at(to)], bound, 40)
    }

    /// Walks `leaving` out of the view step by step with the cap full of it, `staying` the first one left out, and
    /// checks neither's share steps by `bound` or more in a step while it is more than 5% in view (the leaving one
    /// stays whole to its last sliver, then goes with it); returns each one's at the end.
    fn walk_out(staying: Beam, leaving: impl Fn(usize) -> Beam, steps: usize, bound: f32) -> (f32, f32) {
        let frustum = wide_view();
        let mut last = None::<Vec<(f32, f32)>>;
        for step in 0..=steps {
            let now = shares(&[staying, leaving(step)], Vec3::ZERO, &frustum, 1);
            if let Some(before) = &last {
                for (which, (&(was, was_in), &(is, is_in))) in
                    ["staying", "leaving"].iter().zip(before.iter().zip(&now))
                {
                    if was_in > 0.05 && is_in > 0.05 {
                        assert!(
                            (is - was).abs() < bound,
                            "the {which} one steps at {step}: {before:?} to {now:?}"
                        );
                    }
                }
            }
            last = Some(now);
        }
        last.map_or((0.0, 0.0), |end| (end[0].0, end[1].0))
    }

    /// A heavier beam walking out of the view with the cap full hands its place to the one in view as its bound
    /// crosses the edge, with no step: it gives up its claim on the slot as it leaves (V10's re-review). Twice as
    /// heavy, in steps of 5 mm.
    #[test]
    fn a_beam_leaving_the_view_hands_its_place_over_without_a_step() {
        let end = walk_out(lamp(0.0, 1.0), |step| lamp(step as f32 * 0.005, 2.0), 8_000, 0.05);
        assert_eq!(end, (1.0, 0.0), "the one in view holds it at the end");
    }

    /// The walk's case (V10's second re-review): a lamp passed 4.5 m ahead outweighs the first one left out, 116 m
    /// ahead, about 445 times, and at a run (6 m/s, a frame of 60 Hz) the far one still comes in over the frames
    /// the near one takes to cross the view's edge, never in one. Round 4's weight fade brought it in whole within
    /// a frame.
    #[test]
    fn a_far_beam_comes_in_over_a_passing_lamps_crossing_however_much_lighter() {
        let far = Beam { position: Vec3::new(0.0, 3.0, -116.0), ..lamp(0.0, 1.0) };
        let near =
            |frame: usize| Beam { position: Vec3::new(frame as f32 * 0.1, 3.0, -4.5), ..lamp(0.0, 1.0) };
        assert!(far.weight(Vec3::ZERO) * 400.0 < near(0).weight(Vec3::ZERO));
        let end = walk_out(far, near, 120, 0.1);
        assert_eq!(end, (1.0, 0.0), "the far one is whole once the near one has gone");
    }

    /// The cap's rule is continuous (V10's third re-review, after its port's search): random sets of two to ten
    /// beams at caps of 1, 2, 3, 4, and of two to eighteen at 8 (so that it binds), each moved a little in weight
    /// and in its share inside the view (into and out of it), never step a beam more than 0.1% inside by more than
    /// 0.05. It calls `share_out` alone: the cut at [`DRAWN_ROOM`] and the frustum are other tests'. Round 5's rule
    /// fails it in the review's port (a straddling beam whole to its share inside as the count in view crosses the
    /// cap, and the order jumping at the view's edge); round 4's passes.
    #[test]
    fn small_moves_never_step_a_beam_in_view() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        for trial in 0..3_000 {
            let cap = [1, 2, 3, 4, 8][(random() * 5.0) as usize % 5];
            let count = 2 + (random() * if cap == 8 { 17.0 } else { 9.0 }) as usize;
            let spread = [0.05, 0.3, 3.0][(random() * 3.0) as usize % 3];
            let from: Vec<(f64, f64)> = (0..count)
                .map(|_| {
                    let weight = ((random() * 2.0 - 1.0) * spread).exp();
                    let inside = if random() < 0.6 { 1.0 } else { random() * 1.5 - 0.3 };
                    (weight, inside)
                })
                .collect();
            let to: Vec<(f64, f64)> = from
                .iter()
                .map(|&(weight, inside)| (weight * ((random() - 0.5) * 0.6).exp(), inside + random() - 0.5))
                .collect();
            let at = |t: f64| {
                let mut kept: Vec<Kept> = from
                    .iter()
                    .zip(&to)
                    .enumerate()
                    .map(|(index, (&(w0, i0), &(w1, i1)))| {
                        Kept::new(
                            index,
                            (w0 + (w1 - w0) * t) as f32,
                            (i0 + (i1 - i0) * t).clamp(0.0, 1.0) as f32,
                        )
                    })
                    .collect();
                share_out(&mut kept, cap);
                kept.iter().map(|beam| (beam.share, beam.inside)).collect::<Vec<_>>()
            };
            for k in 0..400 {
                let (a, b) = (f64::from(k) / 400.0, f64::from(k + 1) / 400.0);
                let worst = step(&at, a, b, 0.05);
                assert!(worst <= 0.05, "trial {trial} (cap {cap}) steps {worst} at {a}: {from:?} to {to:?}");
            }
        }
    }

    /// Past [`DRAWN_ROOM`] the lightest are cut, whatever their order in the packet, and nothing past it draws:
    /// twenty beams a tenth inside, each twice the one before and so all whole at a cap of 8.
    #[test]
    fn the_cut_takes_the_lightest_past_the_drawn_room() {
        let mut kept: Vec<Kept> =
            (0..20).map(|index| Kept::new(index, 2.0_f32.powi(index as i32), 0.1)).collect();
        share_out(&mut kept, 8);
        assert!(kept.iter().all(|beam| beam.share == 1.0), "all whole before the cut");
        keep_drawn(&mut kept);
        let drawn: Vec<usize> = kept.iter().map(|beam| beam.index).collect();
        assert_eq!(drawn, (4..20).rev().collect::<Vec<_>>(), "the sixteen heaviest, heaviest first");
    }

    /// A full turn at 90°/s (1.5° a frame at 60 Hz) at a cap of 2 among lamps all round the eye, as on Mobile-Low:
    /// no beam more than 0.1% in view steps by more than 0.05 within a frame (V10's third re-review).
    #[test]
    fn a_turn_never_steps_a_beam_in_view() {
        let beams: Vec<Beam> = (0..14)
            .map(|at| {
                let (angle, distance) = (at as f32 * 0.9, 6.0 + at as f32 * 7.0);
                Beam {
                    position: Vec3::new(angle.sin() * distance, 4.5, -angle.cos() * distance),
                    ..lamp(0.0, 1.0)
                }
            })
            .collect();
        let eye = Vec3::new(0.0, 1.5, 0.0);
        let view = |yaw: f64| {
            let forward = Vec3::new((yaw as f32).sin(), -0.17, -(yaw as f32).cos());
            let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(0.96, 16.0 / 9.0, 0.1);
            Frustum::new(proj * glam::camera::rh::view::look_to_mat4(eye, forward, Vec3::Y), (160, 90), 0.0)
        };
        let at = |yaw: f64| shares(&beams, eye, &view(yaw), 2);
        let frame = 1.5_f64.to_radians();
        let mut full = 0;
        for k in 0..240 {
            let (a, b) = (f64::from(k) * frame, f64::from(k + 1) * frame);
            let worst = step(&at, a, b, 0.05);
            assert!(worst <= 0.05, "the turn steps {worst} in frame {k}");
            full += usize::from(at(a).iter().filter(|&&(_, inside)| inside > 0.05).count() > 2);
        }
        assert!(full > 40, "the cap binds for much of the turn: {full} frames of 240");
    }

    /// A beam the view holds only by a thread (its bound's share inside 0, yet not excluded) takes nothing and
    /// draws nothing, and weights of 0 order without dividing by them (V10's re-review).
    #[test]
    fn a_beam_on_the_views_edge_takes_nothing_and_divides_by_nothing() {
        let ahead = |heavier: f32, lighter: f32| ahead(heavier.ln(), lighter.ln());
        assert_eq!((ahead(1.0, 0.0), ahead(0.0, 1.0), ahead(0.0, 0.0)), (1.0, 0.0, 0.5));
        assert_eq!(
            (ahead(1.25, 1.0), ahead(1.0, 1.25), ahead(f32::INFINITY, f32::INFINITY)),
            (1.0, 0.0, 0.5)
        );
        let frustum = wide_view();
        let (mut inside, mut outside) = (0.0_f32, 40.0_f32);
        for _ in 0..80 {
            let middle = 0.5 * (inside + outside);
            if frustum.inside_share(&lamp(middle, 1.0).bound()) > 0.0 {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        let edge = lamp(outside, 50.0);
        assert_eq!(frustum.inside_share(&edge.bound()), 0.0);
        assert!(!frustum.excludes(&edge.bound()), "the view still holds it");
        let mut kept = Vec::new();
        assert_eq!(choose(&[edge, lamp(0.0, 1.0)], Vec3::ZERO, &frustum, 1, &mut kept), 2);
        let drawn: Vec<(f32, usize)> = kept.iter().map(|beam| (beam.share, beam.index)).collect();
        assert_eq!(drawn, [(1.0, 1)], "the one in view is whole, the one on the edge draws nothing");
    }

    /// Walking along a row of equal lamps, the cap's last place changes hands without a blink: the two cross-fade,
    /// half and half as they tie (V10's review).
    #[test]
    fn the_cap_fades_a_beam_out_as_it_loses_its_place() {
        let frustum = wide_view();
        let beams = [lamp(-4.0, 1.0), lamp(0.0, 1.0), lamp(4.0, 1.0)];
        let mut kept = Vec::new();
        let share = |eye: Vec3, kept: &mut Vec<Kept>, index: usize| {
            choose(&beams, eye, &frustum, 2, kept);
            share_of(kept, index)
        };
        // The eye walks from the left lamp to the right one: lamps 0 and 2 trade the second place at the middle.
        let (mut left, mut right) = (share(Vec3::new(-4.0, 3.0, -6.0), &mut kept, 0), 0.0);
        for step in 1..=800 {
            let eye = Vec3::new(-4.0 + step as f32 * 0.01, 3.0, -6.0);
            let (now_left, now_right) = (share(eye, &mut kept, 0), share(eye, &mut kept, 2));
            assert!((now_left - left).abs() < 0.05, "the left lamp jumps at {eye}: {left} to {now_left}");
            assert!(
                (now_right - right).abs() < 0.05,
                "the right lamp jumps at {eye}: {right} to {now_right}"
            );
            (left, right) = (now_left, now_right);
        }
        assert_eq!((left, right), (0.0, 1.0), "the right lamp holds the place at the end");
        assert_eq!(share(Vec3::new(0.0, 3.0, -6.0), &mut kept, 1), 1.0, "the middle lamp is always whole");
    }

    /// A beam that can't draw takes no place: its light out (a lamp by day), behind the eye, or not a cone.
    #[test]
    fn a_beam_that_cant_draw_takes_no_place() {
        let frustum = wide_view();
        let behind = Beam { position: Vec3::new(0.0, 3.0, 20.0), ..lamp(0.0, 1.0) };
        let beams = [
            lamp(0.0, 0.0),
            behind,
            Beam { direction: Vec3::ZERO, ..lamp(0.0, 1.0) },
            Beam { half_angle: 1.6, ..lamp(0.0, 1.0) },
            Beam { length: f32::NAN, ..lamp(0.0, 1.0) },
            lamp(2.0, 1.0),
        ];
        let mut kept = Vec::new();
        assert_eq!(choose(&beams, Vec3::ZERO, &frustum, 8, &mut kept), 1);
        assert_eq!(kept[0].index, 5);
    }

    #[test]
    fn finite_direction_magnitude_does_not_change_a_beams_axis_or_bound() {
        let unit = Beam { direction: Vec3::X, ..lamp(0.0, 1.0) };
        for scale in [1e20, 1e-30] {
            let beam = Beam { direction: scale * Vec3::X, ..unit };
            assert!(beam.drawable());
            assert_eq!(beam.bound().center, unit.bound().center);
            assert_eq!(GpuBeam::new(&beam, 0).axis, GpuBeam::new(&unit, 0).axis);
        }
    }

    #[test]
    fn a_beam_packs_as_the_shader_reads_it() {
        assert_eq!(size_of::<GpuBeam>(), 64);
        let gpu = GpuBeam::new(&Beam { direction: Vec3::new(0.0, -2.0, 0.0), ..lamp(1.0, 2.0) }, 0b1010_0001);
        assert_eq!(gpu.apex, [1.0, 3.0, -10.0, 0.1]);
        assert_eq!(gpu.axis, [0.0, -1.0, 0.0, 2.5]);
        let tan = 0.5_f32.tan();
        assert_eq!(gpu.cone, [tan, 0.6, 0.1 / tan, 0.0]);
        assert_eq!(gpu.color, [2.0, 2.0, 2.0, 161.0], "its light and the volumes it names");
        assert!(BeamSettings { cap: 9 }.validate().is_err());
        assert!(BeamSettings { cap: 8 }.validate().is_ok());
    }
}
