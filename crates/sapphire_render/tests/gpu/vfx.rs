//! The frame's effects (M2 E2): where a particle's pixels land, what the fog and the exposure do to
//! them, depth on both paths, the ribbon's cross-section, that nothing reaches temporal AA's history,
//! and that a frame without effects pays nothing. Run with
//! `cargo test -p sapphire_render --test gpu vfx:: -- --ignored --test-threads=1`.
//!
//! Scenes show linear values as they are (`passthrough`), over a flat grey sky, so each pixel can be
//! predicted.

use glam::{Mat4, Quat, Vec2, Vec3};
use sapphire_assets::material::{
    AnimeCharacterMaterial, CharacterRegion, EnvironmentMaterial, LightSplit, Material, MaterialDocument,
    Outline, Rim, Terminator,
};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::texture::Swizzle;
use sapphire_core::debug_draw::{Color, DebugLine, Depth};
use sapphire_render::graph::{FrameGraph, GraphExecutor};
use sapphire_render::{
    BloomParams, CameraData, CharacterBloom, CharacterBody, CharacterFace, CharacterInstance,
    CharacterLighting, ColorGrade, DirectionalLight, DistortionResolution, Fog, FogLayer, FramePacket,
    FramePacketRing, HeightFog, InstanceId, MaterialDrive, MaterialHandle, MeshHandle, MeshInstance, Msaa,
    PostParams, RenderSettings, Renderer, ShaderFile, ShaderSources, ShaderUpdate, SkyGradient, ToneCurve,
    VfxBend, VfxBound, VfxDecal, VfxDecalBlend, VfxDecalShape, VfxDistortion, VfxFrame, VfxLight, VfxMesh,
    VfxMeshShape, VfxPattern, VfxRibbonPoint, VfxShape, VfxSprite, ViewData, Vignette,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};
use std::sync::Arc;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub(super) const SIDE: u32 = 128;
/// The sky every scene draws over, linear.
pub(super) const GREY: f32 = 0.25;
/// How far a pixel's linear color may be from the model: 8-bit output.
pub(super) const TOLERANCE: f32 = 0.02;

/// Post that shows linear values below about 0.98 as they are.
pub(super) fn passthrough() -> PostParams {
    PostParams {
        exposure: 0.0,
        bloom: BloomParams { intensity: 0.0, ..BloomParams::default() },
        tone_curve: ToneCurve {
            linear_start: 0.001,
            linear_length: 0.99,
            black_tightness: 1.0,
            ..ToneCurve::default()
        },
        grade_a: ColorGrade::NEUTRAL,
        grade_b: ColorGrade::NEUTRAL,
        grade_blend: 0.0,
        filter_strength: 1.0,
        vignette: Vignette { intensity: 0.0, ..Vignette::default() },
        ..PostParams::default()
    }
}

fn srgb_to_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A flat emissive dot of half-width `half`, whose middle is `color` wholly, as light (additive).
pub(super) fn dot(position: Vec3, half: f32, color: Vec3) -> VfxSprite {
    VfxSprite {
        position,
        axis: Vec3::ZERO,
        rotation: 0.0,
        half_width: half,
        half_length: half,
        color,
        alpha: 1.0,
        additive: 1.0,
        soft: 1e-3,
        shape: VfxShape::SoftDot,
        light: VfxLight::Emissive,
        sheet: None,
    }
}

/// A ribbon of two points, a strip from x -1 to 1 at depth `z`, its base rail at y -0.5 and its tip
/// at 0.5, with a thin core at 3/4 of the way across.
fn strip(z: f32, color: Vec3, core: Vec3) -> [VfxRibbonPoint; 2] {
    let point = |x: f32, ends| VfxRibbonPoint {
        base: Vec3::new(x, -0.5, z),
        tip: Vec3::new(x, 0.5, z),
        color,
        alpha: 1.0,
        core,
        core_position: 0.75,
        core_half_width: 0.05,
        glow_reach: 0.5,
        additive: 1.0,
        soft: 1e-3,
        half_width: 0.0,
        ends,
        banded: false,
    };
    [point(-1.0, false), point(1.0, true)]
}

pub(super) fn flat_settings() -> RenderSettings {
    RenderSettings { msaa: Msaa::Off, bloom_levels: 5, ..RenderSettings::default() }
}

pub(super) fn temporal_settings() -> RenderSettings {
    super::upscaled(RenderSettings { msaa: Msaa::Off, temporal: true, ..RenderSettings::default() })
}

/// Both of the paths effects draw through.
pub(super) fn paths() -> [(&'static str, RenderSettings); 2] {
    [("the main pass", flat_settings()), ("after the resolve", temporal_settings())]
}

/// A black environment material, glowing with `emission`.
pub(super) fn glowing(emission: Vec3) -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: [0.0, 0.0, 0.0, 1.0],
        roughness: 0.5,
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        emission: emission.to_array(),
        ..EnvironmentMaterial::default()
    }
}

/// A rectangle across the view at depth `z`, wide enough to fill it at this camera's 90°.
pub(super) fn wall(z: f32, half: f32) -> Mesh {
    let corner = |x: f32, y: f32| Vertex {
        position: [x, y, z],
        normal: [0.0, 0.0, 1.0],
        outline_normal: [0.0, 0.0, 1.0],
        uv: [0.5, 0.5],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let vertices = [corner(-half, -half), corner(half, -half), corner(half, half), corner(-half, half)];
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let placeholder = Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).expect("valid");
    Mesh::from_vertices(
        &vertices,
        vec![0, 1, 2, 0, 2, 3],
        vec![Submesh { first_index: 0, index_count: 6, material: 0 }],
        vec![MaterialSlot::embedded("wall".to_owned(), placeholder)],
        PositionFormat::Float32,
    )
}

/// Triangles `indices` over `corners` in the XY plane, facing +Z.
fn flat(corners: &[[f32; 2]], indices: Vec<u32>) -> Mesh {
    let corner = |&[x, y]: &[f32; 2]| Vertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        outline_normal: [0.0, 0.0, 1.0],
        uv: [0.5, 0.5],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let vertices: Vec<Vertex> = corners.iter().map(corner).collect();
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let placeholder = Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).expect("valid");
    let index_count = u32::try_from(indices.len()).expect("a test's mesh");
    Mesh::from_vertices(
        &vertices,
        indices,
        vec![Submesh { first_index: 0, index_count, material: 0 }],
        vec![MaterialSlot::embedded("flat".to_owned(), placeholder)],
        PositionFormat::Float32,
    )
}

pub(super) struct Harness {
    pub(super) gpu: Arc<GpuContext>,
    pub(super) renderer: Renderer,
    pub(super) graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    added: Vec<MeshInstance>,
    next_id: u64,
    /// The target's width and height.
    size: (u32, u32),
    /// A render scale to set between the next frame's `prepare` and its `record`, as the stage sets dynamic
    /// resolution's (M5 L14).
    pub(super) scale_after_prepare: Option<f32>,
}

impl Harness {
    pub(super) fn new(settings: RenderSettings) -> Self {
        Self::sized(settings, (SIDE, SIDE))
    }

    /// One drawing to a target `size` wide and high, the camera's 90° its height (M5 L6).
    pub(super) fn sized(settings: RenderSettings, size: (u32, u32)) -> Self {
        Self::sized_on(&GpuContextDesc::default(), settings, size)
    }

    /// [`Self::sized`] on a device made as `device` says: one without `shader_f16`, say (M6 P7).
    pub(super) fn sized_on(device: &GpuContextDesc, settings: RenderSettings, size: (u32, u32)) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = Arc::new(GpuContext::new(&instance, device, None).expect("device"));
        let renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            gpu,
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target,
            added: Vec::new(),
            next_id: 0,
            size,
            scale_after_prepare: None,
        }
    }

    pub(super) fn material<D: MaterialDocument>(&mut self, document: &D) -> MaterialHandle {
        let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
        let bytes = Material::from_document(document, &swizzles).expect("valid").to_cooked().expect("cook");
        self.renderer.upload_material(Material::read(&bytes).expect("read"), |_| None).expect("upload")
    }

    pub(super) fn mesh(&mut self, mesh: &Mesh, material: MaterialHandle) -> MeshHandle {
        let bytes = mesh.to_cooked().expect("cook");
        self.renderer.upload_mesh(Mesh::read(&bytes).expect("a valid mesh"), &[material]).expect("upload")
    }

    pub(super) fn add(&mut self, mesh: MeshHandle) -> InstanceId {
        let id = InstanceId(self.next_id);
        self.next_id += 1;
        self.added.push(MeshInstance { id, mesh, transform: Mat4::IDENTITY });
        id
    }

    /// Changes to a tier of `settings` as the stage does at a pause (M4 T3): built off the frame with what this
    /// one built, and taken.
    pub(super) fn change_tier(&mut self, settings: RenderSettings) {
        let mut build = self.renderer.build_tier(&self.gpu, settings).expect("builds");
        for _ in 0..600 {
            if build.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.renderer.take_tier(build, None).expect("taken");
    }

    /// A wall at depth `z` glowing `emission`.
    pub(super) fn add_wall(&mut self, z: f32, emission: Vec3) -> InstanceId {
        let material = self.material(&glowing(emission));
        let mesh = self.mesh(&wall(z, 20.0), material);
        self.add(mesh)
    }

    /// A square two metres a side in its own XY plane, facing +Z, glowing `emission`, placed by `transform`:
    /// the decals' ground (M5 L7). [`Self::place`] moves it.
    pub(super) fn add_surface(&mut self, transform: Mat4, emission: Vec3) -> MeshInstance {
        let material = self.material(&glowing(emission));
        let mesh = self.mesh(&wall(0.0, 1.0), material);
        let id = self.add(mesh);
        let instance = MeshInstance { id, mesh, transform };
        self.place(instance);
        instance
    }

    /// Triangles `indices` over `corners` in its own XY plane, facing +Z, glowing `emission`, placed by
    /// `transform`. [`Self::place`] moves it.
    pub(super) fn add_flat(
        &mut self,
        corners: &[[f32; 2]],
        indices: Vec<u32>,
        transform: Mat4,
        emission: Vec3,
    ) -> MeshInstance {
        let material = self.material(&glowing(emission));
        let mesh = self.mesh(&flat(corners, indices), material);
        let id = self.add(mesh);
        let instance = MeshInstance { id, mesh, transform };
        self.place(instance);
        instance
    }

    /// Draws `instance` as it says from the next frame.
    pub(super) fn place(&mut self, instance: MeshInstance) {
        self.added.retain(|added| added.id != instance.id);
        self.added.push(instance);
    }

    /// Draws one frame, the camera at the origin looking down -Z over 90°, and reads it back as
    /// linear colors. `fill` adds the frame's effects, or changes its look.
    pub(super) fn render(&mut self, fill: impl FnOnce(&mut FramePacket)) -> Frame {
        let packet = self.packets.begin();
        packet.views.push(ViewData::new(camera_for(self.size)));
        packet.sun = DirectionalLight { direction: Vec3::NEG_Z, color: Vec3::ONE, intensity: 0.0 };
        packet.sky =
            SkyGradient { zenith: Vec3::splat(GREY), horizon: Vec3::splat(GREY), ground: Vec3::splat(GREY) };
        packet.post = passthrough();
        packet.instances.changed.append(&mut self.added);
        fill(packet);
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.renderer.prepare(&self.gpu, self.packets.current());
        if let Some(scale) = self.scale_after_prepare.take() {
            self.renderer.set_render_scale(scale);
        }
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        Frame { pixels: self.read_back(), width: self.size.0 }
    }

    /// Prepares a frame as [`Self::render`] does and never records it: a frame lost before its passes run.
    pub(super) fn lose(&mut self, fill: impl FnOnce(&mut FramePacket)) {
        let packet = self.packets.begin();
        packet.views.push(ViewData::new(camera_for(self.size)));
        packet.post = passthrough();
        fill(packet);
        self.renderer.prepare(&self.gpu, self.packets.current());
    }

    fn read_back(&self) -> Vec<[u8; 4]> {
        let (width, height) = self.size;
        let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(padded * height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.gpu.device().create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            self.target.size(),
        );
        self.gpu.queue().submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let pixels = {
            let mapped = buffer.get_mapped_range(..).expect("mapped");
            mapped
                .chunks_exact(padded as usize)
                .flat_map(|row| row[..(width * 4) as usize].as_chunks::<4>().0.iter().copied())
                .collect()
        };
        buffer.unmap();
        pixels
    }

    /// Pipelines the device holds.
    pub(super) fn render_pipelines(&self) -> usize {
        let report = self.gpu.instance().raw().generate_report().expect("a wgpu-core backend");
        report.hub.render_pipelines.num_kept_from_user
    }

    /// Buffers and textures the device holds.
    pub(super) fn resources(&self) -> (usize, usize) {
        let report = self.gpu.instance().raw().generate_report().expect("a wgpu-core backend");
        (report.hub.buffers.num_kept_from_user, report.hub.textures.num_kept_from_user)
    }
}

/// The camera at the origin, looking down -Z over 90°.
fn camera() -> CameraData {
    camera_for((SIDE, SIDE))
}

/// The camera at the origin, looking down -Z over 90° of a target `size` wide and high.
pub(super) fn camera_for((width, height): (u32, u32)) -> CameraData {
    let aspect = width as f32 / height as f32;
    CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, std::f32::consts::FRAC_PI_2, aspect, 0.05)
}

/// The pixel `point` projects into.
fn pixel_of(point: Vec3) -> (u32, u32) {
    let camera = camera();
    let ndc = (camera.proj * camera.view).project_point3(point);
    (((ndc.x + 1.0) * 0.5 * SIDE as f32) as u32, ((1.0 - ndc.y) * 0.5 * SIDE as f32) as u32)
}

pub(super) struct Frame {
    pub(super) pixels: Vec<[u8; 4]>,
    pub(super) width: u32,
}

impl Frame {
    pub(super) fn linear(&self, (x, y): (u32, u32)) -> Vec3 {
        let pixel = self.pixels[(y * self.width + x) as usize];
        Vec3::new(srgb_to_linear(pixel[0]), srgb_to_linear(pixel[1]), srgb_to_linear(pixel[2]))
    }

    /// The linear color at the middle of the frame.
    pub(super) fn middle(&self) -> Vec3 {
        self.linear((SIDE / 2, SIDE / 2))
    }
}

pub(super) fn assert_near(actual: Vec3, expected: Vec3, what: &str) {
    assert!((actual - expected).abs().max_element() < TOLERANCE, "{what}: {actual} against {expected}");
}

/// The readback test: a particle's pixels are where it stands, its color added over the sky, and
/// everywhere else is the sky.
#[test]
#[ignore = "needs a GPU"]
fn a_particles_pixels_are_where_it_stands() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let at = Vec3::new(1.0, 0.5, -4.0);
        let color = Vec3::new(0.6, 0.2, 0.1);
        let frame = harness.render(|packet| packet.vfx.sprites.push(dot(at, 0.5, color)));
        let (x, y) = pixel_of(at);
        assert_near(frame.linear((x, y)), Vec3::splat(GREY) + color, path);
        // 0.5 m at 4 m through this camera is 8 pixels: a dozen pixels away nothing shows.
        for away in [(x + 12, y), (x - 12, y), (x, y + 12), (x, y - 12), (8, 8)] {
            assert_near(frame.linear(away), Vec3::splat(GREY), path);
        }
        let stats = harness.renderer.stats().vfx;
        assert_eq!((stats.sprites, stats.ribbon_points, stats.rejected), (1, 0, 0), "{path}");
        assert_eq!(stats.after_resolve, settings.temporal, "{path}");
        assert_eq!(stats.bytes, 64, "{path}");
    }
}

/// Debug draw's pass follows post, so its lines stay on top of effects on both paths, even a tested
/// line behind one, since effects write no depth.
#[test]
#[ignore = "needs a GPU"]
fn debug_lines_stay_on_top_of_effects() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let at = Vec3::new(0.0, 0.0, -4.0);
        let frame = harness.render(|packet| {
            packet.vfx.sprites.push(dot(at, 3.0, Vec3::splat(0.5)));
            let behind = Vec3::new(0.0, 0.0, -6.0);
            packet.debug.lines.push(DebugLine {
                from: behind - Vec3::X * 2.0,
                to: behind + Vec3::X * 2.0,
                color: Color::rgb(255, 40, 200),
                depth: Depth::Tested,
            });
            packet.debug.stats.lines = 1;
        });
        // The effect's pixels around it, and the line across their middle: at this small target its
        // antialiased width leaves some of what's behind, far less than an effect drawn over it would.
        let (x, y) = pixel_of(at);
        assert!(frame.linear((x, y + 12)).y > 0.5, "{path}: {}", frame.linear((x, y + 12)));
        let line = (y - 2..=y + 2).map(|row| frame.linear((x, row))).min_by(|a, b| a.y.total_cmp(&b.y));
        let line = line.expect("rows");
        assert!(line.x > 0.8 && line.y < 0.4, "{path}: {line}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_streak_lies_along_its_axis_and_its_length() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let streak = VfxSprite {
            axis: Vec3::X,
            half_width: 0.1,
            half_length: 1.0,
            shape: VfxShape::Streak,
            color: Vec3::ONE * 0.6,
            ..dot(Vec3::new(0.0, 0.0, -2.0), 0.0, Vec3::ZERO)
        };
        let frame = harness.render(|packet| packet.vfx.sprites.push(streak));
        // Toward its head, +X, it's bright, and toward its tail fainter; across its axis, the sky.
        let at = |x: f32, y: f32| frame.linear(pixel_of(Vec3::new(x, y, -2.0)));
        assert!(at(0.5, 0.0).x > GREY + 0.4, "{path}: {}", at(0.5, 0.0));
        assert!(at(-0.6, 0.0).x < at(0.5, 0.0).x - 0.1, "{path}: {}", at(-0.6, 0.0));
        assert_near(at(0.5, 0.3), Vec3::splat(GREY), path);
    }
}

/// A spark drag has all but stopped keeps lying along the way it went: an axis takes any length, so a streak along a
/// tiny one draws as along a long one.
#[test]
#[ignore = "needs a GPU"]
fn a_streak_along_a_tiny_axis_still_draws() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        for length in [1.0, 1e-7, 1e-12] {
            let streak = VfxSprite {
                axis: Vec3::X * length,
                half_width: 0.1,
                half_length: 1.0,
                shape: VfxShape::Streak,
                color: Vec3::ONE * 0.6,
                ..dot(Vec3::new(0.0, 0.0, -2.0), 0.0, Vec3::ZERO)
            };
            let frame = harness.render(|packet| packet.vfx.sprites.push(streak));
            let shown = frame.linear(pixel_of(Vec3::new(0.5, 0.0, -2.0)));
            assert!(shown.x > GREY + 0.4, "{path}, an axis of {length}: {shown}");
        }
    }
}

/// Fog over a particle at distance: it fades into the fog as the model says, as light keeping none
/// of the fog's own, and as a surface taking all of it.
#[test]
#[ignore = "needs a GPU"]
fn the_fog_covers_a_particle_at_distance() {
    let fog = Fog {
        near: FogLayer { color: Vec3::new(0.6, 0.5, 0.4), density: 0.04, start: 2.0 },
        far: FogLayer::default(),
        height: HeightFog::default(),
        sun_inscatter: Vec3::ZERO,
        characters: 1.0,
    };
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let distance = 30.0;
        let at = Vec3::new(0.0, 0.0, -distance);
        let horizon = Vec3::splat(GREY);
        let ray = fog.ray(Vec3::ZERO, Vec3::NEG_Z, distance, 1.0, horizon, Vec3::NEG_Z);
        assert!((0.2..0.8).contains(&ray.transmittance), "the test's fog: {}", ray.transmittance);
        let color = Vec3::new(0.7, 0.4, 0.2);
        let sky = |harness: &mut Harness| harness.render(|packet| packet.fog = fog).middle();
        let behind = sky(&mut harness);

        // Light: what's behind, plus the color through the fog.
        let light = dot(at, 6.0, color);
        let frame = harness.render(|packet| {
            packet.fog = fog;
            packet.vfx.sprites.push(light);
        });
        assert_near(frame.middle(), behind + color * ray.transmittance, path);

        // A surface: it covers what's behind, and shows as any surface at that distance does.
        let surface = VfxSprite { additive: 0.0, ..light };
        let frame = harness.render(|packet| {
            packet.fog = fog;
            packet.vfx.sprites.push(surface);
        });
        let fogged = color * ray.transmittance + (ray.light + ray.sun) * (1.0 - ray.transmittance);
        assert_near(frame.middle(), fogged, path);

        // Without fog, the color as it is, at any distance.
        let frame = harness.render(|packet| packet.vfx.sprites.push(surface));
        assert_near(frame.middle(), color, path);
    }
}

/// An emissive color is relative to the display: the same at any exposure. A lit one follows the
/// hour's light.
#[test]
#[ignore = "needs a GPU"]
fn emissive_color_ignores_the_exposure_and_lit_color_takes_the_light() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let at = Vec3::new(0.0, 0.0, -4.0);
        let surface = VfxSprite { additive: 0.0, ..dot(at, 3.0, Vec3::new(0.6, 0.3, 0.1)) };
        let mut shown = Vec::new();
        for exposure in [-1.0, 0.0, 1.5] {
            let frame = harness.render(|packet| {
                packet.post.exposure = exposure;
                packet.vfx.sprites.push(surface);
            });
            shown.push(frame.middle());
        }
        assert_near(shown[0], surface.color, path);
        assert_near(shown[1], surface.color, path);
        assert_near(shown[2], surface.color, path);

        let dust = VfxSprite { light: VfxLight::Lit, ..surface };
        let lit = |harness: &mut Harness, ambient: f32| {
            harness
                .render(|packet| {
                    packet.ambient.sky = Vec3::ONE;
                    packet.ambient.ground = Vec3::ONE;
                    packet.ambient.intensity = ambient;
                    packet.vfx.sprites.push(dust);
                })
                .middle()
        };
        assert_near(lit(&mut harness, 0.0), Vec3::ZERO, path);
        assert_near(lit(&mut harness, 0.5), dust.color * 0.5, path);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn additive_adds_to_whats_behind_and_zero_covers_it() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let color = Vec3::new(0.3, 0.1, 0.05);
        let sprite = dot(Vec3::new(0.0, 0.0, -4.0), 3.0, color);
        let shown = |harness: &mut Harness, additive: f32| {
            let sprite = VfxSprite { additive, ..sprite };
            harness.render(|packet| packet.vfx.sprites.push(sprite)).middle()
        };
        assert_near(shown(&mut harness, 1.0), Vec3::splat(GREY) + color, path);
        assert_near(shown(&mut harness, 0.0), color, path);
        // Half of what's behind stays, and all of the light adds.
        assert_near(shown(&mut harness, 0.5), Vec3::splat(GREY) * 0.5 + color, path);
    }
}

/// Covering quads draw back to front, whatever order the frame lists them.
#[test]
#[ignore = "needs a GPU"]
fn covering_sprites_draw_back_to_front() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let near =
            VfxSprite { additive: 0.0, ..dot(Vec3::new(0.0, 0.0, -2.0), 1.5, Vec3::new(0.7, 0.1, 0.1)) };
        let far =
            VfxSprite { additive: 0.0, ..dot(Vec3::new(0.0, 0.0, -4.0), 3.0, Vec3::new(0.1, 0.1, 0.7)) };
        for list in [[near, far], [far, near]] {
            let frame = harness.render(|packet| packet.vfx.sprites.extend(list));
            assert_near(frame.middle(), near.color, path);
        }
    }
}

/// The frame's sprites over a black sky, seen from `camera`.
fn over_black(harness: &mut Harness, camera: CameraData, sprites: &[VfxSprite]) -> Frame {
    harness.render(|packet| {
        packet.views[0] = ViewData::new(camera);
        packet.sky = SkyGradient { zenith: Vec3::ZERO, horizon: Vec3::ZERO, ground: Vec3::ZERO };
        packet.vfx.sprites.extend_from_slice(sprites);
    })
}

/// A half-covering quad of `color`: where it covers, what's behind it counts for less.
fn covering(position: Vec3, half: f32, color: Vec3) -> VfxSprite {
    VfxSprite { additive: 0.0, alpha: 0.65, ..dot(position, half, color) }
}

/// Quads facing the camera lie in parallel planes, so which covers which is their depth along the
/// view, whichever is farther from the eye: off to the side, a near quad's middle is farther away
/// than a far one's straight ahead (review REN-001). Red in front of blue, on black: what stands in
/// front keeps all its light, whatever order the frame lists them and however the camera has turned.
#[test]
#[ignore = "needs a GPU"]
fn a_near_sprite_off_to_the_side_covers_a_far_one_straight_ahead() {
    let (red, blue) = (Vec3::new(0.8, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.8));
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        for (yaw, height) in [(0.0, 0.0), (0.9, 1.5), (2.4, -2.0), (-1.3, 3.0)] {
            let eye = Mat4::from_rotation_y(yaw).transform_point3(Vec3::new(0.0, height, 6.0));
            let camera =
                CameraData::look_at(eye, Vec3::ZERO, Vec3::Y, std::f32::consts::FRAC_PI_2, 1.0, 0.05);
            let view = camera.view;
            let right = Vec3::new(view.x_axis.x, view.y_axis.x, view.z_axis.x);
            let forward = -Vec3::new(view.x_axis.z, view.y_axis.z, view.z_axis.z);
            let near = covering(eye + forward * 2.0 + right * 1.4, 2.0, red);
            let far = covering(eye + forward * 2.3, 1.8, blue);
            let what = format!("{path}, turned {yaw} from {height} up");
            assert!(near.position.distance(eye) > far.position.distance(eye), "{what}: as the test means");
            let at = (84, 64);
            let near_alone = over_black(&mut harness, camera, &[near]).linear(at).x;
            let far_alone = over_black(&mut harness, camera, &[far]).linear(at).z;
            assert!(near_alone > 0.2 && far_alone > 0.2, "{what}: {near_alone} and {far_alone} reach it");
            for list in [[near, far], [far, near]] {
                let both = over_black(&mut harness, camera, &list).linear(at);
                assert!((both.x - near_alone).abs() < TOLERANCE, "{what}: red {} of {near_alone}", both.x);
                assert!(both.z < far_alone - 0.05, "{what}: blue {} of {far_alone}, covered", both.z);
            }
        }
    }
}

/// Quads at one depth keep the frame's order, the later over the earlier; and quads of light add,
/// whichever draws first.
#[test]
#[ignore = "needs a GPU"]
fn sprites_at_one_depth_keep_the_frames_order_and_light_adds_either_way() {
    let view = camera();
    let (red, blue) = (Vec3::new(0.8, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.8));
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let left = covering(Vec3::new(-0.2, 0.0, -2.0), 1.5, red);
        let right = covering(Vec3::new(0.2, 0.0, -2.0), 1.5, blue);
        let middle = (SIDE / 2, SIDE / 2);
        let left_alone = over_black(&mut harness, view, &[left]).linear(middle).x;
        let right_alone = over_black(&mut harness, view, &[right]).linear(middle).z;
        let right_last = over_black(&mut harness, view, &[left, right]).linear(middle);
        assert!((right_last.z - right_alone).abs() < TOLERANCE, "{path}: {right_last} of {right_alone}");
        assert!(right_last.x < left_alone - 0.05, "{path}: {right_last} covers {left_alone}");
        let left_last = over_black(&mut harness, view, &[right, left]).linear(middle);
        assert!((left_last.x - left_alone).abs() < TOLERANCE, "{path}: {left_last} of {left_alone}");
        assert!(left_last.z < right_alone - 0.05, "{path}: {left_last} covers {right_alone}");

        let near = dot(Vec3::new(1.4, 0.0, -2.0), 2.0, red * 0.6);
        let far = dot(Vec3::new(0.0, 0.0, -2.3), 1.8, blue * 0.6);
        let at = (84, 64);
        let summed = over_black(&mut harness, view, &[near]).linear(at)
            + over_black(&mut harness, view, &[far]).linear(at);
        for list in [[near, far], [far, near]] {
            assert_near(over_black(&mut harness, view, &list).linear(at), summed, path);
        }
    }
}

/// Depth on both paths: behind a wall nothing shows; in front, everything does.
#[test]
#[ignore = "needs a GPU"]
fn walls_hide_what_is_behind_them() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let wall_color = Vec3::new(0.05, 0.1, 0.05);
        harness.add_wall(-5.0, wall_color);
        let bright = Vec3::new(0.6, 0.3, 0.3);
        // Temporal AA's scene prepass is one frame's input to the next's depth test: a frame first.
        harness.render(|_| {});
        let behind = harness.render(|packet| {
            packet.vfx.sprites.push(dot(Vec3::new(0.0, 0.0, -7.0), 3.0, bright));
        });
        assert_near(behind.middle(), wall_color, path);
        let front = harness.render(|packet| {
            packet.vfx.sprites.push(dot(Vec3::new(0.0, 0.0, -3.0), 3.0, bright));
        });
        assert_near(front.middle(), wall_color + bright, path);
    }
}

/// Over temporal AA's frame depth is read by hand: at a smaller render scale too, where the scene's
/// texels aren't the output's.
#[test]
#[ignore = "needs a GPU"]
fn walls_hide_what_is_behind_them_when_the_scene_is_upsampled() {
    let mut harness = Harness::new(temporal_settings());
    harness.renderer.set_render_scale(0.5);
    let wall_color = Vec3::new(0.05, 0.1, 0.05);
    harness.add_wall(-5.0, wall_color);
    let bright = Vec3::new(0.6, 0.3, 0.3);
    for _ in 0..4 {
        harness.render(|_| {});
    }
    let behind = harness.render(|packet| {
        packet.vfx.sprites.push(dot(Vec3::new(0.0, 0.0, -7.0), 3.0, bright));
    });
    assert_near(behind.middle(), wall_color, "behind");
    let front = harness.render(|packet| {
        packet.vfx.sprites.push(dot(Vec3::new(0.0, 0.0, -3.0), 3.0, bright));
    });
    assert_near(front.middle(), wall_color + bright, "in front");
}

/// Soft particles, where the frame has depth to read: a quad just before a wall barely shows, and
/// fades in as it comes away, over its soft distance.
#[test]
#[ignore = "needs a GPU"]
fn over_temporal_aa_a_quad_fades_into_the_surface_behind_it() {
    let mut harness = Harness::new(temporal_settings());
    let wall_color = Vec3::new(0.05, 0.1, 0.05);
    harness.add_wall(-5.0, wall_color);
    harness.render(|_| {});
    let bright = Vec3::new(0.8, 0.4, 0.2);
    let shown = |harness: &mut Harness, gap: f32| {
        let sprite = VfxSprite { soft: 1.0, ..dot(Vec3::new(0.0, 0.0, -5.0 + gap), 3.0, bright) };
        harness.render(|packet| packet.vfx.sprites.push(sprite)).middle() - wall_color
    };
    assert_near(shown(&mut harness, 0.01), bright * 0.01, "at the wall");
    assert_near(shown(&mut harness, 0.5), bright * 0.5, "half way");
    assert_near(shown(&mut harness, 2.0), bright, "clear of it");
}

/// The strip's cross-section: nothing past its rails, a bright crisp band where its core is, a
/// glow falling away from it, and along it no seams.
#[test]
#[ignore = "needs a GPU"]
fn a_ribbon_has_a_crisp_core_and_a_soft_glow() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let glow = Vec3::new(0.0, 0.05, 0.25);
        let core = Vec3::new(0.5, 0.5, 0.4);
        let z = -2.0;
        let frame = harness.render(|packet| packet.vfx.ribbon_points.extend(strip(z, glow, core)));
        let stats = harness.renderer.stats().vfx;
        assert_eq!((stats.sprites, stats.ribbon_points), (0, 2), "{path}");
        let across = |t: f32| frame.linear(pixel_of(Vec3::new(0.0, -0.5 + t, z)));
        // Past the rails the sky, and at the core's middle its color with nearly all of the glow.
        assert_near(frame.linear(pixel_of(Vec3::new(0.0, 0.6, z))), Vec3::splat(GREY), path);
        assert_near(frame.linear(pixel_of(Vec3::new(0.0, -0.6, z))), Vec3::splat(GREY), path);
        assert!((across(0.75).x - (GREY + core.x)).abs() < TOLERANCE, "{path}: {}", across(0.75));
        // A glow that falls away from the core: its reach is half the strip's width, toward the
        // base rail, and whatever's left of the strip, toward the tip.
        let height = |t: f32| (across(t) - Vec3::splat(GREY)).z;
        assert!(
            height(0.6) > height(0.5) && height(0.5) > height(0.4),
            "{path}: {} {} {}",
            height(0.6),
            height(0.5),
            height(0.4)
        );
        assert!(height(0.4) > 0.0 && height(0.2) < 0.005, "{path}: {} {}", height(0.4), height(0.2));
        assert!(height(0.97) < height(0.85), "{path}");
        // Crisp: 0.05 of the 1 m strip at 2 m is about 3 pixels, from the core's full light to the
        // glow alone within a couple of pixels of its edge.
        let core_edge = 0.05 + 2.0 * 2.0 * 2.0 / SIDE as f32;
        let beside = (across(0.75 - core_edge) - Vec3::splat(GREY)).x;
        assert!(beside < 0.1, "{path}: {beside} beside the core");
        // Along the strip it's the same, where the two triangles of its quad meet.
        for x in [-0.8, -0.4, 0.0, 0.4, 0.8] {
            let along = frame.linear(pixel_of(Vec3::new(x, 0.25, z)));
            assert_near(along, across(0.75), path);
        }
    }
}

/// A ribbon through the points `(x, z)`, a metre from its base rail to its tip around y 0, its light
/// `color` all the way across, `additive` as a sword trail's is.
fn glowing_ribbon(points: &[(f32, f32)], color: Vec3, additive: f32) -> Vec<VfxRibbonPoint> {
    points
        .iter()
        .enumerate()
        .map(|(place, &(x, z))| VfxRibbonPoint {
            base: Vec3::new(x, -0.5, z),
            tip: Vec3::new(x, 0.5, z),
            color,
            alpha: 1.0,
            core: color,
            core_position: 0.5,
            core_half_width: 0.5,
            glow_reach: 0.5,
            additive,
            soft: 1e-3,
            half_width: 0.0,
            ends: place + 1 == points.len(),
            banded: false,
        })
        .collect()
}

/// Dust's kind of sprite: a surface that covers what's behind it, wide enough that it covers it whole
/// around the frame's middle.
fn covering_wall(z: f32, color: Vec3) -> VfxSprite {
    VfxSprite { additive: 0.0, ..dot(Vec3::new(0.0, 0.0, z), 60.0, color) }
}

/// A ribbon behind a sprite that covers stays behind it, on both paths. Before this, sprites drew first
/// and ribbons over all of them: a covering sprite alone read (0.69, 0.10, 0.10), and (0.93, 0.49, 0.59)
/// with a ribbon 2 m behind it.
#[test]
#[ignore = "needs a GPU"]
fn a_ribbon_behind_a_covering_sprite_doesnt_show_over_it() {
    let (red, trail) = (Vec3::new(0.69, 0.10, 0.10), Vec3::new(0.2, 0.3, 0.4));
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let wall = covering_wall(-2.0, red);
        let ribbon = glowing_ribbon(&[(-1.0, -4.0), (1.0, -4.0)], trail, 0.8);
        let alone = harness.render(|packet| packet.vfx.sprites.push(wall)).middle();
        assert_near(alone, red, path);
        assert_eq!(harness.renderer.stats().vfx.color_draws, 1, "{path}");
        let frame = harness.render(|packet| {
            packet.vfx.sprites.push(wall);
            packet.vfx.ribbon_points.extend_from_slice(&ribbon);
        });
        assert_near(frame.middle(), alone, path);
        assert_eq!(harness.renderer.stats().vfx.color_draws, 2, "{path}");
        // Moved in front of the sprite it shows over it, in the frame's one draw.
        let ribbon = glowing_ribbon(&[(-1.0, -1.0), (1.0, -1.0)], trail, 0.8);
        let frame = harness.render(|packet| {
            packet.vfx.sprites.push(wall);
            packet.vfx.ribbon_points.extend_from_slice(&ribbon);
        });
        assert!((frame.middle() - alone).max_element() > 0.1, "{path}: {} over {alone}", frame.middle());
        assert_eq!(harness.renderer.stats().vfx.color_draws, 1, "{path}");
    }
}

/// A trail crossing a puff of dust, the real case: what's nearer shows over it, and what's farther
/// doesn't, along one ribbon.
#[test]
#[ignore = "needs a GPU"]
fn a_ribbon_crossing_a_covering_sprite_shows_only_where_its_nearer() {
    let (red, trail) = (Vec3::new(0.6, 0.1, 0.1), Vec3::new(0.2, 0.3, 0.4));
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let wall = covering_wall(-4.0, red);
        // From 2 m on the left to 6 m on the right, through the sprite's plane at 4 m, in fine stretches.
        let points: Vec<(f32, f32)> = (0..=32)
            .map(|place| {
                let t = place as f32 / 32.0;
                (-1.2 + 3.6 * t, -2.0 - 4.0 * t)
            })
            .collect();
        let ribbon = glowing_ribbon(&points, trail, 0.8);
        let along = |t: f32| {
            let x = -1.2 + 3.6 * t;
            let z = -2.0 - 4.0 * t;
            Vec3::new(x, 0.0, z)
        };
        let alone = harness.render(|packet| packet.vfx.sprites.push(wall));
        let frame = harness.render(|packet| {
            packet.vfx.sprites.push(wall);
            packet.vfx.ribbon_points.extend_from_slice(&ribbon);
        });
        let (near, far) = (pixel_of(along(0.25)), pixel_of(along(0.75)));
        assert!((frame.linear(near) - alone.linear(near)).max_element() > 0.1, "{path}: the near end");
        assert_near(frame.linear(far), alone.linear(far), path);
        // What's behind, then the sprite with what's nearer, which follows it in the buffer.
        assert_eq!(harness.renderer.stats().vfx.color_draws, 2, "{path}");
    }
}

/// A list's stretches join only within a ribbon: two ribbons draw nothing between them.
#[test]
#[ignore = "needs a GPU"]
fn ribbons_dont_join_each_other() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let glow = Vec3::new(0.05, 0.1, 0.4);
        let core = Vec3::new(0.7, 0.7, 0.7);
        let z = -2.0;
        let shift = |mut points: [VfxRibbonPoint; 2], y: f32| {
            for point in &mut points {
                point.base.y += y;
                point.tip.y += y;
            }
            points
        };
        let frame = harness.render(|packet| {
            packet.vfx.ribbon_points.extend(shift(strip(z, glow, core), -0.9));
            packet.vfx.ribbon_points.extend(shift(strip(z, glow, core), 0.9));
        });
        assert_near(frame.linear(pixel_of(Vec3::new(0.0, 0.0, z))), Vec3::splat(GREY), path);
        assert!(frame.linear(pixel_of(Vec3::new(0.0, 1.15, z))).x > GREY + 0.3, "{path}");
        assert!(frame.linear(pixel_of(Vec3::new(0.0, -0.65, z))).x > GREY + 0.3, "{path}");
    }
}

/// A point that can't draw still ends what it ended: its ribbon's last, left out, doesn't leave the
/// ribbon open to the next one's first, so nothing draws between them, and the next ribbon does
/// (review REN-002).
#[test]
#[ignore = "needs a GPU"]
fn a_point_left_out_doesnt_join_two_ribbons() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let glow = Vec3::new(0.05, 0.1, 0.4);
        let core = Vec3::new(0.7, 0.7, 0.7);
        let z = -2.0;
        let at = |x: f32, ends| {
            let mut point = strip(z, glow, core)[0];
            point.base.x = x;
            point.tip.x = x;
            point.ends = ends;
            point
        };
        let mut bad = at(0.0, true);
        bad.tip = Vec3::NAN;
        let frame = harness.render(|packet| {
            packet.vfx.ribbon_points.extend([
                at(-1.5, false),
                at(-1.0, false),
                bad,
                at(1.0, false),
                at(1.5, true),
            ]);
        });
        let stats = harness.renderer.stats().vfx;
        assert_eq!((stats.ribbon_points, stats.rejected), (4, 1), "{path}");
        let (y, lit) = (0.25, GREY + 0.3);
        assert_near(frame.linear(pixel_of(Vec3::new(0.0, y, z))), Vec3::splat(GREY), path);
        assert!(frame.linear(pixel_of(Vec3::new(-1.25, y, z))).x > lit, "{path}: what came before");
        assert!(frame.linear(pixel_of(Vec3::new(1.25, y, z))).x > lit, "{path}: what comes after");
    }
}

/// A moving spark over a still world has that world's zero velocity, and temporal AA would hold its
/// first frame to a thirty-third of its light: over the resolved frame it's whole on every frame.
#[test]
#[ignore = "needs a GPU"]
fn a_moving_spark_keeps_its_whole_light_under_temporal_aa() {
    let mut harness = Harness::new(temporal_settings());
    let color = Vec3::new(0.5, 0.3, 0.2);
    for _ in 0..16 {
        harness.render(|_| {});
    }
    for step in 0..8 {
        let at = Vec3::new(-2.0 + step as f32 * 0.6, 0.0, -4.0);
        let frame = harness.render(|packet| packet.vfx.sprites.push(dot(at, 0.5, color)));
        assert_near(frame.linear(pixel_of(at)), Vec3::splat(GREY) + color, "its light");
    }
}

/// The history never holds an effect, so none can ghost: once it's gone the frame is byte for byte
/// what a renderer that never drew one shows, and the same without temporal AA.
#[test]
#[ignore = "needs a GPU"]
fn effects_leave_nothing_behind_them() {
    for (path, settings) in paths() {
        let wall_color = Vec3::new(0.05, 0.1, 0.05);
        let mut clean = Harness::new(settings);
        let mut played = Harness::new(settings);
        clean.add_wall(-5.0, wall_color);
        played.add_wall(-5.0, wall_color);
        let sprite = dot(Vec3::new(0.0, 0.0, -3.0), 1.5, Vec3::ONE);
        for _ in 0..6 {
            clean.render(|_| {});
            played.render(|packet| packet.vfx.sprites.push(sprite));
        }
        let (a, b) = (clean.render(|_| {}), played.render(|_| {}));
        assert_eq!(a.pixels, b.pixels, "{path}: the frame after the effects ended");
        let stats = played.renderer.stats().vfx;
        assert_eq!((stats.sprites, stats.bytes), (0, 0), "{path}");
    }
}

/// A frame with no effects pays nothing: no pipelines, buffers or textures, and no pass. A frame with
/// them builds what it draws through, once.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_with_no_effects_builds_nothing() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        // Whatever the first frames build (the transient textures among them).
        for _ in 0..2 {
            harness.render(|_| {});
        }
        let (pipelines, resources) = (harness.render_pipelines(), harness.resources());
        let passes = harness.graph.stats().passes;
        for _ in 0..4 {
            harness.render(|_| {});
        }
        assert_eq!(harness.render_pipelines(), pipelines, "{path}: no pipelines");
        assert_eq!(harness.resources(), resources, "{path}: no buffers or textures");
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass");
        assert_eq!(harness.renderer.stats().vfx.pipelines, 0, "{path}");

        // The first effect builds its pipeline: post doesn't read the character mask here, so the
        // color's alone. Effects after it build nothing.
        let sprite = dot(Vec3::new(0.0, 0.0, -4.0), 0.5, Vec3::ONE);
        harness.render(|packet| packet.vfx.sprites.push(sprite));
        assert_eq!(harness.render_pipelines(), pipelines + 1, "{path}: the color's");
        assert_eq!(harness.renderer.stats().vfx.pipelines, 1, "{path}");
        let expected_passes = passes + u32::from(settings.temporal);
        assert_eq!(harness.graph.stats().passes, expected_passes, "{path}: its pass, if it has one");
        harness.render(|packet| packet.vfx.sprites.push(sprite));
        assert_eq!(harness.render_pipelines(), pipelines + 1, "{path}: none again");
        // Back to none: its pass goes with it, and it keeps what it built.
        harness.render(|_| {});
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass");
        assert_eq!(harness.render_pipelines(), pipelines + 1, "{path}");
    }
}

/// Writes `effects` into `frame` as `sapphire_vfx` does (M6 E1): each effect's sprites and ribbon points owned by
/// its place, and each bound round its own. After what the frame holds, as a second world appends its own after the
/// first's (M6 N9): its places after the first's.
fn owned(frame: &mut VfxFrame, effects: &[(&[VfxSprite], &[VfxRibbonPoint])]) {
    for (sprites, points) in effects {
        let place = frame.effects.len();
        frame.effects.push(VfxBound::EMPTY);
        frame.sprites.extend_from_slice(sprites);
        frame.owners.sprites.extend(sprites.iter().map(|_| place as u16));
        frame.ribbon_points.extend_from_slice(points);
        frame.owners.ribbon_points.extend(points.iter().map(|_| place as u16));
    }
    frame.bound_effects();
}

/// The view test's three harnesses (M6 E1): one never drawing an effect, one with the test (the tier's) and one
/// without it (`effects_view_test` off, the path before), each over the same wall, one frame drawn so the test
/// knows the frame's size.
fn view_test_harnesses(settings: RenderSettings) -> [Harness; 3] {
    let untested = RenderSettings { effects_view_test: false, ..settings };
    let mut harnesses = [Harness::new(settings), Harness::new(settings), Harness::new(untested)];
    for harness in &mut harnesses {
        harness.add_wall(-6.0, Vec3::new(0.05, 0.1, 0.05));
        harness.render(|_| {});
    }
    harnesses
}

/// M6 E1: effects wholly off screen, one beside the view and one behind the camera with its ribbon, draw nothing:
/// no sprite or ribbon point, no effects pass after the resolve and no display frame for the resolve to write, the
/// frame byte for byte one with no effects. Without the test they take their pass and draw the same frame.
#[test]
#[ignore = "needs a GPU"]
fn effects_wholly_off_screen_draw_nothing_and_take_no_pass() {
    for (path, settings) in paths() {
        let [mut clean, mut tested, mut untested] = view_test_harnesses(settings);
        let beside = [dot(Vec3::new(12.0, 0.0, -4.0), 1.0, Vec3::ONE)];
        let behind = [dot(Vec3::new(0.0, 0.0, 3.0), 1.0, Vec3::ONE)];
        let trail = strip(2.0, Vec3::ONE, Vec3::ONE);
        let fill = |packet: &mut FramePacket| owned(&mut packet.vfx, &[(&beside, &[]), (&behind, &trail)]);
        let none = clean.render(|_| {});
        let empty = clean.graph.stats();
        let culled = tested.render(fill);
        let stats = tested.renderer.stats().vfx;
        assert_eq!((stats.effects_tested, stats.effects_culled), (2, 2), "{path}");
        assert!(stats.all_culled(), "{path}");
        assert_eq!((stats.sprites, stats.ribbon_points, stats.color_draws), (0, 0, 0), "{path}");
        let graph = tested.graph.stats();
        assert_eq!(
            (graph.passes, graph.transients),
            (empty.passes, empty.transients),
            "{path}: no effects pass and no display frame"
        );
        assert_eq!(culled.pixels, none.pixels, "{path}: as a frame with no effects");
        let drawn = untested.render(fill);
        let stats = untested.renderer.stats().vfx;
        assert_eq!(
            (stats.effects_tested, stats.sprites, stats.ribbon_points),
            (0, 2, 2),
            "{path}: all drawn"
        );
        let graph = untested.graph.stats();
        assert_eq!(graph.passes, empty.passes + u32::from(settings.temporal), "{path}: the pass before E1");
        assert_eq!(drawn.pixels, none.pixels, "{path}: drawn, they show nowhere");
    }
}

/// M6 E1: an effect partly in view draws whole. Its sprite at the frame's edge, its middle past the side but its
/// quad reaching in, keeps it, its other sprite off screen with it, while another effect wholly off screen is
/// culled; the frame is the one without the test byte for byte, and the edge's light shows in the last column.
#[test]
#[ignore = "needs a GPU"]
fn an_effect_partly_in_view_draws_whole() {
    for (path, settings) in paths() {
        let [_, mut tested, mut untested] = view_test_harnesses(settings);
        // At 4 m the view's side is at x = 4: this one's middle is 0.3 m past it, its half width 0.5.
        let edge = dot(Vec3::new(4.3, 0.0, -4.0), 0.5, Vec3::new(0.6, 0.3, 0.1));
        let gone = dot(Vec3::new(12.0, 0.0, -4.0), 0.5, Vec3::ONE);
        let elsewhere = dot(Vec3::new(-12.0, 0.0, -4.0), 0.5, Vec3::ONE);
        let fill =
            |packet: &mut FramePacket| owned(&mut packet.vfx, &[(&[edge, gone], &[]), (&[elsewhere], &[])]);
        let (kept, whole) = (tested.render(fill), untested.render(fill));
        let stats = tested.renderer.stats().vfx;
        assert_eq!((stats.effects_tested, stats.effects_culled), (2, 1), "{path}");
        assert!(!stats.all_culled(), "{path}");
        assert_eq!(stats.sprites, 2, "{path}: the edge's effect whole, the other culled");
        assert_eq!(kept.pixels, whole.pixels, "{path}: the frame without the test");
        let (wall, at_edge) = (kept.linear((0, SIDE / 2)), kept.linear((SIDE - 1, SIDE / 2)));
        assert!(at_edge.x > wall.x + 0.1, "{path}: the edge's light, {at_edge} over {wall}");
    }
}

/// M6 N9: one frame from two worlds, combat's written first and the world's appended after it, as `VfxWorld`'s
/// `append_frame` does, its places after combat's. An on-screen combat effect beside an off-screen world effect (a
/// sprite and a trail, both beside the view) draws as combat's alone, byte for byte, the world's culled; and the
/// other way about, an off-screen combat effect beside an on-screen world effect draws as the world's alone.
#[test]
#[ignore = "needs a GPU"]
fn an_off_screen_world_effect_and_an_on_screen_combat_effect_draw_as_each_alone() {
    let on_screen = [dot(Vec3::new(0.0, 0.0, -4.0), 0.5, Vec3::new(0.6, 0.3, 0.1))];
    let beside = [dot(Vec3::new(12.0, 0.0, -4.0), 1.0, Vec3::ONE)];
    // At 4 m the view's side is at x = 4: the trail runs from 11 to 13, wholly past it, as one box with the sprite.
    let trail = strip(-4.0, Vec3::ONE, Vec3::ONE).map(|mut point| {
        point.base.x += 12.0;
        point.tip.x += 12.0;
        point
    });
    let off_screen: (&[VfxSprite], &[VfxRibbonPoint]) = (&beside, &trail);
    let shown: (&[VfxSprite], &[VfxRibbonPoint]) = (&on_screen, &[]);
    for (path, settings) in paths() {
        for (combat, world, alone) in [(shown, off_screen, shown), (off_screen, shown, shown)] {
            let [mut by_itself, mut tested, _] = view_test_harnesses(settings);
            let expected = by_itself.render(|packet| owned(&mut packet.vfx, &[alone]));
            let both = tested.render(|packet| {
                owned(&mut packet.vfx, &[combat]);
                owned(&mut packet.vfx, &[world]);
                assert_eq!(packet.vfx.effects.len(), 2, "{path}: a bound each, the world's after combat's");
            });
            let stats = tested.renderer.stats().vfx;
            assert_eq!((stats.effects_tested, stats.effects_culled), (2, 1), "{path}");
            assert_eq!((stats.sprites, stats.ribbon_points), (1, 0), "{path}: the one in view alone");
            assert_eq!(both.pixels, expected.pixels, "{path}: as the one in view would draw alone");
        }
    }
}

/// M6 E1: an effect wholly off screen with a mesh, a decal and a bend, beside one in view, leaves the frame the
/// untested renderer draws byte for byte, on both paths with bends on: the test drops all three, so post draws its
/// plain composite where the untested one draws the distorted one with nothing to bend; the two agree to the byte.
/// Post's plain fused form at half-resolution bends, the harness's: its other composite variants are equal by reading.
#[test]
#[ignore = "needs a GPU"]
fn an_off_screen_mesh_decal_and_bend_leave_the_frame_as_without_the_test() {
    for (path, settings) in paths() {
        let settings = RenderSettings { distortion: DistortionResolution::Half, ..settings };
        let [_, mut tested, mut untested] = view_test_harnesses(settings);
        let shown = [dot(Vec3::new(0.0, 0.0, -4.0), 0.5, Vec3::new(0.6, 0.3, 0.1))];
        let away = Vec3::new(30.0, 0.0, -4.0);
        let mesh = VfxMesh {
            shape: VfxMeshShape::Card,
            position: away,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            color: Vec3::ONE,
            alpha: 1.0,
            additive: 1.0,
            soft: 1e-3,
            fog: 1.0,
            pattern: VfxPattern::Solid,
            tiling: Vec2::ONE,
            scroll: Vec2::ZERO,
            erosion: None,
            flipbook: None,
        };
        let decal = VfxDecal {
            shape: VfxDecalShape::Disc { radius: 1.0 },
            position: away,
            rotation: Quat::IDENTITY,
            color: Vec3::ONE,
            alpha: 1.0,
            blend: VfxDecalBlend::Light,
            fill: 1.0,
            outline: 0.0,
            body: 1.0,
            noise: 0.0,
        };
        let bend = VfxDistortion { mesh, bend: VfxBend::Outward, strength: 0.5 };
        let fill = |packet: &mut FramePacket| {
            let frame = &mut packet.vfx;
            frame.effects.extend([VfxBound::EMPTY; 2]);
            frame.sprites.extend_from_slice(&shown);
            frame.owners.sprites.push(0);
            frame.meshes.push(mesh);
            frame.owners.meshes.push(1);
            frame.decals.push(decal);
            frame.owners.decals.push(1);
            frame.distortions.push(bend);
            frame.owners.distortions.push(1);
            frame.bound_effects();
        };
        let (kept, whole) = (tested.render(fill), untested.render(fill));
        let stats = tested.renderer.stats().vfx;
        assert_eq!((stats.effects_tested, stats.effects_culled), (2, 1), "{path}");
        assert_eq!((stats.sprites, stats.meshes, stats.decals, stats.distortions), (1, 0, 0, 0), "{path}");
        let drawn = untested.renderer.stats().vfx;
        assert_eq!((drawn.sprites, drawn.meshes, drawn.decals, drawn.distortions), (1, 1, 1, 1), "{path}");
        assert!(untested.renderer.stats().post.distortion, "{path}: untested, the distorted composite drew");
        assert!(!tested.renderer.stats().post.distortion, "{path}: tested, the plain composite drew");
        assert_eq!(kept.pixels, whole.pixels, "{path}: the frame without the test");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn prewarming_builds_ahead_so_the_first_effect_builds_nothing() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.render(|_| {});
        let pipelines = harness.render_pipelines();
        harness.renderer.prewarm_vfx();
        assert_eq!(harness.render_pipelines(), pipelines + 2, "{path}: the color's and the mask's");
        harness.renderer.prewarm_vfx();
        assert_eq!(harness.render_pipelines(), pipelines + 2, "{path}: only once");
        assert_eq!(harness.renderer.stats().vfx.pipelines, 2, "{path}");
        let sprite = dot(Vec3::new(0.0, 0.0, -4.0), 0.5, Vec3::ONE);
        harness.render(|packet| packet.vfx.sprites.push(sprite));
        assert_eq!(harness.render_pipelines(), pipelines + 2, "{path}: none at the first effect");
    }
}

/// What it says of values that aren't finite: where it stands drops it, and its color is made safe.
#[test]
#[ignore = "needs a GPU"]
fn bad_values_draw_nothing_and_count() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let bad = dot(Vec3::NAN, 1.0, Vec3::ONE);
        let poison = dot(Vec3::new(0.0, 0.0, -4.0), 1.0, Vec3::new(f32::NAN, 0.3, 0.0));
        let mut broken = strip(-2.0, Vec3::ONE, Vec3::ONE);
        broken[0].base = Vec3::INFINITY;
        let frame = harness.render(|packet| {
            packet.vfx.sprites.extend([bad, poison]);
            packet.vfx.ribbon_points.extend(broken);
        });
        let stats = harness.renderer.stats().vfx;
        assert_eq!(stats.rejected, 2, "{path}");
        assert_eq!((stats.sprites, stats.ribbon_points), (1, 1), "{path}");
        let middle = frame.middle();
        assert!(middle.is_finite() && (middle.x - GREY).abs() < TOLERANCE, "{path}: {middle}");
    }
}

/// A character with an anime character material, flat, in front of the sky: post's character mask
/// (alpha 0) covers it, so its bloom takes `character_bloom`.
pub(super) fn character_wall(harness: &mut Harness, z: f32) -> InstanceId {
    let material = harness.material(&AnimeCharacterMaterial {
        base_color: [0.1, 0.1, 0.1, 1.0],
        light_split: LightSplit { threshold: -1.0, softness: 0.02 },
        regions: vec![CharacterRegion { shade_color: [1.0; 3], ..CharacterRegion::default() }],
        rim: Rim { strength: 0.0, ..Rim::default() },
        outline: Outline { width: 0.0, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    });
    let mesh = harness.mesh(&wall(z, 20.0), material);
    harness.add(mesh)
}

/// A spark over a character blooms as it does over the world: scene color's alpha, the character
/// mask, rises by what it covers. Bloom's character strength of 0 shows it: with the mask left at 0
/// nothing around the spark would glow at all.
#[test]
#[ignore = "needs a GPU"]
fn a_spark_over_a_character_blooms_as_it_does_over_the_world() {
    let bloom = BloomParams { intensity: 1.0, threshold: 0.5, ..BloomParams::default() };
    let post = PostParams {
        bloom,
        character_bloom: CharacterBloom { threshold: 10.0, strength: 0.0 },
        ..passthrough()
    };
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let id = character_wall(&mut harness, -5.0);
        let character = CharacterInstance {
            id,
            lighting: CharacterLighting::unstyled(DirectionalLight {
                direction: Vec3::NEG_Y,
                color: Vec3::ONE,
                intensity: 1.0,
            }),
            face: CharacterFace::default(),
            body: CharacterBody::default(),
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        };
        let spark = dot(Vec3::new(0.0, 0.0, -3.0), 0.35, Vec3::splat(40.0));
        // Beside the spark, clear of its quad: bloom alone reaches it.
        let beside = pixel_of(Vec3::new(0.9, 0.0, -3.0));
        let glow = |harness: &mut Harness, with_spark: bool| {
            let mut last = Vec3::ZERO;
            for _ in 0..2 {
                let frame = harness.render(|packet| {
                    packet.post = post;
                    packet.characters.push(character);
                    if with_spark {
                        packet.vfx.sprites.push(spark);
                    }
                });
                last = frame.linear(beside);
            }
            last
        };
        let (none, with_spark) = (glow(&mut harness, false), glow(&mut harness, true));
        assert!(
            with_spark.x > none.x + 0.05,
            "{path}: the glow beside it: {with_spark} against {none} without it"
        );
        assert_eq!(harness.renderer.stats().vfx.pipelines, 2, "{path}: the color's and the mask's");
    }
}

/// Hot reload: an edit reaches what's built and builds nothing before the first effect.
#[test]
#[ignore = "needs a GPU"]
fn an_edit_rebuilds_what_it_has_built() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.render(|_| {});
        let sprite = dot(Vec3::new(0.0, 0.0, -4.0), 3.0, Vec3::new(0.6, 0.3, 0.1));
        let edit = |sources: &ShaderSources, text: &str| {
            let mut sources = sources.clone();
            let edited = format!("{}\n// {text}\n", sources.get(ShaderFile::Vfx));
            sources.set(ShaderFile::Vfx, edited);
            sources
        };
        // Nothing built: the programs build, the effects' and the stateless particles' (M6 N8b), which
        // includes this file, and no pipeline.
        let sources = edit(harness.renderer.shader_sources(), "first");
        let update = harness.renderer.set_shader_sources(&sources).expect("a valid edit");
        assert_eq!(update, ShaderUpdate { programs: 2, pipelines: 0 }, "{path}");

        let before = harness.render(|packet| packet.vfx.sprites.push(sprite));
        assert_eq!(harness.renderer.stats().vfx.pipelines, 1, "{path}: the first effect built from it");

        // Now it has one to rebuild, whose pixels a comment doesn't change.
        let sources = edit(harness.renderer.shader_sources(), "second");
        let update = harness.renderer.set_shader_sources(&sources).expect("a valid edit");
        assert_eq!(update, ShaderUpdate { programs: 2, pipelines: 1 }, "{path}");
        let after = harness.render(|packet| packet.vfx.sprites.push(sprite));
        assert_near(after.middle(), before.middle(), path);

        // A broken edit keeps what it has.
        let mut broken = harness.renderer.shader_sources().clone();
        broken.set(ShaderFile::Vfx, "not wgsl");
        assert!(harness.renderer.set_shader_sources(&broken).is_err(), "{path}");
        let kept = harness.render(|packet| packet.vfx.sprites.push(sprite));
        assert_near(kept.middle(), before.middle(), path);
    }
}

/// A list too long for a frame's first buffers grows them, and draws whole.
#[test]
#[ignore = "needs a GPU"]
fn buffers_grow_with_the_list() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let sprite = dot(Vec3::new(0.0, 0.0, -4.0), 3.0, Vec3::splat(0.001));
        let count = 600;
        let frame = harness.render(|packet| packet.vfx.sprites.extend(std::iter::repeat_n(sprite, count)));
        assert_eq!(harness.renderer.stats().vfx.sprites, count as u32, "{path}");
        // Each a half float's few steps over what's behind, so not exactly their sum.
        let middle = frame.middle().x;
        assert!((middle - (GREY + 0.6)).abs() < 0.05, "{path}: {middle}");
    }
}

/// Bright air can round (air + T) back to air even though an admitted HDR effect times T is
/// visible. Cover the sprite color and both ribbon inputs, before and after the temporal resolve.
#[test]
#[ignore = "needs a GPU"]
fn additive_hdr_effects_keep_transmittance_below_the_air_lights_ulp() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let material = harness.material(&AnimeCharacterMaterial {
            base_color: [0.0, 0.0, 0.0, 1.0],
            rim: Rim { strength: 0.0, ..Rim::default() },
            outline: Outline { width: 0.0, ..Outline::default() },
            ..AnimeCharacterMaterial::default()
        });
        let mesh = harness.mesh(&wall(-2.0, 20.0), material);
        let id = harness.add(mesh);
        let character = CharacterInstance {
            id,
            lighting: CharacterLighting::unstyled(DirectionalLight {
                intensity: 0.0,
                ..DirectionalLight::default()
            }),
            face: CharacterFace::default(),
            body: CharacterBody::default(),
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        };
        let fog = Fog {
            near: FogLayer { color: Vec3::splat(256.0), density: 12.5, start: 0.0 },
            characters: 0.0,
            ..Fog::default()
        };
        let fill = |packet: &mut FramePacket| {
            packet.fog = fog;
            packet.characters.push(character);
        };
        let background = harness.render(fill).middle();
        // The four vertices lie at (+/-0.08,+/-0.08,-1), so T is constant over each quad.
        let half = f64::from(0.08f32);
        let distance = (1.0 + 2.0 * half * half).sqrt();
        let transmitted = 1024.0 * (-12.5 * distance).exp();
        let ray = fog.ray(Vec3::ZERO, Vec3::NEG_Z, distance as f32, 1.0, Vec3::splat(GREY), Vec3::Z);
        assert_eq!(ray.apply(Vec3::ONE) - ray.apply(Vec3::ZERO), Vec3::ZERO);
        for consumer in ["sprite", "ribbon color", "ribbon core"] {
            let mut ribbon = strip(-1.0, Vec3::ZERO, Vec3::ZERO);
            for (index, point) in ribbon.iter_mut().enumerate() {
                let x = if index == 0 { -0.08 } else { 0.08 };
                point.base = Vec3::new(x, -0.08, -1.0);
                point.tip = Vec3::new(x, 0.08, -1.0);
                point.core_position = 0.5;
                point.core_half_width = 1.0;
                point.glow_reach = 1.0;
                if consumer == "ribbon color" {
                    point.color = Vec3::splat(1024.0);
                } else {
                    point.core = Vec3::splat(1024.0);
                }
            }
            // At the central pixel of the 90-degree view, world y=-1/SIDE. The broad core
            // covers this pixel fully; the ribbon glow falls away quadratically from its center.
            let across = (half - 1.0 / f64::from(SIDE)) / (2.0 * half);
            let shape = if consumer == "ribbon color" { (1.0 - (across - 0.5).abs()).powi(2) } else { 1.0 };
            let expected = transmitted * shape;
            assert!((0.003..0.004).contains(&expected));
            let frame = harness.render(|packet| {
                fill(packet);
                if consumer == "sprite" {
                    packet.vfx.sprites.push(dot(Vec3::NEG_Z, 0.08, Vec3::splat(1024.0)));
                } else {
                    packet.vfx.ribbon_points.extend_from_slice(&ribbon);
                }
            });
            let actual = frame.middle() - background;
            assert!(
                actual.is_finite()
                    && actual.min_element() > 0.0025
                    && (actual - Vec3::splat(expected as f32)).abs().max_element() < 0.001,
                "{consumer}, {path}: {actual}, expected {expected}"
            );
            let stats = harness.renderer.stats().vfx;
            assert_eq!(
                (stats.sprites, stats.ribbon_points),
                if consumer == "sprite" { (1, 0) } else { (0, 2) }
            );
            assert_eq!(stats.rejected, 0);
            assert_eq!(stats.after_resolve, settings.temporal);
        }
    }
}
