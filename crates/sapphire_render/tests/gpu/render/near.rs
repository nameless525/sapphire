//! The environment's surfaces near the eye (the `near` module, [`ViewData::solid_fade`]): what a view that fades them
//! leaves out of a post, what it never does (a floor, a backdrop, and everything for a view that doesn't ask), and
//! that a main pass testing `Equal` against the scene prepass's depth, which draws them through the opaque pipeline,
//! draws what one cutting them itself does. Run with
//! `cargo test -p sapphire_render --test gpu render::near:: -- --ignored`.

use sapphire_assets::PipelineKey;
use sapphire_assets::material::{
    AlphaMode, EnvironmentMaterial, MaterialDocument, MaterialFamily, MaterialFlags,
};
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::{DepthFade, MainDepth, PipelineInventory, RenderStats};

use super::killed_fragments::derivatives_read_a_killed_fragment_whole;
use super::*;

const SIZE: (u32, u32) = (160, 120);
const FADE: DepthFade = DepthFade { whole: 1.6, gone: 0.4 };
const EYE: f32 = 1.5;

/// What solids are made of where it doesn't matter.
const RED: [f32; 3] = [0.9, 0.1, 0.05];

/// A box `half` metres each way about the origin, of an environment material.
fn solid(half: Vec3, alpha: AlphaMode) -> Mesh {
    solid_of(half, alpha, RED, 1.0)
}

/// The same of another base colour, its alpha `base`, which an opaque material ignores.
fn solid_of(half: Vec3, alpha: AlphaMode, [red, green, blue]: [f32; 3], base: f32) -> Mesh {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for axis in 0..3 {
        for sign in [-1.0, 1.0] {
            let [normal, a, b] = [0, 1, 2].map(|turn| Vec3::AXES[(axis + turn) % 3]);
            let first = vertices.len() as u32;
            for (s, t) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                vertices.push(Vertex {
                    position: ((normal * sign + a * s + b * t) * half).to_array(),
                    normal: (normal * sign).to_array(),
                    outline_normal: (normal * sign).to_array(),
                    uv: [0.5; 2],
                    color: VERTEX_COLOR_NEUTRAL,
                    flags: VertexFlags::NONE,
                });
            }
            let quad = if sign > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            indices.extend(quad.map(|index| first + index));
        }
    }
    let document = EnvironmentMaterial { base_color: [red, green, blue, base], alpha, ..Default::default() };
    let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
    let material = Material::from_document(&document, &swizzles).expect("a valid material");
    let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
    let slots = vec![MaterialSlot::embedded("solid", material)];
    Mesh::from_vertices(&vertices, indices, submeshes, slots, PositionFormat::Unorm16)
}

/// Looking along −Z from `height` metres up, `pitch` radians down.
fn camera(height: f32, pitch: f32) -> CameraData {
    let eye = Vec3::Y * height;
    let toward = Vec3::new(0.0, -pitch.sin(), -pitch.cos());
    CameraData::look_at(eye, eye + toward, Vec3::Y, 0.9, SIZE.0 as f32 / SIZE.1 as f32, 0.05)
}

/// One renderer, and what its view says.
struct Stage<'a> {
    gpu: &'a GpuContext,
    frames: Frames,
    texture: wgpu::Texture,
    view: ViewData,
    /// Sent with the next packet only: instances that never fade, and ones that go.
    unfading: Vec<u64>,
    removed: Vec<u64>,
}

impl<'a> Stage<'a> {
    fn new(gpu: &'a GpuContext, settings: RenderSettings) -> Self {
        let frames = Frames::with_settings(gpu, FORMAT, settings).expect("a renderer");
        let view = ViewData { solid_fade: FADE, ..ViewData::new(camera(EYE, 0.0)) };
        Self {
            gpu,
            frames,
            texture: target(gpu, FORMAT, SIZE),
            view,
            unfading: Vec::new(),
            removed: Vec::new(),
        }
    }

    fn upload(&mut self, half: Vec3, alpha: AlphaMode) -> MeshHandle {
        upload(&mut self.frames.renderer, &solid(half, alpha))
    }

    /// The next frame's pixels, its packet changing `changed`.
    fn frame(&mut self, changed: &[MeshInstance]) -> Vec<[u8; 4]> {
        let packet = self.frames.packets.begin();
        packet.views.push(self.view);
        packet.sun = self.frames.sun;
        packet.sky = self.frames.sky;
        packet.ambient = self.frames.ambient;
        packet.post = self.frames.post;
        packet.instances.changed.extend_from_slice(changed);
        packet.instances.removed.extend(self.removed.drain(..).map(InstanceId));
        packet.instances.unfading.extend(self.unfading.drain(..).map(InstanceId));
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.frames.renderer.prepare(self.gpu, self.frames.packets.current());
        let view = self.texture.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.frames.renderer.record(&mut graph, target).expect("a view and a target");
        self.frames.graph.execute(self.gpu, graph).expect("a valid graph");
        assert!(pollster::block_on(scope.pop()).is_none(), "no validation error");
        read_back(self.gpu, &self.texture)
    }

    /// How much of the next frame is the red of a solid: a pixel it covers in part counts in part.
    fn red(&mut self, changed: &[MeshInstance]) -> f32 {
        let red = |[r, g, _, _]: [u8; 4]| (srgb_to_linear(r) - srgb_to_linear(g)).max(0.0);
        self.frame(changed).into_iter().map(red).sum()
    }

    fn stats(&self) -> RenderStats {
        self.frames.renderer.stats()
    }
}

/// Each way a main pass draws: testing `Equal` against the prepass's depth, and with a depth of its own, one sample a
/// pixel and four, as the phones' tiers draw. Temporal AA's history would hold what a test before drew.
fn arms() -> [(&'static str, RenderSettings); 3] {
    let plain = RenderSettings { msaa: Msaa::Off, ..RenderSettings::default() };
    [
        ("equal", RenderSettings { main_depth: MainDepth::FromPrepass, ..temporal() }),
        ("own", plain),
        ("msaa", RenderSettings { msaa: Msaa::X4, ..plain }),
    ]
}

/// Has `stage` draw at another tier's `settings` from its next frame on, as a player's setting does.
fn change_tier(stage: &mut Stage<'_>, gpu: &std::sync::Arc<GpuContext>, settings: RenderSettings) {
    let mut build = stage.frames.renderer.build_tier(gpu, settings).expect("builds");
    for _ in 0..600 {
        if build.is_ready() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    stage.frames.renderer.take_tier(build, None).expect("taken");
}

/// How often the scene's draws were listed, whole or in part.
fn listed(stats: &RenderStats) -> u32 {
    stats.draw_list_builds + stats.draw_list_patches
}

/// The first desktop tier's that can take the prepass's depth, which has temporal AA.
fn temporal() -> RenderSettings {
    let asks = |settings: &RenderSettings| {
        RenderSettings { main_depth: MainDepth::FromPrepass, ..*settings }.main_depth_from_prepass()
    };
    let table = TierTable::shipped();
    table.tiers().iter().map(|tier| tier.render_settings()).find(asks).expect("a desktop tier")
}

/// The next frames' red, past what temporal AA keeps of the frames before: the mean over its jitter's whole round, and
/// taken from the same place in it each time.
fn settled(stage: &mut Stage<'_>, changed: &[MeshInstance]) -> f32 {
    const ROUND: usize = 16;
    stage.view.cut = true;
    let _ = stage.red(changed);
    stage.view.cut = false;
    let after: Vec<f32> = (1..3 * ROUND).map(|_| stage.red(&[])).collect();
    after[after.len() - ROUND..].iter().sum::<f32>() / ROUND as f32
}

/// A post whole past 1.6 m, half gone half way, and gone at 0.4 m, in every kind of main pass, alpha-tested or not; and
/// whole at every distance to a view that doesn't ask, and where it's a backdrop's.
#[test]
#[ignore = "needs a GPU"]
fn a_post_fades_as_it_nears_the_eye() {
    let gpu = gpu();
    for (name, settings) in arms() {
        for alpha in [AlphaMode::Opaque, AlphaMode::Mask { cutoff: 0.5 }] {
            let mut stage = Stage::new(&gpu, settings);
            let post = stage.upload(Vec3::new(0.05, 3.0, 0.005), alpha);
            let at = |depth: f32| [instance(1, post, Mat4::from_translation(Vec3::new(0.0, EYE, -depth)))];
            // The same post unfaded, for its share at each depth.
            let share = |stage: &mut Stage<'_>, depth: f32| {
                stage.view.solid_fade = DepthFade::NONE;
                let whole = settled(stage, &at(depth));
                assert!(whole > 100.0, "{name}: it shows, {whole}");
                stage.view.solid_fade = FADE;
                settled(stage, &[]) / whole
            };
            let [far, half, gone] = [1.7, 1.0, 0.38].map(|depth| share(&mut stage, depth));
            eprintln!("near: {name} {alpha:?}: {far} at 1.7 m, {half} at 1.0 m, {gone} at 0.38 m");
            assert!((far - 1.0).abs() < 0.01, "{name} {alpha:?}: whole past the fade, {far}");
            assert!((half - 0.5).abs() < 0.08, "{name} {alpha:?}: half gone half way, {half}");
            assert!(gone < 0.01, "{name} {alpha:?}: gone, {gone}");
            let equal = alpha == AlphaMode::Opaque && name == "equal" && gpu.caps().depth32float_stencil8;
            let expected = if equal { MainDepth::FromPrepass } else { MainDepth::Own };
            assert_eq!(stage.stats().main_depth, expected, "{name} {alpha:?}");
            // And a backdrop's stays.
            stage.unfading.push(1);
            let backdrop = share(&mut stage, 0.6);
            assert!((backdrop - 1.0).abs() < 0.01, "{name} {alpha:?}: a backdrop never fades, {backdrop}");
        }
    }
}

/// A slab under the eye is a floor, and stays whole, up to 2 m above the feet of whom the camera follows; higher, it's
/// the roof over them, and fades. A slab over the eye isn't a floor wherever they stand.
#[test]
#[ignore = "needs a GPU"]
fn floors_stay_and_the_roof_over_a_hero_fades() {
    let gpu = gpu();
    for (name, settings) in arms() {
        let mut stage = Stage::new(&gpu, settings);
        let slab = stage.upload(Vec3::new(4.0, 0.05, 4.0), AlphaMode::Opaque);
        // The eye a metre over the slab's top, or a metre under its foot.
        let over = [instance(1, slab, Mat4::from_translation(Vec3::Y * 2.95))];
        let mut share = |height: f32, pitch: f32, feet: Option<f32>| {
            stage.view = ViewData { feet, ..ViewData::new(camera(height, pitch)) };
            let whole = settled(&mut stage, &over);
            stage.view.solid_fade = FADE;
            settled(&mut stage, &[]) / whole
        };
        let (down, up) = (std::f32::consts::FRAC_PI_2 - 0.05, 0.05 - std::f32::consts::FRAC_PI_2);
        let whole = |share: f32| (share - 1.0).abs() < 0.01;
        let [own, terrace, nobody] = [Some(3.0), Some(1.01), None].map(|feet| share(4.0, down, feet));
        assert!(whole(own), "{name}: the floor they stand on stays, {own}");
        assert!(whole(terrace), "{name}: and one 1.99 m over their feet, {terrace}");
        assert!(whole(nobody), "{name}: and one below the eye with nobody followed, {nobody}");
        let roof = share(4.0, down, Some(0.49));
        assert!(roof < 0.7, "{name}: a roof over their head fades, {roof}");
        let [first, later] = [0.98, 0.7].map(|feet| share(4.0, down, Some(feet)));
        assert!(
            first > 0.95 && later < 0.95 && later > roof + 0.05,
            "{name}: one they fall past goes little by little, {first} and {later}"
        );
        let ceiling = share(1.9, up, Some(0.0));
        assert!(ceiling < 0.7, "{name}: and a ceiling over the eye, {ceiling}");
    }
}

/// Posts in front of one another, a wall behind them and a floor, past an eye that walks and turns through them: the
/// main pass that tests `Equal` keeps the opaque pipeline and the prepass's depth on every frame, and draws what the one
/// cutting them itself draws. They're two shaders, so a few pixels may be one step of 255 apart (on WARP 7 of the 768,000
/// differed). One that only one of them leaves out is many steps apart: what's behind it has another colour.
#[test]
#[ignore = "needs a GPU"]
fn testing_equal_draws_what_cutting_in_the_main_pass_draws() {
    let gpu = gpu();
    if !gpu.caps().depth32float_stencil8 {
        return;
    }
    let draw = |main_depth| {
        let mut stage = Stage::new(&gpu, RenderSettings { main_depth, ..temporal() });
        let posts = [[0.05, 0.1, 0.9], [0.05, 0.8, 0.1]].map(|color| {
            let post = solid_of(Vec3::new(0.15, 3.0, 0.15), AlphaMode::Opaque, color, 1.0);
            upload(&mut stage.frames.renderer, &post)
        });
        let wall = stage.upload(Vec3::new(6.0, 3.0, 0.1), AlphaMode::Opaque);
        let floor = stage.upload(Vec3::new(6.0, 0.1, 6.0), AlphaMode::Opaque);
        let at = |id, mesh, x, y, z| instance(id, mesh, Mat4::from_translation(Vec3::new(x, y, z)));
        let mut world = vec![at(1, wall, 0.0, 2.0, -4.0), at(2, floor, 0.0, -0.1, 0.0)];
        world.extend((0..6).map(|n| {
            let post = posts[n as usize % posts.len()];
            at(3 + n, post, n as f32 * 0.3 - 0.8, 1.0, -0.5 - n as f32 * 0.35)
        }));
        (0..40)
            .map(|frame| {
                let eye = Vec3::new(frame as f32 * 0.04 - 0.8, EYE, 0.4 - frame as f32 * 0.03);
                let turn = frame as f32 * 0.05 - 1.0;
                let toward = Vec3::new(turn.sin(), -0.2, -turn.cos());
                let aspect = SIZE.0 as f32 / SIZE.1 as f32;
                let camera = CameraData::look_at(eye, eye + toward, Vec3::Y, 0.9, aspect, 0.05);
                stage.view = ViewData { solid_fade: FADE, feet: Some(0.0), ..ViewData::new(camera) };
                // One goes while it's near.
                stage.removed.extend((frame == 14).then_some(4));
                let pixels = stage.frame(if frame == 0 { &world } else { &[] });
                let stats = stage.stats();
                assert_eq!(stats.main_depth, main_depth, "frame {frame}");
                (pixels, stats)
            })
            .collect::<Vec<_>>()
    };
    let (equal, own) = (draw(MainDepth::FromPrepass), draw(MainDepth::Own));
    let moved = listed(&equal.last().expect("frames").1) - 1;
    assert!(moved > 4, "instances came near and left on {moved} frames");
    let apart = |(equal, own): (&[u8; 4], &[u8; 4])| {
        equal.iter().zip(own).map(|(equal, own)| equal.abs_diff(*own)).max().expect("four channels")
    };
    // How many of each frame's pixels differ, and by how many steps at most.
    let differing: Vec<(usize, u8)> = equal
        .iter()
        .zip(&own)
        .map(|((equal, _), (own, _))| {
            let steps = equal.iter().zip(own).map(apart).filter(|&steps| steps > 0);
            steps.fold((0, 0), |(count, most), steps| (count + 1, most.max(steps)))
        })
        .collect();
    eprintln!("near: pixels that differ, and by how many steps, by frame: {differing:?}");
    // Where a pixel's derivatives read a neighbour the depth test killed (`render::killed_fragments`), its color depends
    // on which was, so there it's printed alone.
    if derivatives_read_a_killed_fragment_whole(&gpu) {
        let (count, most) = differing.iter().fold((0, 0), |(a, b), &(count, most)| (a + count, b.max(most)));
        assert!(count <= 20 && most <= 1, "{count} pixels, by {most} steps at most: {differing:?}");
    }
}

/// A player may change the tier and change it back before anything comes near. The phones' low tier draws no scene
/// prepass, so it builds no near one, and the tier after it has to know all the same that one's wanted.
#[test]
#[ignore = "needs a GPU"]
fn a_declared_fade_lasts_through_a_tier_without_the_prepass() {
    let gpu = std::sync::Arc::new(gpu());
    let table = TierTable::shipped();
    let tier = |id: TierId| table.get(id).render_settings();
    let (high, low) = (tier(TierId::MobileHigh), tier(TierId::MobileLow));
    let mut stage = Stage::new(&gpu, high);
    let post = stage.upload(Vec3::new(0.1, 3.0, 0.1), AlphaMode::Opaque);
    let at = |depth: f32| [instance(1, post, Mat4::from_translation(Vec3::new(0.0, EYE, -depth)))];
    stage.frames.renderer.prewarm(&PipelineInventory { solid_fades: true, ..PipelineInventory::default() });
    let _ = stage.frame(&at(5.0));
    for (name, settings) in [("down", low), ("and up again", high)] {
        change_tier(&mut stage, &gpu, settings);
        let _ = stage.frame(&at(5.0));
        let far = stage.stats().pipelines;
        let _ = stage.frame(&at(1.0));
        let near = stage.stats().pipelines;
        assert_eq!(near.hitches(), far.hitches(), "{name}: nothing's built on the frame the post came near");
        let _ = stage.frame(&at(5.0));
    }
}

/// A zone's trip warms what its pack draws through and doesn't say again that solids fade, which the stage said as it
/// loaded: surfaces that are the first of their kind fade all the same, with nothing built on a frame.
#[test]
#[ignore = "needs a GPU"]
fn a_declared_fade_takes_in_what_a_later_load_brings() {
    let gpu = gpu();
    let high = TierTable::shipped().get(TierId::MobileHigh).render_settings();
    for (name, settings) in arms().into_iter().chain([("mobile-high", high)]) {
        for warmed in [true, false] {
            let mut stage = Stage::new(&gpu, settings);
            let declared = PipelineInventory { solid_fades: true, ..PipelineInventory::default() };
            stage.frames.renderer.prewarm(&declared);
            let _ = stage.frame(&[]);
            if warmed {
                let key = PipelineKey {
                    family: MaterialFamily::Environment,
                    flags: MaterialFlags::empty(),
                    format: PositionFormat::Unorm16,
                    reflection: false,
                };
                let zone = PipelineInventory { meshes: [key].into(), ..PipelineInventory::default() };
                stage.frames.renderer.prewarm(&zone);
            }
            let before = stage.stats().pipelines.first_use_builds;
            let post = stage.upload(Vec3::new(0.1, 3.0, 0.1), AlphaMode::Opaque);
            let at = |depth: f32| [instance(1, post, Mat4::from_translation(Vec3::new(0.0, EYE, -depth)))];
            let _ = stage.frame(&at(5.0));
            let far = stage.stats().pipelines.first_use_builds;
            let _ = stage.frame(&at(1.0));
            let near = stage.stats().pipelines.first_use_builds;
            assert_eq!(near, far, "{name}, warmed {warmed}: nothing's built on the frame the post came near");
            assert_eq!(far == before, warmed, "{name}: a warmed zone's upload builds nothing");
        }
    }
}

/// A load that says its views fade solids builds all they draw through: the first post to come near builds nothing, and
/// a still frame after it leaves the draw list as it is.
#[test]
#[ignore = "needs a GPU"]
fn a_declared_fade_builds_nothing_on_its_first_frame() {
    let gpu = gpu();
    for (name, settings) in arms() {
        for declared in [true, false] {
            let mut stage = Stage::new(&gpu, settings);
            let post = stage.upload(Vec3::new(0.1, 3.0, 0.1), AlphaMode::Opaque);
            let at = |depth: f32| [instance(1, post, Mat4::from_translation(Vec3::new(0.0, EYE, -depth)))];
            let inventory = PipelineInventory { solid_fades: declared, ..PipelineInventory::default() };
            stage.frames.renderer.prewarm(&inventory);
            let _ = stage.frame(&at(5.0));
            let far = stage.stats();
            let _ = stage.frame(&at(1.0));
            let near = stage.stats();
            let built = near.pipelines.first_use_builds - far.pipelines.first_use_builds;
            assert_eq!(built == 0, declared, "{name}: {built} built on the frame it came near");
            assert_eq!(
                near.environment_draws, far.environment_draws,
                "{name}: an environment draw either way"
            );
            assert_eq!(listed(&near), listed(&far) + 1, "{name}: coming near lists it anew");
            let _ = stage.frame(&[]);
            assert_eq!(listed(&stage.stats()), listed(&near), "{name}: and then it's near");
        }
    }
}

/// A post just behind the eye, half faded were it in view, casts its whole shadow down the floor ahead.
#[test]
#[ignore = "needs a GPU"]
fn what_fades_casts_its_whole_shadow() {
    let gpu = gpu();
    let draw = |solid_fade, post: bool| {
        let mut stage = Stage::new(&gpu, temporal());
        stage.frames.sun.direction = Vec3::new(0.1, -1.0, -1.0).normalize();
        stage.view = ViewData { solid_fade, feet: Some(0.0), ..ViewData::new(camera(EYE, 0.5)) };
        let floor = stage.upload(Vec3::new(8.0, 0.1, 8.0), AlphaMode::Opaque);
        let thin = stage.upload(Vec3::new(0.2, 2.0, 0.2), AlphaMode::Opaque);
        let mut world = vec![instance(1, floor, Mat4::from_translation(Vec3::Y * -0.1))];
        if post {
            world.push(instance(2, thin, Mat4::from_translation(Vec3::new(0.0, 2.0, 0.9))));
        }
        let _ = stage.frame(&world);
        (stage.frame(&[]), stage.stats().passes.shadows())
    };
    let (whole, cast) = draw(DepthFade::NONE, true);
    let (faded, near) = draw(FADE, true);
    let shaded =
        whole.iter().zip(&draw(DepthFade::NONE, false).0).filter(|(with, bare)| with != bare).count();
    assert!(shaded > 500, "its shadow shows at {shaded} pixels");
    assert!(whole == faded, "the floor's the same");
    assert_eq!(near, cast, "and the shadow passes draw the same");
}

/// A slope a little under the facing that makes a floor stays whole to its last pixel, and one a little over it fades,
/// however far from the world's origin they stand: world positions there step by as much as a pixel's width.
#[test]
#[ignore = "needs a GPU"]
fn a_slope_is_a_floor_or_not_far_from_the_origin() {
    let gpu = gpu();
    for (name, settings) in arms() {
        for place in [Vec3::new(42.0, 3.0, -100.0), Vec3::new(700.0, 3.0, -900.0)] {
            for (degrees, floor) in [(45.0_f32, true), (46.2, false)] {
                let mut stage = Stage::new(&gpu, settings);
                stage.texture = target(&gpu, FORMAT, (1920, 1080));
                let slab = stage.upload(Vec3::new(4.0, 0.05, 4.0), AlphaMode::Opaque);
                let turn = Mat4::from_rotation_x(degrees.to_radians());
                let at = Mat4::from_translation(place) * turn * Mat4::from_translation(Vec3::Y * -0.05);
                // Square at it from 0.6 m off.
                let eye = place + turn.transform_vector3(Vec3::Y) * 0.6;
                let camera = CameraData::look_at(eye, place, Vec3::X, 0.9, 16.0 / 9.0, 0.05);
                let mut red = |solid_fade| {
                    stage.view =
                        ViewData { solid_fade, feet: Some(place.y), cut: true, ..ViewData::new(camera) };
                    stage.red(&[instance(1, slab, at)])
                };
                let share = red(DepthFade::NONE).recip() * red(FADE);
                eprintln!("near: {name}, {degrees} degrees at {place}: {share}");
                let right = if floor { (share - 1.0).abs() < 1e-3 } else { share < 0.1 };
                assert!(right, "{name}: {degrees} degrees at {place}: {share} of it stays");
            }
        }
    }
}

/// An opaque material's alpha is nobody's business: one of 0 draws every byte one of 1 does, near the eye too, where a
/// main pass with a depth of its own draws it through the alpha-tested surfaces' pipeline.
#[test]
#[ignore = "needs a GPU"]
fn an_opaque_materials_alpha_opens_no_holes() {
    let gpu = gpu();
    for (name, settings) in arms() {
        let draw = |base: f32, depth: f32| {
            let mut stage = Stage::new(&gpu, settings);
            let mesh = solid_of(Vec3::new(0.05, 3.0, 0.005), AlphaMode::Opaque, RED, base);
            let post = upload(&mut stage.frames.renderer, &mesh);
            stage.frame(&[instance(1, post, Mat4::from_translation(Vec3::new(0.0, EYE, -depth)))])
        };
        for depth in [5.0, 1.0] {
            assert!(draw(1.0, depth) == draw(0.0, depth), "{name}: at {depth} m");
        }
    }
}

/// The holes show what's behind, a grey sky here, and not black (docs/conventions.md, "Fragment stages that cut pixels
/// out").
#[test]
#[ignore = "needs a GPU"]
fn the_holes_show_what_is_behind() {
    let gpu = gpu();
    for (name, settings) in arms() {
        let mut stage = Stage::new(&gpu, settings);
        stage.frames.sky =
            SkyGradient { zenith: Vec3::splat(0.4), horizon: Vec3::splat(0.4), ..stage.frames.sky };
        let wall = stage.upload(Vec3::new(4.0, 3.0, 0.005), AlphaMode::Opaque);
        let mut darkest = |solid_fade| {
            stage.view.solid_fade = solid_fade;
            stage.view.cut = true;
            let at = [instance(1, wall, Mat4::from_translation(Vec3::new(0.0, EYE, -1.0)))];
            stage.frame(&at).into_iter().map(|[red, ..]| red).min().expect("pixels")
        };
        let (whole, holed) = (darkest(DepthFade::NONE), darkest(FADE));
        eprintln!("near: {name}: the darkest red is {whole} whole and {holed} with holes");
        assert!(whole > 60 && holed > 60, "{name}: {whole}, {holed}");
    }
}
