//! The characters mirrored in water on Mobile-High (M6 W11, a spike; spec §5.12, "As built (M6 W11)"): the phones
//! trace no screen-space reflections (M6 W10), so a character standing by a lake had no reflection in it, the most
//! visible thing still water shows. Here the frame's characters alone are drawn once more, from the camera
//! mirrored through one water body's plane, into a colour target at half the scene's width and height, which the
//! water's surface reads over its probe's or the sky's reflection.
//!
//! # The view
//!
//! - **Which plane:** one a frame, the nearest flat still body drawn from above under the eye (a lake, never a
//!   river), else the sea (`Water::mirror_plane`). A frame with the eye under it, or less than [`LEAST_HEIGHT`]
//!   over it, mirrors nothing: the oblique depth crowds toward a constant as the eye nears the plane.
//! - **Which characters:** the instances the frame lists as characters (`FramePacket::characters`) whose body
//!   ([`CharacterBody`]) rises above the plane and stands within [`REACH`] metres of the body's bounds (anywhere
//!   for the sea), among those the main view draws (its cull's verdict: a character out of the frame isn't
//!   mirrored). A character with no body, whose place the renderer doesn't know, isn't. A frame with none, or no
//!   water drawn, adds no pass.
//! - **The camera** ([`mirror_camera`]): the main camera reflected through the plane and turned left for right, so
//!   it is a proper camera whose front faces stay front faces through the tier's culling; the water reads its
//!   picture flipped back. Its projection's near plane is the water's (an oblique near plane), so whatever of a
//!   character lies under the surface, a wader's legs, is clipped there, and depth stays monotonic along each ray.
//! - **The pass** ([`PASS`]): one render pass before the main pass, drawing the mirrored characters' main-pass draws
//!   (surfaces, outline hulls, eyes) through the tier's own pipelines, 4× MSAA in tile memory as the main pass,
//!   resolved into the target, cleared to opaque black (0, 0, 0, 1). The character pipelines write alpha as post's
//!   character mask, 0 where a character covers and its glow where it glows, so the resolved alpha is 1 less the
//!   coverage and the colour is premultiplied by it; the read takes `1 − alpha` as coverage. A glowing pixel
//!   (`glow` above 0) reads as partly uncovered, so the probe shows through it by its glow. No mesh pipeline of its
//!   own; its view is a slot of its own after the insets'. Its group 0 is the world's but for the cleared character
//!   prepass targets (1 × 1, never drawn: the oblique projection's depth isn't the one the rim's and the bangs'
//!   shadow's depth tests convert, so the mirrored character takes the rim it would against an empty background,
//!   its Fresnel gate alone, and no bangs' shadow) and the stand-in for the traced reflections, since the main frame
//!   group binds this target there.
//!
//! # The read
//!
//! The world's frame groups bind the target at group 0's binding 25, where the desktops bind W10's trace, and the
//! water's pipelines on a renderer that mirrors read it (`water.wgsl`'s `PLANAR_REFLECTIONS`,
//! `reflections.wgsl`'s `planar_reflection_over`): at the pixel's place flipped left for right, moved by the shading
//! normal's tilt as W10's read is, mixed over the probe's or the sky's reflection by its coverage and the water's
//! gloss, before Fresnel weighs it. Only the mirrored body's water reads it: the plane's height and [`ON_PLANE`]
//! ride the water's ring-events header's second and third words (`Water::set_mirror`), and water whose rest height
//! (before its waves, so no wave cuts the image) lies further than [`ON_PLANE`] from the plane reads nothing,
//! fading out over its outer half; a frame that mirrors nothing sets the gate's width to 0. A frame that mirrors nothing after one that did, and the frame that makes the target anew,
//! clear it to opaque black, which reads as uncovered; until a frame mirrors, binding 25 holds a 1 × 1 opaque black
//! stand-in of its own.
//!
//! # Tiers
//!
//! `tiers.ron`'s `planar_reflection`: on Mobile-High alone. The desktops trace W10's reflections, which take
//! binding 25, so a renderer that traces never mirrors whatever its setting; Mobile-Low has neither. Off, nothing
//! is allocated, no view slot is taken and the water's pipelines are as they were. The dev sandbox's
//! `--planar-reflection on|off` overrides the tier.
//!
//! # What it can't do
//!
//! One plane a frame, chosen by its distance to the eye without hysteresis: walking between two bodies, a character
//! mirrored in one pops out when the other, more than [`REACH`] from her, becomes the nearer. The characters alone:
//! the world, effects and particles stay the probe's. Water further than [`ON_PLANE`] from the plane reads none;
//! water at the plane's height, a brook's last stretch into the pond or a sea at its level, reads it. A transparent
//! character layer (a veil, sheer cloth) over nothing of her own blends over the clear and keeps its alpha, so its
//! colour adds over the probe rather than covering it (only mirror-only blend states, so mirror-only pipelines,
//! would fix it). Only characters the main view draws, so a character just below the frame's edge whose
//! reflection would show is missing. Fog is the world's, by the mirrored camera's distance, which is the reflected ray's length.
//!
//! # Counters (R9)
//!
//! [`PlanarReflectionStats`] in `RenderStats::planar_reflection`: whether the renderer mirrors, whether the frame
//! did, the instances drawn, the target's size and bytes (the memory ledger's `planar_reflection_mib`); the pass's
//! draws count in `FrameCounts::planar_reflection`.

use glam::{Mat4, Vec2, Vec3, Vec4};
use sapphire_rhi::wgpu;

use crate::character_prepass::CharacterPrepassTargets;
use crate::gpu_types::{FrameUniforms, ViewUniforms};
use crate::pipelines::{Layouts, SCENE_COLOR_FORMAT};
use crate::renderer::{FrameBindGroups, FrameBindings, create_frame_bind_groups};
use crate::{CameraData, CharacterBody, CharacterInstance};

/// The pass's name in the frame graph and its timings.
pub const PASS: &str = "planar reflection";

/// The mirrored picture: the scene's colour format, colour × coverage and 1 less the coverage in alpha.
pub(crate) const FORMAT: wgpu::TextureFormat = SCENE_COLOR_FORMAT;

/// Scene pixels per mirrored pixel along each axis: a quarter of the scene's pixels.
pub const DIVISOR: u32 = 2;

/// How far from a body's bounds a character's body may stand and still be mirrored in it, metres, across and
/// above its surface: a character on the bank by a lake's edge.
pub const REACH: f32 = 4.0;

/// The most a body's bounds may rise across it and still mirror, metres: a lake is flat, a river falls.
pub(crate) const FLAT: f32 = 0.05;

/// How far from the plane a water fragment's rest height (before its waves) may lie and still read the mirror,
/// metres: twice `FLAT` (0.05 m), the whole mirror within half of it and fading out to its edge, so a body at another
/// height reads none and no wave cuts the image.
pub const ON_PLANE: f32 = 2.0 * FLAT;

/// The least height of the eye over the plane that mirrors, metres: nearer, the oblique depth along each ray falls
/// by about `h / (c·t)` and crowds toward a constant (at 5 cm and 20 m, about a dozen f32 steps a centimetre).
pub const LEAST_HEIGHT: f32 = 0.1;

/// The pipelines' constants.
pub(crate) mod override_constant {
    /// The water reads the mirrored characters (`water.wgsl`).
    pub const READ: &str = "PLANAR_REFLECTIONS";
}

/// Whether a renderer mirrors characters in water: its setting asks and it doesn't trace screen-space reflections
/// (M6 W10), whose trace binding 25 holds. Only for a tier whose lights go by object (Mobile-High's `PerObject`):
/// clustered lights slice by the view's depth, which the oblique projection bends, so a clustered tier that
/// mirrored would put every mirrored fragment in the nearest slice.
pub(crate) const fn mirrors(setting: bool, traces: bool, lights: crate::LightPath) -> bool {
    setting && !traces && matches!(lights, crate::LightPath::PerObject)
}

/// The mirrored picture's size for a scene of `size`: half each side, rounded up, at least a pixel.
pub fn size_for((width, height): (u32, u32)) -> (u32, u32) {
    (width.div_ceil(DIVISOR).max(1), height.div_ceil(DIVISOR).max(1))
}

/// The plane a frame mirrors its characters in (`Water::mirror_plane`): its height, and the body's bounds across
/// x and z, `None` for the sea, which reaches everywhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MirrorPlane {
    pub height: f32,
    pub across: Option<(Vec2, Vec2)>,
}

impl MirrorPlane {
    /// Whether a character whose body is `body` (placed in the world) is mirrored in it: it rises above the plane
    /// and stands within [`REACH`] of the body, across and above.
    pub(crate) fn reaches(&self, body: &CharacterBody) -> bool {
        if !body.casts() {
            return false;
        }
        let low = body.base.y.min(body.top.y) - body.radius;
        let high = body.base.y.max(body.top.y) + body.radius;
        if high <= self.height || low > self.height + REACH {
            return false;
        }
        let Some((min, max)) = self.across else { return true };
        // The capsule's axis's nearest point across to the bounds, less its radius.
        let (base, top) = (Vec2::new(body.base.x, body.base.z), Vec2::new(body.top.x, body.top.z));
        let distance = |point: Vec2| (point - point.clamp(min, max)).length();
        distance(base).min(distance(top)) - body.radius <= REACH
    }
}

/// `camera` mirrored through the water's plane at `height` (M6 W11): placed at its reflection, turned left for right
/// so its view is a proper rotation (its image is the reflection's, flipped across), its projection's near plane
/// the water's, so nothing under the surface draws. `None` with the eye at or under the plane, or less than
/// [`LEAST_HEIGHT`] over it.
pub fn mirror_camera(camera: &CameraData, height: f32) -> Option<CameraData> {
    // NaN, as at or under the plane, mirrors nothing.
    if (camera.position.y - height).partial_cmp(&LEAST_HEIGHT) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let reflect = Mat4::from_translation(Vec3::new(0.0, 2.0 * height, 0.0))
        * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
    let across = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let view = across * camera.view * reflect;
    // The plane, its upper side in front: a world point p is above it where (0, 1, 0, −height) · p > 0, and planes
    // map into view space by the inverse transpose.
    let plane = view.inverse().transpose() * Vec4::new(0.0, 1.0, 0.0, -height);
    Some(CameraData {
        view,
        proj: oblique(camera.proj, plane),
        position: reflect.transform_point3(camera.position),
    })
}

/// `proj` (reverse-Z, infinite far) with its near plane `plane` (view space, its kept side positive) in place of
/// its own: clip z becomes w less a share of the plane's distance, so a point is kept where it lies above the plane
/// (z ≤ w) and its depth runs from 1 at the plane toward 1 − the share far away, falling along every ray. The
/// share keeps z at or above 0 inside the frustum's sides, where a point's distance from the plane is at most its
/// distance from the eye, at most w times the frustum's widest slope.
fn oblique(proj: Mat4, plane: Vec4) -> Mat4 {
    let plane = plane / plane.truncate().length();
    let (slope_x, slope_y) = (1.0 / proj.x_axis.x, 1.0 / proj.y_axis.y);
    let share = 1.0 / (1.0 + slope_x * slope_x + slope_y * slope_y).sqrt();
    let w = proj.row(3);
    let rows = [proj.row(0), proj.row(1), w - share * plane, w];
    Mat4::from_cols(rows[0], rows[1], rows[2], rows[3]).transpose()
}

/// What the frame's mirror did (R9, `RenderStats::planar_reflection`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanarReflectionStats {
    /// The renderer mirrors characters in water (its tier's setting, on a renderer that doesn't trace).
    pub enabled: bool,
    /// The frame drew the mirrored view: water drew from above with a character within reach of it.
    pub mirrored: bool,
    /// The listed instances it mirrored (each part of a character its own), before the main view's cull.
    pub characters: u32,
    /// Its target's size: (0, 0) until a frame mirrors.
    pub size: (u32, u32),
    /// Its target's bytes, held from the first frame that mirrors while the renderer does (the memory ledger's row).
    pub bytes: u64,
}

/// The mirrored picture, persistent at its size, which group 0 binds.
#[derive(Debug)]
struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// The mirror's view, constants, targets and this frame's plan (M6 W11): made only on a renderer that mirrors.
#[derive(Debug)]
pub(crate) struct PlanarReflection {
    device: wgpu::Device,
    frame_uniforms: wgpu::Buffer,
    frame_groups: FrameBindGroups,
    /// 1 × 1 and never drawn: the mirrored characters read no character prepass (see the module docs).
    character_prepass: CharacterPrepassTargets,
    /// Made by the first frame that mirrors, then kept at the scene's size while the renderer mirrors.
    target: Option<Target>,
    /// What binding 25 holds until then: 1 × 1 opaque black, which reads as uncovered.
    stand_in: wgpu::TextureView,
    /// This frame's plane's height, where it mirrors.
    height: f32,
    /// The frame's listed characters' instance slots and bodies, as the packet gave them.
    bodies: Vec<(u32, CharacterBody)>,
    /// This frame's mirrored characters' instance slots, sorted.
    slots: Vec<u32>,
    constants: FrameUniforms,
    view: ViewUniforms,
    /// The target holds a picture a frame drew, which a frame mirroring nothing clears.
    held: bool,
    /// This frame clears it without drawing.
    clears: bool,
    stats: PlanarReflectionStats,
}

impl PlanarReflection {
    /// The mirror, its group 0 made from `world`'s resources but for its own constants and character targets and
    /// the traced reflections' stand-in, and no target until a frame mirrors.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: &Layouts,
        world: FrameBindings<'_>,
    ) -> Self {
        let frame_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("planar reflection frame uniforms"),
            size: size_of::<FrameUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let character_prepass = CharacterPrepassTargets::new(device);
        let frame_groups = create_frame_bind_groups(
            device,
            layouts,
            FrameBindings { uniforms: &frame_uniforms, character_prepass: &character_prepass, ..world },
        );
        Self {
            device: device.clone(),
            frame_uniforms,
            frame_groups,
            character_prepass,
            target: None,
            stand_in: stand_in(device, queue),
            height: 0.0,
            bodies: Vec::new(),
            slots: Vec::new(),
            constants: bytemuck::Zeroable::zeroed(),
            view: bytemuck::Zeroable::zeroed(),
            held: false,
            clears: false,
            stats: PlanarReflectionStats { enabled: true, ..PlanarReflectionStats::default() },
        }
    }

    /// Makes its group 0 again around the world's resources just replaced (`world`, whose traced reflections are
    /// the stand-in).
    pub(crate) fn rebind(&mut self, layouts: &Layouts, world: FrameBindings<'_>) {
        let bindings = FrameBindings {
            uniforms: &self.frame_uniforms,
            character_prepass: &self.character_prepass,
            ..world
        };
        self.frame_groups = create_frame_bind_groups(&self.device, layouts, bindings);
    }

    /// What the world's group 0 binds at binding 25: the target once a frame has mirrored, the stand-in before.
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        self.target.as_ref().map_or(&self.stand_in, |target| &target.view)
    }

    /// The plane's height this frame where it mirrors (the water's gate, `Water::set_mirror`), `None` where it
    /// doesn't.
    pub(crate) fn plane(&self) -> Option<f32> {
        self.stats.mirrored.then_some(self.height)
    }

    /// Takes the packet's listed `characters`' bodies, with their instance slots from `slot`, for the frame's plan.
    /// Allocates nothing once its list has grown.
    pub(crate) fn take_characters(
        &mut self,
        characters: &[CharacterInstance],
        slot: impl Fn(crate::InstanceId) -> Option<u32>,
    ) {
        self.bodies.clear();
        let placed = characters.iter().filter_map(|character| Some((slot(character.id)?, character.body)));
        self.bodies.extend(placed);
    }

    /// Plans a frame whose scene is `size` pixels: mirrors the characters [`Self::take_characters`] took that `plane`
    /// reaches, from `camera`, under the world's constants `world`; or clears a picture a frame left where it mirrors
    /// nothing. The first frame that mirrors makes the target, and a target kept follows the scene's size: returns
    /// whether it was made anew, so the world's group 0 binds the new one. Allocates nothing else once its list has
    /// grown.
    pub(crate) fn plan(
        &mut self,
        camera: &CameraData,
        plane: Option<MirrorPlane>,
        world: &FrameUniforms,
        size: (u32, u32),
    ) -> bool {
        self.slots.clear();
        let mirror = plane.and_then(|plane| Some((plane, mirror_camera(camera, plane.height)?)));
        if let Some((plane, _)) = mirror {
            let reached = self.bodies.iter().filter(|(_, body)| plane.reaches(body));
            self.slots.extend(reached.map(|&(slot, _)| slot));
            self.slots.sort_unstable();
            self.slots.dedup();
        }
        let mirrors = mirror.is_some() && !self.slots.is_empty();
        let size = size_for(size);
        let made = (mirrors || self.target.is_some())
            && self
                .target
                .as_ref()
                .is_none_or(|target| (target.texture.width(), target.texture.height()) != size);
        if made {
            // A new texture is zeroed, which reads as covered black: the frame that makes it clears it.
            self.target = Some(target(&self.device, size));
        }
        let mirrored = match mirror {
            Some((plane, camera)) if !self.slots.is_empty() => {
                self.height = plane.height;
                self.constants = FrameUniforms {
                    // The mirrored camera stands under the surface: the world's water fog is the main view's.
                    under_water: crate::fog::GpuUnderwater::default(),
                    ..*world
                }
                .inset_capsules();
                self.view = ViewUniforms::new(&camera, size, camera.proj * camera.view, [0.0; 2]);
                true
            }
            _ => false,
        };
        self.clears = !mirrored && (self.held || made);
        self.held = mirrored;
        let size =
            self.target.as_ref().map_or((0, 0), |target| (target.texture.width(), target.texture.height()));
        self.stats = PlanarReflectionStats {
            enabled: true,
            mirrored,
            characters: if mirrored { self.slots.len() as u32 } else { 0 },
            size,
            bytes: u64::from(size.0)
                * u64::from(size.1)
                * u64::from(FORMAT.block_copy_size(None).unwrap_or(8)),
        };
        made
    }

    /// Whether instance slot `slot` is mirrored this frame.
    pub(crate) fn mirrors_slot(&self, slot: u32) -> bool {
        self.stats.mirrored && self.slots.binary_search(&slot).is_ok()
    }

    /// The frame that planned it never ran: whatever it drew or cleared may not be there, so the next frame that
    /// mirrors nothing clears again.
    pub(crate) fn frame_lost(&mut self) {
        self.held = true;
    }

    pub(crate) fn stats(&self) -> PlanarReflectionStats {
        self.stats
    }

    /// This frame's part for its passes, its view at `view_offset` in the view uniforms: `None` where it neither
    /// draws nor clears.
    pub(crate) fn split_for_record(&self, view_offset: u32) -> Option<PlanarDraw<'_>> {
        let target = self.target.as_ref().filter(|_| self.stats.mirrored || self.clears)?;
        Some(PlanarDraw {
            draws: self.stats.mirrored,
            view_offset,
            frame_groups: &self.frame_groups,
            target: &target.view,
            size: self.stats.size,
            frame: &self.frame_uniforms,
            constants: self.constants,
            view: self.view,
        })
    }
}

/// The mirror's frame: its uploads and its pass ([`PlanarReflection::split_for_record`]).
#[derive(Clone, Copy)]
pub(crate) struct PlanarDraw<'f> {
    /// It draws the mirrored characters; else it only clears the target.
    pub draws: bool,
    pub view_offset: u32,
    pub frame_groups: &'f FrameBindGroups,
    pub target: &'f wgpu::TextureView,
    pub size: (u32, u32),
    frame: &'f wgpu::Buffer,
    constants: FrameUniforms,
    view: ViewUniforms,
}

impl PlanarDraw<'_> {
    /// Stages its constants and its view into `views`, where it draws.
    pub(crate) fn write(
        &self,
        belt: &mut wgpu::util::StagingBelt,
        encoder: &mut wgpu::CommandEncoder,
        views: &wgpu::Buffer,
    ) {
        if !self.draws {
            return;
        }
        crate::buffer::stage(belt, encoder, self.frame, 0, bytemuck::bytes_of(&self.constants));
        crate::buffer::stage(
            belt,
            encoder,
            views,
            u64::from(self.view_offset),
            bytemuck::bytes_of(&self.view),
        );
    }
}

/// 1 × 1 opaque black (0, 0, 0, 1): no character covers it.
fn stand_in(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("no planar reflection"),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // Half floats: 0, 0, 0 and 1 (0x3c00), little-endian.
    let texel: [u8; 8] = [0, 0, 0, 0, 0, 0, 0x00, 0x3c];
    queue.write_texture(
        texture.as_image_copy(),
        &texel,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: Some(1) },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn target(device: &wgpu::Device, (width, height): (u32, u32)) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(PASS),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        // Copyable, so tools and tests can read it back.
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    Target { view: texture.create_view(&wgpu::TextureViewDescriptor::default()), texture }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> CameraData {
        // Two metres over a lake at 1 m, looking down at a point ten metres ahead.
        CameraData::look_at(Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 1.0, -10.0), Vec3::Y, 1.0, 1.5, 0.1)
    }

    /// Where `point` lands in `camera`'s clip space, divided.
    fn ndc(camera: &CameraData, point: Vec3) -> Vec3 {
        (camera.proj * camera.view).project_point3(point)
    }

    #[test]
    fn a_point_over_the_water_lands_where_its_reflection_does_flipped_across() {
        let (camera, height) = (camera(), 1.0);
        let mirror = mirror_camera(&camera, height).expect("the eye is over the water");
        assert!((mirror.position - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-6);
        assert!(mirror.view.determinant() > 0.0, "a proper rotation: front faces stay front faces");
        for point in [Vec3::new(0.5, 2.0, -8.0), Vec3::new(-1.5, 1.2, -12.0), Vec3::new(2.0, 3.5, -20.0)] {
            // The main camera sees the point's reflection (under the water) where the mirror draws the point.
            let reflected = Vec3::new(point.x, 2.0 * height - point.y, point.z);
            let (seen, drawn) = (ndc(&camera, reflected), ndc(&mirror, point));
            assert!((seen.x + drawn.x).abs() < 1e-4 && (seen.y - drawn.y).abs() < 1e-4, "{seen} {drawn}");
            assert!(drawn.z > 0.0 && drawn.z <= 1.0, "kept: {drawn}");
        }
    }

    #[test]
    fn the_near_plane_is_the_waters_and_depth_falls_along_a_ray() {
        let (camera, height) = (camera(), 1.0);
        let mirror = mirror_camera(&camera, height).expect("the eye is over the water");
        let clip = |point: Vec3| mirror.proj * mirror.view * point.extend(1.0);
        // Under the surface: clipped (z past w); over it, kept.
        for under in [Vec3::new(0.0, 0.9, -8.0), Vec3::new(1.0, 0.5, -15.0)] {
            let clip = clip(under);
            assert!(clip.z > clip.w, "{under} drew: {clip}");
        }
        let depths: Vec<f32> = (1..40)
            .map(|step| ndc(&mirror, Vec3::new(0.3, 1.0 + 0.1 * step as f32, -9.0)))
            .map(|ndc| ndc.z)
            .collect();
        assert!(depths.iter().all(|depth| (0.0..=1.0).contains(depth)), "{depths:?}");
        // Along one ray from the mirrored eye, nearer points are deeper (reverse-Z).
        let toward = (Vec3::new(0.3, 2.0, -9.0) - mirror.position).normalize();
        let along: Vec<f32> =
            (1..30).map(|step| ndc(&mirror, mirror.position + toward * (2.5 + step as f32)).z).collect();
        assert!(along.windows(2).all(|pair| pair[1] < pair[0]), "{along:?}");
        assert!(along.iter().all(|depth| *depth > 0.0), "{along:?}");
    }

    #[test]
    fn an_eye_at_under_or_within_the_least_height_of_the_water_mirrors_nothing() {
        let camera = camera();
        assert!(mirror_camera(&camera, 3.0).is_none());
        assert!(mirror_camera(&camera, 5.0).is_none());
        assert!(mirror_camera(&camera, 3.0 - 0.5 * LEAST_HEIGHT).is_none());
        assert!(mirror_camera(&camera, 2.8).is_some());
    }

    #[test]
    fn a_character_by_the_water_is_reached_and_one_far_from_it_or_under_it_is_not() {
        let across = Some((Vec2::new(-5.0, -5.0), Vec2::new(5.0, 5.0)));
        let lake = MirrorPlane { height: 1.0, across };
        let body = |x: f32, y: f32| CharacterBody {
            base: Vec3::new(x, y, 0.0),
            top: Vec3::new(x, y + 1.6, 0.0),
            radius: 0.3,
            ..CharacterBody::default()
        };
        assert!(lake.reaches(&body(0.0, 1.0)), "standing in it");
        assert!(lake.reaches(&body(8.5, 1.5)), "on the bank, within reach");
        assert!(!lake.reaches(&body(9.5, 1.5)), "past the reach across");
        assert!(!lake.reaches(&body(0.0, 5.5)), "far above it");
        assert!(!lake.reaches(&body(0.0, -2.5)), "wholly under it");
        assert!(!lake.reaches(&CharacterBody::default()), "no body, no place");
        let sea = MirrorPlane { height: 1.0, across: None };
        assert!(sea.reaches(&body(500.0, 1.5)), "the sea reaches everywhere");
    }

    #[test]
    fn mirrors_need_per_object_lights_and_no_trace_and_take_half_the_scene() {
        use crate::LightPath::{Clustered, PerObject};

        assert_eq!(size_for((1600, 740)), (800, 370));
        assert_eq!(size_for((1601, 1)), (801, 1));
        assert!(mirrors(true, false, PerObject));
        assert!(!mirrors(true, false, Clustered));
        assert!(!mirrors(true, true, PerObject), "the desktops' trace holds binding 25");
        assert!(!mirrors(false, false, PerObject));
    }
}
