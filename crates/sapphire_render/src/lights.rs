//! Local lights (spec §5.12 "Lighting", M1 R5): the packet's point and spot lights, culled to
//! the main view and capped on the CPU, then listed for the anime character shader in one of
//! two ways ([`LightPath`]):
//!
//! - **Clustered forward+ (desktop):** a compute pass bins the lights into a 16 × 9 × 24 grid of
//!   view-space clusters ([`clusters`]), and each pixel walks its cluster's list.
//! - **Per-object lists (mobile):** the CPU picks each instance's four most influential lights
//!   ([`objects`]), and the instance's pixels walk those.
//!
//! Both fill one list buffer (group 0, binding 2) in one layout, a count and then 16-bit light
//! indices, so the anime character shader reads either the same way, and both run on every
//! backend. The path is a [`RenderSettings`] choice made by the app, never a platform one
//! (rule R7).
//!
//! # Per frame
//!
//! 1. **Cull:** lights that can't light anything, or whose range sphere misses the main view's
//!    frustum, are dropped.
//! 2. **Cap:** of the rest, the `max_lights` nearest the camera are kept (spec §3.4 budgets 64
//!    on desktop and 8 on mobile), in packet order. The packet's first
//!    [`priority_lights`](crate::FramePacket::priority_lights) come before any other however far (M6 V3: the
//!    party's carried light, which a phone's eight never drop). Nearest is by rank: the camera's distance
//!    past a light's range, and behind every light present in the view as the light's range sphere nears the
//!    view's edge ([`VIEW_BAND`]) or an effect's light fades ([`FAINT`]). Over the last [`CAP_BAND`] of rank
//!    before the nearest light left out a kept one fades to nothing (M6 Z3), so two lights that change places
//!    at the cap do it dark, as the camera moves or turns, or an effect's light comes and goes. That reads
//!    this frame alone: nothing is remembered, and a light well inside the cap draws whole. Lights near the
//!    cap all fade by their own gap, so a still frame there draws them dimmer, the more where they stand
//!    equally far.
//! 3. **Pack** into the GPU layout (`LocalLight` in `shaders/lights.wgsl`), each at its share. The light
//!    buffer is uploaded only when that changed: every frame the camera moves or turns while a kept light is
//!    in the band, at most a phone's eight lights of 64 bytes.
//! 4. **List:** the cluster pass, or per-object lists chosen for the instances that changed and,
//!    when the lights changed, for every instance. They're chosen by the lights whole, so a light fading
//!    at the cap as the camera moves chooses none again.
//!
//! A frame without lights runs neither: the anime character shader skips local lights on a
//! uniform branch, so it costs nothing beyond the frame constants.
//!
//! **Effects' lights (M6 N13)** join the packet's after them, in the order the effects wrote them
//! (`VfxFrame::lights`, already capped by the tier's effects budget): points, culled, capped and
//! listed as the packet's are, through the same clusters or per-object lists, with no pipeline of
//! their own. They move every frame a burst flies, so on the per-object path a frame with one
//! chooses every instance's list again.
//!
//! # Shading
//!
//! `shaders/anime_character.wgsl` lights a pixel by each listed light the way it lights it by
//! the key light: the same two-tone split of N·L (threshold, ILM bias, softness, one-pixel edge)
//! and the same authored shadow color, in the light's color and brightness, scaled by its smooth
//! range window and spot cone. Local lights therefore push the light/shadow split where they
//! reach and tint both tones, instead of adding a smooth Lambert falloff. Their sum is clamped
//! to a luminance ceiling so stacked lights tint a character rather than blow it out (the
//! reference games' `_FilterLight`): the character light rig's (M1 C2), per character, 2 for
//! anything else. They keep their own directions: the rig's limits on where a key light may come
//! from are for the key light alone.
//!
//! A spot flagged to cast a shadow (M5 L16) carries its tile of the spot layer in its record
//! (`GpuLight::cone`'s z, the tile plus 1), which [`Lights::prepare`] takes from the shadows'
//! choice of the frame's spots, made before the lights are packed. Its shadow enters its own split
//! as occlusion (the `shadows` module docs, "Spot lights' shadows").
//!
//! # Later milestones
//!
//! - **Light layers** keep VFX lights off faces and off the depth-offset rim, which every local
//!   light reaches through the rim's shared mask (M1 C5: a rim from only the strongest light
//!   would pop as lights reorder).
//! - **Ramp and band modes (C1):** each light indexes the ramp (or bands) with its own split, as
//!   the sun does.
//! - **Cluster occupancy on the GPU:** the light lists' debug view (M1 F5, the
//!   [`debug_view`](crate::debug_view) module) draws each pixel's list count from the cluster
//!   buffer, and [`LightStats`] counts lights and clusters; the fullest cluster and the lights a
//!   full one dropped would need the cluster pass to count them and a readback.
//! - **More lights:** beyond a few hundred, cull per tile column first (or z-bin), and
//!   scalarize the per-pixel loop across waves.
//! - **Local-light shadows** for a few hero lights, and environment shading (W4) through the
//!   same lists.

pub(crate) mod capsule_bins;
pub(crate) mod clusters;
mod objects;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::bounds::Sphere;
use crate::buffer::{self, GrowableBuffer};
use crate::foliage::WindPush;
use crate::mesh_pool::MeshRecord;
use crate::pipeline_builds::PipelineBuilds;
use crate::scene::InstanceSlots;
use crate::shader_builds::Step;
use crate::shaders::ShaderSources;
use crate::{CameraData, FramePacket, LightKind, LocalLight, MeshHandle, RenderSettings, VfxPointLight};
use capsule_bins::CapsuleBins;
use clusters::{ClusterPass, ClusterPipelines};
use objects::{LIGHTS_PER_OBJECT, LIST_BYTES, ObjectLists};
pub(crate) use objects::{ObjectLightList, choose as choose_lights, choose_most as choose_most_lights};

/// The most local lights any frame can draw, whatever
/// [`RenderSettings::max_lights`](crate::RenderSettings::max_lights) says: the cluster pass
/// tests every light against every cluster, and lists hold 16-bit indices.
pub const MAX_LIGHTS: u32 = 1024;

/// How local lights reach the shading (spec §5.12 "Lighting"). Both paths run on every
/// backend; each quality tier picks one ([`QualityTier::light_path`](crate::quality::QualityTier)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum LightPath {
    /// Clustered forward+, the desktop path: a compute pass bins the lights into a 16 × 9 × 24
    /// grid of view-space clusters, and each pixel walks its cluster's list.
    #[default]
    Clustered,
    /// Per-object lists, the mobile path: the CPU picks each instance's four most influential
    /// lights, and its pixels walk those. No compute pass.
    PerObject,
}

/// Local-light counters from the last prepared frame (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightStats {
    /// Lights the frame draws with.
    pub drawn: u32,
    /// Lights culled: outside the main view, or unable to light anything.
    pub culled: u32,
    /// Visible lights beyond `max_lights`, dropped farthest first.
    pub dropped: u32,
    /// Of those drawn, the packet's priority lights (M6 V3, [`FramePacket::priority_lights`]).
    pub priority: u32,
    /// Clusters the cluster pass binned the lights into: 16 × 9 × 24, or 0 if it didn't run
    /// (no lights, or the per-object path).
    pub clusters: u32,
    /// The most lights one list holds: per cluster, or 4 per instance.
    pub list_capacity: u32,
    /// Per-object path: instances whose lists were chosen again.
    pub object_lists: u32,
    /// Per-object path: live instances past the list buffer's limit, which get no list (review
    /// RA-004). A list takes a sixteenth of an instance's bytes under the same device limit, so
    /// they are past the instance buffer's too, and don't draw
    /// ([`RenderStats::instances_over_limit`](crate::RenderStats::instances_over_limit)).
    pub lists_over_limit: u32,
    /// Per-object path: lists the foliage field and terrain asked room for past the list buffer's limit (M6 G2d,
    /// W13d), whose chunks and quarters take none. The same limit as `lists_over_limit`, and the same one warning.
    pub room_over_limit: u32,
}

/// One light as the GPU reads it (WGSL `LocalLight` in `shaders/lights.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuLight {
    /// xyz: world position; w: range.
    pub position: [f32; 4],
    /// rgb: color × intensity; w: 1 / range².
    pub radiance: [f32; 4],
    /// xyz: unit vector the spot points along, zero for point lights; w: cos(outer angle), −1
    /// for point lights.
    pub spot: [f32; 4],
    /// xy: the cone as `saturate(cos θ × x + y)` before its smoothstep; z: its spot shadow's tile
    /// plus 1 (M5 L16: `ShadowUniforms::spots`), 0 where it casts none; w: the share of its light its drawn beam
    /// carries, which the froxel grid leaves to the beam (M6 V14a, [`Lights::leave_to_beams`]), 0 without one. x is 0 for point
    /// lights alone (a spot's is at least ½), which the per-object lists' influence tells them
    /// apart by.
    pub cone: [f32; 4],
}

/// Ranges below this light nothing worth a list entry, and would overflow 1 / range².
const MIN_RANGE: f32 = 1e-3;

impl GpuLight {
    /// The GPU form of `light`, or `None` if it can't light anything: a range below a
    /// millimeter or not finite, an intensity that isn't positive, a black or non-finite color,
    /// or a spot without a direction.
    pub(crate) fn new(light: &LocalLight) -> Option<Self> {
        let LocalLight { position, color, intensity, range, kind } = *light;
        let radiance = color.max(Vec3::ZERO) * intensity;
        let valid = position.is_finite()
            && color.is_finite()
            && (MIN_RANGE..f32::INFINITY).contains(&range)
            && intensity > 0.0
            && radiance.is_finite()
            && radiance != Vec3::ZERO;
        if !valid {
            return None;
        }
        let (spot, cone) = match kind {
            LightKind::Point => ([0.0, 0.0, 0.0, -1.0], [0.0, 1.0, 0.0, 0.0]),
            LightKind::Spot { direction, inner_angle, outer_angle, .. } => {
                let direction = direction.try_normalize()?;
                if !(inner_angle.is_finite() && outer_angle.is_finite()) {
                    return None;
                }
                let outer = outer_angle.clamp(0.0, std::f32::consts::PI);
                let inner = inner_angle.clamp(0.0, outer);
                let (cos_outer, cos_inner) = (outer.cos(), inner.cos());
                // An inner angle at the outer one is a hard edge, kept just short of a division
                // by zero.
                let scale = 1.0 / (cos_inner - cos_outer).max(1e-4);
                (direction.extend(cos_outer).to_array(), [scale, -cos_outer * scale, 0.0, 0.0])
            }
        };
        Some(Self {
            position: position.extend(range).to_array(),
            radiance: radiance.extend((range * range).recip()).to_array(),
            spot,
            cone,
        })
    }

    /// The light at `share` of its strength, itself to the bit at 1.
    fn at(mut self, share: f32) -> Self {
        for channel in &mut self.radiance[..3] {
            *channel *= share;
        }
        self
    }
}

/// Rec. 709 luminance of linear RGB (`LUMINANCE` in `frame.wgsl`).
pub(crate) fn luminance(rgb: Vec3) -> f32 {
    rgb.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// What group 0 binding 2 holds (`LIGHT_LISTS_*` in `shaders/lights.wgsl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum ListMode {
    None = 0,
    Clusters = 1,
    Objects = 2,
}

/// The light constants in [`FrameUniforms`](crate::gpu_types::FrameUniforms) (`frame.lights`
/// and `frame.clusters`; see `shaders/lights.wgsl`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LightUniforms {
    pub lights: [u32; 4],
    pub clusters: [f32; 4],
}

/// A visible light, while culling and capping.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    /// Among the packet's priority lights, which the cap keeps first.
    priority: bool,
    /// From the camera to the light's range sphere, below 0 inside it, and behind every light the cap can keep
    /// as the light leaves the view or fades out ([`presence`]).
    rank: f32,
    /// How much of it ranks by its distance alone ([`presence`]).
    present: f32,
    /// In the packet.
    index: u32,
    light: GpuLight,
}

/// The renderer's local lights: the frame's packed lights, the light and list buffers, and the
/// state of whichever path the settings chose.
#[derive(Debug)]
pub(crate) struct Lights {
    path: LightPath,
    max_lights: u32,
    /// The most lights one list holds, and its words in the list buffer.
    capacity: u32,
    stride: u32,
    /// The lights the last frame with a view draws, and the frame before's (kept to tell
    /// whether they changed).
    /// The frame's lights whole, which the lists are chosen by, and the frame's before.
    packed: Vec<GpuLight>,
    previous: Vec<GpuLight>,
    /// Beside `packed`: the share of its light each draws, below 1 near the cap (M6 Z3).
    shares: Vec<f32>,
    /// `packed` at its shares, as the light buffer holds it or will.
    sent: Vec<GpuLight>,
    /// Scratch for culling and capping.
    candidates: Vec<Candidate>,
    /// `sent` differs from what the light buffer holds.
    unsent: bool,
    /// Holds `max_lights` lights (at least one, as bindings can't be empty).
    light_buffer: wgpu::Buffer,
    /// Cluster lists (fixed size) or per-object lists (one per instance slot, growing).
    lists: GrowableBuffer,
    objects: ObjectLists,
    /// The wind used to choose the last per-object foliage lists.
    wind: WindPush,
    /// The clustered path's compute pass, unless local lights are off.
    cluster_pass: Option<ClusterPass>,
    /// The cluster pass runs this frame.
    bin: bool,
    uniforms: LightUniforms,
    stats: LightStats,
    /// The characters' capsules by cluster (M5 L18), over the clusters' grid on every tier.
    capsule_bins: CapsuleBins,
    /// `packed` differs from `previous`.
    changed: bool,
    /// The lists of draws with no instance slot on the per-object path, after the instances': the foliage
    /// field's (M6 G2d) and terrain's (M6 W13d).
    room: ListRoom,
    /// Where the lights whose beams the frame draws stand, and the share of their light the beams draw (M6 V14a),
    /// set by [`Self::leave_to_beams`]; the lights drawn there are marked with it for the froxel grid, and counted.
    beamed: Vec<(Vec3, f32)>,
    left_to_beams: u32,
}

/// Who takes lists in the list buffer's room after the instances' slots on the per-object path (M6 G2d, W13d):
/// draws with no instance slot. Each takes its room in this order, the field first, each at its own base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tenant {
    /// The foliage field's chunks (M6 G2d): each distinct list once.
    Field = 0,
    /// Terrain's quarters in the main view (M6 W13d): a list each, in draw order.
    Terrain = 1,
}

/// The room after the instances' slots in the list buffer on the per-object path (M6 G2d, W13d): one region,
/// within the buffer's one limit, which the field's chunks and terrain's quarters take lists from, each at its own
/// base, written through one upload path.
#[derive(Debug, Default)]
struct ListRoom {
    /// The first list after the instances' slots this frame, and the buffer's limit, in lists.
    start: u32,
    limit: u32,
    tenants: [TenantLists; 2],
    /// What of the buffer still holds a tenant's lists, which the instances' slots take back as they grow.
    written: std::ops::Range<u32>,
    /// Lists the tenants asked room for this frame past the limit.
    short: u32,
    /// Something was past the limit (instances, or lists a tenant asked for): warned once.
    warned: bool,
}

/// One tenant's share of the [`ListRoom`].
#[derive(Debug, Default)]
struct TenantLists {
    /// The list its first goes at this frame, and how many lists it has room for.
    base: u32,
    room: u32,
    /// Its lists, as given, and the base they were last written at.
    lists: Vec<ObjectLightList>,
    sent_at: Option<u32>,
    /// `lists` aren't in the buffer at `base`.
    unsent: bool,
}

impl ListRoom {
    /// Opens the room after `listed` instance slots this frame, within the buffer's `limit`, no tenant given any
    /// yet. Returns the slots that grew over what a tenant last wrote, for the instances' own lists to be written
    /// there again: each slot once, as what's left of the tenants' is only what's past them.
    fn place(&mut self, listed: u32, limit: u32) -> std::ops::Range<u32> {
        let over = self.written.start..self.written.end.min(listed);
        if !over.is_empty() {
            self.written.start = self.written.start.max(listed);
            self.written.end = self.written.end.max(self.written.start);
        }
        (self.start, self.limit, self.short) = (listed, limit, 0);
        self.close();
        over
    }

    /// Gives no tenant room this frame: a frame with nothing listed by object.
    fn close(&mut self) {
        for tenant in &mut self.tenants {
            (tenant.base, tenant.room) = (self.start, 0);
        }
    }

    /// Gives `tenant` room for the `asked` lists it may write, after every tenant before it, within the limit: as
    /// many as fit. Past the limit its draws name a list the buffer doesn't hold, so they take none; but the
    /// instances' own buffer is full long before this one (a list is a sixteenth of an instance's bytes).
    fn give(&mut self, tenant: Tenant, asked: u32) -> u32 {
        let at = tenant as usize;
        let base =
            self.tenants[..at].iter().fold(self.start, |end, before| end.max(before.base + before.room));
        let room = asked.min(self.limit.saturating_sub(base));
        self.short += asked - room;
        self.tenants[at].base = base;
        self.tenants[at].room = room;
        for after in &mut self.tenants[at + 1..] {
            (after.base, after.room) = (base + room, 0);
        }
        room
    }

    /// Where `tenant`'s lists go this frame, and its room.
    fn of(&self, tenant: Tenant) -> (u32, u32) {
        let tenant = &self.tenants[tenant as usize];
        (tenant.base, tenant.room)
    }

    /// The end of the room given this frame: the lists the buffer must hold.
    fn end(&self) -> u32 {
        self.tenants.iter().fold(self.start, |end, tenant| end.max(tenant.base + tenant.room))
    }

    /// Whether to warn that the lists are full, with `instances` slots past the limit this frame: once, the first
    /// time anything is (instances, or lists a tenant asked for).
    fn warns(&mut self, instances: u32) -> bool {
        (instances > 0 || self.short > 0) && !std::mem::replace(&mut self.warned, true)
    }

    /// `tenant`'s lists this frame, at most its room: sent when they or their base changed.
    fn set(&mut self, tenant: Tenant, lists: &[ObjectLightList]) {
        let tenant = &mut self.tenants[tenant as usize];
        let lists = &lists[..lists.len().min(tenant.room as usize)];
        if lists.is_empty() {
            return;
        }
        if tenant.sent_at != Some(tenant.base) || tenant.lists != lists {
            tenant.lists.clear();
            tenant.lists.extend_from_slice(lists);
            tenant.unsent = true;
        }
    }

    /// Writes what changed through `write`: each tenant's lists' byte offset in the list buffer, and the lists.
    fn upload(&mut self, mut write: impl FnMut(u64, &[ObjectLightList])) {
        for index in 0..self.tenants.len() {
            let tenant = &mut self.tenants[index];
            if !std::mem::take(&mut tenant.unsent) {
                continue;
            }
            // Left by a frame that was prepared and never recorded, with no room for them in this one (a zone without
            // foliage since): written, they would go over the next tenant's or past the buffer's end.
            if tenant.lists.len() > tenant.room as usize {
                tenant.sent_at = None;
                continue;
            }
            tenant.sent_at = Some(tenant.base);
            // Fewer lists than last time at the same base leave the old tail in the buffer: still the tenant's, for
            // slots that grow over it to take back. `place` keeps `written.start` at or past the room's start, which
            // never moves down (the instances' slots only grow, and the buffer's size is fixed), and every base is
            // at or past it, so taking the lesser start loses nothing.
            let end = tenant.base + tenant.lists.len() as u32;
            self.written = if self.written.is_empty() {
                tenant.base..end
            } else {
                self.written.start.min(tenant.base)..self.written.end.max(end)
            };
            let start = tenant.base;
            write(u64::from(start) * LIST_BYTES, &tenant.lists);
            // A tenant with no lists this frame may return at the same base after another
            // tenant has written across it. Only disjoint cached ranges are still current.
            for (other, cached) in self.tenants.iter_mut().enumerate() {
                if other != index
                    && let Some(base) = cached.sent_at
                    && base < end
                    && start < base + cached.lists.len() as u32
                {
                    cached.sent_at = None;
                }
            }
        }
    }
}

/// What a tenant of the list buffer's room chooses its lists by on the per-object path (M6 G2d, W13d,
/// [`Lights::field_lights`], [`Lights::terrain_lights`]): the frame's lights, whether they changed since the frame
/// before, and where its lists go in the list buffer, the first of them at `base`, at most `room` of them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoomLights<'a> {
    pub lights: &'a [GpuLight],
    pub changed: bool,
    pub base: u32,
    pub room: u32,
}

impl Lights {
    /// `frame_uniforms` is the buffer the cluster pass reads the frame constants from;
    /// `view_layout` is group 1's.
    pub(crate) fn new(
        device: &wgpu::Device,
        settings: &RenderSettings,
        frame_uniforms: &wgpu::Buffer,
        view_layout: &wgpu::BindGroupLayout,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
    ) -> Self {
        let max_lights = settings.max_lights.min(MAX_LIGHTS);
        let limits = device.limits();
        let max_storage = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        let light_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("local lights"),
            size: u64::from(max_lights.max(1)) * size_of::<GpuLight>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let storage = wgpu::BufferUsages::STORAGE;
        let (capacity, lists, cluster_pass) = match settings.light_path {
            LightPath::Clustered => {
                let capacity = max_lights.min(clusters::MAX_LIGHTS_PER_CLUSTER);
                let bytes = u64::from(clusters::CLUSTER_COUNT * clusters::list_words(capacity)) * 4;
                let lists = GrowableBuffer::new(device, "light clusters", storage, bytes, max_storage);
                let pass = (max_lights > 0).then(|| {
                    ClusterPass::new(
                        device,
                        view_layout,
                        frame_uniforms,
                        &light_buffer,
                        lists.buffer(),
                        builds,
                        sources,
                    )
                });
                (capacity, lists, pass)
            }
            LightPath::PerObject => {
                let lists =
                    GrowableBuffer::new(device, "object light lists", storage, 256 * LIST_BYTES, max_storage);
                (LIGHTS_PER_OBJECT.min(max_lights), lists, None)
            }
        };
        let stride = match settings.light_path {
            LightPath::Clustered => clusters::list_words(capacity),
            LightPath::PerObject => (LIST_BYTES / 4) as u32,
        };
        Self {
            path: settings.light_path,
            max_lights,
            capacity,
            stride,
            packed: Vec::new(),
            previous: Vec::new(),
            shares: Vec::new(),
            sent: Vec::new(),
            candidates: Vec::new(),
            unsent: false,
            light_buffer,
            lists,
            objects: ObjectLists::default(),
            wind: WindPush::default(),
            cluster_pass,
            bin: false,
            uniforms: LightUniforms::default(),
            stats: LightStats::default(),
            capsule_bins: CapsuleBins::new(device, settings.capsule_bins),
            changed: false,
            room: ListRoom::default(),
            beamed: Vec::new(),
            left_to_beams: 0,
        }
    }

    /// The positions of the lights whose beams this frame draws and the share of their light each draws (M6 V10's
    /// beams, `BeamDraw::drawn_lights`), for the next [`Self::prepare`]: a light standing at one is marked with its
    /// share (`GpuLight::cone`'s w, the largest where two match) for the froxel grid to leave that share of its air
    /// to its beam (M6 V14a, one glow a lamp). By position, since a beam stands at its light's: a light without a
    /// beam at the very spot of one with a beam is left too. Only for a frame that can light the grid: elsewhere an
    /// empty list, so a beam entering or leaving the cap changes no light record.
    pub(crate) fn leave_to_beams(&mut self, positions: impl IntoIterator<Item = (Vec3, f32)>) {
        self.beamed.clear();
        self.beamed.extend(positions);
    }

    /// The lights drawn this frame that [`Self::leave_to_beams`] marked.
    pub(crate) fn left_to_beams(&self) -> u32 {
        self.left_to_beams
    }

    /// The cluster pass's pipelines, to build from new sources instead, if the clustered path
    /// runs, for [`Self::set_cluster_pipelines`] (shader hot reload).
    pub(crate) fn rebuild_clusters(&self, device: &wgpu::Device) -> Option<Step<ClusterPipelines>> {
        self.cluster_pass.as_ref().map(|pass| pass.rebuild(device))
    }

    pub(crate) fn set_cluster_pipelines(&mut self, pipelines: ClusterPipelines) {
        if let Some(pass) = &mut self.cluster_pass {
            pass.set_pipelines(pipelines);
        }
    }

    /// A mesh or its foliage material was replaced with new bounds: every per-object list is chosen again on
    /// the next frame (a rare event, so its instances aren't looked for).
    pub(crate) fn bounds_changed(&mut self) {
        self.objects.invalidate();
    }

    /// Culls, caps and packs the packet's lights for its main view, each spot that casts a shadow
    /// with its tile (`spot_tiles`: a light's index in the packet and its tile, M5 L16), and on the
    /// per-object path chooses the lists that need it (`slots` already has the packet's instance
    /// deltas applied), with the bounds of `meshes`, and makes room after them for `field_lists` of the
    /// foliage field's (M6 G2d, [`Self::field_lights`]); terrain takes its room after the field's once its
    /// quarters are chosen ([`Self::place_terrain`]). Returns `true` when the list buffer was replaced, so bind
    /// groups that use it must be rebuilt.
    pub(crate) fn prepare(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        packet: &FramePacket,
        spot_tiles: &[(u32, u8)],
        slots: &InstanceSlots,
        (meshes, wind, margin): (&[MeshRecord], WindPush, impl Fn(&MeshRecord, &Sphere) -> f32),
        field_lists: u32,
    ) -> bool {
        profiling::scope!("Lights::prepare");
        self.bin = false;
        self.room.close();
        let Some(view) = packet.main_view() else {
            // Nothing draws, so nothing is listed; the next frame with a view lists everything.
            self.objects.invalidate();
            self.stats = LightStats { list_capacity: self.capacity, ..LightStats::default() };
            return false;
        };
        let camera = &view.camera;
        std::mem::swap(&mut self.packed, &mut self.previous);
        let effects = packet.vfx.lights.iter().map(effect_light);
        let from = u32::try_from(packet.lights.len()).unwrap_or(u32::MAX);
        let lights = (packet.lights.iter().copied().chain(effects), packet.priority_lights, from);
        let Gathered { culled, dropped, farthest, priority } = gather(
            lights,
            camera,
            self.max_lights,
            &mut self.candidates,
            (&mut self.packed, &mut self.shares),
        );
        // Packed in the candidates' order, each one's index beside it.
        for &(index, tile) in spot_tiles {
            let at = self.candidates.iter().position(|candidate| candidate.index == index);
            if let Some(light) = at.and_then(|at| self.packed.get_mut(at)) {
                light.cone[2] = f32::from(tile) + 1.0;
            }
        }
        // The lights a drawn beam stands for, which the froxel grid leaves to it (M6 V14a).
        self.left_to_beams = 0;
        if !self.beamed.is_empty() {
            for light in &mut self.packed {
                let [x, y, z, _] = light.position;
                let at = Vec3::new(x, y, z);
                let matching = self.beamed.iter().filter(|(spot, _)| *spot == at);
                let share = matching.fold(0.0f32, |most, &(_, share)| most.max(share));
                light.cone[3] = share;
                self.left_to_beams += u32::from(share > 0.0);
            }
        }
        let changed = self.packed != self.previous;
        self.changed = changed;
        let shared = self.packed.iter().zip(&self.shares).map(|(light, &share)| light.at(share));
        if !shared.clone().eq(self.sent.iter().copied()) {
            self.sent.clear();
            self.sent.extend(shared);
            self.unsent = true;
        }

        let drawn = self.packed.len() as u32;
        let (mut replaced, mut lists_over_limit) = (false, 0);
        let mode = match self.path {
            _ if drawn == 0 => ListMode::None,
            LightPath::Clustered => {
                self.bin = true;
                ListMode::Clusters
            }
            LightPath::PerObject => {
                // Slots past the buffer's limit get no list (review RA-004).
                let limit = u32::try_from(self.lists.max_items(LIST_BYTES)).unwrap_or(u32::MAX);
                lists_over_limit = u32::try_from(slots.live_past(limit)).unwrap_or(u32::MAX);
                let listed = (slots.len() as u64).min(u64::from(limit)) as u32;
                // The room after them: the foliage field's first, as many as it may write, within the limit (M6
                // G2d). Slots that grew over where its tenants' lists were are written again with their own.
                let over = self.room.place(listed, limit);
                self.room.give(Tenant::Field, field_lists);
                self.warn_full(lists_over_limit);
                replaced = self.reserve_room((device, queue));
                let margin = &margin;
                let bounds = |mesh: MeshHandle| {
                    let record = meshes.get(mesh.index())?;
                    let padding = move |region: Sphere| margin(record, &region);
                    Some((record.bounds, record.foliage.is_some().then_some(padding)))
                };
                let changes = (changed, self.wind != wind);
                self.wind = wind;
                self.objects.update(&self.packed, changes, slots, &packet.instances.changed, limit, bounds);
                if !over.is_empty() {
                    self.objects.rewrite(over);
                }
                ListMode::Objects
            }
        };
        self.uniforms = LightUniforms {
            lights: [drawn, mode as u32, self.stride, self.capacity],
            clusters: clusters::depth_uniforms(near_plane(camera), farthest),
        };
        self.stats = LightStats {
            drawn,
            culled,
            dropped,
            priority,
            clusters: if self.bin { clusters::CLUSTER_COUNT } else { 0 },
            list_capacity: self.capacity,
            object_lists: if mode == ListMode::Objects { self.objects.chosen() } else { 0 },
            lists_over_limit,
            room_over_limit: self.room.short,
        };
        replaced
    }

    /// The list buffer grown to hold the room given so far, if it must: whether it was replaced. The old buffer
    /// holds every list uploaded so far: a GPU copy keeps them.
    fn reserve_room(&mut self, (device, queue): (&wgpu::Device, &wgpu::Queue)) -> bool {
        let uploaded = self.lists.buffer().size();
        self.lists.reserve(device, queue, u64::from(self.room.end()) * LIST_BYTES, uploaded)
    }

    /// Warns, once, that the per-object lists are full, with `instances` slots past the limit this frame or a
    /// tenant short of the room it asked for.
    fn warn_full(&mut self, instances: u32) {
        if self.room.warns(instances) {
            tracing::warn!(
                target: crate::LOG_TARGET,
                instances,
                lists = self.room.short,
                limit = self.room.limit,
                "the per-object light lists are full: instances, field chunks and terrain quarters past their \
                 limit get none"
            );
        }
    }

    /// Whether this frame lists its lights by object: on the per-object path, with lights to draw.
    fn lists_objects(&self) -> bool {
        self.uniforms.lights[1] == ListMode::Objects as u32
    }

    /// What `tenant` of the room chooses its lists by, if the frame lists by object.
    fn room_lights(&self, tenant: Tenant) -> Option<RoomLights<'_>> {
        let (base, room) = self.room.of(tenant);
        self.lists_objects().then_some(RoomLights { lights: &self.packed, changed: self.changed, base, room })
    }

    /// On the per-object path, with lights to draw, what the foliage field chooses its chunks' lists by
    /// (M6 G2d); `None` on the clustered path, whose pixels find their lights by cluster.
    pub(crate) fn field_lights(&self) -> Option<RoomLights<'_>> {
        self.room_lights(Tenant::Field)
    }

    /// The foliage field's lists this frame (M6 G2d), at most the room [`Self::field_lights`] gave: written
    /// at its base with the frame's uploads when they or the base changed.
    pub(crate) fn set_field_lists(&mut self, lists: &[ObjectLightList]) {
        self.room.set(Tenant::Field, lists);
    }

    /// On the per-object path, with lights to draw, room for `quarters` of terrain's lists after the field's (M6
    /// W13d), as many as fit within the limit, the buffer grown to hold them: whether it was replaced, so bind
    /// groups that use it must be rebuilt. Nothing on a frame that doesn't list by object.
    pub(crate) fn place_terrain(&mut self, gpu: (&wgpu::Device, &wgpu::Queue), quarters: u32) -> bool {
        if !self.lists_objects() {
            return false;
        }
        self.room.give(Tenant::Terrain, quarters);
        self.stats.room_over_limit = self.room.short;
        self.warn_full(0);
        self.reserve_room(gpu)
    }

    /// What terrain chooses its quarters' lists by (M6 W13d), at the room [`Self::place_terrain`] gave; `None`
    /// on a frame that doesn't list by object.
    pub(crate) fn terrain_lights(&self) -> Option<RoomLights<'_>> {
        self.room_lights(Tenant::Terrain)
    }

    /// Terrain's lists this frame (M6 W13d), a quarter each in draw order, at most the room
    /// [`Self::terrain_lights`] gave: written at its base with the frame's uploads when they or the base changed.
    pub(crate) fn set_terrain_lists(&mut self, lists: &[ObjectLightList]) {
        self.room.set(Tenant::Terrain, lists);
    }

    /// `frame.lights` and `frame.clusters` for the last prepared frame.
    pub(crate) fn uniforms(&self) -> LightUniforms {
        self.uniforms
    }

    pub(crate) fn stats(&self) -> LightStats {
        self.stats
    }

    /// Group 0 binding 1.
    pub(crate) fn light_buffer(&self) -> &wgpu::Buffer {
        &self.light_buffer
    }

    /// Group 0 binding 2.
    pub(crate) fn list_buffer(&self) -> &wgpu::Buffer {
        self.lists.buffer()
    }

    /// The characters' capsules by cluster (M5 L18): group 0's [`capsule_bins::FRAME_BINDING`].
    pub(crate) fn capsule_bins(&self) -> &CapsuleBins {
        &self.capsule_bins
    }

    pub(crate) fn capsule_bins_mut(&mut self) -> &mut CapsuleBins {
        &mut self.capsule_bins
    }

    /// Times the list buffer grew.
    pub(crate) fn growths(&self) -> buffer::GrowthStats {
        self.lists.growths()
    }

    /// On the per-object path, a new list buffer that holds at most `slots` lists, for tests of
    /// a full one. The frame's bind group must be rebuilt.
    #[cfg(test)]
    pub(crate) fn limit_lists(&mut self, device: &wgpu::Device, slots: u64) {
        assert_eq!(self.path, LightPath::PerObject, "only the per-object lists grow");
        self.lists = self.lists.limited(device, 256 * LIST_BYTES, slots * LIST_BYTES);
    }

    /// On the per-object path, the lights each instance slot's pixels walk in the last prepared
    /// frame, by slot (none on the clustered path, and 0 for every slot in a frame without
    /// lights): the light-list debug view's tags.
    pub(crate) fn object_counts(&self) -> impl Iterator<Item = u32> + '_ {
        let listed = self.uniforms.lights[1] == ListMode::Objects as u32;
        let capacity = self.capacity;
        let counts = (self.path == LightPath::PerObject).then(|| self.objects.counts()).into_iter().flatten();
        counts.map(move |count| if listed { count.min(capacity) } else { 0 })
    }

    /// The lights the last frame with a view draws, packed and whole: before the shares near the cap.
    #[cfg(test)]
    pub(crate) fn packed(&self) -> &[GpuLight] {
        &self.packed
    }

    /// Splits the lights between a frame's passes: the uploads pass writes what changed, and
    /// the cluster pass, if it runs this frame, bins the drawn lights (the count beside it).
    pub(crate) fn split_for_record(&mut self) -> (LightUpload<'_>, Option<(&ClusterPass, u32)>) {
        let Self {
            ref sent,
            ref mut unsent,
            ref light_buffer,
            ref lists,
            ref mut objects,
            ref cluster_pass,
            bin,
            ref capsule_bins,
            ref mut room,
            ..
        } = *self;
        let upload =
            LightUpload { sent, unsent, light_buffer, lists: lists.buffer(), objects, capsule_bins, room };
        let drawn = sent.len() as u32;
        (upload, cluster_pass.as_ref().filter(|_| bin).map(|pass| (pass, drawn)))
    }
}

/// The lights' share of a frame's uploads pass.
pub(crate) struct LightUpload<'a> {
    sent: &'a [GpuLight],
    unsent: &'a mut bool,
    light_buffer: &'a wgpu::Buffer,
    lists: &'a wgpu::Buffer,
    objects: &'a mut ObjectLists,
    capsule_bins: &'a CapsuleBins,
    room: &'a mut ListRoom,
}

impl LightUpload<'_> {
    /// Writes the lights if they changed, the per-object lists that did, and the capsules' masks
    /// on a frame that reads them, through `belt`.
    pub(crate) fn write(self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        let Self { sent, unsent, light_buffer, lists, objects, capsule_bins, room } = self;
        capsule_bins.upload(belt, encoder);
        if std::mem::take(unsent) {
            buffer::stage(belt, encoder, light_buffer, 0, bytemuck::cast_slice(sent));
        }
        objects.flush(|first, written| {
            buffer::stage(belt, encoder, lists, u64::from(first) * LIST_BYTES, bytemuck::cast_slice(written));
        });
        // The foliage field's and terrain's, after the instances' (M6 G2d, W13d).
        room.upload(|offset, written| {
            buffer::stage(belt, encoder, lists, offset, bytemuck::cast_slice(written));
        });
    }
}

/// What culling and capping a frame's lights found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Gathered {
    /// Lights that can't light anything or miss the view.
    culled: u32,
    /// Visible lights beyond the cap.
    dropped: u32,
    /// The deepest view depth a kept light reaches.
    farthest: f32,
    /// Priority lights kept.
    priority: u32,
}

/// An effect's light (M6 N13) as a local light: a point.
fn effect_light(light: &VfxPointLight) -> LocalLight {
    LocalLight {
        position: light.position,
        color: light.color,
        intensity: light.intensity,
        range: light.range,
        kind: LightKind::Point,
    }
}

/// How far, in meters, before the nearest light the cap leaves out a kept one starts to fade (M6 Z3): about a
/// quarter of a second of a run.
const CAP_BAND: f32 = 2.0;

/// How far inside the view's edge, in radians as the camera sees it, a light's range sphere reaches before it
/// ranks by its distance alone (M6 Z3): nearer the edge it ranks behind the lights the cap keeps, so one that a
/// turning camera brings in comes in through [`CAP_BAND`] and one it takes out leaves through it.
const VIEW_BAND: f32 = 0.3;

/// The luminance below which an effect's light (M6 N13) ranks behind the lights the cap keeps, the same way:
/// about a street lamp's, so a burst's light fading in or out does it through [`CAP_BAND`].
const FAINT: f32 = 1.0;

/// A rank past any a light in the world has, finite so ranks still subtract.
const BEYOND: f32 = 1.0e6;

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The share of its light a kept light ranked `rank` (a [`Candidate`]'s) draws, the nearest light the cap leaves
/// out ranked `left_out`: 1 from [`CAP_BAND`] nearer, 0 where they change places.
fn cap_share(rank: f32, left_out: f32) -> f32 {
    smooth((left_out - rank) / CAP_BAND)
}

/// How much of a light ranks by its distance (M6 Z3), from 1 to 0 as its range sphere goes from [`VIEW_BAND`]
/// inside the view's side planes to their edge (`planes`' first four), and for an effect's light as it goes
/// from [`FAINT`] to nothing: linear, so its rank moves no faster near either end.
fn presence(planes: &[Vec4; 5], eye: Vec3, light: &LocalLight, effect: bool) -> f32 {
    let reach = planes[..4]
        .iter()
        .map(|plane| plane.truncate().dot(light.position) + plane.w + light.range)
        .fold(f32::INFINITY, f32::min);
    let seen = (reach / (light.position.distance(eye).max(light.range) * VIEW_BAND)).clamp(0.0, 1.0);
    let strength = luminance(light.color.max(Vec3::ZERO) * light.intensity);
    if effect { seen * (strength / FAINT).clamp(0.0, 1.0) } else { seen }
}

/// Culls `lights` to `camera`'s view, keeps the `max` nearest it by rank ([`Candidate::rank`]; ties to the lower
/// index), the first `priority` of them before any other, and packs those into `packed`, in packet order, with the
/// share of its light each draws beside it ([`cap_share`]; a light kept by its priority fades for no light without
/// one). The lights from `effects` on are effects'. `candidates` is scratch.
fn gather(
    (lights, priority, effects): (impl IntoIterator<Item = LocalLight>, u32, u32),
    camera: &CameraData,
    max: u32,
    candidates: &mut Vec<Candidate>,
    (packed, shares): (&mut Vec<GpuLight>, &mut Vec<f32>),
) -> Gathered {
    let planes = frustum_planes(camera.proj * camera.view);
    candidates.clear();
    let mut culled = 0;
    let distance = |light: &GpuLight| {
        let [x, y, z, range] = light.position;
        Vec3::new(x, y, z).distance(camera.position) - range
    };
    for (index, light) in lights.into_iter().enumerate() {
        let visible = GpuLight::new(&light).filter(|_| sphere_visible(&planes, light.position, light.range));
        let Some(gpu) = visible else {
            culled += 1;
            continue;
        };
        let index = index as u32;
        let present = presence(&planes, camera.position, &light, index >= effects);
        candidates.push(Candidate { priority: index < priority, rank: 0.0, present, index, light: gpu });
    }
    let keep = max as usize;
    if candidates.len() > keep {
        // Where the cap falls, by each light's distance over the root of its presence: no nearer than any it
        // leaves out ranks (a light ranked below is `present` of its way from its distance to `edge + CAP_BAND`,
        // so the first `keep + 1` by this no further), moved by none coming in, which stands past every other,
        // and by the root, slowly by one partly in.
        for candidate in candidates.iter_mut() {
            let away = distance(&candidate.light).max(0.0);
            candidate.rank = if candidate.present > 0.0 { away / candidate.present.sqrt() } else { BEYOND };
        }
        let by_edge = |a: &Candidate, b: &Candidate| a.rank.total_cmp(&b.rank);
        let edge = candidates.select_nth_unstable_by(keep, by_edge).1.rank.min(BEYOND);
        for candidate in candidates.iter_mut() {
            let distance = distance(&candidate.light);
            candidate.rank = distance + (edge + CAP_BAND - distance).max(0.0) * (1.0 - candidate.present);
        }
    } else {
        for candidate in candidates.iter_mut() {
            candidate.rank = distance(&candidate.light);
        }
    }
    let dropped = candidates.len().saturating_sub(keep);
    let mut left_out = None;
    if dropped > 0 {
        if keep > 0 {
            let nearest = |a: &Candidate, b: &Candidate| {
                (b.priority.cmp(&a.priority)).then(a.rank.total_cmp(&b.rank)).then(a.index.cmp(&b.index))
            };
            let (_, &mut first, _) = candidates.select_nth_unstable_by(keep, nearest);
            left_out = Some(first);
        }
        candidates.truncate(keep);
        candidates.sort_unstable_by_key(|candidate| candidate.index);
    }
    packed.clear();
    shares.clear();
    let mut farthest = 0.0f32;
    for candidate in candidates.iter() {
        packed.push(candidate.light);
        let nearer = left_out.filter(|first| first.priority == candidate.priority);
        shares.push(nearer.map_or(1.0, |first| cap_share(candidate.rank, first.rank)));
        let [x, y, z, range] = candidate.light.position;
        let depth = -camera.view.transform_point3(Vec3::new(x, y, z)).z;
        farthest = farthest.max(depth + range);
    }
    let priority = candidates.iter().filter(|candidate| candidate.priority).count() as u32;
    Gathered { culled, dropped: dropped as u32, farthest, priority }
}

/// The near plane of a reverse-Z projection with an infinite far plane (crate docs,
/// "Conventions"): clip z is the near distance itself, so view depth is `near / z`.
fn near_plane(camera: &CameraData) -> f32 {
    debug_assert!(
        camera.proj.z_axis.z == 0.0 && camera.proj.z_axis.w == -1.0,
        "the camera must be reverse-Z with an infinite far plane"
    );
    camera.proj.w_axis.z
}

/// The view frustum's planes, facing inward, normalized: left, right, bottom, top and near.
/// The far plane is at infinity.
fn frustum_planes(clip_from_world: Mat4) -> [Vec4; 5] {
    let row = |index| clip_from_world.row(index);
    // Reverse-Z: the near plane is clip z = w.
    let planes = [row(3) + row(0), row(3) - row(0), row(3) + row(1), row(3) - row(1), row(3) - row(2)];
    planes.map(|plane| plane / plane.truncate().length().max(f32::MIN_POSITIVE))
}

fn sphere_visible(planes: &[Vec4; 5], center: Vec3, radius: f32) -> bool {
    planes.iter().all(|plane| plane.truncate().dot(center) + plane.w >= -radius)
}

/// A small deterministic generator (xorshift) for the tests.
#[cfg(test)]
pub(crate) struct Rng(pub u64);

#[cfg(test)]
impl Rng {
    /// Uniform in [0, 1).
    pub(crate) fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    pub(crate) fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> CameraData {
        CameraData::look_at(
            Vec3::new(0.0, 1.0, 5.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::Y,
            1.0,
            16.0 / 9.0,
            0.05,
        )
    }

    fn point(position: Vec3, range: f32) -> LocalLight {
        LocalLight { position, color: Vec3::ONE, intensity: 1.0, range, kind: LightKind::Point }
    }

    fn spot(inner_angle: f32, outer_angle: f32) -> LocalLight {
        LocalLight {
            kind: LightKind::Spot {
                direction: Vec3::new(0.0, -2.0, 0.0),
                inner_angle,
                outer_angle,
                shadow: false,
            },
            ..point(Vec3::ZERO, 2.0)
        }
    }

    /// What `room` writes this frame: each tenant's byte offset and its lists.
    fn sent(room: &mut ListRoom) -> Vec<(u64, Vec<ObjectLightList>)> {
        let mut sent = Vec::new();
        room.upload(|offset, lists| sent.push((offset, lists.to_vec())));
        sent
    }

    /// `room` opened after `listed` slots with the field given `asked`, as `Lights::prepare` does, its limit far.
    fn field_at(room: &mut ListRoom, listed: u32, asked: u32) -> std::ops::Range<u32> {
        let over = room.place(listed, 1000);
        room.give(Tenant::Field, asked);
        over
    }

    #[test]
    fn the_fields_lists_follow_the_instances_slots_and_give_back_what_they_grow_over() {
        // M6 G2d: the field's lists go right after the instances' slots, within the buffer's limit.
        let mut room = ListRoom::default();
        room.place(10, 100);
        assert_eq!(room.give(Tenant::Field, 8), 8);
        room.place(95, 100);
        assert_eq!(room.give(Tenant::Field, 8), 5, "within the limit");
        room.place(100, 100);
        assert_eq!(room.give(Tenant::Field, 8), 0);
        let lists = [ObjectLightList::default(), ObjectLightList::new(&[0]), ObjectLightList::new(&[0, 1])];
        let mut room = ListRoom::default();

        // Ten slots: the three lists at 10, at list 10's bytes.
        assert!(field_at(&mut room, 10, 8).is_empty());
        room.set(Tenant::Field, &lists);
        assert_eq!(sent(&mut room), [(10 * LIST_BYTES, lists.to_vec())]);
        // The same lists at the same base aren't sent again.
        assert!(field_at(&mut room, 10, 8).is_empty());
        room.set(Tenant::Field, &lists);
        assert!(sent(&mut room).is_empty());

        // The slots grow to 12, over the field's first two: those two slots are written again with the
        // instances' own lists, once, and the field's go again, at the new base.
        assert_eq!(field_at(&mut room, 12, 8), 10..12);
        room.set(Tenant::Field, &lists);
        assert_eq!(sent(&mut room).first().map(|(offset, _)| *offset), Some(12 * LIST_BYTES));
        assert!(field_at(&mut room, 12, 8).is_empty());

        // The slots grow over all of them while the field writes nothing (no chunk drawn): given back once.
        assert_eq!(field_at(&mut room, 16, 8), 12..15);
        room.set(Tenant::Field, &[]);
        assert!(sent(&mut room).is_empty());
        assert!(field_at(&mut room, 16, 8).is_empty(), "never asked for again");
        assert!(field_at(&mut room, 20, 8).is_empty());

        // Past its room, a frame's lists are cut to it.
        field_at(&mut room, 20, 2);
        room.set(Tenant::Field, &lists);
        assert_eq!(sent(&mut room).first().map(|(_, sent)| sent.len()), Some(2));

        // Three lists at 20, then one: the two left behind are still the field's, and slots growing over them
        // write their own there again.
        field_at(&mut room, 20, 8);
        room.set(Tenant::Field, &lists);
        assert_eq!(sent(&mut room).first().map(|(_, sent)| sent.len()), Some(3));
        field_at(&mut room, 20, 8);
        room.set(Tenant::Field, &lists[..1]);
        assert_eq!(sent(&mut room).first().map(|(_, sent)| sent.len()), Some(1));
        assert_eq!(field_at(&mut room, 23, 8), 20..23);
    }

    #[test]
    fn a_returning_tenant_rewrites_only_if_its_lists_were_overwritten() {
        let mut room = ListRoom::default();
        let field = [ObjectLightList::new(&[1]), ObjectLightList::new(&[2])];
        let terrain = [ObjectLightList::new(&[3])];
        let mut frame = |count: u32, draw: bool| {
            field_at(&mut room, 0, count);
            room.give(Tenant::Terrain, u32::from(draw));
            room.set(Tenant::Field, &field);
            if draw {
                room.set(Tenant::Terrain, &terrain);
            }
            sent(&mut room)
        };
        assert_eq!(frame(1, true).len(), 2);
        assert!(frame(1, false).is_empty());
        assert!(frame(1, true).is_empty());
        assert_eq!(frame(2, false), [(0, field.to_vec())]);
        assert_eq!(frame(1, true), [(0, field[..1].to_vec()), (LIST_BYTES, terrain.to_vec())]);
        assert!(frame(1, true).is_empty());
    }

    #[test]
    fn lists_left_by_a_frame_never_recorded_are_dropped_without_room() {
        // A minimized window prepares a frame and records none: the field's lists stay to be sent. The next frame
        // recorded is in a zone without foliage, so the field has no room and terrain's lists go where its did.
        let field = [ObjectLightList::new(&[1]), ObjectLightList::new(&[2]), ObjectLightList::new(&[3])];
        let terrain = [ObjectLightList::new(&[4])];
        let mut room = ListRoom::default();
        field_at(&mut room, 10, 3);
        room.set(Tenant::Field, &field);

        field_at(&mut room, 10, 0);
        room.set(Tenant::Field, &[]);
        room.give(Tenant::Terrain, 1);
        room.set(Tenant::Terrain, &terrain);
        assert_eq!(room.end(), 11, "the buffer holds the slots and terrain's one list");
        assert_eq!(sent(&mut room), [(10 * LIST_BYTES, terrain.to_vec())]);

        // Back in the first zone, the same lists go to the buffer, which never held them.
        field_at(&mut room, 10, 3);
        room.set(Tenant::Field, &field);
        assert_eq!(sent(&mut room), [(10 * LIST_BYTES, field.to_vec())]);
    }

    #[test]
    fn the_field_and_terrain_share_one_room_and_its_limit() {
        // M6 W13d: terrain's quarters take their lists after the field's room, in the same region, within the
        // same limit, written through the same upload, and anything past the limit warns once.
        let field = [ObjectLightList::default(), ObjectLightList::new(&[1])];
        let terrain = [ObjectLightList::new(&[0]), ObjectLightList::default(), ObjectLightList::new(&[0, 2])];
        let mut room = ListRoom::default();
        assert!(room.place(10, 20).is_empty());
        assert_eq!(room.give(Tenant::Field, 4), 4);
        assert_eq!(room.give(Tenant::Terrain, 3), 3);
        assert_eq!((room.of(Tenant::Field), room.of(Tenant::Terrain)), ((10, 4), (14, 3)));
        assert_eq!(room.end(), 17, "the buffer holds the instances' slots and both tenants' room");
        assert!(!room.warns(0), "nothing past the limit");
        room.set(Tenant::Field, &field);
        room.set(Tenant::Terrain, &terrain);
        assert_eq!(sent(&mut room), [(10 * LIST_BYTES, field.to_vec()), (14 * LIST_BYTES, terrain.to_vec())]);
        // Unchanged, neither goes again; a terrain list that changes sends terrain's alone.
        room.place(10, 20);
        room.give(Tenant::Field, 4);
        room.give(Tenant::Terrain, 3);
        room.set(Tenant::Field, &field);
        room.set(Tenant::Terrain, &terrain);
        assert!(sent(&mut room).is_empty());
        room.place(10, 20);
        room.give(Tenant::Field, 4);
        room.give(Tenant::Terrain, 3);
        room.set(Tenant::Field, &field);
        room.set(Tenant::Terrain, &terrain[1..]);
        assert_eq!(sent(&mut room), [(14 * LIST_BYTES, terrain[1..].to_vec())]);

        // The field's room grows: terrain's base moves after it, and its lists go again there.
        room.place(10, 20);
        room.give(Tenant::Field, 6);
        room.give(Tenant::Terrain, 3);
        assert_eq!(room.of(Tenant::Terrain), (16, 3));
        room.set(Tenant::Field, &field);
        room.set(Tenant::Terrain, &terrain);
        assert_eq!(sent(&mut room), [(16 * LIST_BYTES, terrain.to_vec())]);

        // Both at once past the limit: the field takes what it asks within it, terrain what's left, the rest of
        // its quarters none; the shortfall is counted, and warns once, however many frames it lasts.
        room.place(10, 18);
        assert_eq!(room.give(Tenant::Field, 6), 6);
        assert_eq!(room.give(Tenant::Terrain, 3), 2);
        assert_eq!((room.short, room.end()), (1, 18));
        room.set(Tenant::Terrain, &terrain);
        assert_eq!(sent(&mut room), [(16 * LIST_BYTES, terrain[..2].to_vec())]);
        assert!(room.warns(0));
        room.place(10, 12);
        assert_eq!((room.give(Tenant::Field, 6), room.give(Tenant::Terrain, 3)), (2, 0));
        assert_eq!(room.short, 7);
        assert!(!room.warns(5), "warned once, for instances past it too");
        // A frame that lists nothing by object gives neither room.
        room.close();
        assert_eq!((room.of(Tenant::Field).1, room.of(Tenant::Terrain).1, room.end()), (0, 0, 10));

        // Slots growing over both tenants' lists write their own there again, once.
        let mut room = ListRoom::default();
        room.place(10, 100);
        room.give(Tenant::Field, 2);
        room.give(Tenant::Terrain, 3);
        room.set(Tenant::Field, &field);
        room.set(Tenant::Terrain, &terrain);
        assert_eq!(sent(&mut room).len(), 2);
        assert_eq!(room.place(20, 100), 10..15);
        assert!(room.place(20, 100).is_empty());
    }

    #[test]
    fn lights_that_light_nothing_are_rejected() {
        let good = point(Vec3::ZERO, 2.0);
        assert!(GpuLight::new(&good).is_some());
        let bad = [
            LocalLight { range: 0.0, ..good },
            LocalLight { range: -1.0, ..good },
            LocalLight { range: 1e-4, ..good },
            LocalLight { range: f32::NAN, ..good },
            LocalLight { range: f32::INFINITY, ..good },
            LocalLight { intensity: 0.0, ..good },
            LocalLight { intensity: -1.0, ..good },
            LocalLight { intensity: f32::NAN, ..good },
            LocalLight { color: Vec3::ZERO, ..good },
            LocalLight { color: Vec3::new(-1.0, -2.0, 0.0), ..good },
            LocalLight { color: Vec3::new(1.0, f32::NAN, 0.0), ..good },
            LocalLight { color: Vec3::splat(f32::MAX), intensity: 10.0, ..good },
            LocalLight { position: Vec3::new(0.0, f32::INFINITY, 0.0), ..good },
            LocalLight {
                kind: LightKind::Spot {
                    direction: Vec3::ZERO,
                    inner_angle: 0.1,
                    outer_angle: 0.2,
                    shadow: false,
                },
                ..good
            },
            LocalLight {
                kind: LightKind::Spot {
                    direction: Vec3::splat(f32::NAN),
                    inner_angle: 0.1,
                    outer_angle: 0.2,
                    shadow: false,
                },
                ..good
            },
            spot(f32::NAN, 0.2),
            spot(0.1, f32::INFINITY),
        ];
        for light in bad {
            assert_eq!(GpuLight::new(&light), None, "{light:?}");
        }
        // Negative channels are clamped rather than subtracting light.
        let tinted = GpuLight::new(&LocalLight { color: Vec3::new(-1.0, 0.5, 2.0), ..good }).expect("valid");
        assert_eq!(tinted.radiance[..3], [0.0, 0.5, 2.0]);
    }

    /// The cone factor the shader computes for a direction `angle` off the spot's axis.
    fn cone(light: &GpuLight, angle: f32) -> f32 {
        let t = (angle.cos() * light.cone[0] + light.cone[1]).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    #[test]
    fn packs_points_and_spot_cones() {
        let packed = GpuLight::new(&point(Vec3::new(1.0, 2.0, 3.0), 4.0)).expect("valid");
        assert_eq!(packed.position, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(packed.radiance[3], 1.0 / 16.0);
        assert_eq!((packed.spot, packed.cone), ([0.0, 0.0, 0.0, -1.0], [0.0, 1.0, 0.0, 0.0]));
        assert_eq!(cone(&packed, 2.5), 1.0, "a point light has no cone");

        let packed = GpuLight::new(&spot(0.2, 0.4)).expect("valid");
        assert_eq!(packed.spot[..3], [0.0, -1.0, 0.0], "normalized");
        assert!((packed.spot[3] - 0.4f32.cos()).abs() < 1e-6);
        assert!(cone(&packed, 0.1) == 1.0 && cone(&packed, 0.2) > 0.999);
        // Smooth in the cosine between the angles.
        let between = cone(&packed, 0.3);
        assert!(between > 0.4 && between < 0.8 && cone(&packed, 0.35) < between, "{between}");
        assert!(cone(&packed, 0.4) < 1e-3 && cone(&packed, 0.5) == 0.0);

        // An inner angle past the outer one is a hard edge; angles past π are a full sphere.
        let hard = GpuLight::new(&spot(0.6, 0.4)).expect("valid");
        assert!(cone(&hard, 0.399) == 1.0 && cone(&hard, 0.401) == 0.0);
        let wide = GpuLight::new(&spot(4.0, 5.0)).expect("valid");
        assert_eq!(wide.spot[3], -1.0);
        assert!(cone(&wide, 1.0) == 1.0 && cone(&wide, 3.1) == 1.0);
    }

    fn run(lights: &[LocalLight], max: u32) -> (Gathered, Vec<GpuLight>) {
        let mut packed = Vec::new();
        let into = (&mut packed, &mut Vec::new());
        let gathered = gather((lights.iter().copied(), 0, u32::MAX), &camera(), max, &mut Vec::new(), into);
        (gathered, packed)
    }

    /// Which lights were packed, by their x position.
    fn kept(packed: &[GpuLight]) -> Vec<f32> {
        packed.iter().map(|light| light.position[0]).collect()
    }

    #[test]
    fn culls_lights_whose_reach_misses_the_view() {
        let lights = [
            point(Vec3::new(0.0, 1.0, 0.0), 1.0),
            // Behind the camera, out of reach of the near plane.
            point(Vec3::new(1.0, 1.0, 8.0), 1.0),
            // Behind it, but its range reaches into view.
            point(Vec3::new(2.0, 1.0, 6.0), 3.0),
            // Far off to the side, and far below.
            point(Vec3::new(503.0, 1.0, -100.0), 10.0),
            point(Vec3::new(4.0, -50.0, 0.0), 2.0),
            // Just outside the left edge, reaching in.
            point(Vec3::new(-5.0, 1.0, 0.0), 1.5),
            // Lights nothing.
            point(Vec3::new(6.0, 1.0, 0.0), 0.0),
        ];
        let (gathered, packed) = run(&lights, 64);
        assert_eq!(kept(&packed), [0.0, 2.0, -5.0]);
        assert_eq!((gathered.culled, gathered.dropped), (4, 0));
        // The deepest reach: the light at the left edge, 5 m deep, plus its range.
        assert!((gathered.farthest - 6.5).abs() < 1e-4, "{}", gathered.farthest);
    }

    #[test]
    fn keeps_the_nearest_in_packet_order() {
        // Visible lights at depths 1 to 10, shuffled, each reaching 0.5 m.
        let depths = [7.0, 2.0, 9.0, 1.0, 10.0, 4.0, 3.0, 8.0, 6.0, 5.0];
        let lights: Vec<LocalLight> =
            depths.iter().map(|&depth| point(Vec3::new(depth * 0.1, 1.0, 5.0 - depth), 0.5)).collect();
        let (gathered, packed) = run(&lights, 4);
        // Depths 2, 1, 4 and 3, in the order they came.
        let expected: Vec<f32> = [2.0f32, 1.0, 4.0, 3.0].iter().map(|depth| depth * 0.1).collect();
        assert_eq!(kept(&packed), expected);
        assert_eq!((gathered.culled, gathered.dropped), (0, 6));
        assert!((gathered.farthest - 4.5).abs() < 1e-4);

        // Equally near lights: the earlier ones win.
        let same: Vec<LocalLight> =
            (0..6).map(|i| point(Vec3::new(i as f32 * 1e-3, 1.0, 2.0), 0.5)).collect();
        let (_, packed) = run(&same, 3);
        assert_eq!(kept(&packed), [0.0, 1e-3, 2e-3]);

        // A cap of zero turns local lights off.
        let (gathered, packed) = run(&lights, 0);
        assert!(packed.is_empty());
        assert_eq!(gathered.dropped, 10);
        // More visible lights than ever fit are capped the same way.
        let many: Vec<LocalLight> = (0..MAX_LIGHTS + 10)
            .map(|i| point(Vec3::new((i % 50) as f32 * 0.02 - 0.5, 1.0, -(i as f32) * 0.01), 0.5))
            .collect();
        let (gathered, packed) = run(&many, MAX_LIGHTS);
        assert_eq!((packed.len() as u32, gathered.dropped), (MAX_LIGHTS, 10));
    }

    /// The packet's priority lights (M6 V3: the carried light) are kept past a cap that would drop them for nearer
    /// ones, in packet order still; a culled one is culled all the same.
    #[test]
    fn priority_lights_outlast_the_cap() {
        let depths = [9.0, 10.0, 1.0, 2.0, 3.0, 4.0];
        let mut lights: Vec<LocalLight> =
            depths.iter().map(|&depth| point(Vec3::new(depth * 0.1, 1.0, 5.0 - depth), 0.5)).collect();
        let mut packed = Vec::new();
        let into = (&mut packed, &mut Vec::new());
        let gathered = gather((lights.iter().copied(), 1, u32::MAX), &camera(), 3, &mut Vec::new(), into);
        let x = |depth: f32| depth * 0.1;
        assert_eq!(kept(&packed), [x(9.0), x(1.0), x(2.0)], "the far first light, then the two nearest");
        assert_eq!((gathered.priority, gathered.dropped), (1, 3));
        // Two priority lights over a cap of one: the nearer of them.
        let into = (&mut packed, &mut Vec::new());
        let gathered = gather((lights.iter().copied(), 2, u32::MAX), &camera(), 1, &mut Vec::new(), into);
        assert_eq!((kept(&packed), gathered.priority), (vec![x(9.0)], 1));
        // Behind the camera, out of reach: culled, priority or not.
        lights[0] = point(Vec3::new(0.0, 1.0, 50.0), 0.5);
        let into = (&mut packed, &mut Vec::new());
        let gathered = gather((lights.iter().copied(), 1, u32::MAX), &camera(), 3, &mut Vec::new(), into);
        assert_eq!((kept(&packed), gathered.priority, gathered.culled), (vec![x(1.0), x(2.0), x(3.0)], 0, 1));
    }

    /// Two lights change places at a cap of eight dark (M6 Z3): along a street of lamps in front of a camera walking
    /// back and forth past them, inside some and outside others, what any of them gives changes by a little a
    /// step, whichever the cap keeps; with two fewer than the cap, every one is whole to the bit.
    #[test]
    fn lights_change_places_at_the_cap_dark() {
        let street: Vec<LocalLight> =
            (0..12).map(|i| point(Vec3::new(i as f32 * 3.0, 3.0, -4.0 - (i % 3) as f32), 5.0)).collect();
        let shares = |lights: &[LocalLight], x: f32| {
            let eye = Vec3::new(x, 1.6, 12.0);
            let camera = CameraData::look_at(eye, eye - Vec3::Z, Vec3::Y, 1.2, 3.0, 0.1);
            let (mut candidates, mut packed, mut shares) = (Vec::new(), Vec::new(), Vec::new());
            let into = (&mut packed, &mut shares);
            let gathered = gather((lights.iter().copied(), 0, u32::MAX), &camera, 8, &mut candidates, into);
            let mut all = vec![0.0; lights.len()];
            for (candidate, &share) in candidates.iter().zip(&shares) {
                all[candidate.index as usize] = share;
            }
            assert_eq!(gathered.culled, 0, "at {x}: the whole street is in view");
            (all, gathered.dropped)
        };
        // 1 cm a step: a run at 60 frames a second is about 8.
        let walk = || (0..1200).map(|step| 11.0 + step as f32 * 0.01);
        let mut before = shares(&street, 11.0).0;
        let (mut most, mut swaps) = (0.0f32, 0);
        for x in walk() {
            let (now, dropped) = shares(&street, x);
            assert_eq!(dropped, 4);
            assert!(now.iter().filter(|&&share| share == 1.0).count() >= 1, "at {x}: {now:?}");
            for (was, is) in before.iter().zip(&now) {
                most = most.max((is - was).abs());
                swaps += u32::from(*was == 0.0 && *is > 0.0);
            }
            before = now;
        }
        assert!(swaps >= 2, "the walk changes which are kept: {swaps}");
        assert!(most < 0.02, "a light changes by {most} in a step of 1 cm");
        for x in walk().step_by(50) {
            let (now, dropped) = shares(&street[3..9], x);
            assert_eq!((now, dropped), (vec![1.0; 6], 0), "at {x}");
        }
        let light = GpuLight::new(&street[0]).expect("valid");
        assert_eq!(light.at(1.0), light);
        assert_eq!(light.at(0.0).radiance, [0.0, 0.0, 0.0, light.radiance[3]], "its reach stays");
    }

    /// The shares a cap of eight gives `lights` (by index, 0 for a light not kept) for a camera at `eye` facing
    /// `yaw` radians round from -z, and how many it left out.
    fn shares_facing(lights: &[LocalLight], effects: u32, eye: Vec3, yaw: f32) -> (Vec<f32>, u32) {
        let ahead = Vec3::new(-yaw.sin(), -0.1, -yaw.cos());
        let camera = CameraData::look_at(eye, eye + ahead, Vec3::Y, 1.0, 16.0 / 9.0, 0.1);
        let (mut candidates, mut packed, mut shares) = (Vec::new(), Vec::new(), Vec::new());
        let into = (&mut packed, &mut shares);
        let gathered = gather((lights.iter().copied(), 0, effects), &camera, 8, &mut candidates, into);
        let mut all = vec![0.0; lights.len()];
        for (candidate, &share) in candidates.iter().zip(&shares) {
            all[candidate.index as usize] = share;
        }
        (all, gathered.dropped)
    }

    /// A camera turning on the spot in a square of lamps, a tenth of a degree a frame, brings lamps into the view
    /// and takes others out of it while the cap of eight binds throughout (M6 Z3): no light's share, kept or not,
    /// changes by more than about a third in a frame, where a lamp coming into view pushed the eighth out whole.
    #[test]
    fn a_turning_camera_changes_the_lights_at_the_cap_dark() {
        let mut rng = Rng(0x5A93);
        let mut lamps = Vec::new();
        for i in -5..=5 {
            for j in -5..=5 {
                let at =
                    Vec3::new(i as f32 * 9.0 + rng.range(-2.0, 2.0), rng.range(2.5, 4.0), j as f32 * 9.0);
                lamps.push(point(at + Vec3::Z * rng.range(-2.0, 2.0), rng.range(4.0, 8.0)));
            }
        }
        let eye = Vec3::new(0.3, 1.6, 0.2);
        let steps = 3600;
        let yaw = |step: u32| (step as f32 * 0.1).to_radians();
        let mut before = shares_facing(&lamps, u32::MAX, eye, yaw(0)).0;
        let (mut most, mut swaps) = (0.0f32, 0);
        for step in 1..=steps {
            let (now, dropped) = shares_facing(&lamps, u32::MAX, eye, yaw(step));
            assert!(dropped >= 4, "at step {step}: the cap binds");
            for (was, is) in before.iter().zip(&now) {
                most = most.max((is - was).abs());
                swaps += u32::from(*was == 0.0 && *is > 0.0);
            }
            before = now;
        }
        assert!(swaps >= 20, "the turn changes which are kept: {swaps}");
        assert!(most < 0.35, "a light changes by {most} in a tenth of a degree");

        // An effect's light beside the camera brightening from nothing to a lamp's strength over a second and a
        // half, and back, takes the eighth's place and gives it back as gently.
        let effect = lamps.len();
        lamps.push(LocalLight { intensity: 0.0, ..point(eye + Vec3::new(0.5, 0.0, -2.0), 4.0) });
        let (mut most, mut kept) = (0.0f32, false);
        let mut before = shares_facing(&lamps, effect as u32, eye, 0.0).0;
        for frame in 1..=180 {
            lamps[effect].intensity = 1.0 - (frame as f32 / 90.0 - 1.0).abs();
            let (now, _) = shares_facing(&lamps, effect as u32, eye, 0.0);
            for (was, is) in before.iter().zip(&now) {
                most = most.max((is - was).abs());
            }
            kept |= now[effect] == 1.0;
            before = now;
        }
        assert!(kept, "the effect's light is whole at its brightest");
        assert!(most < 0.35, "a light changes by {most} in a frame of the effect's");
    }

    #[test]
    fn frustum_planes_face_inward() {
        let camera = camera();
        let planes = frustum_planes(camera.proj * camera.view);
        assert!(sphere_visible(&planes, Vec3::new(0.0, 1.0, 0.0), 0.0));
        assert!(sphere_visible(&planes, Vec3::new(0.0, 1.0, -1.0e6), 0.0), "no far plane");
        assert!(!sphere_visible(&planes, Vec3::new(0.0, 1.0, 5.1), 0.0), "behind the near plane");
        assert!(sphere_visible(&planes, Vec3::new(0.0, 1.0, 5.1), 0.2));
        for plane in planes {
            assert!((plane.truncate().length() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn near_plane_comes_from_the_projection() {
        assert!((near_plane(&camera()) - 0.05).abs() < 1e-7);
    }
}

/// Tests that read the cluster buffer back. They need a GPU: run them with
/// `cargo test -p sapphire_render --tests -- --ignored`.
#[cfg(test)]
mod gpu_tests {
    use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};

    use super::clusters::{CLUSTER_COUNT, reference};
    use super::*;
    use crate::graph::{FrameGraph, GraphExecutor};
    use crate::{FramePacketRing, Renderer, ViewData};

    /// A random light near the camera's target: points and spots, some reaching far.
    fn random_light(rng: &mut Rng) -> LocalLight {
        let position = Vec3::new(rng.range(-4.0, 4.0), rng.range(-1.0, 4.0), rng.range(-8.0, 3.0));
        let kind = if rng.next() < 0.4 {
            let outer = rng.range(0.1, 1.4);
            let direction = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
            LightKind::Spot { direction, inner_angle: outer * rng.next(), outer_angle: outer, shadow: false }
        } else {
            LightKind::Point
        };
        let range = if rng.next() < 0.1 { rng.range(4.0, 12.0) } else { rng.range(0.2, 2.5) };
        LocalLight { position, color: Vec3::ONE, intensity: 1.0, range, kind }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn gpu_clusters_match_the_cpu_reference() {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        // More lights than a cluster lists, so crowded clusters overflow.
        let settings = RenderSettings { max_lights: 400, ..RenderSettings::default() };
        let mut renderer =
            Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, settings).expect("renderer");
        let camera = CameraData::look_at(
            Vec3::new(1.0, 2.0, 6.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::Y,
            0.9,
            16.0 / 9.0,
            0.05,
        );
        let mut rng = Rng(5);
        let mut packets = FramePacketRing::new();
        let packet = packets.begin();
        packet.views.push(ViewData::new(camera));
        packet.lights.extend((0..500).map(|_| random_light(&mut rng)));
        renderer.prepare(&gpu, packets.current());

        let stats = renderer.stats().lights;
        assert!(stats.drawn > 200 && stats.culled > 0, "{stats:?}");
        assert_eq!((stats.clusters, stats.list_capacity), (CLUSTER_COUNT, 64));
        let lights = renderer.lights();
        let packed = lights.packed().to_vec();
        let LightUniforms { lights: [drawn, mode, stride, capacity], clusters: depths } = lights.uniforms();
        assert_eq!((drawn as usize, mode), (packed.len(), ListMode::Clusters as u32));
        let lists = lights.list_buffer().clone();
        let readback = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: lists.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 320, height: 180, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());

        let scope = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        renderer.record(&mut graph, target);
        let (lists, readback_buffer) = (&lists, &readback);
        graph.add_pass("read clusters").side_effect().record(move |ctx| {
            ctx.encoder.copy_buffer_to_buffer(lists, 0, readback_buffer, 0, lists.size());
        });
        let mut executor = GraphExecutor::new();
        executor.execute(&gpu, graph).expect("a valid graph");
        assert!(pollster::block_on(scope.pop()).is_none());
        assert_eq!(
            executor.stats().passes,
            16,
            "uploads, light clusters, sky cube, character prepass, main, 9 bloom, post, readback"
        );
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let words: Vec<u32> = bytemuck::cast_slice(&readback.get_mapped_range(..).expect("mapped")).to_vec();

        // The GPU and CPU round differently, so a light whose sphere grazes a cluster may go
        // either way: it must be listed if it touches with a slightly smaller radius, and may
        // be only if it touches with a slightly larger one.
        let view_from_clip = camera.view * (camera.proj * camera.view).inverse();
        let bin = |padding: f32| {
            reference::bin(&packed, camera.view, view_from_clip, (depths[0], depths[3]), u32::MAX, padding)
        };
        let (surely, maybe) =
            (bin(reference::CULL_PADDING * (1.0 - 2e-3)), bin(reference::CULL_PADDING * (1.0 + 2e-3)));
        let exact = bin(reference::CULL_PADDING);
        let (mut full, mut matching) = (0, 0);
        for cluster in 0..CLUSTER_COUNT as usize {
            let base = cluster * stride as usize;
            let count = words[base];
            assert!(count <= capacity, "cluster {cluster} lists {count}");
            let listed: Vec<u32> =
                (0..count as usize).map(|i| (words[base + 1 + i / 2] >> (16 * (i % 2))) & 0xffff).collect();
            assert!(listed.windows(2).all(|pair| pair[0] < pair[1]), "cluster {cluster}: {listed:?}");
            assert!(
                listed.iter().all(|index| maybe[cluster].contains(index)),
                "cluster {cluster}: {listed:?}"
            );
            // A full cluster keeps the earliest lights: every sure light before its last.
            let last = if count == capacity { listed.last().copied().unwrap_or(0) } else { u32::MAX };
            full += usize::from(count == capacity);
            for index in surely[cluster].iter().filter(|&&index| index <= last) {
                assert!(listed.contains(index), "cluster {cluster} misses light {index}: {listed:?}");
            }
            let expected: Vec<u32> = exact[cluster].iter().copied().take(capacity as usize).collect();
            matching += usize::from(listed == expected);
        }
        eprintln!(
            "{} lights: {matching} of {CLUSTER_COUNT} clusters match the reference exactly, {full} are full",
            packed.len()
        );
        assert!(full > 0, "the light set should overflow some clusters");
        assert!(matching * 100 >= CLUSTER_COUNT as usize * 99, "{matching} of {CLUSTER_COUNT} match exactly");
    }

    /// A lamp's drawn beam marks its light for the froxel grid (M6 V14a) only on a tier that can light the grid and
    /// a frame that asks: on the phones, a frame with a beam (and asking) leaves every light record as it was, so a
    /// beam entering or leaving the cap chooses no list again there.
    #[test]
    #[ignore = "needs a GPU"]
    fn only_a_frame_that_can_light_the_grid_marks_a_beams_light() {
        use crate::beams::Beam;
        use crate::quality::{TierId, TierTable};
        use crate::{Fog, FroxelAir, HeightFog};
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let table = TierTable::shipped();
        let lamp = LocalLight {
            position: Vec3::new(0.0, 1.0, -6.0),
            color: Vec3::ONE,
            intensity: 4.0,
            range: 4.0,
            kind: LightKind::Point,
        };
        let beam = Beam {
            position: lamp.position,
            direction: Vec3::NEG_Y,
            half_angle: 0.4,
            radius: 0.1,
            length: 3.0,
            softness: 0.5,
            light: Vec3::ONE,
        };
        let camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 1.2, 16.0 / 9.0, 0.05);
        for (tier, marked) in
            [(TierId::MobileHigh, 0.0), (TierId::MobileLow, 0.0), (TierId::DesktopHigh, 1.0)]
        {
            let mut renderer =
                Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, table.get(tier).render_settings())
                    .expect("renderer");
            let mut packets = FramePacketRing::new();
            let packet = packets.begin();
            packet.views.push(ViewData::new(camera));
            packet.fog = Fog {
                height: HeightFog { color: Vec3::splat(0.3), density: 0.03, falloff: 0.0, base: 0.0 },
                ..Fog::default()
            };
            packet.froxels = Some(FroxelAir::default());
            packet.lights.push(lamp);
            packet.beams.push(beam);
            renderer.prepare(&gpu, packets.current());
            assert_eq!(renderer.stats().beams.drawn, 1, "{tier}: the beam draws");
            let marks: Vec<f32> = renderer.lights().packed().iter().map(|light| light.cone[3]).collect();
            assert_eq!(marks, [marked], "{tier}");
            assert_eq!(renderer.lights().left_to_beams(), u32::from(marked > 0.0), "{tier}");
        }
    }
}
