//! A held inset picture draws again once what drew it is replaced (M3 Z5c): a shader reload's
//! pipelines, a material or mesh reloaded in place. Before, nothing moved a held picture but a
//! change in the packet, so a showcase kept showing the old shader or content until it turned. An
//! inset's soft backdrop (M5 L8) blurs only what isn't a character. At 1.5× (M6 E2) the resolve is the box
//! of each picture pixel's footprint. And an inset takes no storm deck's shadow (M6 V12).

use glam::Vec2;
use sapphire_assets::material::{EnvironmentMaterial, Material};
use sapphire_assets::texture::Swizzle;
use sapphire_render::{
    AmbientOcclusion, CharacterBody, CharacterFace, CharacterInstance, CharacterLighting,
    DepthOfFieldSettings, FramePacket, GtaoSettings, InsetCutIn, InsetSettings, InsetView, MaterialDrive,
    ShaderFile, ShaderSources, ShadowSettings, SpeedLines, StormDeck, StormSky, Supersample, UiDrawList,
    UiQuad,
};

use super::*;

const SIZE: (u32, u32) = (64, 64);
const SPHERE: u64 = 1;

/// Writes a packet's world.
type SetWorld = fn(&mut FramePacket);

/// A renderer showing one inset of a unit sphere across its whole target.
struct Showcase {
    frames: Frames,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    camera: CameraData,
    /// The interface's one quad, showing the inset's picture over the frame.
    ui: UiDrawList,
    material: MaterialHandle,
    mesh: MeshHandle,
    /// The sphere's delta, sent with the first frame only.
    first: bool,
    /// What each packet says of the world past the sun, sky and ambient light.
    world: SetWorld,
}

impl Showcase {
    fn new(gpu: &GpuContext) -> Self {
        let mut frames = Frames::new(gpu, FORMAT, Msaa::default()).expect("renderer");
        let red = cooked_material([1.0, 0.0, 0.0]);
        let material =
            frames.renderer.upload_material(Material::read(&red).expect("valid"), |_| None).expect("upload");
        let mesh = upload_with(&mut frames.renderer, material);
        let texture = target(gpu, FORMAT, SIZE);
        let view = texture.create_view(&Default::default());
        let mut ui = UiDrawList { viewport: [SIZE.0 as f32, SIZE.1 as f32], ..UiDrawList::default() };
        ui.push_inset_quad(1, UiQuad::picture([0.0, 0.0], [SIZE.0 as f32, 0.0], [0.0, SIZE.1 as f32], 255));
        let camera = framing_camera(38.0, SIZE, 0.6);
        Self { frames, texture, view, camera, ui, material, mesh, first: true, world: |_| {} }
    }

    /// Draws a frame, returning how many insets it drew and the linear color at the sphere's center.
    fn frame(&mut self, gpu: &GpuContext) -> (u32, [f32; 3]) {
        self.frame_with(gpu, Some(&[InstanceId(SPHERE)]), false)
    }

    fn frame_with(&mut self, gpu: &GpuContext, ids: Option<&[InstanceId]>, hold: bool) -> (u32, [f32; 3]) {
        let frames = &mut self.frames;
        let packet = frames.packets.begin();
        packet.views.push(ViewData::new(self.camera));
        packet.sun = frames.sun;
        packet.time_seconds = packet.frame as f64;
        packet.sky = frames.sky;
        packet.ambient = frames.ambient;
        packet.post = frames.post;
        (self.world)(packet);
        if std::mem::take(&mut self.first) {
            packet.instances.changed.push(instance(SPHERE, self.mesh, Mat4::IDENTITY));
        }
        let inset = InsetView::new(1, self.camera, SIZE, frames.ambient);
        if let Some(ids) = ids {
            packet.push_inset(inset, ids.iter().copied());
        }
        packet.hold_scene = hold;
        packet.ui.clone_from(&self.ui);
        frames.renderer.prepare(gpu, frames.packets.current());
        let drawn = frames.renderer.stats().insets.drawn;
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &self.view);
        let recorded = frames.renderer.record(&mut graph, target);
        assert!(hold || recorded.is_some());
        frames.graph.execute(gpu, graph).expect("a valid graph");
        let pixels = read_back(gpu, &self.texture);
        (drawn, linear_at(&pixels, SIZE, SIZE.0 as usize / 2))
    }
}

fn cooked_material(rgb: [f32; 3]) -> sapphire_assets::material::AlignedVec {
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    cooked_with(&colored(rgb), &swizzles)
}

/// Mostly red, mostly blue: the sphere's center, lit by the sun along the view.
fn reddest(rgb: [f32; 3]) -> bool {
    rgb[0] > 0.5 && rgb[1] < 0.1 && rgb[2] < 0.1
}

fn bluest(rgb: [f32; 3]) -> bool {
    rgb[2] > 0.5 && rgb[0] < 0.1 && rgb[1] < 0.1
}

#[test]
#[ignore = "needs a GPU"]
fn a_still_inset_follows_membership_and_retires_when_a_held_menu_drops_it() {
    let gpu = gpu();
    let mut showcase = Showcase::new(&gpu);
    let sphere = [InstanceId(SPHERE)];
    assert!(reddest(showcase.frame(&gpu).1));
    let (drawn, center) = showcase.frame_with(&gpu, Some(&[InstanceId(99)]), false);
    assert_eq!(drawn, 1, "same range but another instance");
    assert!(center.iter().all(|&c| c < 0.02), "empty backdrop: {center:?}");
    assert_eq!(showcase.frame_with(&gpu, Some(&[]), false).0, 1);
    assert_eq!(showcase.frame_with(&gpu, Some(&[]), false).0, 0);
    assert!(reddest(showcase.frame_with(&gpu, Some(&sphere), true).1));
    assert_eq!(showcase.frame_with(&gpu, Some(&sphere), true).0, 0);
    showcase.frame_with(&gpu, None, true);
    let insets = showcase.frames.renderer.stats().insets;
    assert_eq!((insets.shown, insets.held_bytes), (0, 0));
    showcase.frame_with(&gpu, None, true);
    assert!(showcase.frames.renderer.stats().hold.unprepared);
    assert_eq!(showcase.frame(&gpu).0, 1, "the retired picture is gone");
}

#[test]
#[ignore = "needs a GPU"]
fn a_held_picture_draws_again_for_a_rewritten_base_map() {
    use sapphire_assets::texture::{Texture, TextureDesc, TextureFormat, TextureTail};
    use sapphire_render::texture::GpuTexture;

    let gpu = gpu();
    let mut showcase = Showcase::new(&gpu);
    let id: sapphire_assets::AssetId = "7c4b0a9e-3f1d-4c2a-9b8e-5d6f7a8b9c0d".parse().unwrap();
    let desc = TextureDesc {
        format: TextureFormat::Rgba8UnormSrgb,
        width: 4,
        height: 4,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    };
    let red = [255, 0, 0, 255].repeat(16);
    let blue = [0, 0, 255, 255].repeat(16);
    let map = GpuTexture::upload(&gpu, &Texture { desc, levels: vec![&red] }, "red").unwrap();
    let document = AnimeCharacterMaterial { base_color_map: Some(id), ..colored([1.0; 3]) };
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let bytes = cooked_with(&document, &swizzles);
    showcase
        .frames
        .renderer
        .update_material(showcase.material, Material::read(&bytes).unwrap(), |_| Some(&map))
        .unwrap();
    assert!(reddest(showcase.frame(&gpu).1));
    assert_eq!(showcase.frame(&gpu).0, 0);
    let tail = TextureTail { texture: Texture { desc, levels: vec![&blue] }, above: 0 };
    showcase.frames.renderer.rewrite_texture_tail(id, &map, &tail).unwrap();
    let (drawn, center) = showcase.frame(&gpu);
    assert!(drawn == 1 && bluest(center), "{center:?}");
    assert_eq!(showcase.frame(&gpu).0, 0);
}

#[test]
#[ignore = "needs a GPU"]
fn a_held_inset_follows_the_sun_but_not_the_clock() {
    let gpu = gpu();
    let mut showcase = Showcase::new(&gpu);
    let (drawn, bright) = showcase.frame(&gpu);
    assert_eq!(drawn, 1);
    assert_eq!(showcase.frame(&gpu).0, 0, "time alone holds the picture");
    showcase.frames.sun.intensity = 0.0;
    let (drawn, dim) = showcase.frame(&gpu);
    assert_eq!(drawn, 1);
    assert!(dim[0] < bright[0], "{dim:?} versus {bright:?}");
    assert_eq!(showcase.frame(&gpu).0, 0);
    showcase.frames.sun.direction = -showcase.frames.sun.direction;
    assert_eq!(showcase.frame(&gpu).0, 1);
}

/// A held picture takes the rest of the world's light and its weather as it takes the sun: before, one drawn under
/// one shadow tint kept it under the next.
#[test]
#[ignore = "needs a GPU"]
fn a_held_inset_follows_the_worlds_shadow_tint_emission_and_weather() {
    let gpu = gpu();
    let mut showcase = Showcase::new(&gpu);
    // A surface of the world's, lit from behind, so its shadowed side shows.
    let swizzles = [Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    let material = Material::from_document(&EnvironmentMaterial::default(), &swizzles).expect("valid");
    let bytes = material.to_cooked().expect("cook");
    let renderer = &mut showcase.frames.renderer;
    let material =
        renderer.upload_material(Material::read(&bytes).expect("valid"), |_| None).expect("upload");
    showcase.mesh = upload_with(renderer, material);
    showcase.frames.sun.direction = -showcase.frames.sun.direction;
    showcase.world = |packet| packet.shadow_tint = Vec3::ZERO;
    let (drawn, dark) = showcase.frame(&gpu);
    assert_eq!(drawn, 1);
    assert_eq!(showcase.frame(&gpu).0, 0, "a still world holds the picture");
    showcase.world = |packet| packet.shadow_tint = Vec3::ONE;
    let (drawn, tinted) = showcase.frame(&gpu);
    assert!(drawn == 1 && tinted[0] > dark[0], "{tinted:?} versus {dark:?}");
    let worlds: [(&str, SetWorld); 6] = [
        ("emission", |packet| packet.emission_scale = 0.5),
        ("night", |packet| packet.day_night = 1.0),
        ("damp", |packet| packet.weather.wetness = 0.4),
        ("wet", |packet| packet.weather.wetness = 0.8),
        ("frost", |packet| packet.frost = 0.4),
        ("hard frost", |packet| packet.frost = 0.8),
    ];
    for (name, world) in worlds {
        showcase.world = world;
        assert_eq!(showcase.frame(&gpu).0, 1, "{name}");
        assert_eq!(showcase.frame(&gpu).0, 0, "{name} holds");
    }
}

/// An inset of a sphere of the world's surfaces, with two spheres meeting behind it in the main view where `crowded`,
/// at the same view depth.
fn occluded_picture(gpu: &GpuContext, crowded: bool) -> Vec<[u8; 4]> {
    // Past GTAO's smallest side.
    let size = (256, 256);
    let ambient_occlusion = AmbientOcclusion { capsules: false, gtao: Some(GtaoSettings::DESKTOP) };
    // At the main view's size, so that a pixel of one is the same pixel of the other.
    let inset = InsetSettings { supersample: Supersample::One, ..InsetSettings::default() };
    let settings = RenderSettings { ambient_occlusion, inset, shadows: None, ..RenderSettings::default() };
    let mut frames = Frames::with_settings(gpu, FORMAT, settings).expect("renderer");
    let swizzles = [Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    let white = EnvironmentMaterial { base_color: [1.0; 4], ..EnvironmentMaterial::default() };
    let bytes = Material::from_document(&white, &swizzles).expect("valid").to_cooked().expect("cook");
    let material =
        frames.renderer.upload_material(Material::read(&bytes).expect("valid"), |_| None).expect("upload");
    let mesh = upload_with(&mut frames.renderer, material);
    let texture = target(gpu, FORMAT, size);
    let view = texture.create_view(&Default::default());
    let mut ui = UiDrawList { viewport: [size.0 as f32, size.1 as f32], ..UiDrawList::default() };
    ui.push_inset_quad(1, UiQuad::picture([0.0, 0.0], [size.0 as f32, 0.0], [0.0, size.1 as f32], 255));
    let camera = framing_camera(38.0, size, 0.4);
    // Occlusion darkens ambient light alone.
    let ambient = AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 0.5 };
    // The second frame's: the first makes the occlusion's textures as it records.
    for first in [true, false] {
        let packet = frames.packets.begin();
        packet.views.push(ViewData::new(camera));
        packet.ambient = ambient;
        packet.sun = DirectionalLight { intensity: 0.0, ..frames.sun };
        packet.post = frames.post;
        if first {
            packet.instances.changed.push(instance(1, mesh, Mat4::IDENTITY));
            let places = [-0.6, 0.6].map(|x| Mat4::from_translation(Vec3::X * x));
            for (index, place) in places.into_iter().enumerate().filter(|_| crowded) {
                packet.instances.changed.push(instance(2 + index as u64, mesh, place));
            }
        }
        // The same picture asked for at another exposure, so the second frame draws it again.
        let exposure = if first { 0.5 } else { 1.0 };
        let inset = InsetView { exposure, ..InsetView::new(1, camera, size, ambient) };
        packet.push_inset(inset, [InstanceId(1)]);
        packet.ui.clone_from(&ui);
        frames.renderer.prepare(gpu, frames.packets.current());
        assert_eq!(frames.renderer.stats().insets.drawn, 1);
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        frames.renderer.record(&mut graph, target).expect("a view and a target");
        frames.graph.execute(gpu, graph).expect("a valid graph");
        assert_ne!(frames.renderer.stats().ambient.gtao_size, (0, 0), "the main view has its occlusion");
    }
    read_back(gpu, &texture)
}

/// The main view's ambient occlusion is read by pixel, so it isn't an inset's: before, the crease between two spheres
/// of the world darkened the picture drawn over them.
#[test]
#[ignore = "needs a GPU"]
fn an_inset_takes_none_of_the_main_views_occlusion() {
    let gpu = gpu();
    let (alone, crowded) = (occluded_picture(&gpu, false), occluded_picture(&gpu, true));
    assert!(alone.iter().any(|pixel| pixel[0] > 20), "the sphere shows");
    let moved = alone.iter().zip(&crowded).filter(|(alone, crowded)| alone != crowded).count();
    assert_eq!(moved, 0, "of {} pixels", alone.len());
}

/// Each replacement draws the held picture again on the next frame, showing the new result, and the
/// frame after it holds again. Without the redraw, each `drawn` after a replacement reads 0 and the
/// picture keeps the old color.
#[test]
#[ignore = "needs a GPU"]
fn a_held_picture_draws_again_after_a_reload() {
    let gpu = gpu();
    let mut showcase = Showcase::new(&gpu);
    let (drawn, center) = showcase.frame(&gpu);
    assert!(drawn == 1 && reddest(center), "the first frame draws the red sphere: {drawn}, {center:?}");
    assert_eq!(showcase.frame(&gpu).0, 0, "an unchanged inset holds its picture");

    showcase.frames.renderer.set_outline_distance(0.0);
    assert_eq!(showcase.frame(&gpu).0, 1, "a new outline cutoff redraws the held picture");
    showcase.frames.renderer.set_outline_distance(-1.0);
    assert_eq!(showcase.frame(&gpu).0, 0, "the normalized cutoff is unchanged");

    // A material reloaded in place, as hot reload applies one.
    let blue = cooked_material([0.0, 0.0, 1.0]);
    let renderer = &mut showcase.frames.renderer;
    renderer.update_material(showcase.material, Material::read(&blue).expect("valid"), |_| None).unwrap();
    let (drawn, center) = showcase.frame(&gpu);
    assert!(drawn == 1 && bluest(center), "a reloaded material draws: {drawn}, {center:?}");
    assert_eq!(showcase.frame(&gpu).0, 0, "and then holds");

    // A shader reload: the inset's resolve swaps red and blue.
    let sources = ShaderSources::compiled_in();
    let line = "var light = scene.rgb;";
    let text = sources.get(ShaderFile::Post);
    assert_eq!(text.matches(line).count(), 1, "fs_inset's picture");
    let mut swapped = sources.clone();
    swapped.set(ShaderFile::Post, text.replace(line, &line.replace(".rgb", ".bgr")));
    showcase.frames.renderer.set_shader_sources(&swapped).expect("a valid edit");
    let (drawn, center) = showcase.frame(&gpu);
    assert!(drawn == 1 && reddest(center), "the new resolve draws: {drawn}, {center:?}");
    assert_eq!(showcase.frame(&gpu).0, 0, "and then holds");

    // A mesh reloaded in place: the sphere moved off the picture's center, so the backdrop shows.
    let away = sphere_at(Vec3::new(4.0, 0.0, 0.0), 1.0, colored([0.0, 0.0, 1.0]), PositionFormat::Unorm16);
    let bytes = away.to_cooked().expect("cook");
    let renderer = &mut showcase.frames.renderer;
    renderer.update_mesh(showcase.mesh, Mesh::read(&bytes).expect("a valid mesh"), |_| None).unwrap();
    let (drawn, center) = showcase.frame(&gpu);
    assert!(drawn == 1 && center.iter().all(|&c| c < 0.02), "a reloaded mesh draws: {drawn}, {center:?}");
    assert_eq!(showcase.frame(&gpu).0, 0, "and then holds");
}

/// One inset picture of a red character sphere before a blue sphere that isn't a character, on a black
/// backdrop, from a fresh renderer with `settings`, its backdrop as soft as `soft` says (M5 L8).
fn soft_backdrop_picture(gpu: &GpuContext, settings: RenderSettings, soft: f32) -> Vec<[u8; 4]> {
    inset_picture(gpu, settings, soft, StormSky::default())
}

/// [`soft_backdrop_picture`]'s, the world's frame under `storm`.
fn inset_picture(gpu: &GpuContext, settings: RenderSettings, soft: f32, storm: StormSky) -> Vec<[u8; 4]> {
    let mut frames = Frames::with_settings(gpu, FORMAT, settings).expect("renderer");
    let red = sphere_at(Vec3::ZERO, 0.6, colored([1.0, 0.0, 0.0]), PositionFormat::Float32);
    let character = upload(&mut frames.renderer, &red);
    let blue = sphere_at(Vec3::new(0.7, 0.5, -2.0), 0.8, colored([0.0, 0.0, 1.0]), PositionFormat::Float32);
    let world = upload(&mut frames.renderer, &blue);
    let texture = target(gpu, FORMAT, SIZE);
    let view = texture.create_view(&Default::default());
    let mut ui = UiDrawList { viewport: [SIZE.0 as f32, SIZE.1 as f32], ..UiDrawList::default() };
    ui.push_inset_quad(1, UiQuad::picture([0.0, 0.0], [SIZE.0 as f32, 0.0], [0.0, SIZE.1 as f32], 255));
    let camera = framing_camera(38.0, SIZE, 0.4);
    // The world under a deck on a tier that casts it takes its shadow, so the inset's test can't pass idle.
    let decked = settings.shadows.is_some_and(|shadows| shadows.clouds) && storm.deck.cover > 0.0;
    let packet = frames.packets.begin();
    packet.views.push(ViewData::new(camera));
    packet.sun = frames.sun;
    packet.sky = frames.sky;
    packet.ambient = frames.ambient;
    packet.post = frames.post;
    packet.storm = storm;
    packet.instances.changed.push(instance(1, character, Mat4::IDENTITY));
    packet.instances.changed.push(instance(2, world, Mat4::IDENTITY));
    packet.characters.push(CharacterInstance {
        id: InstanceId(1),
        lighting: CharacterLighting::unstyled(frames.sun),
        face: CharacterFace::default(),
        body: CharacterBody::default(),
        opacity: 1.0,
        drive: MaterialDrive::NONE,
    });
    let inset = InsetView { soft_backdrop: soft, ..InsetView::new(1, camera, SIZE, frames.ambient) };
    packet.push_inset(inset, [InstanceId(1), InstanceId(2)]);
    packet.ui.clone_from(&ui);
    frames.renderer.prepare(gpu, frames.packets.current());
    assert_eq!(frames.renderer.stats().insets.drawn, 1);
    assert_eq!(frames.renderer.stats().shadows.clouds, decked, "the world takes the deck");
    let mut graph = FrameGraph::new();
    let target = graph.import_texture("target", &view);
    frames.renderer.record(&mut graph, target).expect("a view and a target");
    frames.graph.execute(gpu, graph).expect("a valid graph");
    read_back(gpu, &texture)
}

/// A soft backdrop (M5 L8) blurs what isn't a character behind an inset's characters, so the blue sphere's
/// edge spreads into the black, and leaves every pixel of the character as it was, with none of its red
/// spread into the backdrop. A tier without soft backdrops ignores it.
#[test]
#[ignore = "needs a GPU"]
fn a_soft_backdrop_blurs_what_isnt_a_character_and_leaves_the_characters_exact() {
    let gpu = gpu();
    let soft_tier = RenderSettings {
        depth_of_field: DepthOfFieldSettings { view: false, insets: true },
        ..RenderSettings::default()
    };
    let plain = soft_backdrop_picture(&gpu, soft_tier, 0.0);
    let soft = soft_backdrop_picture(&gpu, soft_tier, 0.02);
    assert_eq!(
        soft_backdrop_picture(&gpu, RenderSettings::default(), 0.02),
        plain,
        "a tier without soft backdrops ignores one"
    );
    let (width, height) = (SIZE.0 as i32, SIZE.1 as i32);
    let at = |x: i32, y: i32| (y.clamp(0, height - 1) * width + x.clamp(0, width - 1)) as usize;
    let linear = |texel: [u8; 4]| [0, 1, 2].map(|c| srgb_to_linear(texel[c]));
    let red = |x: i32, y: i32| reddest(linear(plain[at(x, y)]));
    let (mut exact, mut spread, mut leak) = (0, 0, 0.0f32);
    for y in 0..height {
        for x in 0..width {
            let around = |reach: i32| {
                (-reach..=reach).flat_map(move |dy| (-reach..=reach).map(move |dx| (x + dx, y + dy)))
            };
            let (before, after) = (linear(plain[at(x, y)]), linear(soft[at(x, y)]));
            if around(1).all(|(x, y)| red(x, y)) {
                assert_eq!(soft[at(x, y)], plain[at(x, y)], "the character's pixel ({x}, {y}) is exact");
                exact += 1;
            } else if !around(2).any(|(x, y)| red(x, y)) {
                leak = leak.max(after[0] - before[0]);
                // The blue sphere's light spread into what was black around it.
                spread += usize::from(before[2] < 0.01 && after[2] > 0.02);
            }
        }
    }
    assert!(exact > 100, "{exact} character pixels");
    assert!(spread > 20, "the blue sphere's edge blurs into the backdrop: {spread} pixels");
    assert!(leak < 0.01, "none of the character's red reaches the backdrop: {leak}");
    eprintln!(
        "{exact} character pixels exact; blue spread over {spread} black pixels; red added at most {leak:.4}"
    );
}

/// An inset of nothing but its `backdrop`, `size` pixels across the whole target, at `inset`'s sizes and
/// supersamples: a cut-in's if `cutin`, else a showcase's. Its picture, as the target shows it, drawn by
/// `sources` where given (M6 E2).
fn backdrop_picture(
    gpu: &GpuContext,
    inset: InsetSettings,
    cutin: bool,
    size: (u32, u32),
    backdrop: Vec3,
    sources: Option<&ShaderSources>,
) -> Vec<[u8; 4]> {
    let settings = RenderSettings { inset, ..RenderSettings::default() };
    let mut frames = Frames::with_settings(gpu, FORMAT, settings).expect("renderer");
    if let Some(sources) = sources {
        frames.renderer.set_shader_sources(sources).expect("a valid edit");
    }
    let texture = target(gpu, FORMAT, size);
    let view = texture.create_view(&Default::default());
    let (width, height) = (size.0 as f32, size.1 as f32);
    let mut ui = UiDrawList { viewport: [width, height], ..UiDrawList::default() };
    ui.push_inset_quad(1, UiQuad::picture([0.0, 0.0], [width, 0.0], [0.0, height], 255));
    let camera = framing_camera(38.0, size, 0.4);
    let packet = frames.packets.begin();
    packet.views.push(ViewData::new(camera));
    packet.sun = frames.sun;
    packet.sky = frames.sky;
    packet.ambient = frames.ambient;
    packet.post = frames.post;
    let lines = SpeedLines::NONE;
    let cutin = cutin.then_some(InsetCutIn { backdrop_far: backdrop, toward: Vec2::ZERO, lines });
    let inset = InsetView { backdrop, cutin, ..InsetView::new(1, camera, size, frames.ambient) };
    packet.push_inset(inset, []);
    packet.ui.clone_from(&ui);
    frames.renderer.prepare(gpu, frames.packets.current());
    assert_eq!(frames.renderer.stats().insets.drawn, 1);
    let mut graph = FrameGraph::new();
    let target = graph.import_texture("target", &view);
    frames.renderer.record(&mut graph, target).expect("a view and a target");
    frames.graph.execute(gpu, graph).expect("a valid graph");
    read_back(gpu, &texture)
}

// Both probes replace this load with a synthetic signal. Require a unique match so a
// shader edit cannot silently turn either probe back into a flat backdrop.
const INSET_TEXEL: &str = "return inset_hdr(textureLoad(texture0, clamp(texel, vec2<i32>(0), last), 0));";
const INSET_GRADE: &str = "var display = graded(light * post.composite.x);";

/// The resolve at 1.5× (M6 E2) is an exact box. A flat scene resolves to exactly the picture a whole multiple
/// draws of it, a showcase's and a cut-in's, at an even size and an odd one. A checker of the scene's texels,
/// drawn through a resolve that reads it in place of the scene and skips the grade, is each pixel's area-weighted
/// mean of the texels under its footprint, within one code value, where one bilinear tap would read two or
/// three texels at the wrong weights.
#[test]
#[ignore = "needs a GPU"]
fn the_resolve_at_one_and_a_half_times_is_the_footprints_box() {
    let gpu = gpu();
    let half = InsetSettings {
        supersample: Supersample::OneAndHalf,
        cutin_supersample: Supersample::OneAndHalf,
        ..InsetSettings::default()
    };
    let once = InsetSettings { supersample: Supersample::One, cutin_supersample: Supersample::One, ..half };
    let flat = Vec3::new(0.05, 0.2, 0.6);
    for size in [(64, 64), (63, 45)] {
        for cutin in [false, true] {
            let whole = backdrop_picture(&gpu, once, cutin, size, flat, None);
            let twice = backdrop_picture(&gpu, InsetSettings::default(), cutin, size, flat, None);
            assert_eq!(twice, whole, "{size:?}, cut-in {cutin}: the flat colour at 2× and 1×");
            let footprint = backdrop_picture(&gpu, half, cutin, size, flat, None);
            assert_eq!(footprint, whole, "{size:?}, cut-in {cutin}: the flat colour exactly at 1.5×");
        }
    }

    // The checker: texels whose coordinates sum odd read 0.8, even 0.2, linear and ungraded.
    let sources = ShaderSources::compiled_in();
    let text = sources.get(ShaderFile::Post);
    let checker = "return vec4<f32>(vec3<f32>(select(0.2, 0.8, ((texel.x + texel.y) & 1) == 1)), 1.0);";
    // An even side's one bilinear tap, taken by hand from the same texels so it reads the checker too.
    let tap = "return inset_hdr(textureSampleLevel(texture0, linear_clamp, center / size, 0.0));";
    let by_hand = "let corner = vec2<i32>(floor(center - 0.5));
        let part = fract(center - 0.5);
        let end = vec2<i32>(size) - 1;
        let top = mix(inset_texel(corner, end), inset_texel(corner + vec2<i32>(1, 0), end), part.x);
        let bottom = mix(inset_texel(corner + vec2<i32>(0, 1), end), inset_texel(corner + vec2<i32>(1, 1), end), part.x);
        return mix(top, bottom, part.y);";
    let counts =
        (text.matches(INSET_TEXEL).count(), text.matches(INSET_GRADE).count(), text.matches(tap).count());
    assert_eq!(counts, (1, 1, 1), "fs_inset's footprint");
    let mut edited = sources.clone();
    let text =
        text.replace(INSET_TEXEL, checker).replace(INSET_GRADE, "var display = light;").replace(tap, by_hand);
    edited.set(ShaderFile::Post, text);
    // Only the cut-in's own field is 1.5×, so the cut-in alone resolves by its footprint.
    let cutin_half = InsetSettings { cutin_supersample: Supersample::OneAndHalf, ..InsetSettings::default() };
    let mut worst = 0;
    for size in [(64, 64), (63, 45)] {
        let pixels = backdrop_picture(&gpu, cutin_half, true, size, flat, Some(&edited));
        let scene = (Supersample::OneAndHalf.scene_side(size.0), Supersample::OneAndHalf.scene_side(size.1));
        let ratio = (f64::from(scene.0) / f64::from(size.0), f64::from(scene.1) / f64::from(size.1));
        // The texels under `[low, low + ratio)` along one side, each with the length it covers.
        let covered = |pixel: u32, ratio: f64| {
            let low = f64::from(pixel) * ratio;
            let high = low + ratio;
            (low.floor() as i32..high.ceil() as i32).map(move |texel| {
                let texel_low = f64::from(texel);
                (texel, (high.min(texel_low + 1.0) - low.max(texel_low)).max(0.0))
            })
        };
        for y in 0..size.1 {
            for x in 0..size.0 {
                let (mut sum, mut weights) = (0.0, 0.0);
                for (row, tall) in covered(y, ratio.1) {
                    for (column, wide) in covered(x, ratio.0) {
                        let value = if (row + column) & 1 == 1 { 0.8 } else { 0.2 };
                        sum += value * tall * wide;
                        weights += tall * wide;
                    }
                }
                let expected = (sum / weights * 255.0).round() as i32;
                let got = pixels[(y * size.0 + x) as usize];
                for channel in &got[..3] {
                    let off = (i32::from(*channel) - expected).abs();
                    assert!(off <= 1, "{size:?} ({x}, {y}): {got:?} against {expected}");
                    worst = worst.max(off);
                }
            }
        }
    }
    eprintln!("the 1.5× checker's box within {worst} code value(s) at every pixel");
}

/// The cut-in's 1× filter (M6 E2) leaves a flat scene exact, and only softens where the scene steps. A shallow
/// stair of texels (bright below the line rising one texel in three), read in place of the scene: pixels on the
/// stair move toward the other side, never past the sides' midpoint in the compressed luma the filter blends in,
/// and every pixel two or more from a step keeps its side's value. Through an ungraded resolve with sides 0.2 and
/// 0.8, and through the grade with 0.05 and 8.0, an edge far brighter than white: a linear blend takes its dark
/// side's stair pixels past the midpoint to near white (251 of 255 against a midpoint of 241), where the
/// compressed blend moves them at most a third of the way there. A supersampled cut-in ignores the filter.
#[test]
#[ignore = "needs a GPU"]
fn the_cut_ins_one_times_filter_softens_steps_and_nothing_else() {
    let gpu = gpu();
    let once = InsetSettings { cutin_supersample: Supersample::One, ..InsetSettings::default() };
    let filtered = InsetSettings { cutin_filter: true, ..once };
    let flat = Vec3::new(0.05, 0.2, 0.6);
    let size = (64, 48);
    let plain = backdrop_picture(&gpu, once, true, size, flat, None);
    assert_eq!(backdrop_picture(&gpu, filtered, true, size, flat, None), plain, "a flat scene is exact");
    let twice = InsetSettings { cutin_filter: true, ..InsetSettings::default() };
    assert_eq!(
        backdrop_picture(&gpu, twice, true, size, flat, None),
        backdrop_picture(&gpu, InsetSettings::default(), true, size, flat, None),
        "a supersampled cut-in isn't filtered"
    );
    let ldr = filtered_stair(&gpu, filtered, size, (0.2, 0.8), false);
    assert_eq!(ldr, (51, 204), "the ungraded sides");
    let (dark, bright) = filtered_stair(&gpu, filtered, size, (0.05, 8.0), true);
    assert!(bright - dark > 100, "graded, the sides stand apart: {dark} and {bright}");
}

/// [`the_cut_ins_one_times_filter_softens_steps_and_nothing_else`]'s stair with sides `(dark, bright)`, filtered
/// at 1× and resolved through the grade where `graded`, checked as that test says: its sides' code values.
fn filtered_stair(
    gpu: &GpuContext,
    filtered: InsetSettings,
    size: (u32, u32),
    (dark, bright): (f32, f32),
    graded: bool,
) -> (i32, i32) {
    let flat = Vec3::new(0.05, 0.2, 0.6);
    let sources = ShaderSources::compiled_in();
    let text = sources.get(ShaderFile::Post);
    assert_eq!(text.matches(INSET_TEXEL).count(), 1, "the stair's texel load");
    assert_eq!(text.matches(INSET_GRADE).count(), 1, "the stair's grade");
    let stair = format!(
        "let at = clamp(texel, vec2<i32>(0), last); \
         return vec4<f32>(vec3<f32>(select({dark:.4}, {bright:.4}, at.y * 3 > at.x + 30)), 1.0);"
    );
    // The sides' midpoint in the compressed luma, everywhere: the furthest the filter may take either side.
    let midpoint = format!(
        "let e = post.composite.x; \
         let middle = 0.5 * ({dark:.4} * e / (1.0 + {dark:.4} * e) + {bright:.4} * e / (1.0 + {bright:.4} * e)); \
         return vec4<f32>(vec3<f32>(middle / (1.0 - middle) / e), 1.0);"
    );
    let edit = |texel_now: &str| {
        let mut text = text.replace(INSET_TEXEL, texel_now);
        if !graded {
            text = text.replace(INSET_GRADE, "var display = light;");
        }
        let mut edited = sources.clone();
        edited.set(ShaderFile::Post, text);
        edited
    };
    let on = backdrop_picture(gpu, filtered, true, size, flat, Some(&edit(&stair)));
    let middle = backdrop_picture(gpu, filtered, true, size, flat, Some(&edit(&midpoint)));
    let middle = i32::from(middle[0][0]);
    let (width, height) = (size.0 as i32, size.1 as i32);
    let bright_at = |x: i32, y: i32| {
        let (x, y) = (x.clamp(0, width - 1), y.clamp(0, height - 1));
        y * 3 > x + 30
    };
    let side = |x: i32, y: i32| i32::from(on[(y * width + x) as usize][0]);
    let (dark, bright) = (side(width - 1, 0), side(0, height - 1));
    let sides = format!("sides {dark} and {bright}, midpoint {middle}");
    assert!(dark < middle && middle < bright, "{sides}");
    let (mut moved, mut most) = ([0, 0], [0, 0]);
    for y in 0..height {
        for x in 0..width {
            let index = (y * width + x) as usize;
            let is_bright = bright_at(x, y);
            let expected = if is_bright { bright } else { dark };
            let near_a_step = (-1..=1).any(|dy| (-1..=1).any(|dx| bright_at(x + dx, y + dy) != is_bright));
            let value = i32::from(on[index][0]);
            if near_a_step {
                let between = if is_bright { middle - 1..=bright + 1 } else { dark - 1..=middle + 1 };
                assert!(
                    between.contains(&value),
                    "({x}, {y}) stays its side of the midpoint: {value}, {sides}"
                );
                let shift = (value - expected).abs();
                moved[usize::from(is_bright)] += usize::from(shift > 2);
                most[usize::from(is_bright)] = most[usize::from(is_bright)].max(shift);
            } else {
                let exact = on[index][..3].iter().all(|&c| (i32::from(c) - expected).abs() <= 1);
                assert!(
                    exact,
                    "({x}, {y}) is two or more from a step: its side's {expected}, {:?}",
                    on[index]
                );
            }
        }
    }
    eprintln!(
        "the 1x filter, {sides}: moved {moved:?} pixels (dark side, bright side), at most {most:?} code values"
    );
    assert!(moved[0] + moved[1] > 20, "the stair's pixels soften: {moved:?} moved, {sides}");
    // Where the grade leaves a side room to move: past the midpoint, 8.0's side grades within a few codes of white.
    let reach = |side: usize, span: i32| span < 32 || most[side] * 8 > span;
    assert!(reach(0, middle - dark) && reach(1, bright - middle), "both sides soften: {most:?}, {sides}");
    (dark, bright)
}

/// An inset stands where no weather of the world reaches (M6 V12): on a tier that casts the storm deck's
/// shadow, an inset's picture under the shipped storm's full deck is byte-identical to one under no deck,
/// though its spheres stand inside the world's cascades.
#[test]
#[ignore = "needs a GPU"]
fn an_inset_takes_no_storm_decks_shadow() {
    let gpu = gpu();
    let clouded = RenderSettings {
        shadows: Some(ShadowSettings { clouds: true, ..ShadowSettings::default() }),
        ..RenderSettings::default()
    };
    let storm = StormSky {
        deck: StormDeck { cover: 1.0, base: 650.0, darkness: 0.55, drift: 1.2 },
        ..StormSky::default()
    };
    let calm = inset_picture(&gpu, clouded, 0.0, StormSky::default());
    assert!(calm == inset_picture(&gpu, clouded, 0.0, storm), "the storm reached the inset");
}

#[test]
#[ignore = "needs a GPU"]
fn a_declared_inset_keeps_its_soft_backdrop_ready_across_tier_changes() {
    use sapphire_render::PipelineInventory;
    use sapphire_render::quality::{TierId, TierTable};

    let mut packets = FramePacketRing::new();
    let table = TierTable::shipped();
    let low = table.get(TierId::MobileLow).render_settings();
    let high = table.get(TierId::MobileHigh).render_settings();
    let mut harness = crate::vfx::Harness::sized(low, SIZE);
    harness.renderer.prewarm(&PipelineInventory { insets: true, ui: true, ..Default::default() });
    let camera = framing_camera(38.0, SIZE, 0.4);
    for (tier, softness) in [(high, [0.02, 0.0]), (low, [0.02, 0.0]), (high, [0.0, 0.02])] {
        harness.change_tier(tier);
        harness.renderer.count_hitches_from_now();
        let before = harness.renderer.stats().pipelines;
        for soft_backdrop in softness {
            let packet = packets.begin();
            packet.views.push(ViewData::new(camera));
            let inset = InsetView { soft_backdrop, ..InsetView::new(1, camera, SIZE, packet.ambient) };
            packet.push_inset(inset, []);
            harness.renderer.prepare(&harness.gpu, packets.current());
            let stats = harness.renderer.stats();
            assert_eq!(stats.pipelines.frame_thread_builds, before.frame_thread_builds);
            assert_eq!(stats.pipelines.first_use_builds, before.first_use_builds);
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn only_an_admitted_blurred_inset_builds_its_pipeline() {
    let gpu = gpu();
    let settings = RenderSettings {
        depth_of_field: DepthOfFieldSettings { view: false, insets: true },
        ..RenderSettings::default()
    };
    let camera = framing_camera(38.0, SIZE, 0.6);
    for soft in [3, 2] {
        let mut frames = Frames::with_settings(&gpu, FORMAT, settings).unwrap();
        let packet = frames.packets.begin();
        packet.views.push(ViewData::new(camera));
        for id in 1..=3 {
            let mut view = InsetView::new(id, camera, SIZE, frames.ambient);
            if id == soft {
                view.soft_backdrop = 0.02;
            }
            packet.push_inset(view, []);
        }
        frames.renderer.prepare(&gpu, frames.packets.current());
        assert_eq!(frames.renderer.stats().insets.over_limit, 1);
        let backdrops = frames
            .renderer
            .built_pipelines()
            .iter()
            .filter(|built| built.state.contains("fs_soft_backdrop"))
            .count();
        assert_eq!(backdrops, usize::from(soft == 2));
    }
}
