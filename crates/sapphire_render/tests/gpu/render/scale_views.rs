//! The scale debug views (M5 X1, the renderer's `debug_view` module): each instance's pixels in the
//! colour of what the frame did with it, the level it drew at, its textures' debt, the views that
//! drew it and the runs a cascade drew it in; a cull pose that culls in the camera's place while the
//! passes draw from the camera; the overdraw replay's depth rule; and with no view shown, every tier
//! drawing what it draws without them, byte for byte, with the same pipelines. Run alone with
//! `cargo test -p sapphire_render --test gpu render::scale_views:: -- --ignored --test-threads=1`.

use sapphire_assets::material::EnvironmentMaterial;
use sapphire_assets::texture::{Texture, TextureDesc, TextureFormat};
use sapphire_render::debug_view::{
    CULLING_LEGEND, LEVELS_LEGEND, RUNS_LEGEND, SCALE_CULLED, SCALE_NEUTRAL, ScaleCell, TEXTURES_LEGEND,
};
use sapphire_render::quality::TierTable;
use sapphire_render::texture::GpuTexture;
use sapphire_render::{
    CharacterBody, CharacterDetail, CharacterFace, CharacterInstance, CharacterLighting, CullPose, DebugView,
    DrawRuns, DrawnBy, LevelsMode, MainDepth, MaterialDrive, StreamedTops,
};

use super::character_levels::sphere_with_levels;
use super::levels::{camera_at, frames_with, shadowed, square_with_levels, street, with_levels};
use super::*;

const SIZE: (u32, u32) = (96, 96);

/// A legend's cell's display color as the target's bytes.
fn cell_bytes(legend: &[ScaleCell], name: &str) -> [u8; 3] {
    let cell = legend.iter().find(|cell| cell.name == name).expect("a cell of the legend");
    bytes(cell.color)
}

fn bytes(color: [f32; 3]) -> [u8; 3] {
    color.map(|channel| (channel * 255.0).round() as u8)
}

fn close(pixel: [u8; 4], color: [u8; 3]) -> bool {
    (0..3).all(|c| pixel[c].abs_diff(color[c]) <= 3)
}

fn at(pixels: &[[u8; 4]], (x, y): (u32, u32)) -> [u8; 4] {
    pixels[(y * SIZE.0 + x) as usize]
}

/// How many of `pixels` above the legend bar (which shows every cell, along the bottom 6% of the
/// frame) are `color`.
fn count(pixels: &[[u8; 4]], color: [u8; 3]) -> usize {
    let above = (SIZE.1 as f32 * 0.93) as usize * SIZE.0 as usize;
    pixels[..above].iter().filter(|&&pixel| close(pixel, color)).count()
}

/// One frame (after the first, which adds `instances`) showing `view`, read back.
fn shown(
    gpu: &GpuContext,
    texture: &wgpu::Texture,
    frames: &mut Frames,
    (camera, instances): (CameraData, &[MeshInstance]),
    view: DebugView,
    frame: u32,
) -> Vec<[u8; 4]> {
    let target = texture.create_view(&Default::default());
    frames.renderer.set_debug_view(view);
    let changed = if frame == 0 { instances } else { &[] };
    assert!(frames.render(gpu, &target, camera, changed, &[]).is_none(), "{view:?}");
    read_back(gpu, texture)
}

#[test]
#[ignore = "needs a GPU"]
fn the_levels_view_shows_each_draws_level_and_follows_a_forced_one() {
    let gpu = gpu();
    let texture = target(&gpu, FORMAT, SIZE);
    // The square fills most of the view; its lower-right half is every level's.
    let camera = camera_at(Vec3::new(0.0, 0.0, 1.2), Vec3::ZERO);
    let mesh = square_with_levels();
    let lower_right = (66, 66);
    for (mode, cell) in [(LevelsMode::Fixed(0), "level 0"), (LevelsMode::Fixed(1), "level 1")] {
        let (mut frames, square) = frames_with(&gpu, with_levels(mode, RenderSettings::default()), &mesh);
        let instances = [instance(0, square, Mat4::IDENTITY)];
        let pixels = shown(&gpu, &texture, &mut frames, (camera, &instances), DebugView::Levels, 0);
        let pixel = at(&pixels, lower_right);
        assert!(close(pixel, cell_bytes(&LEVELS_LEGEND, cell)), "{mode:?}: {pixel:?} isn't {cell}'s");
        assert_eq!(frames.renderer.stats().debug_view.view, DebugView::Levels);
    }
    // Chosen by error, the near squares of a street draw level 0 and the far ones level 1.
    let (mut frames, square) = frames_with(&gpu, shadowed(), &mesh);
    let (instances, camera) = street(&mut frames, square);
    let pixels = (0..3)
        .map(|frame| shown(&gpu, &texture, &mut frames, (camera, &instances), DebugView::Levels, frame))
        .last()
        .expect("frames");
    let near = count(&pixels, cell_bytes(&LEVELS_LEGEND, "level 0"));
    let far = count(&pixels, cell_bytes(&LEVELS_LEGEND, "level 1"));
    assert!(near > 0 && far > 0, "level 0 on {near} pixels, level 1 on {far}");
}

/// A 4 × 4 white texture, standing in for a streamed one.
fn white(gpu: &GpuContext) -> GpuTexture {
    let desc = TextureDesc {
        format: TextureFormat::Rgba8UnormSrgb,
        width: 4,
        height: 4,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    };
    let texels = [255u8; 64];
    GpuTexture::upload(gpu, &Texture { desc, levels: vec![&texels] }, "white").expect("a texture")
}

#[test]
#[ignore = "needs a GPU"]
fn the_texture_view_shows_a_materials_worst_streamed_texture() {
    let gpu = gpu();
    let texture = target(&gpu, FORMAT, SIZE);
    let mut frames = Frames::with_settings(&gpu, FORMAT, RenderSettings::default()).expect("renderer");
    let map: sapphire_assets::AssetId = "3d1f6a2b-8c4e-4f5a-9b7d-2e6c8a0f1b3d".parse().expect("an asset ID");
    let environment = EnvironmentMaterial { base_color_map: Some(map), ..EnvironmentMaterial::default() };
    let swizzles = vec![Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    let material = Material::from_document(&environment, &swizzles).expect("a valid material");
    let bytes = material.to_cooked().expect("cook");
    let white = white(&gpu);
    let handle = frames
        .renderer
        .upload_material(Material::read(&bytes).expect("read"), |id| (id == map).then_some(&white))
        .expect("upload");
    let bytes = square_with_levels().to_cooked().expect("cook");
    let square = frames.renderer.upload_mesh(Mesh::read(&bytes).expect("read"), &[handle]).expect("upload");
    let instances = [instance(0, square, Mat4::IDENTITY)];
    let camera = camera_at(Vec3::new(0.0, 0.0, 1.2), Vec3::ZERO);
    let middle = (66, 66);
    // Nothing sent (streaming off, or the texture held whole): not streamed. Then the tops the app
    // sends, each a frame.
    let pixels = shown(&gpu, &texture, &mut frames, (camera, &instances), DebugView::Textures, 0);
    assert!(
        close(at(&pixels, middle), cell_bytes(&TEXTURES_LEGEND, "not streamed")),
        "{:?}",
        at(&pixels, middle)
    );
    for (frame, (wanted, resident, cell)) in (1..).zip([
        (1, 1, "as wanted"),
        (2, 1, "finer than wanted"),
        (0, 1, "a level coarse"),
        (0, 2, "two levels coarse"),
        (1, 5, "three levels coarse or more"),
    ]) {
        frames.renderer.set_texture_tops([(map, StreamedTops { wanted, resident })]);
        let pixels = shown(&gpu, &texture, &mut frames, (camera, &instances), DebugView::Textures, frame);
        let pixel = at(&pixels, middle);
        assert!(
            close(pixel, cell_bytes(&TEXTURES_LEGEND, cell)),
            "{wanted} wanted, {resident} resident: {pixel:?}"
        );
    }
}

/// Two squares a meter either side of the view's axis, 4 m ahead, and the camera; a pose 1 m to the
/// left of the camera turned 20 degrees further left, which sees the left square alone.
fn pair(square: MeshHandle) -> ([MeshInstance; 2], CameraData, CullPose, [(u32, u32); 2]) {
    let (left, right) = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 0.0, -2.0));
    let camera = camera_at(Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -2.0));
    let instances = [
        instance(0, square, Mat4::from_translation(left)),
        instance(1, square, Mat4::from_translation(right)),
    ];
    let pose = CullPose { position: Vec3::new(-1.0, 0.0, 2.0), yaw: (-20f32).to_radians(), pitch: 0.0 };
    // The squares' lower-right quarters, which every level covers.
    let pixel = |center: Vec3| {
        let clip = camera.proj * camera.view * (center + Vec3::new(0.2, -0.2, 0.0)).extend(1.0);
        let ndc = clip.truncate() / clip.w;
        (((ndc.x * 0.5 + 0.5) * SIZE.0 as f32) as u32, ((0.5 - ndc.y * 0.5) * SIZE.1 as f32) as u32)
    };
    (instances, camera, pose, [pixel(left), pixel(right)])
}

/// Whether `pixel` is `color` or, where its stripes are, black.
fn striped(pixel: [u8; 4], color: [f32; 3]) -> bool {
    close(pixel, bytes(color)) || close(pixel, [0; 3])
}

#[test]
#[ignore = "needs a GPU"]
fn a_cull_pose_culls_in_the_cameras_place_while_the_passes_draw_from_the_camera() {
    let gpu = gpu();
    let texture = target(&gpu, FORMAT, SIZE);
    let (mut frames, square) = frames_with(&gpu, RenderSettings::default(), &square_with_levels());
    let (instances, camera, pose, [left, right]) = pair(square);
    let scene = (camera, &instances[..]);
    let neutral = bytes(SCALE_NEUTRAL);
    // From the camera both squares draw, at level 0.
    let pixels = shown(&gpu, &texture, &mut frames, scene, DebugView::Levels, 0);
    assert!(
        close(at(&pixels, left), neutral) && close(at(&pixels, right), neutral),
        "{:?} {:?}",
        at(&pixels, left),
        at(&pixels, right)
    );
    let base = shown(&gpu, &texture, &mut frames, scene, DebugView::Off, 1);
    // From the pose the right square is outside: culled, striped; the left one its level.
    frames.renderer.set_cull_pose(Some(pose));
    let pixels = shown(&gpu, &texture, &mut frames, scene, DebugView::Levels, 2);
    assert!(close(at(&pixels, left), neutral), "inside the pose: {:?}", at(&pixels, left));
    let culled: Vec<_> = (0..12).map(|dx| at(&pixels, (right.0 - 6 + dx, right.1))).collect();
    assert!(culled.iter().all(|&pixel| striped(pixel, SCALE_CULLED)), "outside the pose: {culled:?}");
    assert!(culled.iter().any(|&pixel| close(pixel, bytes(SCALE_CULLED))), "{culled:?}");
    let pixels = shown(&gpu, &texture, &mut frames, scene, DebugView::Culling, 3);
    let frustum =
        CULLING_LEGEND.iter().find(|cell| cell.name == "culled by the frustum").expect("a cell").color;
    assert!(striped(at(&pixels, right), frustum), "{:?}", at(&pixels, right));
    assert!(
        close(at(&pixels, left), cell_bytes(&CULLING_LEGEND, "the main view alone")),
        "{:?}",
        at(&pixels, left)
    );
    assert_eq!(frames.renderer.stats().view_culling.culled, 1, "the pose's verdicts");
    // With no scale view the pose changes nothing: the frame is the camera's, byte for byte.
    let off = shown(&gpu, &texture, &mut frames, scene, DebugView::Off, 4);
    assert!(off == base, "a pose with no view shown is ignored");
    assert_eq!(frames.renderer.stats().view_culling.culled, 0);
}

/// The levels view of the leveled skinned sphere as a character that may draw coarser, from 5 m in front of it,
/// after a frame for each of `steps`: whether it's culled by a pose that looks away, and the bend it's posed with, if
/// that frame sends one. With it, what drew the character in the last frame.
fn levels_of_a_character(
    gpu: &GpuContext,
    settings: RenderSettings,
    steps: &[(bool, Option<f32>)],
) -> (Vec<[u8; 4]>, DrawnBy) {
    let mut frames = Frames::with_settings(gpu, FORMAT, settings).expect("renderer");
    let sphere = upload(&mut frames.renderer, &sphere_with_levels());
    let texture = target(gpu, FORMAT, SIZE);
    let view = texture.create_view(&Default::default());
    let camera = camera_at(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO);
    let away = CullPose { position: Vec3::new(0.0, 0.0, 5.0), yaw: 180f32.to_radians(), pitch: 0.0 };
    let key = DirectionalLight { direction: Vec3::NEG_Y, color: Vec3::ONE, intensity: 1.0 };
    frames.renderer.set_debug_view(DebugView::Levels);
    for (frame, &(culled, pose)) in steps.iter().enumerate() {
        frames.renderer.set_cull_pose(culled.then_some(away));
        let packet = frames.packets.begin();
        packet.views.push(ViewData::new(camera));
        packet.sun = DirectionalLight {
            direction: Vec3::new(-0.3, -0.8, -0.5).normalize(),
            color: Vec3::ONE,
            intensity: 1.0,
        };
        packet.sky = frames.sky;
        packet.ambient = frames.ambient;
        packet.post = frames.post;
        if frame == 0 {
            packet.instances.changed.push(instance(1, sphere, Mat4::IDENTITY));
        }
        if let Some(angle) = pose {
            packet.push_skinned(InstanceId(1), bend(angle, 0.3 * angle), [0.0]);
        }
        packet.characters.push(CharacterInstance {
            id: InstanceId(1),
            lighting: CharacterLighting::unstyled(key),
            face: CharacterFace::default(),
            body: CharacterBody::capsule(Vec3::NEG_Y, Vec3::Y, 0.6).with_detail(CharacterDetail::ByError),
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        });
        let scope = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        frames.renderer.prepare(gpu, frames.packets.current());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        frames.renderer.record(&mut graph, target).expect("a view and a target");
        frames.graph.execute(gpu, graph).expect("a valid graph");
        assert!(pollster::block_on(scope.pop()).is_none(), "no validation error");
    }
    assert_eq!(frames.renderer.stats().view_culling.culled, u32::from(steps.last().expect("a step").0));
    (read_back(gpu, &texture), frames.renderer.drawn_by(InstanceId(1)).expect("live"))
}

#[test]
#[ignore = "needs a GPU"]
fn a_culled_character_replays_whole_and_as_it_was_last_posed() {
    let gpu = gpu();
    let settings = |shadows| {
        let settings = if shadows { shadowed() } else { RenderSettings { shadows: None, ..shadowed() } };
        with_levels(LevelsMode::Fixed(1), settings)
    };
    let magenta = bytes(SCALE_CULLED);
    // Drawn whole with its pose, then culled holding it: its outputs hold what the replay must show.
    let whole = with_levels(LevelsMode::Fixed(0), settings(false));
    let (expected, _) = levels_of_a_character(&gpu, whole, &[(false, Some(0.6)), (true, None)]);
    assert!(count(&expected, magenta) > 200, "{} pixels striped", count(&expected, magenta));
    // Culled from its first frame, no view ever drew it.
    let culled = [(true, Some(0.6)), (true, None)];
    let (never, drawn) = levels_of_a_character(&gpu, settings(false), &culled);
    assert!(!drawn.any(), "{drawn:?}");
    assert!(never == expected, "never drawn: {} pixels striped", count(&never, magenta));
    // Posed again once culled, it shows the new pose, not the one it was last drawn with.
    let again = [(false, Some(0.0)), (true, Some(0.6))];
    let (posed, _) = levels_of_a_character(&gpu, settings(false), &again);
    assert!(posed == expected, "posed again: {} pixels striped", count(&posed, magenta));
    // Its shadow map alone draws it, at level 1: the replay's level 0 still has every vertex.
    let (cast, drawn) = levels_of_a_character(&gpu, settings(true), &culled);
    assert!(!drawn.view && drawn.shadow && drawn.finest == 1, "{drawn:?}");
    assert!(cast == expected, "cast at level 1: {} pixels striped", count(&cast, magenta));
}

#[test]
#[ignore = "needs a GPU"]
fn the_culling_view_tags_what_a_held_cascade_holds_as_a_shadow() {
    // Held cascades (M5 D8, every tier's): a still view draws no cascade after its first frame, and
    // their maps hold what they drew. The square outside the cull pose's view casts into a cascade:
    // the culling view tags it "a shadow alone" on every frame, not only on those that draw a
    // cascade (M5 Z3a). The runs view's tags stay this frame's, as its legend says.
    use sapphire_render::{CascadeCache, ShadowSettings};

    let gpu = gpu();
    let texture = target(&gpu, FORMAT, SIZE);
    let shadows = ShadowSettings { resolution: 256, cache: CascadeCache::Held, ..ShadowSettings::default() };
    let settings = RenderSettings { shadows: Some(shadows), ..RenderSettings::default() };
    let (mut frames, square) = frames_with(&gpu, settings, &square_with_levels());
    frames.sun = DirectionalLight {
        direction: Vec3::new(-0.4, -0.7, -0.6).normalize(),
        color: Vec3::ONE,
        intensity: 1.0,
    };
    let (instances, camera, pose, [_, right]) = pair(square);
    frames.renderer.set_cull_pose(Some(pose));
    let scene = (camera, &instances[..]);
    let alone = cell_bytes(&CULLING_LEGEND, "a shadow alone");
    let (mut drawn, mut tagged) = (Vec::new(), Vec::new());
    for frame in 0..4 {
        let pixels = shown(&gpu, &texture, &mut frames, scene, DebugView::Culling, frame);
        drawn.push(frames.renderer.stats().shadows.cascades_drawn);
        tagged.push(close(at(&pixels, right), alone));
    }
    // The first frame draws the cascades and a still view none after it: the case, or the test
    // proves nothing.
    assert!(drawn[0] > 0 && drawn[2..].iter().all(|&count| count == 0), "cascades drawn {drawn:?}");
    assert!(tagged[0], "the frame that draws the cascades tags the square a shadow alone");
    assert!(tagged.iter().all(|&tag| tag), "a shadow alone on {tagged:?}, cascades drawn {drawn:?}");
    // The runs view: no shadow view drew it this frame.
    let pixels = shown(&gpu, &texture, &mut frames, scene, DebugView::Runs, 4);
    assert!(
        striped(at(&pixels, right), SCALE_CULLED),
        "the runs view: culled with no shadow drawing it this frame: {:?}",
        at(&pixels, right)
    );
}

#[test]
#[ignore = "needs a GPU"]
fn the_runs_view_shows_equal_props_a_cascade_draws_in_one_call() {
    let gpu = gpu();
    let texture = target(&gpu, FORMAT, SIZE);
    let (mut frames, square) = frames_with(&gpu, shadowed(), &square_with_levels());
    frames.sun = DirectionalLight {
        direction: Vec3::new(-0.4, -0.7, -0.6).normalize(),
        color: Vec3::ONE,
        intensity: 1.0,
    };
    // Four equal squares side by side, near enough to draw level 0 in the view and the cascades.
    let instances: Vec<_> = (0..4)
        .map(|n| instance(n, square, Mat4::from_translation(Vec3::new(-1.2 + 0.8 * n as f32, 0.0, -2.0))))
        .collect();
    let camera = camera_at(Vec3::new(0.0, 0.0, 1.5), Vec3::new(0.0, 0.0, -2.0));
    let pixels = (0..3)
        .map(|frame| shown(&gpu, &texture, &mut frames, (camera, &instances), DebugView::Runs, frame))
        .last()
        .expect("frames");
    let runs = frames.renderer.stats().runs;
    let in_runs = count(&pixels, cell_bytes(&RUNS_LEGEND, "a run of 3 to 8"));
    assert!(in_runs > 200, "{in_runs} pixels in a run of 3 to 8; {runs:?}");
    assert_eq!(count(&pixels, cell_bytes(&RUNS_LEGEND, "alone")), 0, "{runs:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn with_no_view_shown_every_tier_draws_what_it_draws_without_them() {
    let gpu = gpu();
    let texture = target(&gpu, FORMAT, SIZE);
    let mesh = square_with_levels();
    let table = TierTable::shipped();
    for tier in table.tiers() {
        let settings = tier.render_settings();
        // A renderer that never hears of the scale views, and one sent a pose and tops with none
        // shown: the same picture, the same counts and the same pipelines.
        let [plain, told] = [false, true].map(|told| {
            let (mut frames, square) = frames_with(&gpu, settings, &mesh);
            let (instances, camera) = street(&mut frames, square);
            if told {
                frames.renderer.set_cull_pose(Some(CullPose { position: Vec3::ZERO, yaw: 3.0, pitch: 0.0 }));
                frames.renderer.set_texture_tops([]);
            }
            let pixels = (0..3)
                .map(|frame| shown(&gpu, &texture, &mut frames, (camera, &instances), DebugView::Off, frame))
                .last()
                .expect("frames");
            let stats = frames.renderer.stats();
            // As shipped, every tier's main pass writes its own depth, which the overdraw
            // view's replay counts as.
            assert_eq!(stats.main_depth, MainDepth::Own, "{:?}", tier.id);
            (pixels, stats)
        });
        assert!(plain.0 == told.0, "{:?}: the same picture", tier.id);
        assert_eq!(plain.1.passes, told.1.passes, "{:?}", tier.id);
        assert_eq!(plain.1.view_culling, told.1.view_culling, "{:?}", tier.id);
        let pipelines = |stats: &sapphire_render::RenderStats| {
            (
                stats.character_pipelines,
                stats.environment_pipelines,
                stats.foliage_pipelines,
                stats.debug_view,
            )
        };
        assert_eq!(pipelines(&plain.1), pipelines(&told.1), "{:?}", tier.id);
        assert_eq!(told.1.debug_view, Default::default(), "{:?}: nothing of the views built", tier.id);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_overdraw_view_answers_to_the_main_depth_a_frame_took() {
    let gpu = gpu();
    let texture = target(&gpu, FORMAT, SIZE);
    let mesh = square_with_levels();
    let table = TierTable::shipped();
    // A desktop tier's settings with its own depth and with the prepass's asked for (M5 D10): the
    // overdraw view shows on both, and the frame says which depth its main pass took. The prepass's
    // holds only where the main view forms no runs, so the shadow views' alone (M5 D2).
    let asked = |tier: &sapphire_render::quality::QualityTier| RenderSettings {
        main_depth: MainDepth::FromPrepass,
        draw_runs: DrawRuns::Shadows,
        ..tier.render_settings()
    };
    let tier =
        table.tiers().iter().find(|tier| asked(tier).main_depth_from_prepass()).expect("a desktop tier");
    for asked in [MainDepth::Own, MainDepth::FromPrepass] {
        let settings =
            RenderSettings { main_depth: asked, draw_runs: DrawRuns::Shadows, ..tier.render_settings() };
        let (mut frames, square) = frames_with(&gpu, settings, &mesh);
        let (instances, camera) = street(&mut frames, square);
        let pixels = (0..3)
            .map(|frame| shown(&gpu, &texture, &mut frames, (camera, &instances), DebugView::Overdraw, frame))
            .last()
            .expect("frames");
        let stats = frames.renderer.stats();
        assert_eq!(stats.main_depth, asked, "the depth the main pass took");
        assert_eq!(stats.debug_view.view, DebugView::Overdraw, "{asked:?}");
        assert!(pixels.iter().any(|pixel| pixel[..3] != [0, 0, 0]), "{asked:?}: the view drew");
    }
}
