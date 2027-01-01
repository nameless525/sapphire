use glam::{Affine3A, Mat4, Vec3};
use sapphire_assets::material::{MaterialFamily, MaterialFlags};
use sapphire_assets::mesh::PositionFormat;

use super::*;
use crate::characters::CharacterList;
use crate::gpu_types::Dequantize;
use crate::levels::LevelsMode;
use crate::materials::MaterialHandle;
use crate::mesh_pool::{DeformSource, MeshStreams, Placement, SubmeshDraw, SubmeshMaterial};
use crate::scene::DrawLimits;
use crate::{CellPart, InstanceDeltas, InstanceId, MeshHandle, MeshInstance};

const SIZE: (u32, u32) = (640, 360);
const NEAR: f32 = 0.05;

/// A camera at `eye` looking down −z, 60° high.
fn camera_at(eye: Vec3) -> CameraData {
    CameraData::look_at(eye, eye + Vec3::NEG_Z, Vec3::Y, 60f32.to_radians(), 640.0 / 360.0, NEAR)
}

fn camera() -> CameraData {
    camera_at(Vec3::ZERO)
}

fn frustum(pad: f32) -> Frustum {
    let camera = camera();
    Frustum::new(camera.proj * camera.view, SIZE, pad)
}

/// The world point `depth` meters ahead that lands at normalized device coordinates `ndc`:
/// reverse-Z with an infinite far plane puts it at depth `NEAR / depth`.
fn at(ndc: [f32; 2], depth: f32) -> Vec3 {
    let camera = camera();
    (camera.proj * camera.view).inverse().project_point3(Vec3::new(ndc[0], ndc[1], NEAR / depth))
}

#[test]
fn spheres_inside_straddling_and_outside() {
    let frustum = frustum(0.0);
    let sphere = |center, radius| Sphere { center, radius };
    assert!(!frustum.excludes(&sphere(Vec3::new(0.0, 0.0, -10.0), 1.0)), "ahead");
    assert!(!frustum.excludes(&sphere(at([1.0, 0.0], 10.0), 0.01)), "on the right edge");
    assert!(!frustum.excludes(&sphere(at([1.2, 0.0], 10.0), 5.0)), "past it, but reaching in");
    assert!(frustum.excludes(&sphere(at([1.2, 0.0], 10.0), 0.5)), "past it");
    assert!(frustum.excludes(&sphere(at([-1.2, 0.3], 10.0), 0.5)), "past the left edge");
    assert!(frustum.excludes(&sphere(at([0.2, 1.3], 10.0), 0.5)), "above");
    assert!(frustum.excludes(&sphere(at([0.2, -1.3], 10.0), 0.5)), "below");
    assert!(frustum.excludes(&sphere(Vec3::new(0.0, 0.0, 10.0), 1.0)), "behind");
    assert!(!frustum.excludes(&sphere(Vec3::new(0.0, 0.0, 0.5), 1.0)), "around the camera");
    // The near plane, 5 cm ahead.
    assert!(frustum.excludes(&sphere(Vec3::new(0.0, 0.0, -0.02), 0.02)), "short of the near plane");
    assert!(!frustum.excludes(&sphere(Vec3::new(0.0, 0.0, -0.02), 0.04)), "reaching past it");
    // Beside the view, without the near plane (a hull's test): the sides still leave out what is
    // behind, and keep what is short of the near plane.
    assert!(!frustum.excludes_beside(&sphere(Vec3::new(0.0, 0.0, -0.02), 0.02)), "short of the near plane");
    assert!(frustum.excludes_beside(&sphere(Vec3::new(0.0, 0.0, 10.0), 1.0)), "behind");
    assert!(frustum.excludes_beside(&sphere(at([1.2, 0.0], 10.0), 0.5)), "past the right edge");
    // Far away, as the mountains are.
    assert!(!frustum.excludes(&sphere(Vec3::new(0.0, 100.0, -3000.0), 200.0)));
    assert!(frustum.excludes(&sphere(Vec3::new(3000.0, 0.0, 0.0), 200.0)), "beside, far");
    // Not finite: kept.
    for center in [Vec3::NAN, Vec3::new(f32::INFINITY, 0.0, -1.0)] {
        assert!(!frustum.excludes(&sphere(center, 1.0)), "{center}");
    }
    assert!(!frustum.excludes(&sphere(Vec3::new(0.0, 0.0, 10.0), f32::NAN)));
}

/// M6 E1: an effect's box is left out only when a side has all of it behind, by its corner farthest along: never
/// a box a sphere round it would keep but whose corner reaches in, and never one that isn't finite.
#[test]
fn boxes_inside_straddling_and_outside() {
    let frustum = frustum(0.0);
    let cube = |center: Vec3, half: f32| (center - half, center + half);
    let excludes = |(min, max): (Vec3, Vec3)| frustum.excludes_box(min, max);
    assert!(!excludes(cube(Vec3::new(0.0, 0.0, -10.0), 1.0)), "ahead");
    assert!(!excludes(cube(at([1.2, 0.0], 10.0), 5.0)), "past the right edge, but reaching in");
    assert!(excludes(cube(at([1.2, 0.0], 10.0), 0.5)), "past it");
    assert!(excludes(cube(at([0.2, -1.3], 10.0), 0.5)), "below");
    assert!(excludes(cube(Vec3::new(0.0, 0.0, 10.0), 1.0)), "behind");
    assert!(!excludes(cube(Vec3::new(0.0, 0.0, 0.5), 1.0)), "round the camera");
    // A long box, a trail along the view's side: its middle is far out, one end in the view.
    let (inside, outside) = (at([0.9, 0.0], 10.0), at([3.0, 0.0], 10.0));
    assert!(!excludes((inside.min(outside), inside.max(outside))), "a trail reaching in");
    // Its farthest corner, not its middle: a box straddling the side's plane by a corner alone.
    let past = at([1.0, 0.0], 10.0) + Vec3::new(0.3, 0.0, 0.0);
    assert!(!excludes(cube(past, 0.31)), "a corner over the side");
    assert!(excludes(cube(past + Vec3::new(0.5, 0.0, 0.0), 0.31)), "wholly past it");
    for (min, max) in [(Vec3::NAN, Vec3::ONE), (Vec3::NEG_INFINITY, Vec3::new(1.0, 1.0, 20.0))] {
        assert!(!excludes((min, max)), "not finite: {min} {max}");
    }
}

#[test]
fn padding_keeps_spheres_within_its_pixels_of_the_edge() {
    let padded = frustum(PAD_PIXELS);
    let unpadded = frustum(0.0);
    // A pixel is 2 / 640 of x, 2 / 360 of y. Tiny spheres a pixel and three pixels past each
    // side.
    let tiny = |ndc: [f32; 2]| Sphere { center: at(ndc, 20.0), radius: 1e-4 };
    let (px, py) = (2.0 / 640.0, 2.0 / 360.0);
    for (x, y) in [(1.0, 0.0), (-1.0, 0.3), (0.5, 1.0), (-0.5, -1.0)] {
        let step = [x * px, y * py];
        let one = tiny([x + step[0], y + step[1]]);
        let three = tiny([x + 3.0 * step[0], y + 3.0 * step[1]]);
        assert!(!padded.excludes(&one) && unpadded.excludes(&one), "a pixel past ({x}, {y})");
        assert!(padded.excludes(&three), "three pixels past ({x}, {y})");
    }
}

#[test]
fn excludes_matches_a_projection_of_the_center_for_points() {
    // Seeded points: excluded exactly when their projection lands outside the padded image
    // or behind the near plane, up to the slack.
    let camera = camera();
    let clip_from_world = camera.proj * camera.view;
    let frustum = frustum(PAD_PIXELS);
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = |low: f32, high: f32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        low + (high - low) * ((state >> 40) as f32 / (1u64 << 24) as f32)
    };
    let mut culled = 0;
    for _ in 0..20_000 {
        let center = Vec3::new(next(-40.0, 40.0), next(-25.0, 25.0), next(-60.0, 5.0));
        let excluded = frustum.excludes(&Sphere { center, radius: 0.0 });
        let shown = on_screen(clip_from_world, SIZE, PAD_PIXELS, center) && -center.z >= NEAR;
        // Within a hair of an edge either answer is right; elsewhere they agree.
        let near_edge = on_screen(clip_from_world, SIZE, PAD_PIXELS + 0.01, center)
            != on_screen(clip_from_world, SIZE, PAD_PIXELS - 0.01, center);
        if !near_edge {
            assert_eq!(excluded, !shown, "{center}");
        }
        culled += u32::from(excluded);
    }
    assert!(culled > 5_000 && culled < 19_000, "{culled}");
}

/// A mesh record of one draw, bounded by a unit sphere, with foliage data where `foliage`.
fn record(foliage: bool, deformed: bool) -> MeshRecord {
    let streams = if deformed {
        MeshStreams::Deformable(DeformSource::default())
    } else {
        MeshStreams::Slab { format: PositionFormat::Unorm16, first_vertex: 0 }
    };
    MeshRecord {
        streams,
        dequantize: Dequantize { position_scale: [1.0; 3], ..Dequantize::default() },
        lods: vec![vec![SubmeshDraw {
            first_index: 0,
            index_count: 3,
            mesh_slot: 0,
            material: SubmeshMaterial { handle: MaterialHandle::from_raw(0), slot: 0 },
        }]],
        texel_density: Default::default(),
        lod_vertices: vec![3],
        lod_errors: vec![0.0],
        placement: Placement::default(),
        slots: Vec::new(),
        proxy: None,
        bounds: Sphere { center: Vec3::ZERO, radius: 1.0 },
        half: Vec3::ONE,
        palette_reach: Vec::new(),
        joint_sets: Default::default(),
        morph_reach: Vec::new(),
        foliage: foliage.then_some(0),
    }
}

/// Meshes 0 to 4: environment, foliage, deformed environment, an anime character's and a fog
/// card's, by their materials' handles.
fn meshes() -> [MeshRecord; 5] {
    let mut meshes = [
        record(false, false),
        record(true, false),
        record(false, true),
        record(false, false),
        record(false, false),
    ];
    meshes[1].lods[0][0].material.handle = MaterialHandle::from_raw(1);
    meshes[3].lods[0][0].material.handle = MaterialHandle::from_raw(2);
    meshes[4].lods[0][0].material.handle = MaterialHandle::from_raw(3);
    meshes
}

fn kind(handle: MaterialHandle) -> (MaterialFamily, MaterialFlags) {
    match handle.index() {
        0 => (MaterialFamily::Environment, MaterialFlags::empty()),
        1 => (MaterialFamily::Foliage, MaterialFlags::empty()),
        2 => (MaterialFamily::AnimeCharacter, MaterialFlags::OUTLINE),
        _ => (MaterialFamily::FogCard, MaterialFlags::empty()),
    }
}

fn place(id: u64, mesh: u32, transform: Mat4) -> MeshInstance {
    MeshInstance { id: InstanceId(id), mesh: MeshHandle::from_raw(mesh), transform }
}

/// A frame of `instances`: their slots and draw list.
fn scene(meshes: &[MeshRecord], instances: &[MeshInstance]) -> (InstanceSlots, DrawList) {
    let mut slots = InstanceSlots::default();
    slots.apply(&InstanceDeltas { changed: instances.to_vec(), ..InstanceDeltas::default() });
    let mut list = DrawList::default();
    list.build(meshes, kind, |_| 0, &slots, DrawLimits::NONE);
    (slots, list)
}

/// One frame's culling of `slots`' instances from the main view of `camera`, at `SIZE`, with
/// `reach` per slot, the wind's `margin` and grass's trail's stirred ground.
#[expect(clippy::too_many_arguments, reason = "a frame's inputs")]
fn cull(
    culling: &mut ViewCull,
    (mode, thresholds): (CullingMode, CullingThresholds),
    camera: &CameraData,
    meshes: &[MeshRecord],
    (slots, list): (&InstanceSlots, &DrawList),
    reach: &[CharacterReach],
    (margin, trail): (f32, Option<&TrailArea>),
    fresh: &[u32],
) {
    let characters = CharacterList::default();
    culling.prepare(
        mode,
        thresholds,
        Some(camera),
        list,
        slots,
        meshes,
        characters.table(),
        fresh.iter().copied(),
    );
    let widest = reach.iter().map(|reach| reach.pixels).fold(0.0, f32::max);
    let mut views = [None; CULL_VIEWS];
    views[0] = Some(CullView::new(camera, SIZE, SIZE, PAD_PIXELS, widest));
    let inputs = CullInputs {
        list,
        slots,
        meshes,
        margin: |_: &MeshRecord, _: &Sphere| margin,
        trail,
        reach,
        stands: &[],
        views,
        levels: LevelSettings::ON,
        cut: false,
    };
    culling.record(&inputs);
}

/// M6 S1g: grass's trail grows a foliage mesh's sphere by `trail_travel` of the height of its top over its root where
/// the stirred ground holds the root (an edge counts), by nothing beside it, with no trail, or for a mesh that isn't
/// foliage; a sphere whose top is under its root (nothing the trail moves) grows by nothing, and a tall one by no
/// more than the push's top (`TRAIL_HEIGHT`'s second, over which nothing moves), about 3.44 m.
#[test]
fn grass_trail_grows_a_foliage_sphere_by_its_travel_where_its_root_is_stirred() {
    use crate::grass_trail::{TRAIL_HEIGHT, TRAIL_PEAK, trail_travel};
    let (bush, cube) = (record(true, false), record(false, false));
    let root = Vec3::new(4.0, 1.0, -6.0);
    // A bush 0.9 m tall, under the push's peak.
    let sphere = Sphere { center: root + Vec3::new(0.3, 0.375, 0.0), radius: 0.525 };
    let stirred = TrailArea::of(&[[3.0, -6.5, 4.0, -5.5]]);
    let beside = TrailArea::of(&[[4.1, -6.5, 5.0, -5.5]]);
    let grown = trail_margin(&bush, Some(&stirred), &sphere, root);
    assert!((grown - trail_travel(0.9)).abs() < 1e-5, "{grown}");
    assert!(
        grown > 0.9 * 0.8 && grown < trail_travel(TRAIL_PEAK),
        "{grown}: at least what lying down takes off"
    );
    assert_eq!(trail_margin(&bush, Some(&beside), &sphere, root), 0.0);
    assert_eq!(trail_margin(&bush, None, &sphere, root), 0.0);
    assert_eq!(trail_margin(&cube, Some(&stirred), &sphere, root), 0.0);
    let buried = Sphere { center: root - Vec3::Y * 2.0, radius: 1.0 };
    assert_eq!(trail_margin(&bush, Some(&stirred), &buried, root), 0.0);
    let tree = Sphere { center: root + Vec3::Y * 8.0, radius: 8.0 };
    let tall = trail_margin(&bush, Some(&stirred), &tree, root);
    assert_eq!(tall, trail_travel(TRAIL_HEIGHT[1]));
    assert!((tall - 3.44).abs() < 0.01, "{tall}");
}

fn verdicts(culling: &ViewCull, count: u32) -> Vec<Verdict> {
    let culled = culling.casters();
    (0..count).map(|slot| culled.verdict(slot)).collect()
}

#[test]
fn every_kind_of_instance_is_tested_by_its_bounds() {
    let meshes = meshes();
    let (ahead, behind) =
        (Mat4::from_translation(Vec3::NEG_Z * 10.0), Mat4::from_translation(Vec3::Z * 10.0));
    // 2.6 m right of the right edge, 10 m ahead: a unit sphere 0.8 m past the padded plane.
    let right = Mat4::from_translation(at([1.0, 0.0], 10.0) + Vec3::X * 2.6);
    let projective =
        Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 1.0, 0.5), Vec4::new(0.0, 0.0, 10.0, 1.0));
    let instances = [
        place(0, 0, ahead),
        place(1, 0, behind),
        place(2, 1, behind),
        place(3, 1, right),
        place(4, 2, behind),
        place(5, 3, behind),
        place(6, 0, projective),
        // Three times the size, where the foliage is: it reaches into the view.
        place(7, 0, right * Mat4::from(Affine3A::from_scale(Vec3::splat(3.0)))),
        // The character and a fog card beside the view, past the padding.
        place(8, 3, right),
        place(9, 4, right),
    ];
    let (slots, list) = scene(&meshes, &instances);
    let candidates: Vec<u32> = list.cullable.iter().map(|candidate| candidate.slot).collect();
    assert_eq!(candidates, (0..10).collect::<Vec<_>>(), "every instance with draws");
    let mut culling = ViewCull::default();
    let on = (CullingMode::On, CullingThresholds::NONE);
    use Verdict::{Drawn, Frustum};
    // Calm, the foliage beside the view is culled; with wind that carries it 2 m, it isn't. The
    // deformed instance and the character behind cull by their (cooked) bounds now; the
    // projective transform isn't tested.
    let calm = [Drawn, Frustum, Frustum, Frustum, Frustum, Frustum, Drawn, Drawn, Frustum, Frustum];
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &[], (0.0, None), &[]);
    assert_eq!(verdicts(&culling, 10), calm);
    assert_eq!((culling.stats().tested, culling.stats().culled), (9, 7));
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &[], (2.0, None), &[]);
    assert_eq!(verdicts(&culling, 10)[3], Drawn, "the wind carries the foliage into view");
    // Grass's trail stirring the ground the foliage beside the view stands on carries it in as well (M6 S1g), by the
    // shadow casters' growth; the trail beside its root, or under the environment mesh behind the eye, carries
    // nothing.
    let root = right.w_axis.truncate();
    let under = TrailArea::of(&[[root.x - 0.1, root.z - 0.1, root.x + 0.1, root.z + 0.1]]);
    let beside = TrailArea::of(&[[root.x + 0.5, root.z - 0.1, root.x + 1.0, root.z + 0.1]]);
    let behind = Vec3::Z * 10.0;
    let behind_area = TrailArea::of(&[[behind.x - 0.1, behind.z - 0.1, behind.x + 0.1, behind.z + 0.1]]);
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &[], (0.0, Some(&under)), &[]);
    assert_eq!(verdicts(&culling, 10)[3], Drawn, "the trail carries the foliage into view");
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &[], (0.0, Some(&beside)), &[]);
    assert_eq!(verdicts(&culling, 10), calm, "a trail beside its root");
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &[], (0.0, Some(&behind_area)), &[]);
    assert_eq!(verdicts(&culling, 10), calm, "a trail under meshes that aren't foliage");
    // A hull that reaches a meter, or 300 pixels at 1080 rows (100 here), brings the character
    // back.
    let mut reach = vec![CharacterReach::default(); 10];
    reach[8] = CharacterReach { hulled: true, meters: 1.0, ..CharacterReach::default() };
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &reach, (0.0, None), &[]);
    assert_eq!(verdicts(&culling, 10)[8], Drawn, "a hull's meters");
    reach[8] = CharacterReach { hulled: true, pixels: 300.0, ..CharacterReach::default() };
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &reach, (0.0, None), &[]);
    assert_eq!(verdicts(&culling, 10)[8], Drawn, "a hull's pixels");
    reach[8] = CharacterReach { drift: 1.0, ..CharacterReach::default() };
    cull(&mut culling, on, &camera(), &meshes, (&slots, &list), &reach, (0.0, None), &[]);
    assert_eq!(verdicts(&culling, 10)[8], Drawn, "an eye's drift");
    // Off: nothing culled, nothing counted.
    cull(
        &mut culling,
        (CullingMode::Off, CullingThresholds::NONE),
        &camera(),
        &meshes,
        (&slots, &list),
        &[],
        (0.0, None),
        &[],
    );
    assert!(verdicts(&culling, 10).iter().all(|&verdict| verdict == Drawn));
    assert!(culling.culled().is_none());
    assert_eq!(culling.stats(), ViewCullingStats { drawn: 10, ..ViewCullingStats::default() });
}

/// The far split's bands (M6 J7) on a synthetic list: an instance's band is how many of `FAR_METERS` its
/// bounds' nearest point lies past from the main view's camera, ahead of it or behind, in view or culled, in
/// every culling mode; one that isn't tested (a projective transform) is near.
#[test]
fn each_instance_is_banded_by_its_nearest_point_from_the_camera() {
    let meshes = meshes();
    let ahead = |meters: f32| Mat4::from_translation(Vec3::NEG_Z * meters);
    let projective =
        Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 1.0, 0.5), Vec4::new(0.0, 0.0, 200.0, 1.0));
    // A unit sphere: its nearest point is a meter nearer than its center.
    let instances = [
        place(0, 0, ahead(10.0)),
        // 32.5 m to its center is 31.5 to its nearest point, within 32; 33.5 is past it.
        place(1, 0, ahead(32.5)),
        place(2, 0, ahead(33.5)),
        place(3, 0, ahead(100.0)),
        // Past 128 m, and three times the size: 140 m less its 3 m radius is 137.
        place(4, 0, ahead(140.0) * Mat4::from(Affine3A::from_scale(Vec3::splat(3.0)))),
        // Behind the camera, out of view: banded the same.
        place(5, 0, Mat4::from_translation(Vec3::Z * 70.0)),
        place(6, 2, ahead(500.0)),
        place(7, 0, projective),
    ];
    let (slots, list) = scene(&meshes, &instances);
    let mut culling = ViewCull::default();
    for mode in [CullingMode::On, CullingMode::FrustumOnly, CullingMode::Off] {
        cull(
            &mut culling,
            (mode, CullingThresholds::NONE),
            &camera(),
            &meshes,
            (&slots, &list),
            &[],
            (0.0, None),
            &[],
        );
        let bands: Vec<u8> = (0..8).map(|slot| culling.levels().band(slot)).collect();
        assert_eq!(bands, [0, 0, 1, 2, 3, 2, 3, 0], "{mode:?}");
        assert_eq!(verdicts(&culling, 8)[5] == Verdict::Frustum, mode.frustum(), "{mode:?}");
    }
    // Banded from the camera's place this frame: walked 70 m on, the one behind is within 1 m of it.
    cull(
        &mut culling,
        (CullingMode::On, CullingThresholds::NONE),
        &camera_at(Vec3::Z * 70.0),
        &meshes,
        (&slots, &list),
        &[],
        (0.0, None),
        &[],
    );
    assert_eq!(culling.levels().band(5), 0);
    assert_eq!(culling.levels().band(0), 2, "80 m less its radius");
    assert_eq!(far_band(Vec3::ZERO, &Sphere { center: Vec3::NAN, radius: 1.0 }), 0, "not finite: near");
}

/// A zone cell's instances take their cell's band (M6 J7b): the least of theirs, so a cell is past a distance
/// only when all of it is; a member that isn't tested holds its cell near; an instance of no cell is band 0;
/// and a cell named for an instance the renderer doesn't draw changes nothing.
#[test]
fn a_cells_instances_take_the_least_band_among_them() {
    let meshes = meshes();
    let ahead = |meters: f32| Mat4::from_translation(Vec3::NEG_Z * meters);
    let projective =
        Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 1.0, 0.5), Vec4::new(0.0, 0.0, 200.0, 1.0));
    let instances = [
        // Cell 4: bands 3 and 2, so 2 (past 64 m, not 128).
        place(0, 0, ahead(200.0)),
        place(1, 0, ahead(100.0)),
        // Cell 0: bands 3 and 0, so near.
        place(2, 0, ahead(300.0)),
        place(3, 0, ahead(10.0)),
        // Cell 9: one far member and one untested, so near.
        place(4, 0, ahead(300.0)),
        place(5, 0, projective),
        // No cell's.
        place(6, 0, ahead(300.0)),
    ];
    let (mut slots, list) = scene(&meshes, &instances);
    let part = |id: u64, cell: u32| (InstanceId(id), CellPart { cell, proxy: false });
    let cells = vec![part(0, 4), part(1, 4), part(2, 0), part(3, 0), part(4, 9), part(5, 9), part(99, 4)];
    slots.apply(&InstanceDeltas { cells, ..InstanceDeltas::default() });
    let mut culling = ViewCull::default();
    cull(
        &mut culling,
        (CullingMode::On, CullingThresholds::NONE),
        &camera(),
        &meshes,
        (&slots, &list),
        &[],
        (0.0, None),
        &[],
    );
    let bands: Vec<u8> = (0..7).map(|slot| culling.levels().band(slot)).collect();
    assert_eq!(bands, [3, 2, 3, 0, 3, 0, 3]);
    let cell_bands: Vec<u8> = (0..7).map(|slot| culling.levels().cell_band(slot)).collect();
    assert_eq!(cell_bands, [2, 2, 0, 0, 0, 0, 0]);
    // The near member walked off: its cell is as far as what's left of it.
    slots.apply(&InstanceDeltas { removed: vec![InstanceId(3)], ..InstanceDeltas::default() });
    let mut list = DrawList::default();
    list.build(&meshes, kind, |_| 0, &slots, DrawLimits::NONE);
    cull(
        &mut culling,
        (CullingMode::On, CullingThresholds::NONE),
        &camera(),
        &meshes,
        (&slots, &list),
        &[],
        (0.0, None),
        &[],
    );
    assert_eq!(culling.levels().cell_band(2), 3);
    assert_eq!(culling.levels().cell_band(3), 0, "a free slot is no cell's");
}

#[test]
fn a_facing_fog_card_is_held_by_its_turn_about_its_origin() {
    // A card mesh whose bounds sit 3 m along x from its origin: facing the camera, its quad turns
    // about the origin, so it can reach 4 m from the origin whichever way.
    let mut meshes = meshes();
    meshes[4].bounds = Sphere { center: Vec3::X * 3.0, radius: 1.0 };
    // The origin 2 m past the right edge, 10 m ahead, its cooked bounds 3 m further right.
    let origin = at([1.0, 0.0], 10.0) + Vec3::X * 2.0;
    let (slots, list) = scene(&meshes, &[place(0, 4, Mat4::from_translation(origin))]);
    let mut culling = ViewCull::default();
    cull(
        &mut culling,
        (CullingMode::On, CullingThresholds::NONE),
        &camera(),
        &meshes,
        (&slots, &list),
        &[],
        (0.0, None),
        &[],
    );
    assert_eq!(verdicts(&culling, 1), [Verdict::Drawn], "the turned quad can reach back into view");
}

/// The number of times slot 0's verdict changes as `camera(frame)` moves over 120 frames.
fn changes_over_120_frames(
    thresholds: CullingThresholds,
    camera: impl Fn(u32) -> CameraData,
) -> (u32, Verdict) {
    let meshes = meshes();
    let (slots, list) = scene(&meshes, &[place(0, 0, Mat4::from_translation(Vec3::NEG_Z * 100.0))]);
    let mut culling = ViewCull::default();
    let mut last = None;
    let mut changes = 0;
    for frame in 0..120 {
        let fresh: &[u32] = if frame == 0 { &[0] } else { &[] };
        cull(
            &mut culling,
            (CullingMode::On, thresholds),
            &camera(frame),
            &meshes,
            (&slots, &list),
            &[],
            (0.0, None),
            fresh,
        );
        let verdict = verdicts(&culling, 1)[0];
        changes += u32::from(last.is_some_and(|last| last != verdict));
        last = Some(verdict);
    }
    (changes, last.expect("frames"))
}

#[test]
fn a_camera_held_on_a_threshold_never_flickers() {
    // A unit sphere 100 m ahead: its nearest point 99 m away. The camera sways 5 cm either side of
    // where it crosses each threshold, every frame.
    let sway = |center: f32| {
        move |frame: u32| camera_at(Vec3::Z * (center + if frame.is_multiple_of(2) { 0.05 } else { -0.05 }))
    };
    // Distance: 99 m at the camera's rest.
    let distance = CullingThresholds { distance: 99.0, ..CullingThresholds::NONE };
    let (changes, verdict) = changes_over_120_frames(distance, sway(0.0));
    assert!(changes <= 1, "{changes} changes on the distance");
    assert_eq!(verdict, Verdict::Distance, "first culled, then held");
    // Without the hysteresis it would change every frame: the band is what holds it.
    let far = |gap: f32| distance.distance < gap;
    assert!(far(99.05) && !far(98.95));
    // Size: the sphere shows 2 × 1 × focal × 180 / 99 pixels across at rest.
    let focal = camera().proj.y_axis.y;
    let pixels = 2.0 * focal * SIZE.1 as f32 * 0.5 / 99.0;
    let size = CullingThresholds { least_pixels: pixels, ..CullingThresholds::NONE };
    let (changes, verdict) = changes_over_120_frames(size, sway(0.0));
    assert!(changes <= 1, "{changes} changes on the size");
    assert_eq!(verdict, Verdict::Size);
    // Walking toward it from 10 m further back, it comes back past the return band, and stays.
    let toward = |frame: u32| camera_at(Vec3::Z * (10.0 - frame as f32 * 0.5));
    let (changes, verdict) = changes_over_120_frames(size, toward);
    assert_eq!((changes, verdict), (1, Verdict::Drawn), "back once, as it nears");
}

#[test]
fn named_characters_and_what_they_hold_are_never_culled_by_distance_or_size() {
    // Without a character table every instance may cull; with the instance overlapping a named
    // character's bounds it's kept: the overlap test.
    let named = [Sphere { center: Vec3::NEG_Z * 100.0, radius: 1.0 }];
    assert!(overlaps(&named, &Sphere { center: Vec3::new(0.5, 0.0, -100.0), radius: 0.2 }));
    assert!(!overlaps(&named, &Sphere { center: Vec3::new(3.0, 0.0, -100.0), radius: 0.2 }));
}

fn part(id: u64, body: crate::CharacterBody) -> crate::CharacterInstance {
    crate::CharacterInstance {
        id: InstanceId(id),
        lighting: crate::CharacterLighting::unstyled(crate::DirectionalLight::default()),
        face: crate::CharacterFace::default(),
        body,
        opacity: 1.0,
        drive: crate::MaterialDrive::NONE,
    }
}

#[test]
fn small_held_props_are_kept_before_cascade_planning() {
    let meshes = meshes();
    let at = Vec3::NEG_Z * 6.0;
    let tiny = Mat4::from_scale(Vec3::splat(0.001));
    let instances = [
        place(0, 3, Mat4::from_translation(at)),
        place(1, 0, Mat4::from_translation(at) * tiny),
        place(2, 0, Mat4::from_translation(at + Vec3::X * 2.0) * tiny),
    ];
    let (mut slots, list) = scene(&meshes, &instances);
    let mut packet = crate::FramePacket {
        views: vec![crate::ViewData::new(camera())],
        characters: vec![part(0, crate::CharacterBody::capsule(at, at + Vec3::Y, 0.3))],
        ..Default::default()
    };
    let mut characters = CharacterList::default();
    for portrait in [false, true] {
        if portrait {
            packet.push_inset(crate::InsetView::new(0, camera(), SIZE, Default::default()), [InstanceId(0)]);
        }
        characters.update(&packet, (&mut slots, &[], &crate::characters::anime_family), false, None);
        for distance in [0.0, 100.0, 3.0] {
            let thresholds = CullingThresholds { distance, least_texels: 4.0, ..CullingThresholds::NONE };
            let mut culling = ViewCull::default();
            culling.prepare(
                CullingMode::On,
                thresholds,
                Some(&camera()),
                &list,
                &slots,
                &meshes,
                characters.table(),
                0..3,
            );
            let culled = culling.culled().expect("on");
            assert_eq!(culled.kept(1), !portrait);
            assert!(!culled.kept(2));
            assert_eq!(culled.far(2), distance == 3.0);
        }
    }
}

#[test]
fn an_empty_part_cannot_reset_a_crowd_members_return_distance() {
    let mut meshes = meshes();
    meshes[0].lods[0].clear();
    let at = Vec3::NEG_Z * 102.0;
    let transform = Mat4::from_translation(at);
    let (mut slots, list) = scene(&meshes, &[place(0, 0, transform), place(1, 3, transform)]);
    let body = crate::CharacterBody::capsule(at, at + Vec3::Y, 0.3).with_role(ShadowRole::Ambient);
    for order in [[0, 1], [1, 0]] {
        let packet = crate::FramePacket {
            views: vec![crate::ViewData::new(camera())],
            characters: order.map(|id| part(id, body)).to_vec(),
            ..Default::default()
        };
        let mut characters = CharacterList::default();
        characters.update(&packet, (&mut slots, &[], &crate::characters::anime_family), false, None);
        let mut culling = ViewCull::default();
        let thresholds = CullingThresholds { distance: 100.0, ..CullingThresholds::NONE };
        for (advance, far) in [(0.0, true), (6.0, true), (14.0, false)] {
            let eye = camera_at(Vec3::NEG_Z * advance);
            let fresh = if advance == 0.0 { 0..2 } else { 0..0 };
            culling.prepare(
                CullingMode::On,
                thresholds,
                Some(&eye),
                &list,
                &slots,
                &meshes,
                characters.table(),
                fresh,
            );
            assert_eq!(culling.culled().expect("on").far(1), far);
        }
    }
}

#[test]
fn who_drew_each_instance_is_published_for_the_next_frame() {
    // Slots 0 to 3: drawn in the main view; culled from it but in a cascade; culled and in no
    // shadow; standing in inset 0, which draws, and in a shadow.
    let mut culling = ViewCull {
        slots: SlotCull::of(&[Verdict::Drawn, Verdict::Frustum, Verdict::Size, Verdict::Drawn]),
        ..ViewCull::default()
    };
    let stands = [0, 0, 0, 1];
    let mut views = [false; CULL_VIEWS];
    views[0] = true;
    views[1] = true;
    culling.publish(&stands, &views, |slot| (slot == 1 || slot == 3).then_some(0));
    let drawn: Vec<DrawnBy> = (0..5).map(|slot| culling.drawn_by(slot)).collect();
    assert_eq!(drawn[0], DrawnBy { view: true, ..DrawnBy::default() });
    assert!(drawn[1].only_shadow(), "{:?}", drawn[1]);
    assert!(!drawn[2].any());
    assert_eq!(drawn[3], DrawnBy { shadow: true, inset: true, ..DrawnBy::default() });
    assert!(!drawn[4].any(), "past the slots");
    let drawn = (0..4).map(|slot| culling.drawn(slot).is_some()).collect::<Vec<_>>();
    assert_eq!(drawn, [true, true, false, true]);
    // An inset whose picture is held draws nothing that stands in it.
    views[1] = false;
    culling.publish(&stands, &views, |_| None);
    assert!(culling.drawn(3).is_none());
}

#[test]
fn the_tiers_thresholds_check_their_ranges() {
    assert_eq!(CullingThresholds::NONE.validate(), Ok(()));
    let bad = CullingThresholds { distance: -1.0, ..CullingThresholds::NONE };
    assert_eq!(bad.validate().map_err(|(field, _)| field), Err("culling.distance"));
    let bad = CullingThresholds { least_texels: f32::NAN, ..CullingThresholds::NONE };
    assert_eq!(bad.validate().map_err(|(field, _)| field), Err("culling.least_texels"));
}

#[test]
fn a_warm_frame_culls_without_allocating() {
    let meshes = meshes();
    let instances: Vec<MeshInstance> = (0..200)
        .map(|id| place(id, (id % 5) as u32, Mat4::from_translation(Vec3::new(id as f32, 0.0, -20.0))))
        .collect();
    let (slots, list) = scene(&meshes, &instances);
    let thresholds = CullingThresholds { distance: 150.0, least_pixels: 2.0, ..CullingThresholds::NONE };
    let reach = vec![CharacterReach::default(); 200];
    let mut culling = ViewCull::default();
    let characters = CharacterList::default();
    let camera = camera();
    culling.prepare(
        CullingMode::On,
        thresholds,
        Some(&camera),
        &list,
        &slots,
        &meshes,
        characters.table(),
        0..200,
    );
    let mut views = [None; CULL_VIEWS];
    views[0] = Some(CullView::new(&camera, SIZE, SIZE, PAD_PIXELS, 0.0));
    let inputs = CullInputs {
        list: &list,
        slots: &slots,
        meshes: &meshes,
        margin: |_: &MeshRecord, _: &Sphere| 0.0,
        trail: None,
        reach: &reach,
        stands: &[],
        views,
        levels: LevelSettings::ON,
        cut: false,
    };
    culling.record(&inputs);
    let ((), allocated) = sapphire_core::alloc::count_in_scope(|| {
        culling.prepare(
            CullingMode::On,
            thresholds,
            Some(&camera),
            &list,
            &slots,
            &meshes,
            characters.table(),
            0..0,
        );
        culling.record(&inputs);
        culling.publish(&[], &[true; CULL_VIEWS], |_| None);
    });
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(allocated.allocations, 0, "a warm frame's culling allocated: {allocated:?}");
    }
}

/// The cook's default chain for a mesh 1 m across (spec §5.27): LOD0, then 0.2 cm, 1 cm and 3 cm.
const CHAIN: [f32; 4] = [0.0, 0.002, 0.01, 0.03];

/// The main view's level of a sphere `stretch` meters across `nearest` meters from `camera` (its
/// center straight ahead), stretched `stretch` times, rendered at `scale` of `SIZE` onto `SIZE`'s
/// rows, chosen fresh.
fn level_at(camera: &CameraData, errors: &[f32], nearest: f32, stretch: f32, scale: f32) -> u8 {
    let size = ((SIZE.0 as f32 * scale) as u32, (SIZE.1 as f32 * scale) as u32);
    let view = CullView::new(camera, size, SIZE, PAD_PIXELS, 0.0);
    let ahead = camera.position + Vec3::NEG_Z * (nearest + stretch);
    let sphere = Sphere { center: ahead, radius: stretch };
    main_level(LevelSettings::ON, errors, stretch, view.meters_per_pixel(&sphere), None)
}

#[test]
fn the_main_view_chooses_by_projected_error_in_output_pixels() {
    let camera = camera();
    // 360 rows at 60°: 311.8 pixels a meter covers at a meter. Level 1's 2 mm covers a pixel from
    // 0.62 m, level 2's 1 cm from 3.12 m, level 3's 3 cm from 9.35 m.
    let ppm = camera.proj.y_axis.y * SIZE.1 as f32 * 0.5;
    let from = |error: f32| error * ppm;
    assert!((from(0.002) - 0.6235).abs() < 1e-3 && (from(0.03) - 9.353).abs() < 1e-2);
    let at = |nearest: f32| level_at(&camera, &CHAIN, nearest, 1.0, 1.0);
    assert_eq!([at(0.5), at(0.7), at(3.0), at(3.2), at(9.3), at(9.4), at(200.0)], [0, 1, 1, 2, 2, 3, 3]);
    // Monotonic in distance, and the same at render scales 0.6 and 1.0: the allowance is the
    // output's pixels, not the scene's.
    let mut last = 0;
    for step in 0..400 {
        let nearest = step as f32 * 0.05;
        let level = at(nearest);
        assert!(level >= last, "{nearest} m: {level} after {last}");
        assert_eq!(level_at(&camera, &CHAIN, nearest, 1.0, 0.6), level, "{nearest} m at 0.6");
        last = level;
    }
    // Twice as big, its errors are twice as big: each switch twice as far.
    let scaled = |nearest: f32| level_at(&camera, &CHAIN, nearest, 2.0, 1.0);
    assert_eq!([scaled(1.2), scaled(1.3), scaled(6.2), scaled(6.3)], [0, 1, 1, 2]);
    // The camera inside the bounds: the near plane's distance, so LOD0, but for a zero-error chain.
    let inside = Sphere { center: Vec3::NEG_Z * 0.5, radius: 1.0 };
    let view = CullView::new(&camera, SIZE, SIZE, PAD_PIXELS, 0.0);
    assert!(view.meters_per_pixel(&inside) <= NEAR / ppm);
    assert_eq!(main_level(LevelSettings::ON, &CHAIN, 1.0, view.meters_per_pixel(&inside), None), 0);
    assert_eq!(main_level(LevelSettings::ON, &[0.0; 3], 1.0, view.meters_per_pixel(&inside), None), 2);
    // One level, and the modes that force one.
    assert_eq!(level_at(&camera, &[0.0], 200.0, 1.0, 1.0), 0);
    let fixed = LevelSettings { mode: LevelsMode::Fixed(1), bias: 0.0 };
    assert_eq!(main_level(fixed, &CHAIN, 1.0, 0.0, None), 1);
    let off = LevelSettings { mode: LevelsMode::Off, bias: 0.0 };
    assert_eq!(main_level(off, &CHAIN, 1.0, 1.0, None), 0);
    // A bias of 1: two pixels' allowance, so each switch at half the distance.
    let biased = LevelSettings { bias: 1.0, ..LevelSettings::ON };
    assert_eq!(main_level(biased, &CHAIN, 1.0, 0.0051, None), 2);
}

#[test]
fn edge_size_and_error_cover_the_full_perspective_stretch() {
    let camera = camera();
    let view = CullView::new(&camera, SIZE, SIZE, PAD_PIXELS, 0.0);
    let sphere = Sphere { center: at([0.95, 0.0], 10.0), radius: 0.1 };
    let focal = camera.proj.y_axis.y * SIZE.1 as f32 * 0.5;
    let stretch = focal * sphere.center.length() / 100.0;
    assert!(view.pixels(&sphere) >= 2.0 * sphere.radius * stretch);
    let meters = view.meters_per_pixel(&sphere);
    assert_eq!(main_level(LevelSettings::ON, &[0.0, 0.03], 1.0, meters, None), 0);
}

#[test]
fn an_orthographic_view_chooses_by_its_scale_alone() {
    // 9 m high over 360 rows: 40 pixels a meter, 2.5 cm a pixel, at any distance: level 2.
    let mut camera = camera();
    // 16 m by 9 m, reversed depth from 0.1 m (1) to 100 m (0).
    let depth = 1.0 / (100.0 - 0.1);
    camera.proj = Mat4::from_cols(
        Vec4::new(2.0 / 16.0, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 / 9.0, 0.0, 0.0),
        Vec4::new(0.0, 0.0, depth, 0.0),
        Vec4::new(0.0, 0.0, 100.0 * depth, 1.0),
    );
    assert_eq!(camera.proj.z_axis.w, 0.0);
    for nearest in [0.5, 5.0, 50.0] {
        assert_eq!(level_at(&camera, &CHAIN, nearest, 1.0, 1.0), 2, "{nearest} m");
    }
    assert_eq!(level_at(&camera, &CHAIN, 5.0, 4.0, 1.0), 1, "four times as big");
}

/// Slot 0, a unit sphere 100 m down −z of the world's origin, with `CHAIN`'s levels, culled from
/// `camera(frame)` for `frames` frames at the bias `bias(frame)`, cut where `cut(frame)`: its level
/// each frame, and the switches the main view counted.
fn levels_over(
    frames: u32,
    camera: impl Fn(u32) -> CameraData,
    bias: impl Fn(u32) -> f32,
    cut: impl Fn(u32) -> bool,
) -> (Vec<u8>, LevelStats) {
    let mut meshes = meshes();
    meshes[0].lod_errors = CHAIN.to_vec();
    let (slots, list) = scene(&meshes, &[place(0, 0, Mat4::from_translation(Vec3::NEG_Z * 100.0))]);
    let characters = CharacterList::default();
    let mut culling = ViewCull::default();
    let mut levels = Vec::new();
    let mut total = LevelStats::default();
    for frame in 0..frames {
        let camera = camera(frame);
        let fresh = if frame == 0 { 0..1 } else { 0..0 };
        let (on, none) = (CullingMode::On, CullingThresholds::NONE);
        culling.prepare(on, none, Some(&camera), &list, &slots, &meshes, characters.table(), fresh);
        let mut views = [None; CULL_VIEWS];
        views[0] = Some(CullView::new(&camera, SIZE, SIZE, PAD_PIXELS, 0.0));
        let inputs = CullInputs {
            list: &list,
            slots: &slots,
            meshes: &meshes,
            margin: |_: &MeshRecord, _: &Sphere| 0.0,
            trail: None,
            reach: &[],
            stands: &[],
            views,
            levels: LevelSettings { bias: bias(frame), ..LevelSettings::ON },
            cut: cut(frame),
        };
        culling.record(&inputs);
        culling.publish(&[], &[true; CULL_VIEWS], |_| None);
        let stats = culling.level_stats();
        (total.coarser, total.finer) = (total.coarser + stats.coarser, total.finer + stats.finer);
        levels.push(culling.levels().level(0));
        assert_eq!(culling.drawn_by(0).level, culling.levels().level(0));
    }
    (levels, total)
}

/// A camera whose distance to slot 0's nearest point is `nearest`.
fn nearest(nearest: f32) -> CameraData {
    camera_at(Vec3::NEG_Z * (99.0 - nearest))
}

#[test]
fn a_camera_held_at_a_switch_never_flaps() {
    // Swaying 5 cm either side of where level 2 becomes good enough (3.12 m), every frame.
    let switch = 0.01 * camera().proj.y_axis.y * SIZE.1 as f32 * 0.5;
    let sway = |frame: u32| nearest(switch + if frame.is_multiple_of(2) { 0.05 } else { -0.05 });
    // Fresh at 2, finer the first frame 2 isn't good enough, then held at 1: going coarser again
    // takes a quarter more distance.
    let (levels, stats) = levels_over(120, sway, |_| 0.0, |_| false);
    assert_eq!(stats, LevelStats { coarser: 0, finer: 1 }, "{levels:?}");
    assert!(levels[0] == 2 && levels[1..].iter().all(|&level| level == 1), "{levels:?}");
    // Without the hysteresis it would switch every frame: a cut each frame chooses afresh.
    let (levels, stats) = levels_over(4, |frame| sway(frame + 1), |_| 0.0, |_| true);
    assert_eq!((levels, stats), (vec![1, 2, 1, 2], LevelStats::default()), "afresh, uncounted");
    // Walking out from 0.3 m to 30 m and back, 5 cm a frame: each level once each way, exactly.
    let walk = |frame: u32| {
        let step = frame.min(1188 - frame) as f32;
        nearest(0.3 + step * 0.05)
    };
    let (levels, stats) = levels_over(1189, walk, |_| 0.0, |_| false);
    assert_eq!((levels[0], levels[594], levels[1188]), (0, 3, 0));
    assert_eq!(stats, LevelStats { coarser: 3, finer: 3 });
    // A rung's bias on and off mid-hold: one switch each way, never a flap.
    let rung = |frame: u32| if (40..80).contains(&frame) { 1.0 } else { 0.0 };
    let (levels, stats) = levels_over(120, |_| nearest(switch * 0.9), rung, |_| false);
    assert_eq!((levels[0], levels[60], levels[119]), (1, 2, 1));
    assert_eq!(stats, LevelStats { coarser: 1, finer: 1 });
    // Inside the band a held level stays; a cut chooses afresh, and counts no switch.
    let back = |frame: u32| nearest(if frame < 10 { 0.3 } else { switch * 1.1 });
    let (levels, stats) = levels_over(20, back, |_| 0.0, |frame| frame == 15);
    assert_eq!((levels[9], levels[12], levels[16]), (0, 1, 2), "held at 1 inside the band, then cut to 2");
    assert_eq!(stats, LevelStats { coarser: 1, finer: 0 });
}

/// Meshes 0 to 2 for a character's three parts: `CHAIN`'s levels, two levels (its coarsest 2 mm
/// off), and a coarser chain that needs a finer level sooner; mesh 3 an environment mesh with
/// `CHAIN`'s levels.
fn character_meshes() -> [MeshRecord; 4] {
    let mut meshes = [record(false, true), record(false, true), record(false, true), record(false, false)];
    meshes[0].lod_errors = CHAIN.to_vec();
    meshes[1].lod_errors = vec![0.0, 0.002];
    meshes[2].lod_errors = vec![0.0, 0.005, 0.02, 0.05];
    meshes[3].lod_errors = CHAIN.to_vec();
    for mesh in &mut meshes[..3] {
        mesh.lods[0][0].material.handle = MaterialHandle::from_raw(2);
    }
    meshes
}

/// Its parts' levels each frame as `camera(frame)` looks at a character of `parts` (its meshes in
/// [`character_meshes`]), standing 100 m down −z, listed with `detail`, chosen with `levels`; a
/// cut where `cut(frame)`. Also each frame, the level a lone environment mesh with mesh 0's levels
/// and bounds draws where the character stands.
fn character_levels(
    parts: &[u32],
    detail: CharacterDetail,
    levels: LevelSettings,
    frames: u32,
    camera: impl Fn(u32) -> CameraData,
    cut: impl Fn(u32) -> bool,
) -> Vec<(Vec<u8>, u8)> {
    let meshes = character_meshes();
    let place_at = Mat4::from_translation(Vec3::NEG_Z * 100.0);
    let mut instances: Vec<MeshInstance> =
        parts.iter().zip(0..).map(|(&mesh, id)| place(id, mesh, place_at)).collect();
    // The lone instance, culled as any static mesh with levels is, for comparison.
    let lone = parts.len() as u32;
    instances.push(place(u64::from(lone), 3, place_at));
    let (mut slots, list) = scene(&meshes, &instances);
    let body = crate::CharacterBody::capsule(Vec3::ZERO, Vec3::Y * 1.6, 0.3).with_detail(detail);
    let lighting = crate::CharacterLighting::unstyled(crate::DirectionalLight {
        intensity: 1.0,
        ..crate::DirectionalLight::default()
    });
    let listed = (0..parts.len() as u64).map(|id| crate::CharacterInstance {
        id: InstanceId(id),
        lighting,
        face: crate::CharacterFace::default(),
        body,
        opacity: 1.0,
        drive: crate::MaterialDrive::NONE,
    });
    let packet = crate::FramePacket {
        views: vec![crate::ViewData::new(camera(0))],
        characters: listed.collect(),
        ..crate::FramePacket::default()
    };
    let mut characters = CharacterList::default();
    characters.update(&packet, (&mut slots, &[], &crate::characters::anime_family), false, None);
    let mut culling = ViewCull::default();
    let mut out = Vec::new();
    for frame in 0..frames {
        let camera = camera(frame);
        let fresh = if frame == 0 { 0..lone + 1 } else { 0..0 };
        let (on, none) = (CullingMode::On, CullingThresholds::NONE);
        culling.prepare(on, none, Some(&camera), &list, &slots, &meshes, characters.table(), fresh);
        let mut views = [None; CULL_VIEWS];
        views[0] = Some(CullView::new(&camera, SIZE, SIZE, PAD_PIXELS, 0.0));
        let inputs = CullInputs {
            list: &list,
            slots: &slots,
            meshes: &meshes,
            margin: |_: &MeshRecord, _: &Sphere| 0.0,
            trail: None,
            reach: &[],
            stands: &[],
            views,
            levels,
            cut: cut(frame),
        };
        culling.record(&inputs);
        culling.publish(&[], &[true; CULL_VIEWS], |_| None);
        let level = |slot: u32| culling.levels().level(slot);
        out.push(((0..lone).map(level).collect(), level(lone)));
        for slot in 0..=lone {
            assert_eq!(culling.drawn(slot), Some(level(slot)), "what skinning skins: the level drawn");
        }
    }
    out
}

#[test]
fn a_characters_parts_choose_one_level_together() {
    // 5 m from its nearest point: a pixel covers 1.6 cm, where `CHAIN` alone would take level 2.
    let at_five = |_: u32| nearest(5.0);
    let by_error = CharacterDetail::ByError;
    let levels =
        |parts: &[u32], detail| character_levels(parts, detail, LevelSettings::ON, 1, at_five, |_| false);
    assert_eq!(levels(&[0], by_error), [(vec![2], 2)], "alone, as a static mesh would");
    // A part at its own coarsest holds its character back no further: it draws that.
    assert_eq!(levels(&[0, 1], by_error), [(vec![2, 1], 2)]);
    // A part that needs a finer level holds every part there: the finest any part needs.
    assert_eq!(levels(&[0, 1, 2], by_error), [(vec![1, 1, 1], 2)]);
    // A character the stage keeps whole draws level 0, whatever its size on screen.
    assert_eq!(levels(&[0, 1, 2], CharacterDetail::Whole), [(vec![0, 0, 0], 2)]);
    // The modes reach characters: off draws level 0; a level holds every part there, or at its
    // coarsest.
    let off = LevelSettings { mode: LevelsMode::Off, bias: 0.0 };
    let fixed = LevelSettings { mode: LevelsMode::Fixed(2), bias: 0.0 };
    let mode = |levels| character_levels(&[0, 1, 2], by_error, levels, 1, at_five, |_| false);
    assert_eq!(mode(off), [(vec![0, 0, 0], 0)]);
    assert_eq!(mode(fixed), [(vec![2, 1, 2], 2)]);
}

#[test]
fn a_character_holds_its_level_as_one_and_chooses_afresh_after_a_cut() {
    // Walking out from 0.3 m to 30 m and back, 5 cm a frame: its parts switch together, at the
    // frames a lone mesh with the same levels and bounds switches, under the same hysteresis.
    let walk = |frame: u32| {
        let step = frame.min(1188 - frame) as f32;
        nearest(0.3 + step * 0.05)
    };
    let frames =
        character_levels(&[0, 1], CharacterDetail::ByError, LevelSettings::ON, 1189, walk, |_| false);
    for (frame, (parts, lone)) in frames.iter().enumerate() {
        assert_eq!(parts[..], [*lone, (*lone).min(1)], "frame {frame}");
    }
    assert_eq!((frames[0].1, frames[594].1, frames[1188].1), (0, 3, 0));
    // Swaying 5 cm either side of a switch never flaps; a cut every frame chooses afresh.
    let switch = 0.01 * camera().proj.y_axis.y * SIZE.1 as f32 * 0.5;
    let sway = |frame: u32| nearest(switch + if frame.is_multiple_of(2) { 0.05 } else { -0.05 });
    let held = character_levels(&[0], CharacterDetail::ByError, LevelSettings::ON, 120, sway, |_| false);
    assert!(held[1..].iter().all(|(parts, _)| parts[..] == [1]), "{held:?}");
    let cut =
        character_levels(&[0], CharacterDetail::ByError, LevelSettings::ON, 4, |f| sway(f + 1), |_| true);
    let chosen: Vec<u8> = cut.iter().map(|(parts, _)| parts[0]).collect();
    assert_eq!(chosen, [1, 2, 1, 2], "afresh each cut");
}

/// A far cell draws as its proxy (M6 J7b): once all of its members are past the line its instances are left out
/// as swapped and its proxy drawn; it comes back only nearer than `PROXY_RETURN` of the line, so a camera
/// standing at the line doesn't flicker between the two. A cell with no proxy, or a line of 0, draws its
/// instances, and no proxy draws. What a swap leaves out is counted as culled by no test.
#[test]
fn a_far_cell_swaps_to_its_proxy_and_back_past_a_margin() {
    let meshes = meshes();
    let ahead = |meters: f32| Mat4::from_translation(Vec3::NEG_Z * meters);
    let instances = [
        // Cell 4: two members and its proxy, 100 m ahead.
        place(0, 0, ahead(100.0)),
        place(1, 0, ahead(102.0)),
        place(2, 0, ahead(100.0)),
        // Cell 6: as far, with no proxy.
        place(3, 0, ahead(100.0)),
    ];
    let (mut slots, list) = scene(&meshes, &instances);
    let member = |id: u64, cell: u32| (InstanceId(id), CellPart { cell, proxy: false });
    let cells =
        vec![member(0, 4), member(1, 4), (InstanceId(2), CellPart { cell: 4, proxy: true }), member(3, 6)];
    slots.apply(&InstanceDeltas { cells, ..InstanceDeltas::default() });
    let mut culling = ViewCull::default();
    let line = CullingThresholds { far_proxies: FAR_PROXY_LINE, ..CullingThresholds::NONE };
    let frame = |culling: &mut ViewCull, thresholds: CullingThresholds, eye: f32| {
        cull(
            culling,
            (CullingMode::On, thresholds),
            &camera_at(Vec3::NEG_Z * eye),
            &meshes,
            (&slots, &list),
            &[],
            (0.0, None),
            &[],
        );
        verdicts(culling, 4)
    };
    use Verdict::{Drawn, Frustum, Swapped};
    let (swapped, instanced) = ([Swapped, Swapped, Drawn, Drawn], [Drawn, Drawn, Swapped, Drawn]);
    // 99 m to its nearest member: past the line.
    assert_eq!(frame(&mut culling, line, 0.0), swapped);
    let stats = culling.stats();
    assert_eq!((stats.proxied_cells, stats.replaced), (1, 2));
    assert!(stats.replaced_draws >= 2, "{stats:?}");
    assert_eq!((stats.culled, stats.culled_by_distance, stats.culled_by_size), (0, 0, 0), "{stats:?}");
    // 59 m: inside the line, but not the margin, so it holds.
    assert_eq!(frame(&mut culling, line, 40.0), swapped, "held past the margin");
    // 54 m: within 0.9 of the line, back to its instances; and at 59 m it stays so.
    const { assert!(54.0 < FAR_PROXY_LINE * PROXY_RETURN) };
    assert_eq!(frame(&mut culling, line, 45.0), instanced, "back within the margin");
    assert_eq!(frame(&mut culling, line, 40.0), instanced, "held within the line");
    let stats = culling.stats();
    assert_eq!((stats.proxied_cells, stats.culled_by_distance), (0, 0), "the near proxy uncounted");
    assert_eq!(frame(&mut culling, line, 0.0), swapped, "past it again");
    // From behind, count only the chosen representation and the unproxied member.
    assert_eq!(frame(&mut culling, line, 200.0), [Swapped, Swapped, Frustum, Frustum]);
    assert_eq!(culling.stats().culled, 2);
    assert_eq!(frame(&mut culling, line, 120.0), [Frustum, Frustum, Swapped, Frustum]);
    assert_eq!(culling.stats().culled, 3);
    // With the line disabled the proxy never draws, wherever the camera is.
    assert_eq!(frame(&mut culling, CullingThresholds::NONE, 0.0), instanced, "off");
    assert_eq!(culling.stats().proxied_cells, 0);
}

#[test]
fn a_variant_without_draws_never_publishes_a_skinning_level() {
    let meshes = meshes();
    let (slots, mut list) = scene(&meshes, &[place(0, 0, Mat4::from_translation(Vec3::NEG_Z * 5.0))]);
    let mut culling = ViewCull::default();
    let mut frame = |list: &DrawList| {
        cull(
            &mut culling,
            (CullingMode::Off, CullingThresholds::NONE),
            &camera(),
            &meshes,
            (&slots, list),
            &[],
            (0.0, None),
            &[],
        );
        culling.publish(&[], &[true; CULL_VIEWS], |_| None);
        culling.drawn(0)
    };
    assert_eq!(frame(&list), Some(0));
    let hidden = std::mem::take(&mut list.cullable);
    assert_eq!(frame(&list), None);
    list.cullable = hidden;
    assert_eq!(frame(&list), Some(0));
}
