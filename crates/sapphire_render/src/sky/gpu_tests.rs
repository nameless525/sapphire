//! Sky tests that render and read back. They need a GPU: run them with
//! `cargo test -p sapphire_render --tests -- --ignored`.
//!
//! Frames go through post with a linear tone curve and no bloom, grade or vignette, so the
//! target holds the sky's own colors, sRGB-encoded, to within the LUT's precision.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec3, Vec4};
use half::f16;
use sapphire_assets::AssetId;
use sapphire_assets::material::{CloudLayer, CloudShading, Material, MaterialDocument, SkyMaterial};
use sapphire_assets::texture::{Swizzle, Texture, TextureDesc, TextureFormat, TextureTail};
use sapphire_look::{HALO_RING, PRIMARY_BOW, SECONDARY_BOW};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

use super::{CUBE_FACES, SkySettings, cube_face_axes};
use crate::graph::{FrameGraph, GraphExecutor};
use crate::shaders::{ShaderFile, ShaderSources};
use crate::texture::GpuTexture;
use crate::{
    BloomParams, CameraData, CloudLight, ColorGrade, DirectionalLight, FramePacket, FramePacketRing,
    MaterialHandle, PipelineInventory, PostParams, RenderSettings, Renderer, SkyDisc, SkyGradient, StormDeck,
    StormSky, ToneCurve, ViewData, Vignette,
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The CPU twin of `sky_color()` in frame.wgsl.
fn sky_color(sky: &SkyGradient, dir: Vec3) -> Vec3 {
    if dir.y >= 0.0 {
        sky.horizon.lerp(sky.zenith, dir.y.clamp(0.0, 1.0).sqrt())
    } else {
        sky.horizon.lerp(sky.ground, (-dir.y * 5.0).clamp(0.0, 1.0))
    }
}

fn srgb_to_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Post that shows linear values below about 0.98 as they are.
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

const BLACK: SkyGradient = SkyGradient { zenith: Vec3::ZERO, horizon: Vec3::ZERO, ground: Vec3::ZERO };

/// A renderer drawing sky-only frames into a readable sRGB target.
struct Harness {
    gpu: GpuContext,
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    size: (u32, u32),
    camera: CameraData,
    /// Copied into every packet.
    sky: SkyGradient,
}

impl Harness {
    fn new(settings: RenderSettings, size: (u32, u32)) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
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
        let camera = Self::looking(Vec3::NEG_Z, Vec3::Y, 50.0, size);
        Self {
            gpu,
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target,
            size,
            camera,
            sky: BLACK,
        }
    }

    /// A camera at the origin looking along `forward`.
    fn looking(forward: Vec3, up: Vec3, fov_degrees: f32, (width, height): (u32, u32)) -> CameraData {
        CameraData::look_at(
            Vec3::ZERO,
            forward,
            up,
            fov_degrees.to_radians(),
            width as f32 / height as f32,
            0.05,
        )
    }

    fn look(&mut self, forward: Vec3, fov_degrees: f32) {
        let up = if forward.normalize().y.abs() > 0.99 { Vec3::NEG_Z } else { Vec3::Y };
        self.camera = Self::looking(forward, up, fov_degrees, self.size);
    }

    /// Renders one frame whose packet `fill` sets up, and reads the target back as linear RGB.
    fn render(&mut self, fill: impl FnOnce(&mut FramePacket)) -> Vec<Vec3> {
        let packet = self.packets.begin();
        packet.views.push(ViewData::new(self.camera));
        packet.sky = self.sky;
        packet.post = passthrough();
        fill(packet);
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.renderer.prepare(&self.gpu, self.packets.current());
        let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        assert!(pollster::block_on(scope.pop()).is_none(), "no validation errors");
        let texels = read_texture(&self.gpu, &self.target, 0, 4);
        let linear: [f32; 256] = std::array::from_fn(|value| srgb_to_linear(value as u8));
        texels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|t| {
                Vec3::new(linear[usize::from(t[0])], linear[usize::from(t[1])], linear[usize::from(t[2])])
            })
            .collect()
    }

    /// The direction through pixel `(x, y)`'s center, as the sky shader unprojects it.
    fn directions(&self) -> impl Fn(u32, u32) -> Vec3 + '_ {
        let inverse = (self.camera.proj * self.camera.view).inverse();
        move |x, y| {
            let ndc = Vec4::new(
                (x as f32 + 0.5) / self.size.0 as f32 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) / self.size.1 as f32 * 2.0,
                1.0,
                1.0,
            );
            let near = inverse * ndc;
            (near.truncate() / near.w - self.camera.position).normalize()
        }
    }

    fn direction(&self, x: u32, y: u32) -> Vec3 {
        self.directions()(x, y)
    }

    /// Where direction `dir` lands on the target, in pixels from the top left.
    fn project(&self, dir: Vec3) -> (f32, f32) {
        let clip = self.camera.proj * self.camera.view * dir.extend(0.0);
        let ndc = clip.truncate() / clip.w;
        ((ndc.x + 1.0) * 0.5 * self.size.0 as f32, (1.0 - ndc.y) * 0.5 * self.size.1 as f32)
    }

    /// Uploads a linear `Rgba16Float` texture `width` × `height`, each texel `texel(u, v)` at its
    /// center.
    fn texture(&self, size: (u32, u32), texel: impl Fn(f32, f32) -> [f32; 4]) -> GpuTexture {
        let bytes = texels(size, texel);
        let desc = texels_desc(size);
        GpuTexture::upload(&self.gpu, &Texture { desc, levels: vec![&bytes] }, "sky test").expect("texture")
    }

    /// Cooks and uploads `material`, each map it names bound to the texture `maps` pairs with that
    /// map's ID.
    fn sky_material(
        &mut self,
        material: &SkyMaterial,
        maps: &[(Option<AssetId>, &GpuTexture)],
    ) -> MaterialHandle {
        let swizzles = [Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()];
        let bytes = Material::from_document(material, &swizzles).expect("valid").to_cooked().expect("cook");
        let lookup =
            |asked: AssetId| maps.iter().find(|(id, _)| *id == Some(asked)).map(|&(_, texture)| texture);
        self.renderer.upload_material(Material::read(&bytes).expect("read"), lookup).expect("upload")
    }

    /// [`Self::sky_material`] for `material`'s two cloud maps.
    fn upload_clouds(
        &mut self,
        material: &SkyMaterial,
        clouds: &GpuTexture,
        cirrus: &GpuTexture,
    ) -> MaterialHandle {
        self.sky_material(material, &[(material.clouds.map, clouds), (material.cirrus.map, cirrus)])
    }
}

/// A `width` × `height` `Rgba16Float` level of `texel` at each texel's center (u right, v down, 0 to 1).
fn texels((width, height): (u32, u32), texel: impl Fn(f32, f32) -> [f32; 4]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((width * height * 8) as usize);
    for y in 0..height {
        for x in 0..width {
            let value = texel((x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32);
            for channel in value {
                bytes.extend_from_slice(&f16::from_f32(channel).to_le_bytes());
            }
        }
    }
    bytes
}

/// [`texels`]' shape: one level.
fn texels_desc((width, height): (u32, u32)) -> TextureDesc {
    TextureDesc {
        format: TextureFormat::Rgba16Float,
        width,
        height,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    }
}

/// Copies the named layers in order, with one submission and map wait.
fn read_layers(gpu: &GpuContext, texture: &wgpu::Texture, layers: &[u32], bytes: u32) -> Vec<Vec<u8>> {
    let (width, height) = (texture.width(), texture.height());
    let padded = (width * bytes).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let layer_bytes = u64::from(padded) * u64::from(height);
    let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: layer_bytes * layers.len() as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    for (index, &layer) in layers.iter().enumerate() {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: layer_bytes * index as u64,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }
    gpu.queue().submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
    gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let layers = {
        let mapped = buffer.get_mapped_range(..).expect("mapped");
        mapped
            .chunks_exact(layer_bytes as usize)
            .map(|layer| {
                let mut texels = Vec::with_capacity((width * height * bytes) as usize);
                for row in layer.chunks_exact(padded as usize) {
                    texels.extend_from_slice(&row[..(width * bytes) as usize]);
                }
                texels
            })
            .collect()
    };
    buffer.unmap();
    layers
}

/// Copies one layer of `texture` (`bytes` per texel) back.
fn read_texture(gpu: &GpuContext, texture: &wgpu::Texture, layer: u32, bytes: u32) -> Vec<u8> {
    read_layers(gpu, texture, &[layer], bytes).pop().expect("one layer")
}

/// A gradient with a different color at each stop, so any change to the mix shows.
fn tricolor() -> SkyGradient {
    SkyGradient {
        zenith: Vec3::new(0.05, 0.2, 0.7),
        horizon: Vec3::new(0.7, 0.6, 0.4),
        ground: Vec3::new(0.1, 0.3, 0.1),
    }
}

fn disc(color: Vec3, intensity: f32, glow: Vec3, glow_degrees: f32) -> SkyDisc {
    SkyDisc { color, intensity, glow, glow_radius: glow_degrees.to_radians() }
}

/// A body at `elevation` and `azimuth` degrees (azimuth from −Z toward +X), as the direction its
/// light travels.
fn toward(elevation: f32, azimuth: f32) -> Vec3 {
    let (elevation, azimuth) = (elevation.to_radians(), azimuth.to_radians());
    -Vec3::new(azimuth.sin() * elevation.cos(), elevation.sin(), -azimuth.cos() * elevation.cos())
}

#[test]
#[ignore = "needs a GPU"]
fn the_gradient_is_unchanged_by_layers_that_draw_nothing_here() {
    let mut harness = Harness::new(RenderSettings::default(), (160, 120));
    harness.sky = tricolor();
    harness.look(Vec3::new(0.0, 0.1, -1.0), 70.0);
    let plain = harness.render(|_| {});
    // Every layer set but none reaching the view: the sun and its glow behind the camera, the
    // moon below the horizon, no stars, and clouds with no maps to draw.
    let idle = harness.render(|packet| {
        packet.celestial.sun.direction = toward(20.0, 180.0);
        packet.celestial.moon.direction = toward(-20.0, 0.0);
        packet.sky_layers.sun = disc(Vec3::ONE, 30.0, Vec3::splat(0.5), 40.0);
        packet.sky_layers.moon = disc(Vec3::ONE, 2.0, Vec3::ZERO, 0.0);
        packet.sky_layers.clouds =
            CloudLight { lit: Vec3::ONE, coverage: 0.8, cirrus: 0.8, ..CloudLight::default() };
    });
    assert_eq!(plain, idle, "exactly the gradient");
    // And the gradient is `sky_color`'s, to within the grading LUT's precision.
    let sky = tricolor();
    let direction = harness.directions();
    for (index, color) in plain.iter().enumerate() {
        let (x, y) = (index as u32 % harness.size.0, index as u32 / harness.size.0);
        let expected = sky_color(&sky, direction(x, y));
        let error = (color.to_array().map(linear_to_srgb), expected.to_array().map(linear_to_srgb));
        let worst = (0..3).map(|c| (error.0[c] - error.1[c]).abs()).fold(0.0, f32::max);
        assert!(worst < 2.5 / 255.0, "pixel ({x}, {y}): {color} vs {expected}");
    }
}

/// The centroid and pixel count of pixels brighter than `threshold` in red, among those
/// `filter` keeps.
fn bright_spot(
    harness: &Harness,
    image: &[Vec3],
    threshold: f32,
    filter: impl Fn(u32, u32) -> bool,
) -> (f32, f32, f32) {
    let (mut sum, mut weight) = ((0.0, 0.0), 0.0);
    for (index, color) in image.iter().enumerate() {
        let (x, y) = (index as u32 % harness.size.0, index as u32 / harness.size.0);
        if color.x > threshold && filter(x, y) {
            sum.0 += (x as f32 + 0.5) * color.x;
            sum.1 += (y as f32 + 0.5) * color.x;
            weight += color.x;
        }
    }
    (sum.0 / weight, sum.1 / weight, weight)
}

#[test]
#[ignore = "needs a GPU"]
fn sun_and_moon_discs_sit_where_celestial_puts_them() {
    let mut harness = Harness::new(RenderSettings::default(), (320, 320));
    harness.look(Vec3::new(0.0, 0.25, -1.0), 40.0);
    let (sun, moon) = (toward(18.0, 8.0), toward(12.0, -9.0));
    let image = harness.render(|packet| {
        packet.celestial.sun.direction = sun;
        packet.celestial.moon.direction = moon;
        packet.sky_layers.sun = disc(Vec3::new(1.0, 0.0, 0.0), 0.6, Vec3::ZERO, 0.0);
        packet.sky_layers.moon = disc(Vec3::new(1.0, 0.0, 0.0), 0.4, Vec3::ZERO, 0.0);
    });
    let middle = harness.size.0 / 2;
    let defaults = SkyMaterial::default();
    for (body, size, side, name) in
        [(sun, defaults.sun.size, true, "sun"), (moon, defaults.moon.disc.size, false, "moon")]
    {
        let (x, y, light) = bright_spot(&harness, &image, 0.02, |x, _| (x >= middle) == side);
        let (expected_x, expected_y) = harness.project(-body);
        assert!(
            (x - expected_x).abs() < 0.25 && (y - expected_y).abs() < 0.25,
            "{name} at ({x}, {y}), expected ({expected_x}, {expected_y})"
        );
        // Its area: π r², with r the disc's angular radius in pixels.
        let pixels_per_radian = harness.size.1 as f32 / (2.0 * (20f32.to_radians()).tan());
        let radius = (size * 0.5).to_radians() * pixels_per_radian;
        let brightness = if name == "sun" { 0.6 } else { 0.4 };
        let area = light / brightness;
        let expected = PI * radius * radius;
        assert!((area / expected - 1.0).abs() < 0.12, "{name}: {area} pixels, expected {expected}");
    }
    // Set below the horizon, a disc is gone.
    let set = harness.render(|packet| {
        packet.celestial.sun.direction = toward(-3.0, 8.0);
        packet.sky_layers.sun = disc(Vec3::ONE, 0.6, Vec3::ZERO, 0.0);
    });
    assert!(set.iter().all(|color| *color == Vec3::ZERO), "nothing under the horizon");
}

/// The CPU twin of `glow()` in sky.wgsl, for a body toward `body`: `light` at its center over
/// `radius` radians.
fn glow(dir: Vec3, body: Vec3, light: f32, radius: f32) -> f32 {
    let mut offset = dir - body;
    offset.y *= 2.0 + (1.0 - 2.0) * (body.y * 4.0).clamp(0.0, 1.0);
    let fall = 1.0 - (offset.length() * radius.recip()).clamp(0.0, 1.0);
    let halo = fall * fall * fall;
    let smooth = |e0: f32, e1: f32, x: f32| {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    light * (halo + halo.powi(4)) * smooth(-0.08, 0.0, dir.y)
}

/// The sum of every pixel's light.
fn total(image: &[Vec3]) -> f32 {
    image.iter().map(|color| color.x + color.y + color.z).sum()
}

#[test]
#[ignore = "needs a GPU"]
fn stars_fade_with_the_hour_and_hold_still_under_sub_pixel_motion() {
    let size = (480, 360);
    let mut harness = Harness::new(RenderSettings::default(), size);
    let fov = 60.0;
    let forward = Vec3::new(0.3, 1.0, -0.6).normalize();
    harness.look(forward, fov);
    let stars = |brightness: f32| move |packet: &mut FramePacket| packet.sky_layers.stars = brightness;
    let full = harness.render(stars(1.0));
    let lit = full.iter().filter(|color| color.length() > 0.01).count();
    assert!(lit > 500, "a field of stars: {lit} pixels");
    // Dim enough that no star reaches the tone curve's shoulder, so light adds up linearly.
    let light = total(&harness.render(stars(0.5)));
    let quarter = total(&harness.render(stars(0.25)));
    assert!((quarter / light - 0.5).abs() < 0.03, "half as bright: {quarter} of {light}");
    assert!(harness.render(stars(0.0)).iter().all(|color| *color == Vec3::ZERO), "none by day");

    // Turning the camera by fractions of a pixel moves every star between pixels; each keeps its
    // light, so the frame's total holds, where point stars would flicker in and out.
    let pixel = (fov.to_radians() * 0.5).tan() * 2.0 / size.1 as f32;
    for step in 1..4 {
        let turn = Quat::from_rotation_y(step as f32 * 0.25 * pixel);
        harness.look(turn * forward, fov);
        let moved = total(&harness.render(stars(0.5)));
        assert!((moved / light - 1.0).abs() < 0.01, "{step} quarter pixels: {moved} vs {light}");
    }
}

/// A sky material with a card cloud map bound, repeated once around the horizon, and a cirrus
/// map, scrolled by `cirrus_scroll`.
fn cloud_material(cirrus_scroll: [f32; 2]) -> SkyMaterial {
    let id = |text| Some(AssetId::from_text(text));
    SkyMaterial {
        clouds: CloudLayer {
            map: id("00000000-0000-4000-8000-0000000000c1"),
            scale: 1.0,
            scroll: [0.0; 2],
            dissolve_softness: 0.0,
            shading: CloudShading::Painted,
        },
        cirrus: CloudLayer {
            map: id("00000000-0000-4000-8000-0000000000c2"),
            scale: 1.0,
            scroll: cirrus_scroll,
            dissolve_softness: 0.0,
            shading: CloudShading::Painted,
        },
        ..SkyMaterial::default()
    }
}

/// The key light toward `light` (where it shines from), its color white.
fn key_light(light: Vec3) -> DirectionalLight {
    DirectionalLight { direction: -light.normalize(), color: Vec3::ONE, intensity: 1.0 }
}

#[test]
#[ignore = "needs a GPU"]
fn lit_card_clouds_are_shaded_by_the_key_light() {
    let mut harness = Harness::new(RenderSettings::default(), (240, 160));
    // One lobe on the band, ahead (−Z) at about 23° up, 20° across: a sphere facing the viewer,
    // its normal across and up in R and G, its distance field in B, open to the sky everywhere
    // (A).
    let (width, height) = (720, 96);
    let lobe = (0.5, 0.5);
    let radius = 40.0;
    let clouds = harness.texture((width, height), |u, v| {
        // u from −Z; the map's u is the azimuth over a turn, centered on −Z at its edge, so
        // measure across the seam.
        let x = ((u + 0.5).fract() - lobe.0) * width as f32;
        let y = (lobe.1 - v) * height as f32;
        let (nx, ny) = (x / radius, y / radius);
        let distance = (nx * nx + ny * ny).sqrt() * radius - radius;
        let b = (0.5 - distance / 64.0).clamp(0.0, 1.0);
        [(0.5 + 0.5 * nx).clamp(0.0, 1.0), (0.5 + 0.5 * ny).clamp(0.0, 1.0), b, 1.0]
    });
    let cirrus = harness.texture((4, 4), |_, _| [0.0; 4]);
    let material = SkyMaterial {
        clouds: CloudLayer { shading: CloudShading::Lit, ..cloud_material([0.0; 2]).clouds },
        ..cloud_material([0.0; 2])
    };
    let handle = harness.upload_clouds(&material, &clouds, &cirrus);
    let elevation = (-0.035 + (1.0 - lobe.1) * TAU * height as f32 / width as f32).asin();
    let center = Vec3::new(0.0, elevation.sin(), -elevation.cos());
    harness.look(center, 60.0);
    let lit = Vec3::new(1.0, 0.0, 0.0);
    let shade = Vec3::new(0.0, 0.0, 1.0);
    let shot = |harness: &mut Harness, light: Vec3| {
        harness.render(|packet| {
            packet.sky_material = Some(handle);
            packet.sun = key_light(light);
            packet.sky_layers.clouds = CloudLight { lit, shade, coverage: 1.0, ..CloudLight::default() };
        })
    };
    // Samples a quarter of the lobe's radius in from its left, right, top and bottom.
    let sample = |harness: &Harness, image: &[Vec3], offset: (f32, f32)| {
        let pixels = harness.size.1 as f32 / (2.0 * (30f32.to_radians()).tan());
        let angle = radius * TAU / width as f32 * 0.75;
        let (x, y) = harness.project(center);
        let at = (x + offset.0 * angle * pixels, y - offset.1 * angle * pixels);
        image[at.1 as usize * harness.size.0 as usize + at.0 as usize]
    };
    // A sun low on the left lights the left side and leaves the right in shade.
    let side = shot(&mut harness, Vec3::new(-1.0, 0.1, 0.0));
    let (left, right) = (sample(&harness, &side, (-1.0, 0.0)), sample(&harness, &side, (1.0, 0.0)));
    assert!(left.x > 0.9 && left.z < 0.1, "the side toward the sun is lit: {left}");
    assert!(right.z > 0.9 && right.x < 0.1, "the far side is in shade: {right}");
    // On the right it is the other way round, and a high sun lights the top over a shaded base.
    let side = shot(&mut harness, Vec3::new(1.0, 0.1, 0.0));
    assert!(sample(&harness, &side, (1.0, 0.0)).x > 0.9 && sample(&harness, &side, (-1.0, 0.0)).z > 0.9);
    let noon = shot(&mut harness, Vec3::new(0.0, 1.0, 0.2));
    assert!(sample(&harness, &noon, (0.0, 1.0)).x > 0.9, "a lit top");
    assert!(sample(&harness, &noon, (0.0, -1.0)).z > 0.9, "a shaded base");
    assert!(harness.renderer.stats().sky.lit_clouds);
    // The lit clouds' variants were built with the material, five more than the plainest sky's.
    assert_eq!(harness.renderer.stats().sky.pipelines, 6 + 3);
}

#[test]
#[ignore = "needs a GPU"]
fn lit_card_clouds_shade_the_zenith_like_the_sky_around_it() {
    // Review WI-005: a lit cloud map tall enough for its band to reach the zenith (height over
    // width at least about 0.165 a repeat; here square, once around) shades a pixel looking
    // straight up in a frame across the band, whose horizontal axis is zero there: normalized, it
    // was NaN, and the pixel took the shade tone. A one-pixel target looks exactly along the
    // camera's axis (a larger one's middle pixel misses it by the rasterizer's rounding). The
    // map is the same lobe everywhere, tilted across the band, just inside its edge (so rimmed)
    // and open to the sky; with the key light straight above or below, the lobes around the
    // zenith are lit alike, so the one pixel must match a 33-pixel frame's middle at the same
    // pixel size.
    let lights = [Vec3::Y, Vec3::NEG_Y];
    let shots = |side: u32| {
        let mut harness = Harness::new(RenderSettings::default(), (side, side));
        let map = harness.texture((64, 64), |_, _| [0.8, 0.5, 0.505, 1.0]);
        let cirrus = harness.texture((4, 4), |_, _| [0.0; 4]);
        let material = SkyMaterial {
            clouds: CloudLayer { shading: CloudShading::Lit, ..cloud_material([0.0; 2]).clouds },
            ..cloud_material([0.0; 2])
        };
        let handle = harness.upload_clouds(&material, &map, &cirrus);
        harness.look(Vec3::Y, 40.0 * side as f32 / 33.0);
        if side == 1 {
            assert_eq!(harness.direction(0, 0), Vec3::Y, "the one pixel looks straight up");
        }
        let images = lights.map(|light| {
            harness.render(|packet| {
                packet.sky_material = Some(handle);
                packet.sun = key_light(light);
                packet.sky_layers.clouds = CloudLight {
                    lit: Vec3::new(0.9, 0.6, 0.3),
                    shade: Vec3::new(0.2, 0.3, 0.5),
                    coverage: 1.0,
                    ..CloudLight::default()
                };
            })
        });
        assert!(harness.renderer.stats().sky.lit_clouds);
        images
    };
    let zenith = shots(1);
    let around = shots(33);
    for ((light, zenith), around) in lights.into_iter().zip(zenith).zip(around) {
        let at = |(x, y): (usize, usize)| around[y * 33 + x];
        let middle = at((16, 16));
        for (x, y) in [(15, 16), (17, 16), (16, 15), (16, 17), (15, 15), (17, 17)] {
            assert!(at((x, y)).abs_diff_eq(middle, 0.01), "{light}: shaded alike around the zenith");
        }
        let zenith = zenith[0];
        assert!(zenith.abs_diff_eq(middle, 0.02), "{light}: {zenith} at the zenith, {middle} beside it");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_nebula_glows_in_its_keyed_colors_and_not_by_day() {
    let mut harness = Harness::new(RenderSettings::default(), (128, 128));
    // A nebula map whose channels are even densities over the whole sphere: 0.5 broad cloud,
    // 0.25 wisps and no accents.
    let nebula = harness.texture((64, 32), |_, _| [0.5, 0.25, 0.0, 1.0]);
    let id = Some(AssetId::from_text("00000000-0000-4000-8000-0000000000c3"));
    let material = SkyMaterial {
        stars: sapphire_assets::material::Stars { nebula: id, ..Default::default() },
        ..SkyMaterial::default()
    };
    let handle = harness.sky_material(&material, &[(id, &nebula)]);
    harness.look(Vec3::Y, 60.0);
    let night = |colors: crate::Nebula| {
        move |packet: &mut FramePacket| {
            packet.sky_material = Some(handle);
            packet.sky_layers.nebula = colors;
        }
    };
    let day = harness.render(night(crate::Nebula::default()));
    assert!(day.iter().all(|color| *color == Vec3::ZERO), "black by day: nothing");
    assert!(!harness.renderer.stats().sky.nebula && !harness.renderer.stats().sky.stars);
    let colors = crate::Nebula {
        clouds: Vec3::new(0.0, 0.2, 0.4),
        wisps: Vec3::new(0.4, 0.0, 0.0),
        accents: Vec3::new(5.0, 5.0, 5.0),
    };
    let image = harness.render(night(colors));
    assert!(harness.renderer.stats().sky.nebula, "drawn with the night sky's variant, stars or not");
    // Overhead, past the horizon's haze: each channel's density times its color.
    let expected = colors.clouds * 0.5 + colors.wisps * 0.25;
    let zenith = image[64 * 128 + 64];
    assert!(zenith.abs_diff_eq(expected, 0.01), "{zenith} vs {expected}");
    // Without its map the material draws no nebula, whatever time of day says.
    let bare = harness.sky_material(&SkyMaterial::default(), &[]);
    let image = harness.render(|packet| {
        packet.sky_material = Some(bare);
        packet.sky_layers.nebula = colors;
    });
    assert!(image.iter().all(|color| *color == Vec3::ZERO));
}

/// One night frame of `handle`'s sky, its stars at half brightness and its nebula in `nebula`'s
/// colors, and whether it drew with the nebula's variant.
fn night_with(harness: &mut Harness, handle: MaterialHandle, nebula: crate::Nebula) -> (Vec<Vec3>, bool) {
    let image = harness.render(|packet| {
        packet.sky_material = Some(handle);
        packet.sky_layers.stars = 0.5;
        packet.sky_layers.nebula = nebula;
    });
    (image, harness.renderer.stats().sky.nebula)
}

/// The nebula's own grid of stars (M5 L17) crowds into its clouds and wisps and nowhere else: a
/// nebula map whose R and G are zero draws, bit for bit, the night sky the variant without the
/// nebula draws, so the grid adds nothing where the nebula isn't; a map full of cloud draws many
/// more stars, and they keep their light under sub-pixel motion as the other grids' do.
#[test]
#[ignore = "needs a GPU"]
fn the_nebula_stars_crowd_only_where_the_nebula_is() {
    // Narrow enough that the nebula's grid draws whole: its cells are about 9 pixels wide here.
    let (size, fov) = ((256, 256), 12.0);
    let mut harness = Harness::new(RenderSettings::default(), size);
    let forward = Vec3::new(0.3, 1.0, -0.6).normalize();
    harness.look(forward, fov);
    let id = Some(AssetId::from_text("00000000-0000-4000-8000-0000000000c4"));
    let material = SkyMaterial {
        stars: sapphire_assets::material::Stars { nebula: id, ..Default::default() },
        ..SkyMaterial::default()
    };
    let empty = harness.texture((64, 32), |_, _| [0.0, 0.0, 0.0, 1.0]);
    let empty = harness.sky_material(&material, &[(id, &empty)]);
    let full = harness.texture((64, 32), |_, _| [1.0, 0.0, 0.0, 1.0]);
    let full = harness.sky_material(&material, &[(id, &full)]);
    // The accents' color picks the nebula's variant, and the maps' B, zero, draws none of it.
    let accents = crate::Nebula { accents: Vec3::ONE, ..crate::Nebula::default() };
    let (plain, variant) = night_with(&mut harness, empty, crate::Nebula::default());
    assert!(!variant, "no nebula color: the plain night sky's variant");
    let (bare, variant) = night_with(&mut harness, empty, accents);
    assert!(variant, "the nebula's variant");
    assert!(bare == plain, "no cloud or wisp in the map: not a star more, not a bit moved");
    let (crowded, _) = night_with(&mut harness, full, accents);
    let (before, after) = (total(&plain), total(&crowded));
    assert!(after > 1.5 * before, "a crowd in the nebula: {after} against {before}");

    // Turning the camera by quarter pixels moves the crowd between pixels without its light
    // flickering.
    let pixel = (fov.to_radians() * 0.5).tan() * 2.0 / size.1 as f32;
    for step in 1..4 {
        let turn = Quat::from_rotation_y(step as f32 * 0.25 * pixel);
        harness.look(turn * forward, fov);
        let moved = total(&night_with(&mut harness, full, accents).0);
        assert!((moved / after - 1.0).abs() < 0.01, "{step} quarter pixels: {moved} vs {after}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn card_clouds_dissolve_from_their_edges_with_coverage() {
    let mut harness = Harness::new(RenderSettings::default(), (200, 400));
    // The band's map, 256 × 32 once around: 45° of elevation from 2° under the horizon. Its
    // distance channel rises from 0 at the top to 1 at the bottom, so a cloud fills the band from
    // its bottom to where B meets the dissolve threshold.
    let clouds = harness.texture((256, 32), |_, v| [1.0, 0.0, v, 1.0]);
    let cirrus = harness.texture((4, 4), |_, _| [0.0; 4]);
    let material = cloud_material([0.0; 2]);
    let handle = harness.upload_clouds(&material, &clouds, &cirrus);
    harness.look(Vec3::new(0.0, 0.35, -1.0), 50.0);
    let band = TAU * 32.0 / 256.0;
    let mut top = |coverage: f32| {
        let image = harness.render(|packet| {
            packet.sky_material = Some(handle);
            packet.sky_layers.clouds = CloudLight { lit: Vec3::X, coverage, ..CloudLight::default() };
        });
        // The highest red pixel in the middle column, as an elevation.
        let column = harness.size.0 / 2;
        let row = (0..harness.size.1).find(|&y| image[(y * harness.size.0 + column) as usize].x > 0.3)?;
        Some(harness.direction(column, row).y.asin().to_degrees())
    };
    // Up the band, the map follows the direction's height, the sine of its elevation.
    let expected = |threshold: f32| (-0.035 + (1.0 - threshold) * band).asin().to_degrees();
    // Coverage 1 keeps the painted edge (B = 0.5); half dissolves to 0.75; none clears the sky.
    let full = top(1.0).expect("clouds at full coverage");
    assert!((full - expected(0.5)).abs() < 0.3, "full: top at {full}°, expected {}°", expected(0.5));
    let half = top(0.5).expect("clouds at half coverage");
    assert!((half - expected(0.75)).abs() < 0.3, "half: top at {half}°, expected {}°", expected(0.75));
    assert_eq!(top(0.0), None, "a clear sky");
    assert!(!harness.renderer.stats().sky.clouds, "no clouds drawn at zero coverage");
}

#[test]
#[ignore = "needs a GPU"]
fn cirrus_drifts_with_time_without_jumping_late_in_a_session() {
    let mut harness = Harness::new(RenderSettings::default(), (256, 256));
    // One small block of cirrus at u and v 0.0625–0.125, near the zenith wherever it drifts.
    let cirrus = harness.texture((64, 64), |u, v| {
        let inside = (0.0625..0.125).contains(&u) && (0.0625..0.125).contains(&v);
        if inside { [1.0, 0.0, 1.0, 1.0] } else { [1.0, 0.0, 0.0, 1.0] }
    });
    let clouds = harness.texture((4, 4), |_, _| [0.0; 4]);
    let speed = 0.004;
    let handle = harness.upload_clouds(&cloud_material([speed, 0.0]), &clouds, &cirrus);
    harness.look(Vec3::Y, 60.0);
    // Where the block shows, in the cirrus plane's coordinates before drift: its centroid in u,
    // each pixel weighted by its coverage and by the plane area it spans (pixels away from the
    // zenith span more of it).
    let mut center = |seconds: f64, cirrus: f32| {
        let image = harness.render(|packet| {
            packet.time_seconds = seconds;
            packet.sky_material = Some(handle);
            packet.sky_layers.clouds = CloudLight { lit: Vec3::X, cirrus, ..CloudLight::default() };
        });
        let (mut sum, mut weight) = (0.0, 0.0);
        let direction = harness.directions();
        let plane = |x, y| {
            let dir = direction(x, y);
            glam::Vec2::new(dir.x, dir.z) * (0.5 / (dir.y + 0.15))
        };
        for (index, color) in image.iter().enumerate() {
            let (x, y) = (index as u32 % 256, index as u32 / 256);
            if color.x > 0.01 && x < 255 && y < 255 {
                let at = plane(x, y);
                let area = (plane(x + 1, y) - at).perp_dot(plane(x, y + 1) - at).abs();
                sum += at.x * color.x * area;
                weight += color.x * area;
            }
        }
        (weight > 0.0).then(|| sum / weight)
    };
    let start = center(0.0, 1.0).expect("the block in view");
    let later = center(10.0, 1.0).expect("the block in view");
    assert!((later - start + 10.0 * speed).abs() < 0.002, "drifted {} in 10 s", start - later);
    // Five million seconds in (58 days), f32 time would have lost the hundredths of a second;
    // drift is reduced in f64, so a step moves it the same.
    let late = 5.0e6;
    let (from, to) = (center(late, 1.0).expect("in view"), center(late + 10.0, 1.0).expect("in view"));
    assert!((to - from + 10.0 * speed).abs() < 0.002, "drifted {} in 10 s late on", from - to);
    assert_eq!(center(0.0, 0.0), None, "no cirrus at zero coverage");
    // A tier without the cirrus layer draws none.
    let mut low = Harness::new(
        RenderSettings {
            sky: SkySettings { cirrus: false, ..SkySettings::default() },
            ..RenderSettings::default()
        },
        (64, 64),
    );
    let cirrus = low.texture((64, 64), |_, _| [1.0, 0.0, 1.0, 1.0]);
    let clouds = low.texture((4, 4), |_, _| [0.0; 4]);
    let handle = low.upload_clouds(&cloud_material([0.0; 2]), &clouds, &cirrus);
    low.look(Vec3::Y, 60.0);
    let image = low.render(|packet| {
        packet.sky_material = Some(handle);
        packet.sky_layers.clouds = CloudLight { lit: Vec3::X, cirrus: 1.0, ..CloudLight::default() };
    });
    assert!(image.iter().all(|color| *color == Vec3::ZERO));
}

/// sky.wgsl with its skips taken out: every layer that is on drawn at every pixel, under the
/// horizon too, and cloud texels painted where they cover nothing, as the sky first drew.
fn sources_skipping_nothing() -> ShaderSources {
    let mut sources = ShaderSources::compiled_in();
    let mut text = sources.get(ShaderFile::Sky).to_owned();
    for (skip, draw, count) in [
        ("SKY_CLOUDS && quad_any(dir.y > -1.001 * footprint)", "SKY_CLOUDS", 1),
        ("if dir.y > -SKY_GLOW_FRINGE {", "if true {", 1),
        ("if alpha > 0.0 {", "if true {", 3),
    ] {
        assert_eq!(text.matches(skip).count(), count, "{skip:?} in sky.wgsl");
        text = text.replace(skip, draw);
    }
    sources.set(ShaderFile::Sky, text);
    sources
}

#[test]
#[ignore = "needs a GPU"]
fn skipping_what_cannot_reach_a_pixel_changes_nothing() {
    // A view rolled across the horizon, so it cuts the 2 × 2 quads every way, with every layer
    // on: the sun low with its glow, the moon, stars, card clouds and cirrus; then the same with
    // the card clouds lit by the key light and a nebula (M1 X1 part 2e).
    let size = (161, 121);
    let mut harness = Harness::new(RenderSettings::default(), size);
    harness.sky = tricolor();
    // B rises toward the band's foot, so the card clouds cover the horizon; R and G lean the
    // lit clouds' lobes every way.
    let clouds = harness.texture((64, 16), |u, v| [u, 0.5 * v, v, 1.0]);
    let cirrus = harness.texture((32, 32), |u, v| [v, 0.0, 0.2 + 0.7 * u, 0.8]);
    let nebula = harness.texture((64, 32), |u, v| [u, v, 0.5 * u, 1.0]);
    let painted = harness.upload_clouds(&cloud_material([0.01, 0.02]), &clouds, &cirrus);
    let mut material = cloud_material([0.01, 0.02]);
    material.clouds.shading = CloudShading::Lit;
    material.stars.nebula = Some(AssetId::from_text("00000000-0000-4000-8000-0000000000c3"));
    let maps =
        [(material.clouds.map, &clouds), (material.cirrus.map, &cirrus), (material.stars.nebula, &nebula)];
    let lit = harness.sky_material(&material, &maps);
    let up = Vec3::new(0.3, 1.0, 0.0).normalize();
    harness.camera = Harness::looking(Vec3::new(0.1, 0.05, -1.0), up, 70.0, size);
    let layers = |handle: MaterialHandle| {
        move |packet: &mut FramePacket| {
            packet.sky_material = Some(handle);
            packet.celestial.sun.direction = toward(3.0, 12.0);
            packet.celestial.moon.direction = toward(14.0, -15.0);
            packet.sky_layers.sun = disc(Vec3::new(1.0, 0.7, 0.4), 4.0, Vec3::new(0.5, 0.3, 0.1), 30.0);
            packet.sky_layers.moon = disc(Vec3::ONE, 1.5, Vec3::splat(0.1), 10.0);
            packet.sky_layers.stars = 1.0;
            packet.sky_layers.nebula = crate::Nebula {
                clouds: Vec3::new(0.05, 0.1, 0.3),
                wisps: Vec3::new(0.1, 0.4, 0.4),
                accents: Vec3::new(0.3, 0.1, 0.3),
            };
            packet.sky_layers.clouds = CloudLight {
                lit: Vec3::new(1.0, 0.9, 0.8),
                shade: Vec3::new(0.3, 0.3, 0.5),
                rim: Vec3::splat(0.4),
                coverage: 0.8,
                cirrus: 0.7,
            };
        }
    };
    let read_faces = |harness: &Harness| {
        let cube = harness.renderer.sky().cube_texture();
        let bytes = cube.format().block_copy_size(None).expect("an uncompressed format");
        let faces = std::array::from_fn::<_, { CUBE_FACES as usize }, _>(|face| face as u32);
        read_layers(&harness.gpu, cube, &faces, bytes)
    };
    let mut frames = Vec::new();
    for (handle, name) in [(painted, "painted clouds"), (lit, "lit clouds and a nebula")] {
        // The first frame draws all six cube faces, as does the first after new shaders.
        let faces = harness.renderer.stats().sky.cube_faces;
        harness.renderer.set_shader_sources(&ShaderSources::compiled_in()).expect("the shaders as built");
        let skipping = harness.render(layers(handle));
        let skipping_faces = read_faces(&harness);
        harness.renderer.set_shader_sources(&sources_skipping_nothing()).expect("a valid edit");
        let drawing = harness.render(layers(handle));
        assert_eq!(harness.renderer.stats().sky.cube_faces - faces, 12, "{name}: every face drawn by each");
        assert!(harness.renderer.stats().sky.lit_clouds == (handle == lit), "{name}");
        assert!(skipping == drawing, "{name}: the frame changed");
        assert!(skipping_faces == read_faces(&harness), "{name}: the cube changed");
        frames.push(skipping);
    }
    assert!(frames[0] != frames[1], "the lit clouds and the nebula drew");
    // The view shows the layers above the horizon, and the gradient alone well under it.
    let plain = harness.render(|_| {});
    let changed = plain.iter().zip(&frames[0]).filter(|(a, b)| a != b).count();
    let total = plain.len();
    assert!(changed > total / 4 && changed < total * 3 / 4, "{changed} of {total} pixels drawn over");
}

/// A cube face texel's color, decoded from `Rg11b10Ufloat` or `Rgba16Float`.
fn cube_texels(format: wgpu::TextureFormat, bytes: &[u8]) -> Vec<Vec3> {
    let small_float = |bits: u32, mantissa_bits: u32| {
        let mantissa = bits & ((1 << mantissa_bits) - 1);
        let exponent = (bits >> mantissa_bits) as i32;
        let fraction = mantissa as f32 / (1 << mantissa_bits) as f32;
        if exponent == 0 { fraction * 2f32.powi(-14) } else { (1.0 + fraction) * 2f32.powi(exponent - 15) }
    };
    match format {
        wgpu::TextureFormat::Rg11b10Ufloat => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&texel| {
                let bits = u32::from_le_bytes(texel);
                Vec3::new(
                    small_float(bits & 0x7ff, 6),
                    small_float((bits >> 11) & 0x7ff, 6),
                    small_float(bits >> 22, 5),
                )
            })
            .collect(),
        wgpu::TextureFormat::Rgba16Float => bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|texel| {
                let channel = |i: usize| f16::from_le_bytes([texel[2 * i], texel[2 * i + 1]]).to_f32();
                Vec3::new(channel(0), channel(1), channel(2))
            })
            .collect(),
        other => panic!("unexpected cube format {other:?}"),
    }
}

/// The direction through texel `(x, y)` of cube face `face`, as a cube-map lookup reads it.
fn cube_direction(face: usize, (x, y): (u32, u32), size: u32) -> Vec3 {
    let [right, up, forward] = cube_face_axes(face);
    let (s, t) = ((x as f32 + 0.5) / size as f32 * 2.0 - 1.0, (y as f32 + 0.5) / size as f32 * 2.0 - 1.0);
    (forward + s * right - t * up).normalize()
}

#[test]
#[ignore = "needs a GPU"]
fn the_sky_cube_draws_every_face_first_then_one_a_frame() {
    let size = 32;
    let settings = RenderSettings {
        sky: SkySettings { cube_size: size, ..SkySettings::default() },
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings, (64, 64));
    let first = tricolor();
    let second = SkyGradient {
        zenith: Vec3::new(0.8, 0.1, 0.1),
        horizon: Vec3::new(0.1, 0.8, 0.1),
        ground: Vec3::new(0.1, 0.1, 0.8),
    };
    let read_faces = |harness: &Harness| {
        let cube = harness.renderer.sky().cube_texture();
        let bytes = cube.format().block_copy_size(None).expect("an uncompressed format");
        (0..CUBE_FACES)
            .map(|face| cube_texels(cube.format(), &read_texture(&harness.gpu, cube, face, bytes)))
            .collect::<Vec<_>>()
    };
    let matches = |texels: &[Vec3], face: usize, sky: &SkyGradient| {
        texels.iter().enumerate().all(|(index, texel)| {
            let dir = cube_direction(face, (index as u32 % size, index as u32 / size), size);
            // The gradient's √elevation is steep just over the horizon, where a direction's last
            // bits move the color most: those texels are left out.
            if dir.y.abs() < 0.02 {
                return true;
            }
            // Rg11b10 keeps 6 mantissa bits in red and green and 5 in blue, which the GPU may
            // truncate: within one step, 3.2% of the value.
            let expected = sky_color(sky, dir);
            (*texel - expected).abs().max_element() < 0.032 * expected.max_element() + 2e-3
        })
    };
    // The first frame draws all six faces, each as a lookup would see it.
    harness.sky = first;
    harness.render(|_| {});
    let faces = read_faces(&harness);
    for (face, texels) in faces.iter().enumerate() {
        assert!(matches(texels, face, &first), "face {face} holds the sky");
    }
    assert_eq!(harness.renderer.stats().sky.cube_faces, 6);
    // Then one face a frame, in order: after frame k of the new sky, faces 0..k hold it.
    harness.sky = second;
    for frame in 1..=CUBE_FACES as usize {
        harness.render(|_| {});
        assert_eq!(harness.renderer.stats().sky.last_face, Some((frame - 1) as u8));
        let faces = read_faces(&harness);
        for (face, texels) in faces.iter().enumerate() {
            let sky = if face < frame { &second } else { &first };
            assert!(matches(texels, face, sky), "frame {frame}: face {face}");
        }
    }
}

/// M6 line 51: the cube draws no face while what it's drawn from stands still, nor for what it doesn't draw (the
/// stars, the discs, the optics); a change draws all six in turn from +X, then none; and a face drawn again from
/// the same inputs is the same face, so the cube that has caught up holds, to the byte, what a fresh renderer's
/// first frame draws of the same sky.
#[test]
#[ignore = "needs a GPU"]
fn the_sky_cube_draws_no_face_while_the_sky_stands_still() {
    let size = 32;
    let settings = RenderSettings {
        sky: SkySettings { cube_size: size, ..SkySettings::default() },
        ..RenderSettings::default()
    };
    let new_harness = || {
        let mut harness = Harness::new(settings, (64, 64));
        harness.sky = tricolor();
        let cirrus = harness.texture((16, 16), |u, v| [u, 0.0, v, 1.0]);
        let clouds = harness.texture((16, 16), |u, v| [v, 0.0, u, u]);
        let handle = harness.upload_clouds(&cloud_material([0.01, 0.02]), &clouds, &cirrus);
        (harness, handle, [clouds, cirrus])
    };
    let (mut harness, handle, maps) = new_harness();
    let sky = |handle: MaterialHandle, seconds: f64, stars: f32| {
        move |packet: &mut FramePacket| {
            packet.time_seconds = seconds;
            packet.sky_material = Some(handle);
            packet.sky_layers.clouds =
                CloudLight { lit: Vec3::X, cirrus: 0.8, coverage: 0.6, ..CloudLight::default() };
            packet.sky_layers.stars = stars;
            packet.sky_layers.sun = disc(Vec3::ONE, 5.0 + stars, Vec3::splat(0.2), 20.0);
            packet.celestial.sphere = Quat::from_rotation_y(stars);
        }
    };
    let read_faces = |harness: &Harness| {
        let cube = harness.renderer.sky().cube_texture();
        let bytes = cube.format().block_copy_size(None).expect("an uncompressed format");
        let faces = std::array::from_fn::<_, { CUBE_FACES as usize }, _>(|face| face as u32);
        read_layers(&harness.gpu, cube, &faces, bytes)
    };
    let faces = |harness: &Harness| {
        let stats = harness.renderer.stats().sky;
        (stats.cube_faces, stats.last_face)
    };
    harness.render(sky(handle, 0.0, 0.0));
    assert_eq!(faces(&harness), (6, Some(5)), "the first frame fills the cube");
    // The same sky, then one whose stars, sun disc and turn of the celestial sphere change, none of which the cube
    // draws: no face.
    for stars in [0.0, 0.0, 0.0, 0.5, 0.9] {
        harness.render(sky(handle, 0.0, stars));
        assert_eq!(faces(&harness), (6, None), "the sky stands still for the cube, stars at {stars}");
    }
    // The clouds drift a step: all six in turn, from +X, then none while the sky holds.
    for face in 0..CUBE_FACES as u8 {
        harness.render(sky(handle, 1.0, 0.9));
        assert_eq!(faces(&harness), (7 + u64::from(face), Some(face)), "the turn after a change");
    }
    for _ in 0..3 {
        harness.render(sky(handle, 1.0, 0.9));
        assert_eq!(faces(&harness), (12, None), "caught up");
    }
    // The same sky drawn whole on a fresh renderer's first frame: every face the same, to the byte.
    let turned = read_faces(&harness);
    let (mut fresh, fresh_handle, _fresh_maps) = new_harness();
    fresh.render(sky(fresh_handle, 1.0, 0.0));
    assert!(read_faces(&fresh) == turned, "a face drawn again from the same inputs is the same face");
    // A change two faces in: all six again, going on from the third, as a sky that moves every frame turns.
    harness.render(sky(handle, 2.0, 0.9));
    harness.render(sky(handle, 2.0, 0.9));
    harness.render(sky(handle, 3.0, 0.9));
    assert_eq!(faces(&harness), (15, Some(2)));
    for face in [3, 4, 5, 0, 1] {
        harness.render(sky(handle, 3.0, 0.9));
        assert_eq!(faces(&harness).1, Some(face));
    }
    harness.render(sky(handle, 3.0, 0.9));
    assert_eq!(faces(&harness), (20, None), "caught up again");
    // The clouds' map written over in place, as hot reload writes it: its group is the same object, yet all six are
    // drawn again from the new map, in turn, then none.
    let still = read_faces(&harness);
    let clouds = cloud_material([0.01, 0.02]).clouds.map.expect("a map");
    let bytes = texels((16, 16), |u, v| [1.0 - v, 0.5, u, 1.0 - u]);
    let tail =
        TextureTail { texture: Texture { desc: texels_desc((16, 16)), levels: vec![&bytes] }, above: 0 };
    harness.renderer.rewrite_texture_tail(clouds, &maps[0], &tail).expect("rewritten");
    for face in 0..CUBE_FACES as u8 {
        harness.render(sky(handle, 3.0, 0.9));
        assert_eq!(faces(&harness), (21 + u64::from(face), Some(face)), "the turn after a rewrite");
    }
    harness.render(sky(handle, 3.0, 0.9));
    assert_eq!(faces(&harness), (26, None), "caught up with the new map");
    let rewritten = read_faces(&harness);
    assert!(rewritten != still, "the faces show the new map");
}

/// What a sky doesn't draw redraws no face of its cube: without a storm nothing in it stands in the world, so the
/// camera moves under it freely, and clouds with no coverage drift unseen. Under a deck, which does stand in the
/// world, the camera's move is a change.
#[test]
#[ignore = "needs a GPU"]
fn the_sky_cube_draws_no_face_for_a_layer_that_is_not_there() {
    let settings = RenderSettings {
        sky: SkySettings { cube_size: 32, ..SkySettings::default() },
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings, (64, 64));
    harness.sky = tricolor();
    let cirrus = harness.texture((16, 16), |u, v| [u, 0.0, v, 1.0]);
    let clouds = harness.texture((16, 16), |u, v| [v, 0.0, u, u]);
    let mut material = cloud_material([0.01, 0.02]);
    material.clouds.scroll = [0.01, 0.0];
    let handle = harness.upload_clouds(&material, &clouds, &cirrus);
    let frame = |harness: &mut Harness, metres: f32, seconds: f64, cover: f32| {
        let eye = Vec3::new(metres, 0.0, -metres);
        harness.camera = CameraData::look_at(eye, eye + Vec3::NEG_Z, Vec3::Y, 0.9, 1.0, 0.05);
        harness.render(|packet| {
            packet.time_seconds = seconds;
            packet.sky_material = Some(handle);
            packet.storm = storm(cover, 7);
        });
        harness.renderer.stats().sky.last_face
    };
    assert_eq!(frame(&mut harness, 0.0, 0.0, 0.0), Some(5), "the first frame fills the cube");
    for metres in [1.0, 2.0, 40.0] {
        assert_eq!(frame(&mut harness, metres, 0.0, 0.0), None, "the camera {metres} m on under a clear sky");
    }
    for seconds in [1.0, 2.0] {
        assert_eq!(frame(&mut harness, 40.0, seconds, 0.0), None, "clouds with no coverage, {seconds} s on");
    }
    for face in 0..CUBE_FACES as u8 {
        assert_eq!(frame(&mut harness, 40.0, 2.0, 1.0), Some(face), "the deck came in");
    }
    assert_eq!(frame(&mut harness, 40.0, 2.0, 1.0), None, "and stands still");
    assert_eq!(frame(&mut harness, 41.0, 2.0, 1.0), Some(0), "the camera moved under the deck");
}

/// Samples `cube` the way its readers will, through a cube view: a `width` × `height`
/// equirectangular panorama (u around +Y from +X toward +Z, v down from +Y), in `Rgba16Float`.
fn panorama(gpu: &GpuContext, cube: &wgpu::TextureView, (width, height): (u32, u32)) -> Vec<Vec3> {
    let device = gpu.device();
    let source = format!(
        "@group(0) @binding(0) var cube: texture_cube<f32>;
        @group(0) @binding(1) var cube_sampler: sampler;
        @vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {{
            let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
            return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
        }}
        @fragment fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {{
            let theta = position.y / {height}.0 * 3.14159265;
            let phi = position.x / {width}.0 * 6.28318531;
            let dir = vec3<f32>(sin(theta) * cos(phi), cos(theta), sin(theta) * sin(phi));
            return vec4<f32>(textureSampleLevel(cube, cube_sampler, dir, 0.0).rgb, 1.0);
        }}"
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let format = wgpu::TextureFormat::Rgba16Float;
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(cube) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
        ],
    });
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
    gpu.queue().submit([encoder.finish()]);
    cube_texels(format, &read_texture(gpu, &target, 0, 8))
}

#[test]
#[ignore = "needs a GPU"]
fn the_sky_cube_reads_back_as_the_sky_through_a_cube_view() {
    let settings = RenderSettings {
        sky: SkySettings { cube_size: 32, ..SkySettings::default() },
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings, (64, 64));
    harness.sky = tricolor();
    harness.render(|_| {});
    let size = (64, 32);
    let texels = panorama(&harness.gpu, harness.renderer.sky().cube_view(), size);
    let sky = tricolor();
    for (index, texel) in texels.iter().enumerate() {
        let (x, y) = (index as u32 % size.0, index as u32 / size.0);
        let (theta, phi) = ((y as f32 + 0.5) / size.1 as f32 * PI, (x as f32 + 0.5) / size.0 as f32 * TAU);
        let dir = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
        // Bilinear filtering of a 32² face rounds the gradient's corner at the horizon off.
        if dir.y.abs() < 0.12 {
            continue;
        }
        let expected = sky_color(&sky, dir);
        let error = (*texel - expected).abs().max_element();
        assert!(
            error < 0.04 * expected.max_element() + 0.01,
            "({x}, {y}) toward {dir}: {texel} vs {expected}"
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_sky_cube_keeps_glows_but_not_discs() {
    let size = 64;
    let settings = RenderSettings {
        sky: SkySettings { cube_size: size, ..SkySettings::default() },
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings, (64, 64));
    // The sun straight along +X with a big disc: the +X face's center would be all disc.
    let material = SkyMaterial {
        sun: sapphire_assets::material::Disc { size: 30.0, softness: 0.0 },
        ..SkyMaterial::default()
    };
    material.validate().expect("valid");
    let handle = harness.sky_material(&material, &[]);
    harness.render(|packet| {
        packet.sky_material = Some(handle);
        packet.celestial.sun = DirectionalLight { direction: Vec3::NEG_X, ..DirectionalLight::default() };
        packet.sky_layers.sun = disc(Vec3::ONE, 50.0, Vec3::new(0.25, 0.0, 0.0), 60.0);
    });
    let cube = harness.renderer.sky().cube_texture();
    let bytes = cube.format().block_copy_size(None).expect("uncompressed");
    let face = cube_texels(cube.format(), &read_texture(&harness.gpu, cube, 0, bytes));
    // The texel just above the +X face's center: the glow's center and core (the CPU twin of the
    // shader's), and none of the disc's 50.
    let (x, y) = (size / 2, size / 2 - 1);
    let texel = face[(y * size + x) as usize];
    let expected = glow(cube_direction(0, (x, y), size), Vec3::X, 0.25, 60f32.to_radians());
    assert!((texel.x - expected).abs() < 0.035 * expected, "{texel} vs a glow of {expected}");
    assert!(texel.y < 1e-3 && texel.z < 1e-3);
}

#[test]
#[ignore = "needs a GPU"]
fn a_handle_that_is_no_sky_material_draws_the_default_sky() {
    let mut harness = Harness::new(RenderSettings::default(), (64, 64));
    harness.sky = tricolor();
    let plain = harness.render(|_| {});
    let unknown = harness.render(|packet| packet.sky_material = Some(MaterialHandle::from_raw(999)));
    assert_eq!(plain, unknown);
    assert_eq!(harness.renderer.stats().sky.ignored_materials, 1);
}

#[test]
#[ignore = "needs a GPU"]
fn fog_light_respects_the_actual_sky_cube_format() {
    let settings = RenderSettings {
        sky: SkySettings { cube_size: 32, cube_interval: 1, ..SkySettings::default() },
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings, (64, 64));
    let format = harness.renderer.sky().cube_texture().format();
    let packed = format == wgpu::TextureFormat::Rg11b10Ufloat;
    let render = |harness: &mut Harness, color: f32| {
        harness.render(|packet| {
            packet.fog.near = crate::FogLayer { color: Vec3::splat(color), density: 0.001, start: 0.0 };
        });
    };
    let read_face = |harness: &Harness, face| {
        let cube = harness.renderer.sky().cube_texture();
        let bytes = format.block_copy_size(None).expect("an uncompressed format");
        read_texture(&harness.gpu, cube, face, bytes)
    };
    let check_finite_lit = |harness: &Harness| {
        for face in 0..CUBE_FACES {
            let bytes = read_face(harness, face);
            // Inspect raw exponent fields. The existing display decoder is not a finite oracle
            // for exponent 31 in the packed format.
            if packed {
                let texels = bytes.as_chunks::<4>().0;
                assert!(texels.iter().any(|&texel| u32::from_le_bytes(texel) != 0));
                assert!(texels.iter().all(|&texel| {
                    let word = u32::from_le_bytes(texel);
                    ((word >> 6) & 31) != 31 && ((word >> 17) & 31) != 31 && (word >> 27) != 31
                }));
            } else {
                let texels = bytes.as_chunks::<8>().0;
                let rgb = |texel: &[u8; 8], channel: usize| {
                    u16::from_le_bytes([texel[2 * channel], texel[2 * channel + 1]])
                };
                assert!(texels.iter().any(|texel| rgb(texel, 0) != 0));
                assert!(texels.iter().all(|texel| (0..3).all(|i| rgb(texel, i) & 0x7c00 != 0x7c00)));
            }
        }
    };
    render(&mut harness, 65_500.0);
    assert_eq!(harness.renderer.stats().fog.unsupported_profile, packed);
    if packed {
        // The first frame writes all faces. On the packed target, admission substituted
        // clear atmosphere over the black sky before any of those faces were drawn.
        assert!((0..CUBE_FACES).all(|face| read_face(&harness, face).iter().all(|&b| b == 0)));
    } else {
        check_finite_lit(&harness);
    }
    // Recover to an accepted profile and refresh each face using the existing schedule.
    for _ in 0..CUBE_FACES {
        render(&mut harness, 64_000.0);
        assert!(!harness.renderer.stats().fog.unsupported_profile);
    }
    check_finite_lit(&harness);
}

/// A storm deck over the shipped storm's numbers (`content/weather/presets.weather.ron`), in a zone seeded `seed`
/// at half past noon (each hour's cells stand whole in its middle), in still air and with no flash.
fn storm(cover: f32, seed: u64) -> StormSky {
    StormSky::new(StormDeck { cover, base: 650.0, darkness: 0.55, drift: 1.2 }, seed, 12.5, Vec3::ZERO)
}

/// The share of pixels whose colors differ between two images by more than a step of 8-bit sRGB.
fn changed(a: &[Vec3], b: &[Vec3]) -> f32 {
    let moved = a.iter().zip(b).filter(|(a, b)| (**a - **b).abs().max_element() > 1.0 / 255.0).count();
    moved as f32 / a.len() as f32
}

/// The storm deck (M6 Y4) draws only with a cover, through the sky's storm variants, which a storm no load
/// declared builds at its first frame and never again; a frame with no storm draws exactly the plain sky,
/// before the storm and after it.
#[test]
#[ignore = "needs a GPU"]
fn the_storm_deck_draws_with_its_cover_and_leaves_the_plain_sky_alone() {
    let mut harness = Harness::new(RenderSettings::default(), (160, 120));
    harness.sky = tricolor();
    harness.look(Vec3::new(0.0, 0.5, -1.0), 70.0);
    let sun = key_light(toward(40.0, 30.0));
    let plain = harness.render(|packet| packet.sun = sun);
    let stats = harness.renderer.stats();
    assert!(!stats.sky.storm);
    assert_eq!(stats.sky.pipelines, 6, "no storm variant yet");
    // A deck with no cover is no storm: the plain variants, the same pixels.
    let uncovered = harness.render(|packet| (packet.sun, packet.storm) = (sun, storm(0.0, 7)));
    assert_eq!(plain, uncovered);
    assert_eq!(harness.renderer.stats().sky.pipelines, 6);
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    let stormy = harness.render(|packet| (packet.sun, packet.storm) = (sun, storm(1.0, 7)));
    let stats = harness.renderer.stats();
    assert!(stats.sky.storm, "the deck drew");
    assert_eq!(stats.sky.pipelines, 12, "the storm's variants, into the main pass and the cube");
    assert!(stats.pipelines.first_use_builds > builds, "built as first uses, with no load declaring them");
    // The deck over the upper half: most of it moved off the gradient.
    let half = plain.len() / 2;
    let moved = changed(&plain[..half], &stormy[..half]);
    assert!(moved > 0.6, "the deck covers the sky above: {moved}");
    // Again: nothing more to build, and the same pixels (the deck drifts with no wind by none).
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    let again = harness.render(|packet| (packet.sun, packet.storm) = (sun, storm(1.0, 7)));
    assert_eq!(harness.renderer.stats().pipelines.first_use_builds, builds);
    assert_eq!(stormy, again);
    // And the storm gone, the plain sky exactly.
    let after = harness.render(|packet| packet.sun = sun);
    assert_eq!(plain, after);
    assert!(!harness.renderer.stats().sky.storm);
}

/// A load that declares a storm (`PipelineInventory::storm_sky`, M6 Y4) builds the sky's storm variants off the
/// frame, so its first stormy frame builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn a_declared_storm_builds_nothing_at_its_first_frame() {
    let mut harness = Harness::new(RenderSettings::default(), (64, 64));
    harness.sky = tricolor();
    harness.render(|_| {});
    let built =
        harness.renderer.prewarm(&PipelineInventory { storm_sky: true, ..PipelineInventory::default() });
    assert!(built > 0, "the declaration builds the storm's variants");
    assert_eq!(harness.renderer.stats().sky.pipelines, 12);
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    harness.render(|packet| packet.storm = storm(1.0, 7));
    let stats = harness.renderer.stats();
    assert!(stats.sky.storm);
    assert_eq!(stats.pipelines.first_use_builds, builds, "no first use");
    assert_eq!(
        harness.renderer.prewarm(&PipelineInventory { storm_sky: true, ..PipelineInventory::default() }),
        0
    );
}

/// A strike under the deck (M6 W8b's flash, `StormSky::light`) lights it from within: brighter toward the
/// strike than the same deck with none.
#[test]
#[ignore = "needs a GPU"]
fn a_strike_under_the_deck_lights_it_from_within() {
    let mut harness = Harness::new(RenderSettings::default(), (160, 120));
    harness.sky = tricolor();
    harness.look(Vec3::new(0.0, 0.4, -1.0), 70.0);
    let dark = harness.render(|packet| packet.storm = storm(1.0, 7));
    let lit = harness.render(|packet| {
        packet.storm = storm(1.0, 7);
        packet.storm.light(Vec3::ZERO, std::iter::once((Vec3::new(0.0, 0.0, -400.0), 0.7)));
    });
    assert!(harness.renderer.stats().sky.storm);
    let half = dark.len() / 2;
    let (dark, lit) = (total(&dark[..half]), total(&lit[..half]));
    assert!(lit > dark * 1.2, "the flash lifts the deck: {lit} vs {dark}");
}

/// The storm cells (M6 Y4) stand on the horizon where the zone's seed and the hour put them, as many as the
/// tier's sky draws: a tier that draws none shows the deck alone there.
#[test]
#[ignore = "needs a GPU"]
fn storm_cells_stand_on_the_horizon_as_many_as_the_tier_draws() {
    let seed =
        (0..64).find(|&seed| storm(1.0, seed).cells[0].height > 0.1).expect("a seed with a tall first cell");
    let cell = storm(1.0, seed).cells[0];
    let forward = Vec3::new(cell.azimuth.sin(), 0.06, -cell.azimuth.cos());
    let images = [4, 0].map(|cells| {
        let settings = RenderSettings {
            sky: SkySettings { storm_cells: cells, ..SkySettings::default() },
            ..RenderSettings::default()
        };
        let mut harness = Harness::new(settings, (160, 120));
        harness.sky = tricolor();
        harness.look(forward, 20.0);
        let image = harness.render(|packet| packet.storm = storm(1.0, seed));
        let stats = harness.renderer.stats().sky;
        assert!(stats.storm);
        assert_eq!(stats.storm_cells, storm(1.0, seed).cells_drawn(cells as usize) as u32);
        image
    });
    let moved = changed(&images[0], &images[1]);
    assert!(moved > 0.04, "the cell stands in front of the deck's horizon: {moved}");
}

/// A wide cell samples many billows across the top. A nearly transparent deck
/// keeps the crown visible in the strip above the unperturbed tower.
#[test]
#[ignore = "needs a GPU"]
fn storm_billows_can_rise_above_the_tallest_base() {
    let (width, height) = (160, 128);
    let mut harness = Harness::new(RenderSettings::default(), (width, height));
    harness.sky = tricolor();
    harness.look(-toward(12.0, 0.0), 6.0);
    let mut sky = storm(0.01, 0);
    sky.cells = Default::default();
    let plain = harness.render(|packet| packet.storm = sky);
    sky.cells[0].height = super::storm::MAX_CELL_HEIGHT;
    sky.cells[0].half_width = 0.5;
    let drawn = harness.render(|packet| packet.storm = sky);
    let direction = harness.directions();
    let mut highest = 0.0_f32;
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) as usize;
            if (drawn[i] - plain[i]).abs().max_element() > 0.02 {
                highest = highest.max(direction(x, y).y);
            }
        }
    }
    // The maximum is 0.218 with half a pixel of filtering.
    assert!((0.202..0.219).contains(&highest), "crown at {highest}");
}

/// The angle in degrees between unit directions `a` and `b`, as the sky shader measures it.
fn degrees_between(a: Vec3, b: Vec3) -> f32 {
    a.cross(b).length().atan2(a.dot(b)).to_degrees()
}

/// Every face of `harness`'s sky cube, as stored.
fn cube_faces(harness: &Harness) -> Vec<Vec<u8>> {
    let cube = harness.renderer.sky().cube_texture();
    let bytes = cube.format().block_copy_size(None).expect("an uncompressed format");
    let faces = std::array::from_fn::<_, { CUBE_FACES as usize }, _>(|face| face as u32);
    read_layers(&harness.gpu, cube, &faces, bytes)
}

/// The layers skipped under a whole storm deck (M6 W4c, `SkySettings::deck_skip`): a view rolled across the deck's
/// gap over the horizon, so whole and partly covered quads meet every way, with every layer the deck can hide on
/// (the sun low with its glow and disc, the moon, stars, lit card clouds, cirrus and the storm's cells), draws the
/// same frames and the same cube with the skip as without it, byte for byte. The counters find the sky's pixels
/// and those in quads the deck covers whole, a share of them, and none under no storm.
#[test]
#[ignore = "needs a GPU"]
fn skipping_the_layers_under_a_whole_deck_changes_nothing() {
    let size = (161, 121);
    let seed =
        (0..64).find(|&seed| storm(1.0, seed).cells[0].height > 0.1).expect("a seed with a tall first cell");
    let cell = storm(1.0, seed).cells[0];
    let draw = |settings: RenderSettings, stormy: bool, frames: usize| {
        let mut harness = Harness::new(settings, size);
        harness.sky = tricolor();
        let clouds = harness.texture((64, 16), |u, v| [u, 0.5 * v, v, 1.0]);
        let cirrus = harness.texture((32, 32), |u, v| [v, 0.0, 0.2 + 0.7 * u, 0.8]);
        let mut material = cloud_material([0.01, 0.02]);
        material.clouds.shading = CloudShading::Lit;
        let handle = harness.upload_clouds(&material, &clouds, &cirrus);
        // Toward the first cell, a little up, so the view holds the cells, the gap and the whole deck over them.
        let forward = Vec3::new(cell.azimuth.sin(), 0.35, -cell.azimuth.cos());
        let up = Vec3::new(0.3, 1.0, 0.0).normalize();
        harness.camera = Harness::looking(forward, up, 70.0, size);
        let fill = |packet: &mut FramePacket| {
            packet.sky_material = Some(handle);
            packet.celestial.sun.direction = toward(3.0, cell.azimuth.to_degrees() + 12.0);
            packet.celestial.moon.direction = toward(30.0, cell.azimuth.to_degrees() - 15.0);
            packet.sky_layers.sun = disc(Vec3::new(1.0, 0.7, 0.4), 4.0, Vec3::new(0.5, 0.3, 0.1), 30.0);
            packet.sky_layers.moon = disc(Vec3::ONE, 1.5, Vec3::splat(0.1), 10.0);
            packet.sky_layers.stars = 1.0;
            packet.sky_layers.clouds = CloudLight {
                lit: Vec3::new(1.0, 0.9, 0.8),
                shade: Vec3::new(0.3, 0.3, 0.5),
                rim: Vec3::splat(0.4),
                coverage: 0.8,
                cirrus: 0.7,
            };
            if stormy {
                packet.storm = storm(1.0, seed);
            }
        };
        let images: Vec<Vec<Vec3>> = (0..frames).map(|_| harness.render(fill)).collect();
        let stats = harness.renderer.stats();
        (images, cube_faces(&harness), stats)
    };
    let skipping = RenderSettings::default();
    assert!(skipping.sky.deck_skip, "the tiers' and the goldens' sky skips");
    let drawing = RenderSettings { sky: SkySettings { deck_skip: false, ..skipping.sky }, ..skipping };
    let (skipped, skipped_faces, stats) = draw(skipping, true, 2);
    let (drawn, drawn_faces, _) = draw(drawing, true, 2);
    assert!(stats.sky.storm && stats.sky.storm_cells > 0 && stats.sky.lit_clouds, "{:?}", stats.sky);
    assert!(skipped == drawn, "the frames changed");
    assert!(skipped_faces == drawn_faces, "the cube changed");
    let (clear, ..) = draw(skipping, false, 1);
    let moved = changed(&clear[0], &skipped[0]);
    assert!(moved > 0.3 && moved < 0.95, "the deck covers the upper sky, not all of it: {moved}");
    // The counters, a few frames late: every pixel is sky here.
    let counting = RenderSettings { measure_sky_deck: true, ..skipping };
    let counted = draw(counting, true, 8).2.measured;
    let total = size.0 * size.1;
    assert!(counted.frame > 0 && counted.sky_pixels == total, "{counted:?}");
    let whole = counted.sky_pixels_whole_deck;
    assert!(
        whole > total / 4 && whole < total * 9 / 10,
        "{whole} of {total} under a whole deck: {counted:?}"
    );
    let clear = draw(counting, false, 8).2.measured;
    assert!(clear.sky_pixels == total && clear.sky_pixels_whole_deck == 0, "{clear:?}");
}

/// The centre column of a frame from `harness`: each row's direction's angle from `about`, and the light the
/// optics added over `plain` there.
fn column(harness: &Harness, about: Vec3, plain: &[Vec3], drawn: &[Vec3]) -> Vec<(f32, Vec3)> {
    let (width, height) = harness.size;
    let x = width / 2;
    (0..height)
        .map(|y| {
            let at = (y * width + x) as usize;
            (degrees_between(harness.direction(x, y), about), drawn[at] - plain[at])
        })
        .collect()
}

/// The largest angle between neighboring rows of a column: a pixel.
fn row_pixel(rows: &[(f32, Vec3)]) -> f32 {
    rows.windows(2).map(|pair| (pair[0].0 - pair[1].0).abs()).fold(0.0, f32::max)
}

/// The bows' widths, violet to red: `sky.wgsl`'s `BOW_WIDTH`, 2° and 3.5°.
const PRIMARY_WIDTH: f32 = 2.0;
const SECONDARY_WIDTH: f32 = 3.5;

/// The rainbow (M6 V11) stands where the CPU's model of it does, to a pixel: the primary's red outer edge at 42°
/// about the antisolar point, red outermost and violet in; the secondary's red inner edge at 51°, its colors
/// reversed; the sky between them darker (Alexander's band). Drawn through the optics' variants, built at first
/// use; without one the plain sky exactly.
#[test]
#[ignore = "needs a GPU"]
fn the_rainbow_stands_at_its_angles_to_a_pixel() {
    let mut harness = Harness::new(RenderSettings::default(), (96, 240));
    harness.sky = tricolor();
    harness.look(-toward(40.0, 0.0), 40.0);
    let antisolar = -toward(-5.0, 0.0);
    let plain = harness.render(|_| {});
    assert_eq!(harness.renderer.stats().sky.pipelines, 6);
    let bow = crate::Rainbow { strength: 1.0, antisolar };
    let drawn = harness.render(|packet| packet.sky_optics.rainbow = bow);
    let stats = harness.renderer.stats().sky;
    assert!(stats.rainbow && !stats.halo && !stats.aurora && !stats.moon_phase);
    assert_eq!(stats.pipelines, 10, "the optics' variants, in the main pass alone");
    let rows = column(&harness, antisolar, &plain, &drawn);
    let pixel = row_pixel(&rows);
    assert!(pixel < 0.25, "rows a fifth of a degree apart: {pixel}");
    let within = |angle: f32, from: f32, to: f32| angle > from + pixel && angle < to - pixel;
    let (mut primary, mut secondary, mut between) = (0, 0, 0);
    for &(angle, added) in &rows {
        if within(angle, PRIMARY_BOW - PRIMARY_WIDTH, PRIMARY_BOW) {
            primary += 1;
            assert!(added.max_element() > 0.03, "the primary at {angle}°: {added}");
        } else if within(angle, PRIMARY_BOW, SECONDARY_BOW) {
            between += 1;
            assert!(added.max_element() < 0.0, "Alexander's band at {angle}°: {added}");
        } else if within(angle, SECONDARY_BOW, SECONDARY_BOW + SECONDARY_WIDTH) {
            secondary += 1;
            assert!(added.max_element() > 0.01, "the secondary at {angle}°: {added}");
        }
    }
    assert!(primary > 6 && between > 30 && secondary > 12, "{primary}, {between}, {secondary} rows");
    // Its hues: red at the primary's outer edge and the secondary's inner one, violet at the far sides.
    let near = |target: f32| {
        rows.iter().min_by(|a, b| (a.0 - target).abs().total_cmp(&(b.0 - target).abs())).expect("rows").1
    };
    let (outer, inner) = (near(PRIMARY_BOW - 0.3), near(PRIMARY_BOW - PRIMARY_WIDTH + 0.3));
    assert!(outer.x > outer.z && inner.z > inner.x, "red outside, violet inside: {outer}, {inner}");
    let (inner, outer) = (near(SECONDARY_BOW + 0.4), near(SECONDARY_BOW + SECONDARY_WIDTH - 0.3));
    assert!(outer.z > outer.x && inner.x > inner.z, "the secondary reversed: {inner}, {outer}");
    // And gone, the plain sky exactly.
    assert_eq!(harness.render(|_| {}), plain);
    assert!(!harness.renderer.stats().sky.rainbow);
}

/// Move the inner violet edge across a pixel. Its green rises from the white
/// glow's 0.18 share to violet's 0.30. A hard glow cutoff leaves a dark step.
#[test]
#[ignore = "needs a GPU"]
fn the_rainbows_inner_glow_fades_across_a_pixel() {
    for height in [120, 240] {
        let width = 96;
        let mut harness = Harness::new(RenderSettings::default(), (width, height));
        harness.sky = tricolor();
        harness.look(-toward(40.0, 0.0), 40.0);
        let (x, y) = (width / 2, height / 2);
        let pixel = (harness.direction(x, y) - harness.direction(x, y + 1)).length();
        let dir = harness.direction(x, y);
        let edge = (PRIMARY_BOW - PRIMARY_WIDTH).to_radians();
        let mut samples = Vec::new();
        for step in -4..=4 {
            let angle = edge + step as f32 * pixel / 8.0;
            let antisolar = Quat::from_rotation_x(-angle) * dir;
            let image = harness
                .render(|packet| packet.sky_optics.rainbow = crate::Rainbow { strength: 1.0, antisolar });
            samples.push(image[(y * width + x) as usize].y);
        }
        assert!(samples[8] > samples[0] + 0.02, "{height}: {samples:?}");
        assert!(samples.windows(2).all(|p| (p[1] - p[0]).abs() < 0.025), "{height}: {samples:?}");
    }
}

/// The halo (M6 V11) rings the sun at 22° to a pixel, its inner edge warm and sharp, nothing inside it; at night
/// it rings the moon instead, fainter.
#[test]
#[ignore = "needs a GPU"]
fn the_halo_rings_its_body_at_22_degrees() {
    let mut harness = Harness::new(RenderSettings::default(), (96, 240));
    harness.sky = tricolor();
    harness.look(-toward(40.0, 0.0), 40.0);
    let sun = toward(25.0, 0.0);
    let day = |packet: &mut FramePacket| {
        packet.celestial.sun.direction = sun;
        packet.sky_layers.sun = disc(Vec3::ONE, 20.0, Vec3::ZERO, 0.0);
    };
    let plain = harness.render(day);
    let drawn = harness.render(|packet| {
        day(packet);
        packet.sky_optics.halo = 1.0;
    });
    assert!(harness.renderer.stats().sky.halo);
    let rows = column(&harness, -sun, &plain, &drawn);
    let pixel = row_pixel(&rows);
    let step = 1.5 / 255.0;
    let (mut inside, mut ring) = (0, 0);
    for &(angle, added) in &rows {
        if angle > 8.0 && angle < HALO_RING - pixel {
            inside += 1;
            assert!(added.abs().max_element() < step, "nothing inside the ring at {angle}°: {added}");
        } else if angle > HALO_RING + pixel && angle < HALO_RING + 0.5 {
            ring += 1;
            assert!(added.x > 0.08 && added.x > added.z * 1.1, "the warm inner edge at {angle}°: {added}");
        } else if angle > HALO_RING + 0.5 && angle < HALO_RING + 1.5 {
            assert!(added.x > 0.01, "fading out at {angle}°: {added}");
        } else if angle > HALO_RING + 2.2 {
            assert!(added.abs().max_element() < step, "faded out at {angle}°: {added}");
        }
    }
    assert!(inside > 50 && ring > 0, "{inside}, {ring} rows");
    // Set, the moon's: a fainter ring about it.
    let moon = toward(25.0, 0.0);
    let night = |packet: &mut FramePacket| {
        packet.celestial.sun.direction = toward(-20.0, 180.0);
        packet.celestial.moon.direction = moon;
        packet.sky_layers.moon = disc(Vec3::ONE, 2.0, Vec3::ZERO, 0.0);
    };
    let plain = harness.render(night);
    let drawn = harness.render(|packet| {
        night(packet);
        packet.sky_optics.halo = 1.0;
    });
    let rows = column(&harness, -moon, &plain, &drawn);
    let ring: Vec<Vec3> = rows
        .iter()
        .filter(|(angle, _)| *angle > HALO_RING + pixel && *angle < HALO_RING + 1.0)
        .map(|row| row.1)
        .collect();
    assert!(ring.len() > 2 && ring.iter().all(|added| added.x > 0.005 && added.x < 0.05), "{ring:?}");
    // A new moon's light rings nothing: the plain sky exactly.
    let new = |packet: &mut FramePacket| {
        night(packet);
        packet.sky_layers.moon_phase = crate::MoonPhase(0.5);
    };
    let plain = harness.render(new);
    let drawn = harness.render(|packet| {
        new(packet);
        packet.sky_optics.halo = 1.0;
    });
    assert!(!harness.renderer.stats().sky.halo);
    assert_eq!(drawn, plain);
}

/// The aurora (M6 V11) hangs its curtains in the night sky and draws nothing by day or at share 0: the weather's
/// share gated by the sun (`SkyOptics::new`), the plain sky exactly. Its curtains drift on the presentation clock.
#[test]
#[ignore = "needs a GPU"]
fn the_aurora_shows_only_at_night_and_with_a_share() {
    let mut harness = Harness::new(RenderSettings::default(), (160, 120));
    harness.look(-toward(28.0, 180.0), 70.0);
    let environment = |aurora: f32| sapphire_look::WeatherEnvironment { aurora, ..Default::default() };
    let night = toward(-30.0, 180.0);
    let plain = harness.render(|packet| packet.celestial.sun.direction = night);
    for (sun, share) in [(toward(30.0, 180.0), 1.0), (night, 0.0)] {
        let image = harness.render(|packet| {
            packet.celestial.sun.direction = sun;
            packet.sky_optics = crate::SkyOptics::new(crate::Rainbow::default(), environment(share), -sun);
        });
        let stats = harness.renderer.stats().sky;
        assert!(!stats.aurora, "none with the sun at {sun} and share {share}");
        assert_eq!(stats.pipelines, 6);
        if share == 0.0 {
            assert_eq!(image, plain, "the plain night exactly");
        }
    }
    let lit = |harness: &mut Harness, seconds: f64| {
        harness.render(|packet| {
            packet.celestial.sun.direction = night;
            packet.time_seconds = seconds;
            packet.sky_optics = crate::SkyOptics::new(crate::Rainbow::default(), environment(1.0), -night);
        })
    };
    let curtains = lit(&mut harness, 100.0);
    assert!(harness.renderer.stats().sky.aurora);
    let moved = changed(&plain, &curtains);
    assert!(moved > 0.1, "curtains over a tenth of the frame: {moved}");
    // Green more than violet: their feet are brightest.
    let light = curtains.iter().fold(Vec3::ZERO, |sum, light| sum + *light);
    assert!(light.y > light.x && light.y > light.z, "{light}");
    // A second later they have moved a little; a minute later more.
    let later = lit(&mut harness, 101.0);
    let much_later = lit(&mut harness, 160.0);
    let (a, b) = (changed(&curtains, &later), changed(&curtains, &much_later));
    assert!(a > 0.0 && a < b, "a second {a}, a minute {b}");
}

/// The moon's disc hides the aurora's curtains behind it (M6 V11), as it hides the stars: inside a full moon standing in
/// the curtains every pixel draws as it does with no aurora at all, though the curtains light the same pixels with the
/// moon elsewhere.
#[test]
#[ignore = "needs a GPU"]
fn the_moon_hides_the_aurora_behind_it() {
    let mut harness = Harness::new(RenderSettings::default(), (128, 128));
    // Toward +Z at 35 degrees: in the first band's curtain, above its foot.
    let moon = toward(35.0, 180.0);
    let size = SkyMaterial::default().moon.disc.size;
    harness.look(-moon, size * 2.5);
    let night = toward(-30.0, 180.0);
    let frame = |harness: &mut Harness, share: f32, moon: Vec3| {
        harness.render(|packet| {
            packet.celestial.sun.direction = night;
            packet.celestial.moon.direction = moon;
            packet.sky_layers.moon = disc(Vec3::ONE, 0.2, Vec3::ZERO, 0.0);
            let environment = sapphire_look::WeatherEnvironment { aurora: share, ..Default::default() };
            packet.sky_optics = crate::SkyOptics::new(crate::Rainbow::default(), environment, -night);
        })
    };
    // The moon out of view, toward -Z.
    let away = toward(20.0, 0.0);
    let (dark, curtains) = (frame(&mut harness, 0.0, away), frame(&mut harness, 1.0, away));
    let (moonlit, both) = (frame(&mut harness, 0.0, moon), frame(&mut harness, 1.0, moon));
    assert!(harness.renderer.stats().sky.aurora);
    let radius = (size * 0.5).to_radians();
    let (mut inside, mut lit) = (0, 0);
    for y in 0..harness.size.1 {
        for x in 0..harness.size.0 {
            // Clear of the limb, where the disc's edge lets the sky behind show.
            if (harness.direction(x, y) + moon).length() / radius > 0.85 {
                continue;
            }
            let at = (y * harness.size.0 + x) as usize;
            inside += 1;
            if (curtains[at] - dark[at]).max_element() > 2.0 / 255.0 {
                lit += 1;
            }
            assert_eq!(both[at], moonlit[at], "the moon's face at ({x}, {y}) shows no curtain");
        }
    }
    assert!(inside > 1000 && lit * 2 > inside, "the curtains cross the disc: {lit} of {inside}");
}

/// The moon's phase (M6 V11) lights its face from the side the phase says: every pixel the CPU's hand-computed
/// face calls lit (the face a sphere toward the viewer, the sunlight in its frame) draws bright and every one it
/// calls dark keeps only the faint earthshine, the terminator within its soft band. A full moon draws as before.
#[test]
#[ignore = "needs a GPU"]
fn the_moon_phase_lights_the_face_the_hand_computed_face_does() {
    let mut harness = Harness::new(RenderSettings::default(), (128, 128));
    let moon = toward(20.0, 0.0);
    let size = SkyMaterial::default().moon.disc.size;
    harness.look(-moon, size * 2.5);
    let fill = |packet: &mut FramePacket, phase: f32| {
        packet.celestial.sun.direction = toward(-30.0, 180.0);
        packet.celestial.moon.direction = moon;
        packet.sky_layers.moon = disc(Vec3::ONE, 0.5, Vec3::ZERO, 0.0);
        packet.sky_layers.moon_phase = crate::MoonPhase(phase);
    };
    let full = harness.render(|packet| fill(packet, 0.0));
    assert!(!harness.renderer.stats().sky.moon_phase);
    let radius = (size * 0.5).to_radians();
    let (up, right) = {
        let at = -moon;
        let up = (Vec3::Y - at * at.y).normalize();
        (up, at.cross(up))
    };
    for phase in [0.125, 0.25, 0.35, 0.75] {
        let image = harness.render(|packet| fill(packet, phase));
        assert!(harness.renderer.stats().sky.moon_phase);
        let light = crate::MoonPhase(phase).light();
        let (mut lit, mut dark) = (0, 0);
        for y in 0..harness.size.1 {
            for x in 0..harness.size.0 {
                let offset = (harness.direction(x, y) + moon) / radius;
                let across = Vec3::new(offset.dot(right), offset.dot(up), 0.0);
                // Clear of the limb, where the disc's edge softens it.
                if across.length() > 0.85 {
                    continue;
                }
                let normal = across + Vec3::Z * (1.0 - across.length_squared()).sqrt();
                let facing = normal.dot(light);
                let drawn = image[(y * harness.size.0 + x) as usize];
                if facing > 0.08 {
                    lit += 1;
                    assert!(drawn.x > 0.4, "lit at ({x}, {y}), phase {phase}: {drawn}");
                } else if facing < -0.08 {
                    dark += 1;
                    assert!(
                        drawn.x < 0.04 && drawn.z > 0.03,
                        "earthshine at ({x}, {y}), phase {phase}: {drawn}"
                    );
                }
            }
        }
        assert!(lit > 50 && (dark > 50 || phase == 0.125), "phase {phase}: {lit} lit, {dark} dark");
    }
    assert_eq!(harness.render(|packet| fill(packet, 1.0)), full, "a whole turn is full again");
}

/// A load that declares the optics (`PipelineInventory::sky_optics`, M6 V11) builds their variants off the frame,
/// so its first rainbow builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn declared_optics_build_nothing_at_their_first_frame() {
    let mut harness = Harness::new(RenderSettings::default(), (64, 64));
    harness.sky = tricolor();
    harness.render(|_| {});
    let declared = PipelineInventory { sky_optics: true, ..PipelineInventory::default() };
    assert!(harness.renderer.prewarm(&declared) > 0, "the declaration builds the optics' variants");
    assert_eq!(harness.renderer.stats().sky.pipelines, 10);
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    let bow = crate::Rainbow { strength: 1.0, antisolar: Vec3::NEG_Z };
    harness.render(|packet| packet.sky_optics.rainbow = bow);
    let stats = harness.renderer.stats();
    assert!(stats.sky.rainbow);
    assert_eq!(stats.pipelines.first_use_builds, builds, "no first use");
    assert_eq!(harness.renderer.prewarm(&declared), 0);
}
