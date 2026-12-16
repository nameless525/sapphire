//! Fog tests that need a GPU (M1 W3): the world and the sky against the CPU model (`Fog::ray`),
//! frames without density drawing as without fog, characters' share, and fog cards' fades,
//! facings and order; fog volumes (M6 V2) and their darkness and lifts (M6 V3) against `Fog::ray_through`, and the sea's grid (M6 H1b) drawn through
//! them, built with their constants on their first frame, at a load that declared them, or as a load's warm-up is
//! taken in after the sea built without them; and the volumes a ray skips (M6 W28b) changing no pixel. Run with `cargo test -p sapphire_render --test gpu fog:: -- --ignored`.
//!
//! Scenes have no MSAA (temporal AA where a test is about it) and post that shows linear values
//! as they are, so each pixel can be predicted: surfaces are emissive or black, and each pixel's
//! expected color comes from the model along the exact ray it shades.

use glam::{Mat4, Quat, Vec3};
use sapphire_assets::material::{
    AnimeCharacterMaterial, CardFacing, CharacterRegion, DistanceStylization, EnvironmentMaterial, Foam,
    FogCardMaterial, LightSplit, Material, MaterialDocument, Outline, Rim, Sparkles, Terminator,
    WaterMaterial,
};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::texture::Swizzle;
use sapphire_render::fog::SKY_DISTANCE;
use sapphire_render::graph::{FrameGraph, GraphExecutor};
use sapphire_render::{
    AmbientLight, BloomParams, CameraData, CharacterBody, CharacterFace, CharacterInstance,
    CharacterLighting, ColorGrade, DirectionalLight, Fog, FogLayer, FogLift, FogVolume, FogVolumeSettings,
    FogVolumeShape, FogVolumeSkip, FramePacketRing, HeightFog, InstanceId, MaterialDrive, MaterialHandle,
    MeshHandle, MeshInstance, Msaa, PipelineInventory, PostParams, RenderSettings, Renderer, SkyGradient,
    ToneCurve, ViewData, Vignette, WaterLook,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Image side in pixels.
const SIDE: u32 = 128;
/// How far a pixel's linear color may be from the model: 8-bit output.
const TOLERANCE: f32 = 0.02;

/// Post-processing that shows linear values below about 0.98 as they are.
fn passthrough() -> PostParams {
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

/// `card_fade` in `fog_card.wgsl`: 0 at `start`, 1 from `end` on, eased.
fn smoothstep(start: f32, end: f32, x: f32) -> f32 {
    let t = ((x - start) / (end - start).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The frame's fog: every layer, the sun's inscatter, and characters taking a quarter of it.
fn thick_fog() -> Fog {
    Fog {
        near: FogLayer { color: Vec3::new(0.6, 0.5, 0.4), density: 0.01, start: 3.0 },
        far: FogLayer { color: Vec3::new(0.9, 0.95, 1.0), density: 0.005, start: 20.0 },
        height: HeightFog { color: Vec3::new(0.4, 0.5, 0.6), density: 0.04, falloff: 0.25, base: 0.0 },
        sun_inscatter: Vec3::new(0.15, 0.1, 0.05),
        characters: 0.25,
    }
}

/// A sky the fog's horizon colors, distinct at the zenith and below the horizon.
const SKY: SkyGradient = SkyGradient {
    zenith: Vec3::new(0.2, 0.3, 0.6),
    horizon: Vec3::new(0.5, 0.55, 0.6),
    ground: Vec3::new(0.3, 0.3, 0.3),
};

/// `sky_color` in `frame.wgsl`.
fn sky_color(sky: &SkyGradient, dir: Vec3) -> Vec3 {
    if dir.y >= 0.0 {
        sky.horizon.lerp(sky.zenith, dir.y.clamp(0.0, 1.0).sqrt())
    } else {
        sky.horizon.lerp(sky.ground, (-dir.y * 5.0).clamp(0.0, 1.0))
    }
}

/// A black environment material, glowing with `emission`: its color is the emission alone.
fn glowing(emission: Vec3) -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: [0.0, 0.0, 0.0, 1.0],
        roughness: 0.5,
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        emission: emission.to_array(),
        ..EnvironmentMaterial::default()
    }
}

/// A flat anime character material, without rim or outline.
fn flat_character(rgb: Vec3) -> AnimeCharacterMaterial {
    AnimeCharacterMaterial {
        base_color: rgb.extend(1.0).to_array(),
        light_split: LightSplit { threshold: 0.0, softness: 0.02 },
        regions: vec![CharacterRegion { shade_color: [0.4; 3], ..CharacterRegion::default() }],
        rim: Rim { strength: 0.0, ..Rim::default() },
        outline: Outline { width: 0.0, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    }
}

/// A fog card without a map: evenly dense, `opacity` of it, tinted `tint`.
fn card(tint: Vec3, opacity: f32, facing: CardFacing) -> FogCardMaterial {
    FogCardMaterial {
        color: tint.extend(opacity).to_array(),
        map: None,
        scroll: [0.0; 2],
        depth_fade: 0.0,
        camera_fade: [0.0, 0.0],
        sun_scatter: 0.0,
        facing,
    }
}

/// One rendered frame.
struct Frame {
    pixels: Vec<[u8; 4]>,
    camera: CameraData,
}

impl Frame {
    fn linear(&self, x: u32, y: u32) -> Vec3 {
        let pixel = self.pixels[(y * SIDE + x) as usize];
        Vec3::new(srgb_to_linear(pixel[0]), srgb_to_linear(pixel[1]), srgb_to_linear(pixel[2]))
    }

    /// The world-space ray through pixel `(x, y)`'s center: the eye and a unit direction.
    fn rays(&self) -> impl Fn(u32, u32) -> (Vec3, Vec3) + '_ {
        let inverse = (self.camera.proj * self.camera.view).inverse();
        move |x, y| {
            let ndc_x = (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let ndc_y = 1.0 - (y as f32 + 0.5) / SIDE as f32 * 2.0;
            let far = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 0.5));
            (self.camera.position, (far - self.camera.position).normalize())
        }
    }

    /// The pixel `point` projects into.
    fn pixel_of(&self, point: Vec3) -> (u32, u32) {
        let ndc = (self.camera.proj * self.camera.view).project_point3(point);
        (((ndc.x + 1.0) * 0.5 * SIDE as f32) as u32, ((1.0 - ndc.y) * 0.5 * SIDE as f32) as u32)
    }
}

/// A rectangle facing `normal`: `width` along `across`, `height` along `normal × across`.
#[derive(Clone, Copy)]
struct Rect {
    center: Vec3,
    normal: Vec3,
    across: Vec3,
    width: f32,
    height: f32,
}

impl Rect {
    /// The distance along the ray from `eye` along unit `direction` to where it crosses the
    /// rectangle, if it does, from its front, past `margin` from its edges (negative: beyond).
    fn hit(&self, eye: Vec3, direction: Vec3, margin: f32) -> Option<f32> {
        let denominator = direction.dot(self.normal);
        if denominator > -1e-4 {
            return None;
        }
        let distance = (self.center - eye).dot(self.normal) / denominator;
        let offset = eye + direction * distance - self.center;
        let up = self.normal.cross(self.across);
        let inside = offset.dot(self.across).abs() < self.width * 0.5 - margin
            && offset.dot(up).abs() < self.height * 0.5 - margin;
        (distance > 0.0 && inside).then_some(distance)
    }

    /// Its two triangles, counter-clockwise from the front, UVs across it with V down.
    fn part(&self) -> (Vec<Vertex>, Vec<u32>) {
        let up = self.normal.cross(self.across);
        let corner = |s: f32, t: f32| Vertex {
            position: (self.center + self.across * (s * self.width * 0.5) + up * (t * self.height * 0.5))
                .to_array(),
            normal: self.normal.to_array(),
            outline_normal: self.normal.to_array(),
            uv: [(s + 1.0) * 0.5, (1.0 - t) * 0.5],
            color: VERTEX_COLOR_NEUTRAL,
            flags: VertexFlags::NONE,
        };
        (
            vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)],
            vec![0, 1, 2, 0, 2, 3],
        )
    }
}

/// A UV sphere of `radius` around the origin.
fn sphere(radius: f32) -> (Vec<Vertex>, Vec<u32>) {
    const RINGS: u32 = 48;
    const SEGMENTS: u32 = 64;
    let mut vertices = Vec::new();
    for ring in 0..=RINGS {
        let theta = std::f32::consts::PI * ring as f32 / RINGS as f32;
        for segment in 0..=SEGMENTS {
            let phi = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
            vertices.push(Vertex {
                position: (n * radius).to_array(),
                normal: n.to_array(),
                outline_normal: n.to_array(),
                uv: [segment as f32 / SEGMENTS as f32, ring as f32 / RINGS as f32],
                color: VERTEX_COLOR_NEUTRAL,
                flags: VertexFlags::NONE,
            });
        }
    }
    let stride = SEGMENTS + 1;
    let mut indices = Vec::new();
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            let a = ring * stride + segment;
            let (b, c, d) = (a + stride, a + 1, a + stride + 1);
            indices.extend([a, c, b, c, d, b]);
        }
    }
    (vertices, indices)
}

/// A mesh of `parts`, each its own submesh drawing its own material slot, with f32 positions.
fn mesh(parts: Vec<(Vec<Vertex>, Vec<u32>)>) -> Mesh {
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let placeholder = Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).expect("valid");
    let (mut vertices, mut indices, mut submeshes, mut slots) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (part, (part_vertices, part_indices)) in parts.into_iter().enumerate() {
        let first = vertices.len() as u32;
        submeshes.push(Submesh {
            first_index: indices.len() as u32,
            index_count: part_indices.len() as u32,
            material: part as u32,
        });
        indices.extend(part_indices.into_iter().map(|index| first + index));
        vertices.extend(part_vertices);
        slots.push(MaterialSlot::embedded(format!("part {part}"), placeholder.clone()));
    }
    Mesh::from_vertices(&vertices, indices, submeshes, slots, PositionFormat::Float32)
}

/// A renderer and everything a test frame needs.
struct Harness {
    gpu: GpuContext,
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    camera: CameraData,
    sun: DirectionalLight,
    sky: SkyGradient,
    ambient: AmbientLight,
    fog: Fog,
    /// The frame's fog volumes (M6 V2), as a stage's choice would offer them, and the lights lifting their darkness
    /// (M6 V3).
    volumes: Vec<FogVolume>,
    lifts: Vec<FogLift>,
    exposure: f32,
    characters: Vec<CharacterInstance>,
    added: Vec<MeshInstance>,
    next_id: u64,
}

/// The harness's target.
fn target_descriptor() -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    }
}

impl Harness {
    fn new(settings: RenderSettings) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        let target = gpu.device().create_texture(&target_descriptor());
        Self {
            gpu,
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target,
            camera: CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 1.0, 1.0, 0.05),
            // Toward the camera's back: no inscatter lobe unless a test turns it.
            sun: DirectionalLight { direction: Vec3::NEG_Z, color: Vec3::ONE, intensity: 0.0 },
            sky: SKY,
            // None: black surfaces stay black, their ambient reflection too.
            ambient: AmbientLight { sky: Vec3::ZERO, ground: Vec3::ZERO, intensity: 0.0 },
            fog: Fog::default(),
            volumes: Vec::new(),
            lifts: Vec::new(),
            exposure: 0.0,
            characters: Vec::new(),
            added: Vec::new(),
            next_id: 0,
        }
    }

    /// Without MSAA, so every interior pixel is shaded once at its center, as the model is.
    fn exact() -> Self {
        Self::new(RenderSettings { msaa: Msaa::Off, ..RenderSettings::default() })
    }

    /// Cooks `document` (which names no textures) and uploads it.
    fn material<D: MaterialDocument>(&mut self, document: &D) -> MaterialHandle {
        let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
        let bytes = Material::from_document(document, &swizzles).expect("valid").to_cooked().expect("cook");
        self.renderer.upload_material(Material::read(&bytes).expect("read"), |_| None).expect("upload")
    }

    /// Uploads `mesh`, its slots drawn with `materials`.
    fn mesh(&mut self, mesh: &Mesh, materials: &[MaterialHandle]) -> MeshHandle {
        let bytes = mesh.to_cooked().expect("cook");
        self.renderer.upload_mesh(Mesh::read(&bytes).expect("a valid mesh"), materials).expect("upload")
    }

    /// Adds an instance of `mesh` with the next frame.
    fn add(&mut self, mesh: MeshHandle, transform: Mat4) -> InstanceId {
        let id = InstanceId(self.next_id);
        self.next_id += 1;
        self.added.push(MeshInstance { id, mesh, transform });
        id
    }

    /// Lists instance `id` as a character, lit by the world's key light.
    fn character(&mut self, id: InstanceId) {
        self.characters.push(CharacterInstance {
            id,
            lighting: CharacterLighting::unstyled(self.sun),
            face: CharacterFace::default(),
            body: CharacterBody::default(),
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        });
    }

    /// The unit vector toward the key light, as the shaders take it.
    fn toward_key(&self) -> Vec3 {
        (-self.sun.direction).normalize()
    }

    /// Draws one frame and reads the target back. Fails on any validation error.
    fn render(&mut self) -> Frame {
        self.draw(&self.target.clone());
        Frame { pixels: self.read_back(), camera: self.camera }
    }

    /// Runs and completes a frame whose pixels are not inspected.
    fn complete(&mut self) {
        self.draw(&self.target.clone());
        self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("frame complete");
    }

    /// Draws one frame into `target`. Fails on any validation error.
    fn draw(&mut self, target: &wgpu::Texture) {
        let packet = self.packets.begin();
        packet.views.push(ViewData::new(self.camera));
        packet.sun = self.sun;
        packet.sky = self.sky;
        packet.ambient = self.ambient;
        packet.fog = self.fog;
        packet.fog_volumes.extend_from_slice(&self.volumes);
        packet.fog_lifts.extend_from_slice(&self.lifts);
        packet.post = passthrough();
        packet.post.exposure = self.exposure;
        packet.characters.extend_from_slice(&self.characters);
        packet.instances.changed.append(&mut self.added);
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.renderer.prepare(&self.gpu, self.packets.current());
        let view = target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    fn read_back(&self) -> Vec<[u8; 4]> {
        let padded = (SIDE * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(padded * SIDE),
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
                    rows_per_image: Some(SIDE),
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
                .flat_map(|row| row[..(SIDE * 4) as usize].as_chunks::<4>().0.iter().copied())
                .collect()
        };
        buffer.unmap();
        pixels
    }
}

/// The worst difference over `pixels` between the frame and `expected` (None skips a pixel),
/// where it was, and how many pixels were compared.
fn compare(frame: &Frame, mut expected: impl FnMut(u32, u32) -> Option<Vec3>) -> (f32, (u32, u32), usize) {
    let mut worst = (0.0f32, (0, 0));
    let mut compared = 0;
    for y in 0..SIDE {
        for x in 0..SIDE {
            let Some(expected) = expected(x, y) else { continue };
            compared += 1;
            let error = (frame.linear(x, y) - expected).abs().max_element();
            if error > worst.0 {
                worst = (error, (x, y));
            }
        }
    }
    (worst.0, worst.1, compared)
}

/// A glowing floor under the camera and a glowing wall far off, under the sky.
const FLOOR: Rect = Rect {
    center: Vec3::new(0.0, 0.0, -60.0),
    normal: Vec3::Y,
    across: Vec3::X,
    width: 160.0,
    height: 120.0,
};
const WALL: Rect = Rect {
    center: Vec3::new(30.0, 8.0, -110.0),
    normal: Vec3::Z,
    across: Vec3::X,
    width: 60.0,
    height: 16.0,
};

#[test]
#[ignore = "needs a GPU"]
fn the_world_and_the_sky_take_the_model_s_fog() {
    world_and_sky_against_the_model(thick_fog());
}

/// The same with the height layer's base 2 m over the floor (M6 H6b): the eye, 3 m up, stands over it, and every ray
/// down to the floor falls through it into the base's density, held below it.
#[test]
#[ignore = "needs a GPU"]
fn rays_falling_through_the_height_fog_s_base_take_the_model_s_fog() {
    let fog = thick_fog();
    world_and_sky_against_the_model(Fog { height: HeightFog { base: 2.0, ..fog.height }, ..fog });
}

/// And with the base 5 m up, over the eye (M6 H6b): the eye in the base's density, the floor under it all, and the
/// rays to the sky rising out through the base.
#[test]
#[ignore = "needs a GPU"]
fn an_eye_under_the_height_fog_s_base_takes_the_model_s_fog() {
    let fog = thick_fog();
    world_and_sky_against_the_model(Fog { height: HeightFog { base: 5.0, ..fog.height }, ..fog });
}

/// The floor, the wall and the sky, from 3 m up, against `Fog::ray` under `fog`.
fn world_and_sky_against_the_model(fog: Fog) {
    let mut harness = Harness::exact();
    let (floor_glow, wall_glow) = (Vec3::new(0.1, 0.25, 0.05), Vec3::new(0.3, 0.15, 0.1));
    let floor = harness.material(&glowing(floor_glow));
    let wall = harness.material(&glowing(wall_glow));
    let scene = harness.mesh(&mesh(vec![FLOOR.part(), WALL.part()]), &[floor, wall]);
    harness.add(scene, Mat4::IDENTITY);
    // Inside the height layer, 3 m up, looking a little down across the floor to the wall, the
    // horizon and the sky above it; the key light ahead and low, so its lobe is in view.
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 2.0, -20.0), Vec3::Y, 1.2, 1.0, 0.05);
    harness.sun.direction = -Vec3::new(0.2, 0.15, -1.0).normalize();
    harness.fog = fog;
    let frame = harness.render();
    let (fog, toward_key) = (harness.fog, harness.toward_key());
    let (mut floors, mut walls, mut skies) = (0, 0, 0);
    let ray = frame.rays();
    let (worst, at, compared) = compare(&frame, |x, y| {
        let (eye, dir) = ray(x, y);
        // Clear of the edges by a pixel's footprint, where a pixel center may fall either side.
        let margin = 0.6;
        let floor = FLOOR.hit(eye, dir, margin).map(|distance| (distance, floor_glow));
        let wall = WALL.hit(eye, dir, margin).map(|distance| (distance, wall_glow));
        let near_an_edge = |rect: &Rect| rect.hit(eye, dir, -margin).is_some();
        let nearest = match (wall, floor) {
            (Some(wall), Some(floor)) => Some(if wall.0 < floor.0 { wall } else { floor }),
            (wall, floor) => wall.or(floor),
        };
        match nearest {
            Some((distance, glow)) => {
                if glow == floor_glow {
                    floors += 1
                } else {
                    walls += 1
                }
                Some(fog.ray(eye, dir, distance, 1.0, SKY.horizon, toward_key).apply(glow))
            }
            None if near_an_edge(&FLOOR) || near_an_edge(&WALL) => None,
            None => {
                skies += 1;
                Some(
                    fog.ray(eye, dir, SKY_DISTANCE, 1.0, SKY.horizon, toward_key).apply(sky_color(&SKY, dir)),
                )
            }
        }
    });
    assert!(floors > 2000 && walls > 100 && skies > 2000, "{floors} floor, {walls} wall, {skies} sky pixels");
    assert!(worst < TOLERANCE, "{worst} off the model at {at:?} ({compared} pixels)");
}

#[test]
#[ignore = "needs a GPU"]
fn distant_geometry_meets_the_sky_without_a_seam() {
    // The floor's far edge, 1 km out, against the sky just above the horizon: the fog over both
    // has saturated, so the two sides of the edge agree.
    let mut harness = Harness::exact();
    let floor = harness.material(&glowing(Vec3::new(0.05, 0.3, 0.05)));
    let far_floor = Rect { center: Vec3::new(0.0, 0.0, -500.0), width: 400.0, height: 1000.0, ..FLOOR };
    let scene = harness.mesh(&mesh(vec![far_floor.part()]), &[floor]);
    harness.add(scene, Mat4::IDENTITY);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, -10.0), Vec3::Y, 0.6, 1.0, 0.05);
    harness.fog = thick_fog();
    let frame = harness.render();
    let edge = frame.pixel_of(Vec3::new(0.0, 0.0, -1000.0));
    let (below, above) = (frame.linear(edge.0, edge.1 + 2), frame.linear(edge.0, edge.1.saturating_sub(2)));
    assert!((below - above).abs().max_element() < 0.02, "a seam: {below} below the edge, {above} above");
    // Without fog the edge shows.
    harness.fog = Fog::default();
    let clear = harness.render();
    let (below, above) = (clear.linear(edge.0, edge.1 + 2), clear.linear(edge.0, edge.1.saturating_sub(2)));
    assert!((below - above).abs().max_element() > 0.1, "{below} against {above}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_frame_without_density_draws_exactly_as_without_fog() {
    let mut harness = Harness::exact();
    let floor = harness.material(&glowing(Vec3::new(0.1, 0.25, 0.05)));
    let character = harness.material(&flat_character(Vec3::new(0.8, 0.5, 0.4)));
    let haze = harness
        .material(&FogCardMaterial { camera_fade: [1.0, 4.0], ..card(Vec3::ONE, 0.5, CardFacing::World) });
    let card = Rect {
        center: Vec3::new(-2.0, 1.0, -12.0),
        normal: Vec3::Z,
        across: Vec3::X,
        width: 4.0,
        height: 3.0,
    };
    let scene = harness.mesh(&mesh(vec![FLOOR.part(), card.part()]), &[floor, haze]);
    harness.add(scene, Mat4::IDENTITY);
    let figure = harness.mesh(&mesh(vec![sphere(1.0)]), &[character]);
    let id = harness.add(figure, Mat4::from_translation(Vec3::new(2.0, 1.0, -8.0)));
    harness.character(id);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 1.0, -10.0), Vec3::Y, 1.0, 1.0, 0.05);
    let without = harness.render();
    // Colors, inscatter and the characters' share, but no density: nothing to draw.
    harness.fog = Fog {
        near: FogLayer { density: 0.0, ..thick_fog().near },
        far: FogLayer { density: 0.0, ..thick_fog().far },
        height: HeightFog { density: 0.0, ..thick_fog().height },
        ..thick_fog()
    };
    let none = harness.render();
    assert!(without.pixels == none.pixels, "every pixel as without fog");
    harness.fog = thick_fog();
    let fogged = harness.render();
    assert!(without.pixels != fogged.pixels, "and fog does draw");
}

#[test]
#[ignore = "needs a GPU"]
fn characters_take_their_share_of_the_fog() {
    // Two spheres in the anime character material at the same distance: the left one listed as
    // a character, the right one not (a prop, which fogs as the world). Each pixel's fogged color
    // is its clear color under the model's fog, with the characters' share for the left.
    let mut harness = Harness::exact();
    // Both lit alike, from behind the camera (the inscatter lobe out of view).
    harness.sun = DirectionalLight {
        direction: Vec3::new(-0.3, -0.5, -0.8).normalize(),
        color: Vec3::ONE,
        intensity: 1.0,
    };
    let material = harness.material(&flat_character(Vec3::new(0.8, 0.5, 0.4)));
    let figure = harness.mesh(&mesh(vec![sphere(1.0)]), &[material]);
    let (left, right) = (Vec3::new(-1.3, 2.0, -24.0), Vec3::new(1.3, 2.0, -24.0));
    let character = harness.add(figure, Mat4::from_translation(left));
    harness.add(figure, Mat4::from_translation(right));
    harness.character(character);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, -24.0), Vec3::Y, 0.2, 1.0, 0.05);
    let clear = harness.render();
    harness.fog = thick_fog();
    let fogged = harness.render();
    let (fog, toward_key) = (harness.fog, harness.toward_key());
    let ray = fogged.rays();
    for (center, share) in [(left, fog.characters), (right, 1.0)] {
        let (worst, at, compared) = compare(&fogged, |x, y| {
            let (eye, dir) = ray(x, y);
            let to_center = center - eye;
            let along = to_center.dot(dir);
            let miss = (to_center - dir * along).length();
            // Well inside the silhouette, where every pixel is the sphere.
            (miss < 0.8).then(|| {
                let distance = along - (1.0 - miss * miss).sqrt();
                fog.ray(eye, dir, distance, share, SKY.horizon, toward_key).apply(clear.linear(x, y))
            })
        });
        assert!(compared > 100, "{compared} pixels");
        assert!(worst < TOLERANCE, "share {share}: {worst} off at {at:?}");
    }
    // The character reads: less of the fog than the prop beside it.
    let pixel = |frame: &Frame, at: Vec3| {
        let (x, y) = frame.pixel_of(at);
        frame.linear(x, y)
    };
    let fogged_by = |at: Vec3| (pixel(&fogged, at) - pixel(&clear, at)).abs().max_element();
    assert!(fogged_by(left + Vec3::Z) < 0.5 * fogged_by(right + Vec3::Z));
}

#[test]
#[ignore = "needs a GPU"]
fn fog_cards_fade_toward_the_lens_and_face_as_they_are_made_to() {
    // Black ground and a black wall behind, a sky whose horizon lights the cards (no fog, so
    // their light is the horizon's).
    let mut harness = Harness::exact();
    let horizon = Vec3::splat(0.5);
    harness.sky = SkyGradient { zenith: horizon, horizon, ground: horizon };
    let black = harness.material(&glowing(Vec3::ZERO));
    let ground = Rect { center: Vec3::new(0.0, -1.5, -20.0), ..FLOOR };
    let wall = Rect {
        center: Vec3::new(0.0, 0.0, -30.0),
        normal: Vec3::Z,
        across: Vec3::X,
        width: 100.0,
        height: 60.0,
    };
    let world = harness.mesh(&mesh(vec![ground.part(), wall.part()]), &[black, black]);
    harness.add(world, Mat4::IDENTITY);
    // A sheet lying across the ground, fading in from 2 m to 12 m.
    let fading = harness
        .material(&FogCardMaterial { camera_fade: [2.0, 12.0], ..card(Vec3::ONE, 0.8, CardFacing::World) });
    let sheet = Rect {
        center: Vec3::new(0.0, -1.0, -11.0),
        normal: Vec3::Y,
        across: Vec3::X,
        width: 4.0,
        height: 20.0,
    };
    let sheet_mesh = harness.mesh(&mesh(vec![sheet.part()]), &[fading]);
    harness.add(sheet_mesh, Mat4::IDENTITY);
    // Unit cards turned away from the camera, scaled to 2 m: one turned to face it whole, one
    // turned about the up axis alone, and one as placed.
    let unit = mesh(vec![
        Rect { center: Vec3::ZERO, normal: Vec3::Z, across: Vec3::X, width: 1.0, height: 1.0 }.part(),
    ]);
    let facings = [
        (CardFacing::Camera, Vec3::new(-4.0, 2.0, -12.0)),
        (CardFacing::Upright, Vec3::new(0.0, 2.5, -12.0)),
        (CardFacing::World, Vec3::new(4.0, 2.0, -12.0)),
    ];
    let turn = Quat::from_rotation_y(1.0) * Quat::from_rotation_x(0.5);
    for (facing, at) in facings {
        let material = harness.material(&card(Vec3::ONE, 1.0, facing));
        let handle = harness.mesh(&unit, &[material]);
        harness.add(handle, Mat4::from_scale_rotation_translation(Vec3::new(2.0, 2.0, 1.0), turn, at));
    }
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.0, -12.0), Vec3::Y, 1.1, 1.0, 0.05);
    let frame = harness.render();

    // The sheet: its opacity × the camera fade at each pixel's distance, over black.
    let ray = frame.rays();
    let (worst, at, compared) = compare(&frame, |x, y| {
        let (eye, dir) = ray(x, y);
        let distance = sheet.hit(eye, dir, 0.1)?;
        Some(horizon * 0.8 * smoothstep(2.0, 12.0, distance))
    });
    assert!(compared > 500, "{compared} pixels");
    assert!(worst < TOLERANCE, "the sheet's fade: {worst} off at {at:?}");

    // Each turned card's coverage against the plane it should face in.
    let view = frame.camera.view;
    let camera_right = Vec3::new(view.x_axis.x, view.y_axis.x, view.z_axis.x);
    let camera_up = Vec3::new(view.x_axis.y, view.y_axis.y, view.z_axis.y);
    let level_right = Vec3::new(camera_right.x, 0.0, camera_right.z).normalize();
    let planes = [
        (camera_right, camera_up, facings[0].1),
        (level_right, Vec3::Y, facings[1].1),
        (turn * Vec3::X, turn * Vec3::Y, facings[2].1),
    ];
    for ((right, up, center), (facing, _)) in planes.into_iter().zip(facings) {
        let normal = right.cross(up).normalize();
        let normal = if normal.dot(frame.camera.position - center) > 0.0 { normal } else { -normal };
        let across = if normal.cross(right).dot(up) > 0.0 { right } else { -right };
        let expected = Rect { center, normal, across, width: 2.0, height: 2.0 };
        let mut mismatched = 0;
        let mut covered = 0;
        for y in 0..SIDE {
            for x in 0..SIDE {
                let (eye, dir) = ray(x, y);
                let inside = expected.hit(eye, dir, 0.08).is_some();
                let outside = expected.hit(eye, dir, -0.08).is_none();
                let drawn = frame.linear(x, y).max_element() > 0.25;
                covered += usize::from(inside);
                // Around the card alone: the sheet and the other cards draw elsewhere.
                let (cx, cy) = frame.pixel_of(center);
                let near = (cx as i32 - x as i32).abs() < 16 && (cy as i32 - y as i32).abs() < 16;
                if (inside && !drawn) || (outside && drawn && near) {
                    mismatched += 1;
                }
            }
        }
        assert!(covered > 40, "{facing:?}: {covered} pixels");
        assert!(mismatched == 0, "{facing:?}: {mismatched} pixels off its plane");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn fog_cards_soften_where_they_meet_geometry_under_temporal_aa() {
    let horizon = Vec3::splat(0.5);
    // Two cards parallel to a black wall 10 m off: one 0.5 m in front of it, one 3 m in front,
    // fading over 2 m where they meet geometry.
    let draw = |temporal: bool| {
        let mut harness =
            Harness::new(RenderSettings { msaa: Msaa::Off, temporal, ..RenderSettings::default() });
        harness.sky = SkyGradient { zenith: horizon, horizon, ground: horizon };
        let black = harness.material(&glowing(Vec3::ZERO));
        let wall = Rect {
            center: Vec3::new(0.0, 0.0, -10.0),
            normal: Vec3::Z,
            across: Vec3::X,
            width: 40.0,
            height: 40.0,
        };
        let soft =
            harness.material(&FogCardMaterial { depth_fade: 2.0, ..card(Vec3::ONE, 1.0, CardFacing::World) });
        let close = Rect {
            center: Vec3::new(-1.5, 0.0, -9.5),
            normal: Vec3::Z,
            across: Vec3::X,
            width: 2.0,
            height: 3.0,
        };
        let clear = Rect { center: Vec3::new(1.5, 0.0, -7.0), ..close };
        let world = harness.mesh(&mesh(vec![wall.part(), close.part(), clear.part()]), &[black, soft, soft]);
        harness.add(world, Mat4::IDENTITY);
        harness.camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 0.8, 1.0, 0.05);
        for _ in 0..24 {
            harness.complete();
        }
        let frame = harness.render();
        let at = |point: Vec3| {
            let (x, y) = frame.pixel_of(point);
            frame.linear(x, y)
        };
        (at(Vec3::new(-1.5, 0.0, -9.5)), at(Vec3::new(1.5, 0.0, -7.0)))
    };
    // The desktop tiers' temporal AA runs the scene prepass, whose depth the cards fade against:
    // a quarter of the near card is left, all of the far one.
    let (close, clear) = draw(true);
    assert!((close - horizon * 0.25).abs().max_element() < 0.03, "{close}");
    assert!((clear - horizon).abs().max_element() < 0.03, "{clear}");
    // Without it (phones' MSAA), no depth: whole cards, the map's soft edges carrying them.
    let (close, clear) = draw(false);
    assert!((close - horizon).abs().max_element() < TOLERANCE, "{close}");
    assert!((clear - horizon).abs().max_element() < TOLERANCE, "{clear}");
}

/// Review RC-3: the transient pool promises that a size left behind doesn't stay resident past its
/// eviction, which only holds if nothing else keeps those textures. Every bind group cache here
/// keeps views, and a view keeps its texture: post's and temporal AA's, and the cards' depth
/// groups, which is why this scene has a card.
#[test]
#[ignore = "needs a GPU"]
fn a_size_left_behind_stays_resident_no_longer_than_the_pool_keeps_it() {
    let mut harness =
        Harness::new(RenderSettings { msaa: Msaa::Off, temporal: true, ..RenderSettings::default() });
    let black = harness.material(&glowing(Vec3::ZERO));
    let wall = Rect {
        center: Vec3::new(0.0, 0.0, -10.0),
        normal: Vec3::Z,
        across: Vec3::X,
        width: 40.0,
        height: 40.0,
    };
    // Fading where it meets the wall, so the family binds the prepass's depth.
    let soft =
        harness.material(&FogCardMaterial { depth_fade: 2.0, ..card(Vec3::ONE, 1.0, CardFacing::World) });
    let close = Rect { center: Vec3::new(0.0, 0.0, -9.5), width: 2.0, height: 3.0, ..wall };
    let world = harness.mesh(&mesh(vec![wall.part(), close.part()]), &[black, soft]);
    harness.add(world, Mat4::IDENTITY);
    harness.camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 0.8, 1.0, 0.05);

    let small = harness.target.clone();
    let large = harness.gpu.device().create_texture(&wgpu::TextureDescriptor {
        size: wgpu::Extent3d { width: SIDE * 4, height: SIDE * 4, depth_or_array_layers: 1 },
        ..target_descriptor()
    });
    let held = |harness: &Harness| {
        let report = harness.gpu.instance().raw().generate_report().expect("a wgpu-core backend");
        (report.hub.textures.num_kept_from_user, report.hub.texture_views.num_kept_from_user)
    };
    // Each time for longer than the pool keeps a texture nothing used.
    let past_eviction = sapphire_rhi::EVICT_AFTER_FRAMES + 8;
    for _ in 0..past_eviction {
        harness.draw(&small);
    }
    let settled = held(&harness);
    for _ in 0..8 {
        harness.draw(&large);
    }
    assert!(held(&harness) > settled, "the larger size's own textures: {:?}", held(&harness));
    // The size holding is what lets this bite: a third size would replace the entries kept.
    for _ in 0..past_eviction {
        harness.draw(&small);
    }
    assert_eq!(held(&harness), settled, "textures and views held, against the first time at this size");
}

#[test]
#[ignore = "needs a GPU"]
fn fog_cards_draw_back_to_front() {
    // Two half-opaque cards overlapping, added nearest first: blended back to front, the near
    // one's color covers half of the far one's.
    let mut harness = Harness::exact();
    let horizon = Vec3::splat(0.8);
    harness.sky = SkyGradient { zenith: horizon, horizon, ground: horizon };
    let black = harness.material(&glowing(Vec3::ZERO));
    let wall = Rect {
        center: Vec3::new(0.0, 0.0, -30.0),
        normal: Vec3::Z,
        across: Vec3::X,
        width: 60.0,
        height: 60.0,
    };
    let world = harness.mesh(&mesh(vec![wall.part()]), &[black]);
    harness.add(world, Mat4::IDENTITY);
    let unit = mesh(vec![
        Rect { center: Vec3::ZERO, normal: Vec3::Z, across: Vec3::X, width: 4.0, height: 4.0 }.part(),
    ]);
    let (red, green) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    for (tint, z) in [(green, -10.0), (red, -20.0)] {
        let material = harness.material(&card(tint, 0.5, CardFacing::World));
        let handle = harness.mesh(&unit, &[material]);
        harness.add(handle, Mat4::from_translation(Vec3::new(0.0, 0.0, z)));
    }
    harness.camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 0.4, 1.0, 0.05);
    for _ in 0..2 {
        let frame = harness.render();
        let (x, y) = frame.pixel_of(Vec3::new(0.0, 0.0, -10.0));
        let expected = green * horizon * 0.5 + red * horizon * 0.5 * 0.5;
        let drawn = frame.linear(x, y);
        assert!((drawn - expected).abs().max_element() < TOLERANCE, "{drawn} against {expected}");
    }
}

/// A card in [`two_cards`]: its tint, where its instance stands, its turn about the up axis, its
/// size, and where its mesh's middle lies from that origin, in a square of side 1.
#[derive(Clone, Copy)]
struct PlacedCard {
    tint: Vec3,
    at: Vec3,
    yaw: f32,
    size: Vec3,
    middle: Vec3,
}

/// The horizon's light in [`two_cards`].
const CARD_LIGHT: Vec3 = Vec3::splat(0.8);

/// What half-opaque `cards`, in their draw list's order, show where the ray through `probe` crosses
/// them: facing as `facing`, over a black wall, seen from the origin along `forward`.
fn two_cards(facing: CardFacing, forward: Vec3, cards: [PlacedCard; 2], probe: Vec3) -> Vec3 {
    let mut harness = Harness::exact();
    harness.sky = SkyGradient { zenith: CARD_LIGHT, horizon: CARD_LIGHT, ground: CARD_LIGHT };
    let black = harness.material(&glowing(Vec3::ZERO));
    let wall = Rect {
        center: Vec3::new(0.0, 0.0, -60.0),
        normal: Vec3::Z,
        across: Vec3::X,
        width: 300.0,
        height: 300.0,
    };
    let world = harness.mesh(&mesh(vec![wall.part()]), &[black]);
    harness.add(world, Mat4::IDENTITY);
    for placed in cards {
        let square =
            Rect { center: placed.middle, normal: Vec3::Z, across: Vec3::X, width: 1.0, height: 1.0 };
        let material = harness.material(&card(placed.tint, 0.5, facing));
        let handle = harness.mesh(&mesh(vec![square.part()]), &[material]);
        let turn = Quat::from_rotation_y(placed.yaw);
        harness.add(handle, Mat4::from_scale_rotation_translation(placed.size, turn, placed.at));
    }
    harness.camera = CameraData::look_at(Vec3::ZERO, forward, Vec3::Y, 1.0, 1.0, 0.05);
    let frame = harness.render();
    let (x, y) = frame.pixel_of(probe);
    frame.linear(x, y)
}

/// What half-opaque `over` shows over half-opaque `under`, over black, in [`two_cards`].
fn card_over(over: Vec3, under: Vec3) -> Vec3 {
    over * CARD_LIGHT * 0.5 + under * CARD_LIGHT * 0.25
}

/// A card turned whole lies in a plane its depth along the view says all about, and upright ones in
/// planes parallel to each other whatever the pitch, so a near card stands in front of a far one
/// whichever is farther from the eye and whichever the draw list holds first (review REN-001).
/// World-placed sheets stay on their distance from the eye.
#[test]
#[ignore = "needs a GPU"]
fn cards_draw_by_the_planes_they_lie_in() {
    let (red, green) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    let check = |what, facing, forward, near: PlacedCard, far: PlacedCard, probe| {
        for cards in [[near, far], [far, near]] {
            let drawn = two_cards(facing, forward, cards, probe);
            let expected = card_over(near.tint, far.tint);
            assert!(
                (drawn - expected).abs().max_element() < TOLERANCE,
                "{what}, {} first: {drawn} against {expected}",
                if cards[0].at == near.at { "near" } else { "far" },
            );
        }
    };
    let placed = |tint, at, size| PlacedCard { tint, at, yaw: 0.0, size, middle: Vec3::ZERO };

    // Off to the side, the near card's middle is farther from the eye than the far one's.
    let wide = Vec3::new(8.0, 8.0, 1.0);
    let near = placed(red, Vec3::new(3.0, 0.0, -6.0), wide);
    let far = placed(green, Vec3::new(0.0, 0.0, -6.5), wide);
    assert!(near.at.length() > far.at.length(), "as the test means");
    let probe = Vec3::new(1.0, 0.0, -6.5);
    for (what, facing) in [("turned to the camera", CardFacing::Camera), ("upright", CardFacing::Upright)] {
        check(what, facing, Vec3::NEG_Z, near, far, probe);
    }

    // Looking down, depth along the view counts a card's height too. The near upright card stands
    // low and the far one high, deeper along the view than it, but their planes stand as they do
    // on the ground, however the camera has turned.
    let pitched = Vec3::new(0.0, -0.6_f32.sin(), -0.6_f32.cos());
    for yaw in [0.0, 0.7] {
        let turn = Quat::from_rotation_y(yaw);
        let tall = Vec3::new(6.0, 10.0, 1.0);
        let near = placed(red, turn * Vec3::new(0.0, -3.0, -6.0), tall);
        let far = placed(green, turn * Vec3::new(0.0, 0.0, -7.0), tall);
        let forward = turn * pitched;
        check("upright, looking down", CardFacing::Upright, forward, near, far, forward * 8.0);
    }

    // A card turned to the camera lies in the plane through its instance's origin wherever its
    // mesh lies from there. The far card here rises from its foot, which brings its mesh's middle
    // nearer along a view looking down than the near card's plane.
    let near = placed(red, pitched * 6.0, wide);
    let far = PlacedCard {
        tint: green,
        at: pitched * 6.5,
        yaw: 0.0,
        size: Vec3::new(8.0, 14.0, 1.0),
        middle: Vec3::new(0.0, 0.4, 0.0),
    };
    check("turned to the camera, rising", CardFacing::Camera, pitched, near, far, pitched * 8.0);

    // World-placed sheets facing the eye, as the look-dev valley's rings of mist do: the far one
    // lies off to the side, where its depth along the view is the less of the two, and the near
    // one still stands in front where they meet, as it does however the camera turns.
    let bearing = |angle: f32, reach: f32| Vec3::new(angle.sin(), 0.0, -angle.cos()) * reach;
    let far_side = 55.0_f32.to_radians();
    let near = placed(red, bearing(0.0, 6.0), Vec3::new(12.0, 8.0, 1.0));
    let far =
        PlacedCard { yaw: -far_side, ..placed(green, bearing(far_side, 9.0), Vec3::new(18.0, 8.0, 1.0)) };
    let view = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 1.0, 1.0, 0.05);
    let depth = |at: Vec3| -view.view.transform_point3(at).z;
    assert!(depth(far.at) < depth(near.at), "as the test means");
    let probe = bearing(20.0_f32.to_radians(), 8.0);
    check("as placed, facing the eye", CardFacing::World, Vec3::NEG_Z, near, far, probe);
}

/// Cards at one depth keep the draw list's order, the later over the earlier.
#[test]
#[ignore = "needs a GPU"]
fn cards_at_one_depth_keep_the_draw_lists_order() {
    let placed = |tint, x| PlacedCard {
        tint,
        at: Vec3::new(x, 0.0, -6.0),
        yaw: 0.0,
        size: Vec3::new(8.0, 8.0, 1.0),
        middle: Vec3::ZERO,
    };
    let red = placed(Vec3::new(1.0, 0.0, 0.0), -0.5);
    let green = placed(Vec3::new(0.0, 1.0, 0.0), 0.5);
    for [under, over] in [[red, green], [green, red]] {
        let probe = Vec3::new(0.0, 0.0, -6.0);
        let drawn = two_cards(CardFacing::Camera, Vec3::NEG_Z, [under, over], probe);
        let expected = card_over(over.tint, under.tint);
        assert!((drawn - expected).abs().max_element() < TOLERANCE, "{drawn} against {expected}");
    }
}

/// Subnormal authored tint can produce normal half-float light beside a finite HDR sun.
/// A mixed block must keep its tiny, ordinary and zero channels independently.
#[test]
#[ignore = "needs a GPU"]
fn subnormal_card_tint_stays_visible_with_normal_half_float_scene_color() {
    let tiny = f32::from_bits(256);
    for (sun, tint) in [
        (Vec3::splat(f32::MAX), Vec3::splat(tiny)),
        (Vec3::new(f32::MAX, 0.5, f32::MAX), Vec3::new(tiny, 0.25, 0.0)),
    ] {
        let mut harness = Harness::exact();
        harness.sky = SkyGradient { zenith: Vec3::ZERO, horizon: Vec3::ZERO, ground: Vec3::ZERO };
        harness.sun.direction = Vec3::Z;
        harness.fog.sun_inscatter = sun;
        // MAX*tiny is about2^-13, normal in the HDR attachment. Supported EV8 exposes it.
        harness.exposure = 8.0;
        let material =
            harness.material(&FogCardMaterial { sun_scatter: 1.0, ..card(tint, 1.0, CardFacing::World) });
        let rect = Rect {
            center: Vec3::new(0.0, 0.0, -5.0),
            normal: Vec3::Z,
            across: Vec3::X,
            width: 4.0,
            height: 4.0,
        };
        let sheet = harness.mesh(&mesh(vec![rect.part()]), &[material]);
        harness.add(sheet, Mat4::IDENTITY);
        let frame = harness.render();
        let (x, y) = (SIDE / 2, SIDE / 2);
        let (_, direction) = frame.rays()(x, y);
        let lobe = f64::from(direction.dot(Vec3::NEG_Z).clamp(0.0, 1.0)).powi(8);
        let red = f64::from(tint.x) * f64::from(sun.x) * lobe * 256.0;
        assert!((0.03..0.032).contains(&red), "independent exposed product {red}");
        let expected = Vec3::from_array(std::array::from_fn(|i| {
            (f64::from(tint[i]) * f64::from(sun[i]) * lobe * 256.0).clamp(0.0, 1.0) as f32
        }));
        let actual = frame.linear(x, y);
        assert!(
            actual.is_finite() && actual.x > 0.02 && (actual - expected).abs().max_element() < 0.001,
            "tint {tint}: {actual}, expected {expected}"
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn unsupported_volume_and_card_light_degrade_at_their_owners() {
    let mut harness = Harness::exact();
    let horizon = Vec3::splat(0.2);
    harness.sky = SkyGradient { zenith: horizon, horizon, ground: horizon };
    let clear = harness.render();
    harness.fog = Fog {
        near: FogLayer { color: Vec3::ONE, density: f32::MAX, start: 0.0 },
        characters: f32::from_bits(1),
        ..Fog::default()
    };
    assert_eq!(harness.render().pixels, clear.pixels);
    assert!(harness.renderer.stats().fog.unsupported_profile);
    assert_eq!(harness.renderer.stats().fog.layers, 0);

    let sheet =
        Rect { center: Vec3::new(0.0, 0.0, -5.0), normal: Vec3::Z, across: Vec3::X, width: 4.0, height: 4.0 };
    let unsafe_card = harness.material(&card(Vec3::splat(f32::MAX), 1.0, CardFacing::World));
    let mesh = harness.mesh(&mesh(vec![sheet.part()]), &[unsafe_card]);
    harness.add(mesh, Mat4::IDENTITY);
    harness.fog = Fog::default();
    assert_eq!(harness.render().pixels, clear.pixels);
    let fog = harness.renderer.stats().fog;
    assert!(!fog.unsupported_profile);
    assert_eq!((fog.cards, fog.unsupported_cards), (0, 1));

    harness.fog.near = FogLayer { color: Vec3::splat(0.6), density: 0.2, start: 0.0 };
    assert!(harness.render().pixels != clear.pixels);
    assert_eq!(harness.renderer.stats().fog.layers, 1);
}

/// The fog volumes' test scene (M6 V2): an ellipsoid the eye stands in, a box the floor cuts through with a soft
/// edge most of its half-height deep, a sphere off to the side no ray reaches, and a sphere behind the wall, which no ray
/// reaching the wall goes into.
fn volumes() -> [FogVolume; 4] {
    [
        FogVolume {
            center: Vec3::new(1.0, 3.5, -6.0),
            shape: FogVolumeShape::Ellipsoid { radii: Vec3::new(5.0, 3.0, 9.0) },
            yaw: 30f32.to_radians(),
            density: 0.06,
            color: Some(Vec3::new(0.8, 0.35, 0.3)),
            falloff: 0.2,
            edge: 1.5,
            darkness: 0.0,
        },
        FogVolume {
            center: Vec3::new(8.0, 1.5, -45.0),
            shape: FogVolumeShape::Box { half_extents: Vec3::new(9.0, 3.5, 14.0) },
            yaw: -20f32.to_radians(),
            density: 0.08,
            color: Some(Vec3::new(0.2, 0.55, 0.9)),
            falloff: 0.0,
            edge: 3.0,
            darkness: 0.0,
        },
        FogVolume {
            center: Vec3::new(-300.0, 4.0, 60.0),
            shape: FogVolumeShape::Ellipsoid { radii: Vec3::splat(20.0) },
            density: 0.5,
            color: Some(Vec3::ONE),
            ..FogVolume::default()
        },
        FogVolume {
            center: Vec3::new(30.0, 8.0, -140.0),
            shape: FogVolumeShape::Ellipsoid { radii: Vec3::splat(12.0) },
            density: 0.5,
            ..FogVolume::default()
        },
    ]
}

/// The world and the sky through fog volumes, each pixel against `Fog::ray_through` along its ray: from inside a
/// volume, through one the floor cuts (the surface inside it), at its soft edge, past one no ray reaches and in
/// front of one behind the wall. The frame's counts say what it drew.
#[test]
#[ignore = "needs a GPU"]
fn fog_volumes_take_the_model_s_depth_inside_outside_straddling_and_at_the_edge() {
    volumes_against_the_model(FogVolumeSettings::default(), false);
}

/// The same frame with the eye's volume and the cut box dark (M6 V3), lifted by two lights, one beside the eye and
/// one inside the box: every pixel against `Fog::ray_through` with the same lifts, so the shader's darkness, its
/// lifts' integrals along each path and the sun's dimming are the mirror's. Then on Mobile-Low's, two lifts
/// drawn of the three offered.
#[test]
#[ignore = "needs a GPU"]
fn dark_fog_volumes_take_the_model_s_darkness_and_lifts() {
    volumes_against_the_model(FogVolumeSettings::default(), true);
    volumes_against_the_model(
        FogVolumeSettings { volumes: 4, falloff: false, lifts: 2, ..FogVolumeSettings::default() },
        true,
    );
}

/// `fog_volumes_take_the_model_s_depth_inside_outside_straddling_and_at_the_edge` on Mobile-Low's volumes: four,
/// none thinning with height, which the model reads as volumes with no falloff, since that is what the frame hands
/// the shader.
#[test]
#[ignore = "needs a GPU"]
fn mobile_low_s_fog_volumes_take_the_model_s_depth_without_falloff() {
    volumes_against_the_model(
        FogVolumeSettings { volumes: 4, falloff: false, lifts: 2, ..FogVolumeSettings::default() },
        false,
    );
}

/// The lights lifting the dark test scene (M6 V3): one beside the eye, one deep in the box, and one far off that a
/// tier of two leaves out.
fn lifts() -> [FogLift; 3] {
    [
        FogLift { position: Vec3::new(2.0, 2.5, -8.0), radius: 5.0 },
        FogLift { position: Vec3::new(6.0, 1.0, -42.0), radius: 8.0 },
        FogLift { position: Vec3::new(-6.0, 2.0, -30.0), radius: 6.0 },
    ]
}

fn volumes_against_the_model(fog_volumes: FogVolumeSettings, dark: bool) {
    let mut harness =
        Harness::new(RenderSettings { msaa: Msaa::Off, fog_volumes, ..RenderSettings::default() });
    let (floor_glow, wall_glow) = (Vec3::new(0.1, 0.25, 0.05), Vec3::new(0.3, 0.15, 0.1));
    let floor = harness.material(&glowing(floor_glow));
    let wall = harness.material(&glowing(wall_glow));
    let scene = harness.mesh(&mesh(vec![FLOOR.part(), WALL.part()]), &[floor, wall]);
    harness.add(scene, Mat4::IDENTITY);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 2.0, -20.0), Vec3::Y, 1.2, 1.0, 0.05);
    harness.sun.direction = -Vec3::new(0.2, 0.15, -1.0).normalize();
    // Thin layers, so the volumes show through them.
    harness.fog = Fog {
        near: FogLayer { color: Vec3::new(0.6, 0.5, 0.4), density: 0.002, start: 3.0 },
        far: FogLayer { color: Vec3::new(0.9, 0.95, 1.0), density: 0.001, start: 20.0 },
        height: HeightFog { color: Vec3::new(0.4, 0.5, 0.6), density: 0.01, falloff: 0.25, base: 0.0 },
        sun_inscatter: Vec3::new(0.15, 0.1, 0.05),
        characters: 0.25,
    };
    let without = harness.render();
    let mut volumes = volumes();
    if dark {
        volumes[0].darkness = 0.9;
        volumes[1].darkness = 0.6;
        harness.lifts = lifts().to_vec();
    }
    harness.volumes = volumes.to_vec();
    let frame = harness.render();
    let stats = harness.renderer.stats().fog;
    assert_eq!((stats.volumes_offered, stats.volumes_drawn, stats.volume_constants), (4, 4, true));
    let lifted = if dark { fog_volumes.lifts.min(3) } else { 0 };
    assert_eq!((stats.dark_volumes, stats.lifts_drawn), (if dark { 2 } else { 0 }, lifted));
    let drawn_lifts = &lifts()[..lifted as usize];
    if dark {
        // The lifts move the picture past the tolerance, so a shader that took none would fail the comparison below.
        let offered = std::mem::take(&mut harness.lifts);
        let unlifted = harness.render();
        harness.lifts = offered;
        let moved = (0..SIDE)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .filter(|&(x, y)| (frame.linear(x, y) - unlifted.linear(x, y)).abs().max_element() > TOLERANCE)
            .count();
        assert!(moved > 500, "the lifts moved {moved} pixels past {TOLERANCE}");
    }
    let (fog, toward_key) = (harness.fog, harness.toward_key());
    let [inside, cut, _, behind] = volumes;
    // As the shader draws them: without falloff where the tier has none.
    let drawn = volumes.map(|volume| FogVolume {
        falloff: if fog_volumes.falloff { volume.falloff } else { 0.0 },
        ..volume
    });
    let (mut straddling, mut soft, mut moved) = (0, 0, 0);
    let ray = frame.rays();
    let (worst, at, compared) = compare(&frame, |x, y| {
        let (eye, dir) = ray(x, y);
        let margin = 0.6;
        let floor = FLOOR.hit(eye, dir, margin).map(|distance| (distance, floor_glow));
        let wall = WALL.hit(eye, dir, margin).map(|distance| (distance, wall_glow));
        let near_an_edge = |rect: &Rect| rect.hit(eye, dir, -margin).is_some();
        let nearest = match (wall, floor) {
            (Some(wall), Some(floor)) => Some(if wall.0 < floor.0 { wall } else { floor }),
            (wall, floor) => wall.or(floor),
        };
        let (distance, color) = match nearest {
            Some(hit) => hit,
            None if near_an_edge(&FLOOR) || near_an_edge(&WALL) => return None,
            None => (SKY_DISTANCE, sky_color(&SKY, dir)),
        };
        let depth = cut.depth(eye, dir, distance);
        if depth > 0.0 && depth < cut.depth(eye, dir, SKY_DISTANCE) {
            straddling += 1;
        }
        if depth > 0.0 && depth < (FogVolume { edge: 0.0, ..cut }).depth(eye, dir, distance) {
            soft += 1;
        }
        if (frame.linear(x, y) - without.linear(x, y)).abs().max_element() > 0.05 {
            moved += 1;
        }
        assert!(inside.depth(eye, dir, distance) > 0.0, "the eye is inside the first");
        if distance < SKY_DISTANCE && WALL.hit(eye, dir, margin).is_some() {
            assert_eq!(behind.depth(eye, dir, distance), 0.0, "the wall hides the last");
        }
        let lifts = if dark { drawn_lifts } else { &[] };
        Some(
            fog.ray_through(eye, dir, distance, 1.0, (SKY.horizon, toward_key), (&drawn, lifts)).apply(color),
        )
    });
    assert!(straddling > 100 && soft > 200 && moved > 4000, "{straddling} cut, {soft} soft, {moved} moved");
    assert!(worst < TOLERANCE, "{worst} off the model at {at:?} ({compared} pixels)");
    // Without volumes again, the frame is the one before them: the programs keep their constants, the loop takes
    // none.
    harness.volumes.clear();
    harness.lifts.clear();
    assert_eq!(harness.render().pixels, without.pixels);
    assert_eq!(harness.renderer.stats().fog.volumes_drawn, 0);
}

/// The fog volumes a ray skips change no pixel (M6 W28b): the volume scene, with a fog card, one more volume across
/// the view's right side and one just off its left, drawn under each `FogVolumeSkip`, with MSAA and over temporal AA's
/// jitter, is the same to the byte; the main view sees the four of the six its rays reach (not the one behind the eye
/// nor the one off its left), whatever the arm, and the one across its side is drawn.
#[test]
#[ignore = "needs a GPU"]
fn fog_volume_skips_change_no_pixel() {
    let across = FogVolume {
        center: Vec3::new(30.0, 3.0, -40.0),
        shape: FogVolumeShape::Ellipsoid { radii: Vec3::splat(6.0) },
        density: 0.3,
        color: Some(Vec3::new(0.9, 0.6, 0.2)),
        ..FogVolume::default()
    };
    // The view's sides run 27.4 m out at 40 m: that one's sphere crosses the right by 4 m, this one's ends 8 m short
    // of the left.
    let off = FogVolume { center: Vec3::new(-44.0, 3.0, -40.0), ..across };
    let draw = |fog_volume_skip: FogVolumeSkip, temporal: bool, extra: bool| {
        let msaa = if temporal { Msaa::Off } else { Msaa::X4 };
        let mut harness =
            Harness::new(RenderSettings { msaa, temporal, fog_volume_skip, ..RenderSettings::default() });
        let floor = harness.material(&glowing(Vec3::new(0.1, 0.25, 0.05)));
        let wall = harness.material(&glowing(Vec3::new(0.3, 0.15, 0.1)));
        let mist = harness.material(&card(Vec3::new(0.8, 0.9, 1.0), 0.6, CardFacing::World));
        let sheet = Rect {
            center: Vec3::new(18.0, 3.0, -36.0),
            normal: Vec3::Z,
            across: Vec3::X,
            width: 10.0,
            height: 6.0,
        };
        let scene = harness.mesh(&mesh(vec![FLOOR.part(), WALL.part(), sheet.part()]), &[floor, wall, mist]);
        harness.add(scene, Mat4::IDENTITY);
        harness.camera = CameraData::look_at(
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::new(0.0, 2.0, -20.0),
            Vec3::Y,
            1.2,
            1.0,
            0.05,
        );
        harness.sun.direction = -Vec3::new(0.2, 0.15, -1.0).normalize();
        harness.sun.intensity = 1.0;
        harness.fog = Fog {
            near: FogLayer { color: Vec3::new(0.6, 0.5, 0.4), density: 0.002, start: 3.0 },
            far: FogLayer { color: Vec3::new(0.9, 0.95, 1.0), density: 0.001, start: 20.0 },
            height: HeightFog { color: Vec3::new(0.4, 0.5, 0.6), density: 0.01, falloff: 0.25, base: 0.0 },
            sun_inscatter: Vec3::new(0.15, 0.1, 0.05),
            characters: 0.25,
        };
        harness.volumes = volumes().to_vec();
        if extra {
            harness.volumes.extend([across, off]);
        }
        let frames: Vec<Vec<[u8; 4]>> =
            (0..if temporal { 4 } else { 1 }).map(|_| harness.render().pixels).collect();
        let stats = harness.renderer.stats().fog;
        (frames, (stats.volumes_drawn, stats.volumes_in_view))
    };
    for temporal in [false, true] {
        let (shipped, counts) = draw(FogVolumeSkip::View, temporal, true);
        assert_eq!(counts, (6, 4), "temporal {temporal}");
        for skip in [FogVolumeSkip::Off, FogVolumeSkip::Rays] {
            let (frames, counts) = draw(skip, temporal, true);
            assert_eq!(counts, (6, 4), "{skip:?}, temporal {temporal}: counted whatever the arm");
            for (frame, (pixels, wanted)) in frames.iter().zip(&shipped).enumerate() {
                let moved = pixels.iter().zip(wanted).filter(|(a, b)| a != b).count();
                assert_eq!(moved, 0, "{skip:?} against the view's skip, temporal {temporal}, frame {frame}");
            }
        }
        // The volume across the side is drawn: without the two, the right edge's pixels change.
        let (without, counts) = draw(FogVolumeSkip::View, temporal, false);
        assert_eq!(counts, (4, 3));
        let (last, before) = (shipped.last().expect("a frame"), without.last().expect("a frame"));
        let edge = (0..SIDE)
            .filter(|&y| last[(y * SIDE + SIDE - 1) as usize] != before[(y * SIDE + SIDE - 1) as usize]);
        assert!(edge.count() > 10, "temporal {temporal}");
    }
    // Off is a pipeline constant, which a device refuses for a program that doesn't declare it: every family the
    // volumes' constants reach builds with it.
    let mut off =
        Harness::new(RenderSettings { fog_volume_skip: FogVolumeSkip::Off, ..RenderSettings::default() });
    let inventory = PipelineInventory {
        fog_volumes: true,
        water: true,
        ocean: true,
        terrain: true,
        ice: true,
        precipitation: true,
        beams: true,
        effects: true,
        effect_meshes: true,
        stateless_effects: true,
        decals: true,
        foliage_field: true,
        grass_trail: true,
        ..PipelineInventory::default()
    };
    let built = off.renderer.prewarm(&inventory);
    assert!(built > 20, "{built} built");
}

/// A box of fog over the sea west of x = 20 (M6 H1b's sea under fog volumes): from 2 m below the sea's surface at
/// −1 m to 3 m above it, a hard edge and one density throughout, so every ray from an eye over x = 20 to the sea
/// west of it passes at least 4 m of it and none to the east passes any.
fn fog_west() -> FogVolume {
    FogVolume {
        center: Vec3::new(10.0, 0.0, 0.0),
        shape: FogVolumeShape::Box { half_extents: Vec3::new(10.0, 3.0, 20.0) },
        yaw: 0.0,
        density: 0.3,
        color: Some(Vec3::new(0.9, 0.3, 0.1)),
        falloff: 0.0,
        edge: 0.0,
        darkness: 0.0,
    }
}

/// An opaque, still sea at −1 m (M6 H1b) under the hemisphere's light alone, looked at straight down from 7 m over
/// x = 20, x to the right: [`fog_west`] lies under the left half of the view.
fn sea_under_fog(harness: &mut Harness) {
    let opaque = WaterMaterial {
        clear_depth: 0.1,
        ripple_strength: 0.0,
        reflection: 0.0,
        foam: Foam { width: 0.0, ..Foam::default() },
        sparkles: Sparkles { intensity: 0.0, ..Sparkles::default() },
        ..WaterMaterial::default()
    };
    let material = harness.material(&opaque);
    let look = WaterLook {
        material: Some(material),
        probe: None,
        shore_margin: 0.0,
        shown: true,
        ..WaterLook::default()
    };
    harness.renderer.upload_sea(-1.0, None, look).expect("a sea");
    harness.ambient = AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 1.0 };
    harness.camera = CameraData::look_at(
        Vec3::new(20.0, 6.0, 0.0),
        Vec3::new(20.0, -1.0, 0.0),
        Vec3::NEG_Z,
        0.9,
        1.0,
        0.05,
    );
}

/// The pixels left of the view's middle, short of it by [`fogged_west`]'s margin.
const WEST: usize = ((SIDE / 2 - 4) * SIDE) as usize;

/// What [`fog_west`] did to the sea, `with` it against `without` it: the pixels left of the view's middle, by a
/// margin, that it moved by more than two codes, and the most it moved a pixel right of the middle.
fn fogged_west(without: &Frame, with: &Frame) -> (usize, u8) {
    let margin = 4;
    let (mut west, mut east) = (0, 0);
    for (index, (before, after)) in without.pixels.iter().zip(&with.pixels).enumerate() {
        let column = index as u32 % SIDE;
        let most = before[..3].iter().zip(&after[..3]).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        if column + margin < SIDE / 2 {
            west += usize::from(most > 2);
        } else if column > SIDE / 2 + margin {
            east = east.max(most);
        }
    }
    (west, east)
}

/// The sea under fog volumes (M6 H1b, the line's review): with the bodies' pair prewarmed and a sea uploaded, the
/// first frame with volumes builds both pairs again with the volumes' constants, the sea's grid's among them, so
/// the sea draws through a volume where it lies in one and as before where it doesn't; and a load that declared the
/// sea and fog volumes builds nothing at the sea's upload or at the first frame with volumes, and draws it fogged.
#[test]
#[ignore = "needs a GPU"]
fn the_sea_draws_through_fog_volumes_built_on_their_first_frame_or_at_load() {
    let mut harness = Harness::exact();
    harness.renderer.prewarm(&PipelineInventory { water: true, ..PipelineInventory::default() });
    sea_under_fog(&mut harness);
    let without = harness.render();
    let stats = harness.renderer.stats();
    assert_eq!(stats.water.pipelines, 4, "the bodies' pair and the sea's");
    assert!(!stats.fog.volume_constants, "no volume yet");
    harness.volumes = vec![fog_west()];
    let with = harness.render();
    let after = harness.renderer.stats();
    assert_eq!((after.fog.volumes_drawn, after.fog.volume_constants), (1, true));
    assert_eq!(after.water.pipelines, 4, "the same pairs, built again");
    assert!(after.pipelines.built() >= stats.pipelines.built() + 4, "both pairs built again among the rest");
    let (west, east) = fogged_west(&without, &with);
    assert!(west > WEST * 9 / 10, "the sea in the volume takes its fog: {west} of {WEST}");
    assert!(east <= 1, "the sea out of it draws as before: {east} codes");

    let mut declared = Harness::exact();
    let inventory = PipelineInventory { ocean: true, fog_volumes: true, ..PipelineInventory::default() };
    let built = declared.renderer.prewarm(&inventory);
    assert!(built >= 2, "the grid's two among what's prewarmed: {built}");
    let before = declared.renderer.stats().pipelines;
    sea_under_fog(&mut declared);
    declared.volumes = vec![fog_west()];
    let with = declared.render();
    let stats = declared.renderer.stats();
    assert_eq!(stats.pipelines, before, "nothing built at the upload or the first frame with volumes");
    assert_eq!((stats.water.pipelines, stats.fog.volumes_drawn), (2, 1), "the grid's pair alone");
    declared.volumes.clear();
    let without = declared.render();
    assert_eq!(declared.renderer.stats().pipelines, before, "nor a frame without them");
    let (west, east) = fogged_west(&without, &with);
    assert!(west > WEST * 9 / 10, "the declared sea takes the volume's fog: {west} of {WEST}");
    assert!(east <= 1, "{east} codes");
}

/// A pair built without the fog volumes' constants while a load's warm-up builds the rest with them (M6 H1b, the
/// line's review): a sea the load didn't declare, uploaded before the warm-up is taken in, is built again with them
/// as it's taken in, so it draws through a volume. Without that it would keep drawing unfogged, since the renderer
/// takes the constants then and the first frame with volumes builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn a_sea_built_while_a_fogged_warm_up_builds_takes_the_fog_as_its_taken_in() {
    let mut harness = Harness::exact();
    let inventory = PipelineInventory { water: true, fog_volumes: true, ..PipelineInventory::default() };
    let request = harness.renderer.warm(&inventory);
    sea_under_fog(&mut harness);
    for _ in 0..30_000 {
        if harness.renderer.is_warm(request) {
            break;
        }
        harness.renderer.take_in_warm_up();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(harness.renderer.is_warm(request), "the warm-up is taken in");
    let without = harness.render();
    let stats = harness.renderer.stats();
    assert_eq!(stats.water.pipelines, 4, "the bodies' pair warmed, the sea's built at its upload");
    harness.volumes = vec![fog_west()];
    let with = harness.render();
    let after = harness.renderer.stats();
    assert_eq!(
        after.pipelines, stats.pipelines,
        "the first frame with volumes builds nothing: the load declared them"
    );
    assert_eq!(after.fog.volumes_drawn, 1);
    let (west, east) = fogged_west(&without, &with);
    assert!(west > WEST * 9 / 10, "the sea takes the volume's fog: {west} of {WEST}");
    assert!(east <= 1, "{east} codes");
}
