//! 3D insets (M3 U6, spec §5.17's "render-to-texture insets"): a few instances drawn from a camera of
//! their own into a picture the interface shows, such as a character screen's showcase. The packet
//! names each ([`InsetView`]) and the instances it draws; the interface's list names the quads that
//! show it (`UiDrawList::inset_runs`). Neither knows of the other's node or tree (rule R4).
//!
//! # The passes
//!
//! An inset that draws this frame adds three passes after the main view's: its own character
//! prepass (the rim, the bangs' shadow and eyes through hair read it, as the world's characters read
//! theirs), its main pass and its resolve. They draw through the tier's pipelines, so an inset brings
//! no mesh pipeline of its own: 4× MSAA in tile memory on phones, as their main pass has, and no MSAA
//! on desktop, whose temporal AA has no history to give a picture that holds still. Desktop
//! supersamples instead ([`InsetSettings::supersample`], a cut-in by [`InsetSettings::cutin_supersample`]):
//! its scene is twice the picture's width and height, and the resolve's one bilinear tap at each pixel's
//! center is the box of four under it. At one and a half times (M6 E2) one tap is no box, so the resolve
//! weighs every scene texel under the pixel's footprint by the area it covers ([`Supersample::OneAndHalf`]).
//! The resolve exposes by the inset's exposure and grades through the frame's LUTs into the picture,
//! sRGB-encoded 8-bit RGBA, which is all the interface samples. It is post's one pipeline more
//! (`fs_inset`, `PipelineFamily::Inset`), which an inventory declares (`PipelineInventory::insets`).
//!
//! An inset's instances stand in its view (`MeshDraws::stands`): every pass of the world's skips
//! them, shadow maps and debug views included, and its passes draw them alone. Its group 0 is the
//! world's but for its constants (its ambient light and no fog) and its character prepass's targets;
//! its view is a slot of its own after the shadow views. A character in an inset lights by its own
//! entry, resolved for the inset's camera, under the inset's ambient light. It still reads the
//! world's shadow maps, probe grid and local lights where it stands, so a showcase stands far from
//! all of them.
//!
//! # Drawing only on a change
//!
//! An inset draws only in a frame where what it shows changed: its view (camera, size, exposure,
//! ambient, backdrop), its instances' deltas, the poses sent for them, their character entries,
//! what its surfaces take of the world's light and weather (the sun, the shadow tint, the emission's scale,
//! the night's share, wetness, cover and rain) or the grade. Otherwise its picture holds, costing the
//! interface's one draw.
//! A frame that never ran leaves every picture it would have drawn to draw again, and so does replacing what drew one
//! (M3 Z5c): a shader reload's pipelines (or the fallback to the compiled-in shaders), a mesh or
//! material reloaded in place or adopted, or a probe grid set. Each is caught where the renderer
//! replaces it, not compared each frame. Time alone doesn't move a held picture, so a breathing
//! emission or an eye highlight's drift stops while nothing else moves. Nor does the sky cube, whose faces
//! follow the clouds and the sky's colors: metal and glass in a held picture keep the sky they last reflected.
//!
//! # Memory
//!
//! An inset holds its picture and its character prepass's targets while frames show it, and gives
//! them up in the first frame that doesn't: [`InsetStats::held_bytes`]. A frame that draws it takes
//! its scene color and depth from the transient pool ([`InsetStats::drawn_bytes`]; on phones the MSAA
//! attachments stay in tile memory).

use std::hash::{DefaultHasher, Hasher};

use bevy_reflect::Reflect;
use glam::{Affine3A, Vec3};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::character_prepass::{CharacterPrepassTargets, IDS_FORMAT};
use crate::gpu_types::{FrameUniforms, ViewUniforms};
use crate::pipelines::{DEPTH_FORMAT, Layouts, SCENE_COLOR_FORMAT};
use crate::post::{InsetPost, PostProcess, PostUniforms};
use crate::renderer::{FrameBindGroups, FrameBindings, create_frame_bind_groups};
use crate::scene::InstanceSlots;
use crate::ui::Ui;
use crate::{CameraData, CharacterInstance, FramePacket, InsetView, PacketRange};

/// The most insets a frame draws. Past them, insets are left out and counted
/// ([`InsetStats::over_limit`]).
pub const MAX_INSETS: usize = 2;

/// An inset's picture: what the interface samples, in display encoding, as the target is.
pub(crate) const INSET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The frame graph passes an inset adds, for GPU timings.
pub const INSET_CHARACTER_PASS: &str = "inset characters";
pub const INSET_MAIN_PASS: &str = "inset main";
pub const INSET_RESOLVE_PASS: &str = "inset resolve";
/// All of them, in the order they run.
pub const PASSES: [&str; 3] = [INSET_CHARACTER_PASS, INSET_MAIN_PASS, INSET_RESOLVE_PASS];

/// How much larger an inset's scene is than its picture, along each side ([`InsetSettings`]): a fixed set, so a
/// tier reads its value exactly, and the scene's sides are whole pixels the same way on every backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum Supersample {
    /// The picture's own size: the phones', whose MSAA antialiases it, and nothing on desktop.
    One,
    /// One and a half times (M6 E2), rounded up to a whole pixel: the resolve weighs the scene's texels under
    /// each picture pixel's footprint by the area each covers, an exact box.
    OneAndHalf,
    /// Twice: the resolve's one bilinear tap at each pixel's center is the box of four under it.
    Two,
}

impl Supersample {
    /// The scene's side for a picture's `side` pixels: 1.5× rounds up, so an odd side's last half texel is
    /// still drawn.
    pub fn scene_side(self, side: u32) -> u32 {
        match self {
            Self::One => side,
            Self::OneAndHalf => (side * 3).div_ceil(2),
            Self::Two => side * 2,
        }
    }

    /// The multiple from its number, as the sandbox's flags write it: `"1"`, `"1.5"` or `"2"`.
    pub fn from_factor(text: &str) -> Option<Self> {
        match text {
            "1" => Some(Self::One),
            "1.5" => Some(Self::OneAndHalf),
            "2" => Some(Self::Two),
            _ => None,
        }
    }
}

/// How large an inset's picture and scene are on a tier ([`RenderSettings::inset`](crate::RenderSettings::inset)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(deny_unknown_fields)]
pub struct InsetSettings {
    /// The longest side of a picture in pixels, 64..=2048: a larger node shows its picture stretched.
    pub max_side: u32,
    /// A showcase's scene's width and height over its picture's: two on desktop, whose main pass has no
    /// MSAA; one on phones, which draw insets with MSAA as their main pass.
    pub supersample: Supersample,
    /// The longest side of a cut-in's picture in pixels (M5 L10), 64..=4096: desktop draws one at up to 1080p's
    /// width, phones at less, which the interface scales up. Its scene is [`Self::cutin_supersample`] times it.
    pub cutin_side: u32,
    /// A cut-in's scene's width and height over its picture's (M6 E2), apart from a showcase's: the cut-in is
    /// the fight's most-watched frame and draws every frame while it plays, so its price is its own.
    pub cutin_supersample: Supersample,
    /// Whether a cut-in drawn at [`Supersample::One`] is filtered along its edges in its resolve (M6 E2): a
    /// 3 × 3 neighbourhood a pixel, the cheap antialiasing a 1× cut-in has in place of a supersample. Off on
    /// every tier; the sandbox's `--cutin-filter` prices it.
    pub cutin_filter: bool,
}

impl Default for InsetSettings {
    /// The desktop tiers': pictures up to 960 pixels and cut-ins up to 1080p's width, both supersampled twice.
    fn default() -> Self {
        Self {
            max_side: 960,
            supersample: Supersample::Two,
            cutin_side: 1920,
            cutin_supersample: Supersample::Two,
            cutin_filter: false,
        }
    }
}

impl InsetSettings {
    /// Checks the sides' ranges, returning the field and what is wrong; the supersamples are a fixed set.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(64..=2048).contains(&self.max_side) {
            return Err(("inset.max_side", "must be within 64..=2048"));
        }
        if !(64..=4096).contains(&self.cutin_side) {
            return Err(("inset.cutin_side", "must be within 64..=4096"));
        }
        Ok(())
    }

    /// The picture's and scene's sizes for `view` ([`Self::sizes`]): a cut-in's longest side is
    /// [`Self::cutin_side`] and its scene [`Self::cutin_supersample`] times it, a showcase's [`Self::max_side`]
    /// and [`Self::supersample`].
    pub fn sizes_of(&self, view: &InsetView) -> Option<((u32, u32), (u32, u32))> {
        self.sizes_on(view, u32::MAX)
    }

    fn sizes_on(&self, view: &InsetView, limit: u32) -> Option<((u32, u32), (u32, u32))> {
        match view.cutin {
            Some(_) => sizes(view.size, self.cutin_side, self.cutin_supersample, limit),
            None => sizes(view.size, self.max_side, self.supersample, limit),
        }
    }

    /// A showcase's picture's size for a node covering `size` pixels, and its scene's: the node's, scaled down
    /// to [`Self::max_side`] if it is longer, then times [`Self::supersample`]. `None` for an empty one.
    pub fn sizes(&self, size: (u32, u32)) -> Option<((u32, u32), (u32, u32))> {
        sizes(size, self.max_side, self.supersample, u32::MAX)
    }

    /// The bytes an inset of these sizes holds while shown: its picture, and its character prepass's
    /// depth and IDs at the scene's size.
    pub fn held_bytes(picture: (u32, u32), scene: (u32, u32)) -> u64 {
        let pixels = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
        let character = bytes_per_pixel(DEPTH_FORMAT) + bytes_per_pixel(IDS_FORMAT);
        pixels(picture) * bytes_per_pixel(INSET_FORMAT) + pixels(scene) * character
    }

    /// The transient bytes a frame drawing an inset of scene size `scene` takes, at `samples` per
    /// pixel: its scene color, and its main pass's depth (in `depth`, the scene's depth format: with the
    /// tie bit's stencil on a renderer that may test `Equal`, M6 F5) and color under MSAA.
    pub fn drawn_bytes(scene: (u32, u32), samples: u32, depth: wgpu::TextureFormat) -> u64 {
        let pixels = u64::from(scene.0) * u64::from(scene.1);
        let color = bytes_per_pixel(SCENE_COLOR_FORMAT);
        let multisampled = if samples > 1 { color * u64::from(samples) } else { 0 };
        pixels * (color + multisampled + depth_bytes(depth) * u64::from(samples))
    }
}

/// A picture's size for a node covering `width` × `height` pixels, scaled down to `max_side` if it is longer,
/// and its scene's, `supersample` times it.
fn sizes(
    (width, height): (u32, u32),
    max_side: u32,
    supersample: Supersample,
    limit: u32,
) -> Option<((u32, u32), (u32, u32))> {
    let max_side = max_side.min(limit);
    if width == 0 || height == 0 || max_side == 0 {
        return None;
    }
    let longest = width.max(height);
    let picture = if longest > max_side {
        let scale = f64::from(max_side) / f64::from(longest);
        let side = |pixels: u32| ((f64::from(pixels) * scale).round() as u32).max(1);
        (side(width), side(height))
    } else {
        (width, height)
    };
    // Keep the picture at its requested size where possible. Drop only the supersample
    // levels that would make its scene larger than a device attachment.
    let side = picture.0.max(picture.1);
    let supersample = if supersample.scene_side(side) <= limit {
        supersample
    } else if Supersample::OneAndHalf.scene_side(side) <= limit {
        Supersample::OneAndHalf
    } else {
        Supersample::One
    };
    Some((picture, (supersample.scene_side(picture.0), supersample.scene_side(picture.1))))
}

/// How an inset's resolve reads its scene at each picture pixel (M6 E2; post's `composite.w` there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SceneRead {
    /// One bilinear tap at the pixel's center: the scene's texel at 1×, the box of four at 2×.
    Tap,
    /// The box of every scene texel under the pixel's footprint, weighted by the area each covers: 1.5×.
    Footprint,
    /// A 1× cut-in's texel, filtered along its edges ([`InsetSettings::cutin_filter`]).
    EdgeFiltered,
}

impl SceneRead {
    /// From a scene of `scene` pixels for a picture of `picture`: one tap where the scene is the picture's size
    /// or twice it on both sides, else the footprint's box; a cut-in at the picture's size, `filter`ed, filters.
    pub(crate) fn of(picture: (u32, u32), scene: (u32, u32), filter: bool) -> Self {
        let whole = |factor: u32| scene == (picture.0 * factor, picture.1 * factor);
        match (whole(1), whole(2)) {
            (true, _) if filter => Self::EdgeFiltered,
            (true, _) | (_, true) => Self::Tap,
            _ => Self::Footprint,
        }
    }

    /// Its value in post's `composite.w`.
    pub(crate) fn mode(self) -> f32 {
        match self {
            Self::Tap => 0.0,
            Self::Footprint => 1.0,
            Self::EdgeFiltered => 2.0,
        }
    }
}

fn bytes_per_pixel(format: wgpu::TextureFormat) -> u64 {
    u64::from(format.block_copy_size(None).unwrap_or(4))
}

/// A depth format's bytes a pixel, as the transient pool that holds the inset's depth counts them
/// ([`sapphire_rhi::TransientDesc::estimated_bytes`]: 32-bit depth with a stencil counts 8), so the two agree.
fn depth_bytes(format: wgpu::TextureFormat) -> u64 {
    let pixel = sapphire_rhi::TransientDesc {
        width: 1,
        height: 1,
        format,
        sample_count: 1,
        usage: wgpu::TextureUsages::empty(),
    };
    pixel.estimated_bytes()
}

/// What the insets did in the last prepared frame (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InsetStats {
    /// Insets the frame shows.
    pub shown: u32,
    /// Of them, those it draws, for a change; the others hold their pictures.
    pub drawn: u32,
    /// Insets left out: past [`MAX_INSETS`], a second view of one number, or of no size.
    pub over_limit: u32,
    /// Pictures and character prepass targets the shown insets hold.
    pub held_bytes: u64,
    /// The transient bytes the drawn ones take this frame.
    pub drawn_bytes: u64,
}

/// One inset's GPU state, kept while frames show it.
#[derive(Debug)]
struct InsetTarget {
    /// The number the packet and the interface name it by.
    inset: u16,
    picture_size: (u32, u32),
    scene_size: (u32, u32),
    /// How its resolve reads its scene, from the sizes and, for a cut-in, the filter (M6 E2).
    read: SceneRead,
    frame_uniforms: wgpu::Buffer,
    frame_groups: FrameBindGroups,
    character_prepass: CharacterPrepassTargets,
    picture: wgpu::Texture,
    picture_view: wgpu::TextureView,
    /// The interface's group reading the picture, once its pipeline is built.
    ui_group: Option<wgpu::BindGroup>,
    post_buffer: wgpu::Buffer,
    post: InsetPost,
    /// Named by this frame's packet.
    live: bool,
    /// Draws this frame.
    draw: bool,
    constants: FrameUniforms,
    view: ViewUniforms,
    post_uniforms: PostUniforms,
    backdrop: Vec3,
    /// What its picture shows, once drawn: the view without its range, its characters' entries, the
    /// last pose sent and the grade. `None` until drawn, and after a frame that never ran.
    drawn: Option<(InsetView, [u32; 8], u64)>,
    instances: Vec<crate::InstanceId>,
    /// Material indices used by those instances when the picture was drawn.
    materials: Vec<u32>,
    characters: Vec<CharacterInstance>,
    /// This frame's characters, swapped with `characters` when it draws.
    scratch: Vec<CharacterInstance>,
}

/// What the world's frame lends an inset's group 0, but its constants and character targets.
pub(crate) struct InsetBindings<'a> {
    pub device: &'a wgpu::Device,
    pub layouts: &'a Layouts,
    pub world: FrameBindings<'a>,
    pub post: &'a PostProcess,
    pub ui: &'a Ui,
    pub labels: bool,
}

/// What view culling needs of an inset (M5 D3).
#[derive(Clone, Copy, Debug)]
pub(crate) struct InsetCullView {
    pub camera: CameraData,
    /// Its scene's size, in pixels.
    pub scene: (u32, u32),
    /// Whether it draws this frame.
    pub draws: bool,
}

/// The renderer's insets. See the module docs.
#[derive(Debug)]
pub(crate) struct Insets {
    settings: InsetSettings,
    targets: Vec<InsetTarget>,
    /// Per instance slot: 0 for the world's view, `n` for target `n - 1` (`MeshDraws::stands`).
    stands: Vec<u16>,
    /// Per target, its camera, for the outline cull.
    cameras: Vec<CameraData>,
    stats: InsetStats,
}

impl Insets {
    pub(crate) fn new(settings: InsetSettings) -> Self {
        Self {
            settings,
            targets: Vec::new(),
            stands: Vec::new(),
            cameras: Vec::new(),
            stats: InsetStats::default(),
        }
    }

    /// Takes the packet's insets: makes, resizes or drops their targets, says which instance slots
    /// stand in them, and decides which draw. `world` is the main view's constants, which an inset's
    /// take but for its ambient light and fog. The world's group 0 made again makes every inset's again
    /// there ([`Self::rebind`]), so here only a resize does. Allocates nothing once its targets and
    /// vectors have grown, unless a target is made or resized.
    pub(crate) fn prepare(
        &mut self,
        packet: &FramePacket,
        slots: &InstanceSlots,
        meshes: &[crate::mesh_pool::MeshRecord],
        world: &FrameUniforms,
        bindings: &InsetBindings<'_>,
    ) {
        profiling::scope!("Insets::prepare");
        self.stats = InsetStats::default();
        for target in &mut self.targets {
            target.live = false;
            target.draw = false;
        }
        let views = packet.active_insets();
        for view in views.clone() {
            let Some((picture, scene)) =
                self.settings.sizes_on(view, bindings.device.limits().max_texture_dimension_2d)
            else {
                continue;
            };
            let index = match self.targets.iter().position(|target| target.inset == view.inset) {
                Some(index) => index,
                None => {
                    self.targets.push(InsetTarget::new(view.inset, bindings));
                    self.targets.len() - 1
                }
            };
            let target = &mut self.targets[index];
            target.live = true;
            target.fit(picture, scene, bindings);
            target.read = SceneRead::of(picture, scene, view.cutin.is_some() && self.settings.cutin_filter);
        }
        self.targets.retain(|target| target.live);

        self.stands.clear();
        self.stands.resize(slots.len(), 0);
        self.cameras.clear();
        let grade = bindings.post.inset_grade();
        self.stats.over_limit = (packet.insets.len() - self.targets.len()) as u32;
        for (index, target) in self.targets.iter_mut().enumerate() {
            let Some(view) = views.clone().find(|view| view.inset == target.inset) else { continue };
            let instances = packet.inset_instances(view).unwrap_or_default();
            let stand = index as u16 + 1;
            for &id in instances {
                if let Some(slot) = slots.slot(id) {
                    self.stands[slot as usize] = stand;
                }
            }
            self.cameras.push(view.camera);
            target.plan(packet, view, instances, world, grade, bindings.post);
            if target.draw {
                target.materials.clear();
                for &id in instances {
                    let Some(mesh) = slots.slot(id).and_then(|slot| slots.mesh(slot)) else { continue };
                    let Some(record) = meshes.get(mesh.index()) else { continue };
                    target
                        .materials
                        .extend(record.slots.iter().map(|slot| slot.material.handle.index() as u32));
                }
            }
            self.stats.shown += 1;
            self.stats.drawn += u32::from(target.draw);
            self.stats.held_bytes += InsetSettings::held_bytes(target.picture_size, target.scene_size);
        }
    }

    /// Per instance slot, the view it stands in (`MeshDraws::stands`), and each inset's camera.
    pub(crate) fn stands(&self) -> crate::outlines::Insets<'_> {
        crate::outlines::Insets { stands: &self.stands, cameras: &self.cameras }
    }

    /// Per inset, by index (its stand − 1): what view culling needs of it (M5 D3); `None` past the
    /// frame's insets.
    pub(crate) fn cull_views(&self) -> [Option<InsetCullView>; MAX_INSETS] {
        std::array::from_fn(|index| {
            let target = self.targets.get(index)?;
            Some(InsetCullView {
                camera: *self.cameras.get(index)?,
                scene: target.scene_size,
                draws: target.draw,
            })
        })
    }

    /// Whether the frame shows any inset.
    pub(crate) fn any(&self) -> bool {
        !self.targets.is_empty()
    }

    /// Whether any inset the frame shows asks for a soft backdrop (M5 L8).
    pub(crate) fn any_soft_backdrop(&self) -> bool {
        self.targets.iter().any(|target| target.draw && target.post_uniforms.focus_blur[2] > 0.0)
    }

    /// The last prepared frame's, with the transient bytes of `samples` per pixel and a depth in `depth`.
    pub(crate) fn stats(&self, samples: u32, depth: wgpu::TextureFormat) -> InsetStats {
        let drawn = self.targets.iter().filter(|target| target.draw);
        let drawn_bytes =
            drawn.map(|target| InsetSettings::drawn_bytes(target.scene_size, samples, depth)).sum();
        InsetStats { drawn_bytes, ..self.stats }
    }

    /// Every held picture draws again in the next frame that shows it: what drew it was replaced, a
    /// pipeline by a shader reload, or a mesh, material or probe grid by a content reload. The
    /// renderer calls it where each is replaced, so a frame with no reload pays nothing for it.
    pub(crate) fn redraw(&mut self) {
        for target in &mut self.targets {
            target.drawn = None;
        }
    }

    /// Only pictures that used the replaced texture's material need a new resolve.
    pub(crate) fn texture_changed(&mut self, material: u32) {
        for target in &mut self.targets {
            if target.materials.contains(&material) {
                target.drawn = None;
            }
        }
    }

    /// Every picture the last frame would have drawn draws again: it never ran.
    pub(crate) fn frame_lost(&mut self) {
        for target in self.targets.iter_mut().filter(|target| target.draw) {
            target.drawn = None;
        }
    }

    /// Makes each inset's group 0 again, around the world's resources just replaced.
    pub(crate) fn rebind(&mut self, bindings: &InsetBindings<'_>) {
        for target in &mut self.targets {
            target.frame_groups = target.frame_groups(bindings);
        }
    }

    /// This frame's insets for its passes: the uploads, those that draw, and those it shows, by
    /// target, each view at `first_view` onward in the view uniforms, `view_stride` apart.
    pub(crate) fn split_for_record(&mut self, first_view: u32, view_stride: u32) -> InsetFrame<'_> {
        let mut frame = InsetFrame { stands: &self.stands, ..InsetFrame::default() };
        for (index, target) in self.targets.iter_mut().enumerate() {
            let InsetTarget {
                inset,
                scene_size,
                ref frame_uniforms,
                ref frame_groups,
                ref character_prepass,
                ref picture_view,
                ref ui_group,
                ref post_buffer,
                ref mut post,
                draw,
                constants,
                view,
                post_uniforms,
                backdrop,
                ..
            } = *target;
            let view_offset = view_stride * (first_view + index as u32);
            frame.shown[index] = Some(InsetShown { inset, group: ui_group.as_ref(), picture: picture_view });
            if !draw {
                continue;
            }
            frame.uploads[index] = Some(InsetUpload {
                frame: frame_uniforms,
                constants,
                view,
                view_offset: u64::from(view_offset),
                post: post_buffer,
                post_uniforms,
            });
            frame.draws[index] = Some(InsetDraw {
                stand: index as u16 + 1,
                view_offset,
                frame_groups,
                character_prepass,
                post,
                scene_size,
                backdrop: wgpu::Color {
                    r: f64::from(backdrop.x),
                    g: f64::from(backdrop.y),
                    b: f64::from(backdrop.z),
                    a: 1.0,
                },
                soft_backdrop: post_uniforms.focus_blur[2] > 0.0,
            });
        }
        frame
    }
}

impl InsetTarget {
    /// A new target for inset `inset`, 1 × 1 until fitted.
    fn new(inset: u16, bindings: &InsetBindings<'_>) -> Self {
        let device = bindings.device;
        let frame_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: bindings.labels.then_some("inset frame uniforms"),
            size: size_of::<FrameUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let character_prepass = CharacterPrepassTargets::new(device);
        let frame_groups = create_frame_bind_groups(
            device,
            bindings.layouts,
            FrameBindings {
                uniforms: &frame_uniforms,
                character_prepass: &character_prepass,
                inset: true,
                ..bindings.world
            },
        );
        let picture = picture_texture(device, (1, 1), bindings.labels);
        let (post_buffer, post) = bindings.post.inset_post();
        Self {
            inset,
            picture_size: (1, 1),
            scene_size: (1, 1),
            read: SceneRead::Tap,
            frame_uniforms,
            frame_groups,
            character_prepass,
            picture_view: picture.create_view(&Default::default()),
            picture,
            ui_group: None,
            post_buffer,
            post,
            live: true,
            draw: false,
            constants: bytemuck::Zeroable::zeroed(),
            view: bytemuck::Zeroable::zeroed(),
            post_uniforms: PostUniforms::default(),
            backdrop: Vec3::ZERO,
            drawn: None,
            instances: Vec::new(),
            materials: Vec::new(),
            characters: Vec::new(),
            scratch: Vec::new(),
        }
    }

    fn frame_groups(&self, bindings: &InsetBindings<'_>) -> FrameBindGroups {
        let target = FrameBindings {
            uniforms: &self.frame_uniforms,
            character_prepass: &self.character_prepass,
            inset: true,
            ..bindings.world
        };
        create_frame_bind_groups(bindings.device, bindings.layouts, target)
    }

    /// Sizes its picture and targets, and makes again the groups that bind what changed.
    fn fit(&mut self, picture: (u32, u32), scene: (u32, u32), bindings: &InsetBindings<'_>) {
        let resized = self.character_prepass.resize(bindings.device, scene);
        if resized {
            self.frame_groups = self.frame_groups(bindings);
        }
        if (self.picture.width(), self.picture.height()) != picture {
            self.picture = picture_texture(bindings.device, picture, bindings.labels);
            self.picture_view = self.picture.create_view(&Default::default());
            self.ui_group = None;
            self.drawn = None;
        }
        if resized {
            self.drawn = None;
        }
        if self.ui_group.is_none() {
            self.ui_group = bindings.ui.picture_group(&self.picture_view);
        }
        (self.picture_size, self.scene_size) = (picture, scene);
    }

    /// Decides whether it draws this frame, and if so what it draws with.
    fn plan(
        &mut self,
        packet: &FramePacket,
        view: &InsetView,
        instances: &[crate::InstanceId],
        world: &FrameUniforms,
        grade: [u32; 8],
        post: &PostProcess,
    ) {
        let named = |id: &crate::InstanceId| instances.contains(id);
        self.scratch.clear();
        self.scratch.extend(packet.characters.iter().filter(|character| named(&character.id)).copied());
        // The poses sent this frame, by their matrices' and weights' bits.
        let mut hasher = DefaultHasher::new();
        let mut posed = false;
        for skinned in packet.skinned.iter().filter(|skinned| named(&skinned.id)) {
            posed = true;
            hasher.write_u64(skinned.id.0);
            let palette = packet.palettes.get(skinned.palette.range()).unwrap_or_default();
            for matrix in palette {
                write_floats(&mut hasher, &Affine3A::to_cols_array(matrix));
            }
            write_floats(
                &mut hasher,
                packet.morph_weights.get(skinned.morph_weights.range()).unwrap_or_default(),
            );
        }
        let deltas = &packet.instances;
        let moved =
            deltas.changed.iter().any(|instance| named(&instance.id)) || deltas.removed.iter().any(named);
        let key = InsetView { instances: PacketRange::default(), ..*view };
        // A cut-in's character moves every frame, and its lines with the clock: it always draws.
        let draw = match self.drawn {
            _ if view.cutin.is_some() => true,
            None => true,
            Some((drawn, drawn_grade, pose)) => {
                drawn != key
                    || self.instances != instances
                    || drawn_grade != grade
                    || self.instances != instances
                    || steady(&self.constants) != steady(world)
                    || moved
                    || (posed && hasher.finish() != pose)
                    || self.characters != self.scratch
            }
        };
        self.draw = draw;
        if !draw {
            return;
        }
        let pose = if posed { hasher.finish() } else { self.drawn.map_or(0, |(_, _, pose)| pose) };
        self.drawn = Some((key, grade, pose));
        self.instances.clear();
        self.instances.extend_from_slice(instances);
        std::mem::swap(&mut self.characters, &mut self.scratch);
        let ambient = view.ambient;
        self.constants = FrameUniforms {
            ambient_sky: (ambient.sky * ambient.intensity).extend(0.0).to_array(),
            ambient_ground: (ambient.ground * ambient.intensity).extend(0.0).to_array(),
            fog: crate::fog::GpuFog::new(&sapphire_look::Fog::default()),
            fog_volumes: crate::fog::GpuFogVolumes::default(),
            under_water: crate::fog::GpuUnderwater::default(),
            ..*world
        }
        .inset_capsules();
        let camera = view.camera;
        self.view = ViewUniforms::new(&camera, self.scene_size, camera.proj * camera.view, [0.0; 2]);
        self.backdrop = if view.backdrop.is_finite() { view.backdrop.max(Vec3::ZERO) } else { Vec3::ZERO };
        let (picture, read) = (self.picture_size, self.read);
        self.post_uniforms = match &view.cutin {
            Some(cutin) => post.cutin_uniforms(view.exposure, cutin, self.backdrop, picture, read),
            None => post.inset_uniforms(view.exposure, view.soft_backdrop, picture, read),
        };
    }
}

/// What an inset's surfaces shade by of the world's constants, but for the clock and the lists, which move while the
/// world holds still.
fn steady(frame: &FrameUniforms) -> ([[f32; 4]; 6], [f32; 2]) {
    let vectors =
        [frame.sun_direction, frame.sun_radiance, frame.shadow_tint, frame.weather, frame.cover, frame.rain];
    (vectors, [frame.emission_scale, frame.day_night])
}

fn write_floats(hasher: &mut DefaultHasher, floats: &[f32]) {
    for value in floats {
        hasher.write_u32(value.to_bits());
    }
}

fn picture_texture(device: &wgpu::Device, (width, height): (u32, u32), labels: bool) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: labels.then_some("inset picture"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: INSET_FORMAT,
        // Copyable, so tools and tests can read it back.
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// This frame's insets, by target ([`Insets::split_for_record`]).
#[derive(Default)]
pub(crate) struct InsetFrame<'f> {
    /// Per instance slot, the view it stands in (`MeshDraws::stands`).
    pub stands: &'f [u16],
    pub uploads: [Option<InsetUpload<'f>>; MAX_INSETS],
    pub draws: [Option<InsetDraw<'f>>; MAX_INSETS],
    pub shown: [Option<InsetShown<'f>>; MAX_INSETS],
}

/// What the uploads pass writes for an inset that draws.
pub(crate) struct InsetUpload<'f> {
    frame: &'f wgpu::Buffer,
    constants: FrameUniforms,
    view: ViewUniforms,
    view_offset: u64,
    post: &'f wgpu::Buffer,
    post_uniforms: PostUniforms,
}

impl InsetUpload<'_> {
    /// Stages its constants, its view into `views` and its post constants.
    pub(crate) fn write(
        &self,
        belt: &mut wgpu::util::StagingBelt,
        encoder: &mut wgpu::CommandEncoder,
        views: &wgpu::Buffer,
    ) {
        crate::buffer::stage(belt, encoder, self.frame, 0, bytemuck::bytes_of(&self.constants));
        crate::buffer::stage(belt, encoder, views, self.view_offset, bytemuck::bytes_of(&self.view));
        crate::buffer::stage(belt, encoder, self.post, 0, bytemuck::bytes_of(&self.post_uniforms));
    }
}

/// An inset that draws this frame, for its passes.
pub(crate) struct InsetDraw<'f> {
    /// What its instances stand in (`MeshDraws::stand`).
    pub stand: u16,
    /// Its view's offset in the view uniforms.
    pub view_offset: u32,
    pub frame_groups: &'f FrameBindGroups,
    pub character_prepass: &'f CharacterPrepassTargets,
    pub post: &'f mut InsetPost,
    pub scene_size: (u32, u32),
    /// Its main pass's clear: the backdrop.
    pub backdrop: wgpu::Color,
    /// Its backdrop blurs behind its characters before its resolve (M5 L8).
    pub soft_backdrop: bool,
}

/// An inset the frame shows, for the interface.
#[derive(Clone, Copy)]
pub(crate) struct InsetShown<'f> {
    pub inset: u16,
    /// The interface's group reading its picture, once its pipeline is built.
    pub group: Option<&'f wgpu::BindGroup>,
    pub picture: &'f wgpu::TextureView,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_the_tier_and_the_scene_supersamples_it() {
        let desktop = InsetSettings::default();
        assert_eq!(desktop.sizes((400, 600)), Some(((400, 600), (800, 1200))));
        // Longer than the tier's side: scaled down, keeping its shape.
        assert_eq!(desktop.sizes((640, 1920)), Some(((320, 960), (640, 1920))));
        let phone = PHONE;
        assert_eq!(phone.sizes((1024, 512)), Some(((512, 256), (512, 256))));
        assert_eq!(phone.sizes((0, 512)), None, "an empty node shows nothing");
        assert_eq!(phone.sizes((5000, 1)), Some(((512, 1), (512, 1))), "never below a pixel");
    }

    #[test]
    fn a_large_cut_in_fits_both_attachments_on_the_device() {
        let fit = |limit| sizes((4096, 2048), 4096, Supersample::Two, limit);
        assert_eq!(fit(8192), Some(((4096, 2048), (8192, 4096))));
        assert_eq!(fit(6144), Some(((4096, 2048), (6144, 3072))));
        assert_eq!(fit(4096), Some(((4096, 2048), (4096, 2048))));
        assert_eq!(fit(2048), Some(((2048, 1024), (2048, 1024))));
        assert_eq!(sizes((1, 2731), 4096, Supersample::OneAndHalf, 4096), Some(((1, 2731), (1, 2731))));
    }

    /// Mobile-Low's: no supersample, the main pass's MSAA instead.
    const PHONE: InsetSettings = InsetSettings {
        max_side: 512,
        supersample: Supersample::One,
        cutin_side: 960,
        cutin_supersample: Supersample::One,
        cutin_filter: false,
    };

    /// The 1× filter (M6 E2) acts only where the scene is the picture's size: a supersampled cut-in reads its tap
    /// or its footprint as before, filter or not.
    #[test]
    fn only_a_scene_at_the_pictures_size_is_filtered() {
        assert_eq!(SceneRead::of((960, 540), (960, 540), true), SceneRead::EdgeFiltered);
        assert_eq!(SceneRead::of((960, 540), (1920, 1080), true), SceneRead::Tap);
        assert_eq!(SceneRead::of((960, 540), (1440, 810), true), SceneRead::Footprint);
        let modes = [SceneRead::Tap, SceneRead::Footprint, SceneRead::EdgeFiltered].map(SceneRead::mode);
        assert_eq!(modes, [0.0, 1.0, 2.0], "post.wgsl's `composite.w`");
    }

    /// 1.5× (M6 E2) is exact where the picture's side is even and rounds up where it is odd, by integers alone,
    /// so every backend and call gets the same scene; only its sizes resolve by the footprint.
    #[test]
    fn one_and_a_half_times_rounds_each_side_up_to_a_whole_pixel() {
        let half = InsetSettings { supersample: Supersample::OneAndHalf, ..InsetSettings::default() };
        assert_eq!(half.sizes((400, 600)), Some(((400, 600), (600, 900))));
        assert_eq!(half.sizes((63, 1)), Some(((63, 1), (95, 2))), "94.5 and 1.5 round up");
        for side in [1, 2, 63, 64, 959, 960, 1081, 1919, 1920, 4096] {
            let scene = Supersample::OneAndHalf.scene_side(side);
            assert_eq!(scene, (3 * side).div_ceil(2), "{side}");
            assert!(2 * scene >= 3 * side && 2 * scene <= 3 * side + 1, "{side}: within half a texel");
            assert_eq!(Supersample::One.scene_side(side), side);
            assert_eq!(Supersample::Two.scene_side(side), 2 * side);
        }
        let multiples = [("1", Supersample::One), ("1.5", Supersample::OneAndHalf), ("2", Supersample::Two)];
        for (text, supersample) in multiples {
            assert_eq!(Supersample::from_factor(text), Some(supersample), "{text}");
        }
        for text in ["3", "1.50", "2.0", "OneAndHalf", ""] {
            assert_eq!(Supersample::from_factor(text), None, "{text}");
        }

        // One tap resolves the whole multiples; 1.5× takes the footprint, and a side that rounded to a whole
        // multiple alone still does when the other didn't.
        let read = |picture, scene| SceneRead::of(picture, scene, false);
        assert_eq!(read((960, 540), (960, 540)), SceneRead::Tap);
        assert_eq!(read((960, 540), (1920, 1080)), SceneRead::Tap);
        assert_eq!(read((1920, 1080), (2880, 1620)), SceneRead::Footprint);
        assert_eq!(read((63, 1), (95, 2)), SceneRead::Footprint);
        assert_eq!(
            read((1, 1), (2, 2)),
            SceneRead::Tap,
            "1.5× of one pixel rounds to two: one tap is its box"
        );
    }

    #[test]
    fn settings_out_of_range_are_refused() {
        assert_eq!(InsetSettings::default().validate(), Ok(()));
        let small = InsetSettings { max_side: 32, ..InsetSettings::default() };
        assert_eq!(small.validate(), Err(("inset.max_side", "must be within 64..=2048")));
        let huge = InsetSettings { cutin_side: 8192, ..InsetSettings::default() };
        assert_eq!(huge.validate(), Err(("inset.cutin_side", "must be within 64..=4096")));
    }

    /// A tier says 1.5× by name and reads it exactly; a number or another name is refused with the table's error.
    #[test]
    fn a_tier_reads_its_supersamples_exactly() {
        let shipped = include_str!("../tiers.ron");
        let field = "cutin_side: 1920, cutin_supersample: Two";
        assert_eq!(shipped.matches(field).count(), 1, "Desktop-High's cut-in");
        let half = shipped.replace(field, "cutin_side: 1920, cutin_supersample: OneAndHalf");
        let table = crate::quality::TierTable::from_ron(&half).expect("1.5× is a tier's value");
        let inset = table.get(crate::quality::TierId::DesktopHigh).inset;
        assert_eq!((inset.supersample, inset.cutin_supersample), (Supersample::Two, Supersample::OneAndHalf));
        for wrong in ["1.5", "2", "Three"] {
            let text = shipped.replace(field, &format!("cutin_side: 1920, cutin_supersample: {wrong}"));
            assert!(crate::quality::TierTable::from_ron(&text).is_err(), "{wrong} is refused");
        }
    }

    #[test]
    fn a_cut_in_is_sized_by_its_own_side() {
        let phone = PHONE;
        let camera = CameraData::look_at(Vec3::Z, Vec3::ZERO, Vec3::Y, 1.0, 1.0, 0.1);
        let ambient = crate::AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 1.0 };
        let showcase = InsetView::new(0, camera, (1920, 1080), ambient);
        assert_eq!(phone.sizes_of(&showcase), Some(((512, 288), (512, 288))));
        let lines = crate::post::SpeedLines::NONE;
        let cutin = crate::InsetCutIn { backdrop_far: Vec3::ONE, toward: glam::Vec2::X, lines };
        let cutin = InsetView { cutin: Some(cutin), ..showcase };
        assert_eq!(phone.sizes_of(&cutin), Some(((960, 540), (960, 540))));
        // Desktop's is 1080p's, supersampled as a showcase is, and no more on a larger frame.
        assert_eq!(InsetSettings::default().sizes_of(&cutin), Some(((1920, 1080), (3840, 2160))));
        let wide = InsetView { size: (3840, 2160), ..cutin };
        assert_eq!(InsetSettings::default().sizes_of(&wide), Some(((1920, 1080), (3840, 2160))));

        // Its supersample is its own (M6 E2): a showcase keeps twice while the cut-in takes 1.5×, and the other
        // way about.
        let half = InsetSettings { cutin_supersample: Supersample::OneAndHalf, ..InsetSettings::default() };
        assert_eq!(half.sizes_of(&cutin), Some(((1920, 1080), (2880, 1620))));
        assert_eq!(half.sizes_of(&showcase), Some(((960, 540), (1920, 1080))));
        let showcase_half =
            InsetSettings { supersample: Supersample::OneAndHalf, ..InsetSettings::default() };
        assert_eq!(showcase_half.sizes_of(&cutin), Some(((1920, 1080), (3840, 2160))));
        assert_eq!(showcase_half.sizes_of(&showcase), Some(((960, 540), (1440, 810))));
    }

    #[test]
    fn memory_counts_the_picture_and_the_character_targets() {
        // A 4-byte picture texel, and 4 bytes of depth and 4 of IDs per scene pixel.
        assert_eq!(InsetSettings::held_bytes((10, 10), (20, 20)), 400 + 400 * 8);
        // Desktop-High's cut-in: its 1080p picture, and its scene at 1.5× (2880 × 1620) against twice (3840 × 2160).
        assert_eq!(InsetSettings::held_bytes((1920, 1080), (2880, 1620)), 8_294_400 + 37_324_800);
        assert_eq!(InsetSettings::held_bytes((1920, 1080), (3840, 2160)), 8_294_400 + 66_355_200);
        // 8 bytes of scene color and 4 of depth, then 4× MSAA's color and depth.
        assert_eq!(InsetSettings::drawn_bytes((10, 10), 1, DEPTH_FORMAT), 100 * 12);
        assert_eq!(InsetSettings::drawn_bytes((10, 10), 4, DEPTH_FORMAT), 100 * (8 + 32 + 16));
        // With the tie bit's stencil (M6 F5): 8 bytes of depth and stencil, as the transient pool counts them.
        let stencil = wgpu::TextureFormat::Depth32FloatStencil8;
        assert_eq!(InsetSettings::drawn_bytes((10, 10), 1, stencil), 100 * (8 + 8));
    }
}
