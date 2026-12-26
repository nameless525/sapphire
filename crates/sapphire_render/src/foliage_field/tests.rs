//! The field's CPU side: levels and their hysteresis, the crossfade between them, culling by chunk,
//! the casters it leaves out, the draw cap, and the runs a vertex stage searches.

use glam::{Mat4, Vec3};

use super::*;
use crate::frame::CameraData;

mod gpu_tests;
mod uploads;

/// `foliage.wgsl`'s `field_plant`, operation for operation: the plant buffer's index of a draw's
/// `index`th plant, halving the draw's runs.
fn plant_of(runs: &[Run], block: &FieldDrawBlock, index: u32) -> u32 {
    let mut low = block.first_run;
    let mut high = block.first_run + block.run_count.max(1);
    for _ in 0..32 {
        if high - low <= 1 {
            break;
        }
        let middle = low + (high - low) / 2;
        if runs[middle as usize][1] <= index {
            low = middle;
        } else {
            high = middle;
        }
    }
    let run = runs[low as usize];
    run[0] + index - run[1]
}

/// The runs' buffer as the GPU holds it (M6 W28e): the frame's runs, then their tables.
fn run_buffer(lists: &FieldLists) -> Vec<Run> {
    lists.runs.iter().chain(&lists.tables).copied().collect()
}

/// `foliage.wgsl`'s `field_run`, operation for operation, with the draw's table where it has one (M6 W28e): the run
/// holding a draw's `index`th plant, in `buffer`, the runs' buffer as the GPU holds it ([`run_buffer`]).
fn run_by_table(buffer: &[Run], block: &FieldDrawBlock, index: u32) -> Run {
    let mut low = block.first_run;
    let mut high = block.first_run + block.run_count.max(1);
    if block.buckets != NO_TABLE {
        let bucket = index >> BUCKET.trailing_zeros();
        let word = buffer[(block.buckets + (bucket >> 2)) as usize][(bucket & 3) as usize];
        low = block.first_run + (word & 0xffff);
        high = block.first_run + (word >> 16) + 1;
    }
    for _ in 0..32 {
        if high - low <= 1 {
            break;
        }
        let middle = low + (high - low) / 2;
        if buffer[middle as usize][1] <= index {
            low = middle;
        } else {
            high = middle;
        }
    }
    buffer[low as usize]
}

/// [`plant_of`] through [`run_by_table`].
fn plant_by_table(buffer: &[Run], block: &FieldDrawBlock, index: u32) -> u32 {
    let run = run_by_table(buffer, block, index);
    run[0] + index - run[1]
}

/// The run [`plant_of`] halves to, the whole of it.
fn run_by_halving(runs: &[Run], block: &FieldDrawBlock, index: u32) -> Run {
    let plant = plant_of(runs, block, index);
    let draw = &runs[block.first_run as usize..(block.first_run + block.run_count.max(1)) as usize];
    let run = draw.iter().rev().find(|run| run[1] <= index).expect("the first run starts at 0");
    assert_eq!(run[0] + index - run[1], plant);
    *run
}

/// A kind of `levels` levels, each one opaque submesh, reaching 1 m past its roots.
fn kind(levels: usize) -> KindDraws {
    let submesh = |level: u32| KindSubmesh {
        indices: (level * 300, 300),
        material: MaterialHandle::from_raw(1),
        slot: 7,
        mesh_slot: 0,
        coverage: Coverage::Opaque,
        density: 1.0,
    };
    KindDraws {
        format: Some(PositionFormat::Unorm16),
        first_vertex: 11,
        foliage: 5,
        reach: 1.0,
        levels: (0..levels as u32).map(|level| vec![submesh(level)]).collect(),
        ..KindDraws::default()
    }
}

/// A row of `n` plants of kind `kind` along +x from `x`, in one chunk.
fn chunk_plants(x: f32, z: f32, n: usize) -> Vec<FieldInstance> {
    (0..n).map(|i| FieldInstance::new(Vec3::new(x + i as f32, 0.0, z), 0, 127, 0, 0)).collect()
}

fn chunk(kind: u32, plants: &[FieldInstance]) -> FieldChunk<'_> {
    let min = plants.iter().fold(Vec3::splat(f32::MAX), |min, plant| min.min(plant.position.into()));
    let max = plants.iter().fold(Vec3::splat(f32::MIN), |max, plant| max.max(plant.position.into()));
    FieldChunk { kind, roots_min: min, roots_max: max, instances: plants, far: false }
}

/// Lists with `kinds`, whose casting each says, resolved as `resolved`.
fn lists(kinds: &[bool], resolved: Vec<KindDraws>) -> FieldLists {
    let kinds = kinds.iter().map(|&casts_shadows| FieldKind {
        mesh: MeshHandle::from_raw(0),
        casts_shadows,
        ring_grass: false,
        impostor: None,
        vine: false,
        palettes: 0,
    });
    FieldLists { kinds: kinds.collect(), resolved, ..FieldLists::default() }
}

/// A camera at the origin, 2 m up, looking down −Z.
fn camera() -> CameraData {
    CameraData::look_at(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, -1.0), Vec3::Y, 1.0, 16.0 / 9.0, 0.1)
}

fn frame(camera: &CameraData, settings: FieldSettings) -> CullFrame<'static> {
    CullFrame {
        frustum: Frustum::new(camera.proj * camera.view, (1600, 900), PAD_PIXELS + 1.0),
        eye: camera.position,
        settings,
        preview: FieldPreview::default(),
        cut: false,
        time: 0.0,
        cascades: [None; MAX_CASCADES],
        regions: [None; MAX_CASCADES],
        replay_eyes: [None; MAX_CASCADES],
        refit: BalancedHalves::default(),
        first: None,
        trail_reach: None,
        kept: [None; MAX_CASCADES],
        cascade_starts: [0.0; MAX_CASCADES],
        spots: [None; MAX_SPOT_SHADOWS],
        lights: None,
        sink_grid: 0.0,
        trail: &NO_TRAIL,
        ground: None,
    }
}

/// No trail pushes anywhere.
static NO_TRAIL: TrailArea = TrailArea::NONE;

/// Where a body standing at `at` pushes plants on a first frame of Mobile-Low's trail (its nearest bodies, no
/// buffer), as [`grass_trail::TrailFrames::area`] gives it (M6 W28e).
fn trail_by(at: Vec3) -> TrailArea {
    let settings = GrassTrailSettings { texels: 0, extent: 32, near_bodies: 1 };
    let body = crate::CharacterBody::capsule(at, at + Vec3::Y * 1.4, 0.3);
    let mut frames = grass_trail::TrailFrames::default();
    frames.frame(&settings, 0.0, at, &[body], &WindField::CALM);
    let mut area = TrailArea::NONE;
    frames.area(&mut area);
    area
}

fn cull(lists: &mut FieldLists, frame: &CullFrame<'_>) {
    lists.begin();
    lists.cull(frame);
}

#[test]
fn levels_go_coarser_at_once_and_finer_within_the_return_share() {
    let settings = FieldSettings::default();
    let [first, second, _] = settings.level_distances.map(|distance| distance as f32);
    // Fresh: the switches each distance is past, clamped to the mesh's levels.
    assert_eq!(settings.level(first - 0.01, 4, None), 0);
    assert_eq!(settings.level(first + 0.01, 4, None), 1);
    assert_eq!(settings.level(second + 0.01, 4, None), 2);
    assert_eq!(settings.level(1e6, 4, None), 3);
    assert_eq!(settings.level(1e6, 2, None), 1, "a mesh of two levels");
    assert_eq!(settings.level(1e6, 1, None), 0, "a mesh of one");
    // Held at 1: back to 0 only within the return share of the switch.
    let inside = first * LEVEL_RETURN;
    assert_eq!(settings.level(first - 0.01, 4, Some(1)), 1, "within the band");
    assert_eq!(settings.level(inside + 0.01, 4, Some(1)), 1, "within the band");
    assert_eq!(settings.level(inside - 0.01, 4, Some(1)), 0);
    // Coarser at once, and two levels at once where the distance is past both.
    assert_eq!(settings.level(second + 0.01, 4, Some(0)), 2);
    // A held level past the mesh's levels clamps.
    assert_eq!(settings.level(0.0, 1, Some(3)), 0);
}

#[test]
fn settings_validate_their_distances_and_cap() {
    assert!(FieldSettings::default().validate().is_ok());
    let descending = FieldSettings { level_distances: [50, 40, 160], ..FieldSettings::default() };
    assert_eq!(descending.validate().unwrap_err().0, "foliage_field.level_distances");
    let zero = FieldSettings { level_distances: [0, 40, 160], ..FieldSettings::default() };
    assert!(zero.validate().is_err());
    let none = FieldSettings { max_draws: 0, ..FieldSettings::default() };
    assert_eq!(none.validate().unwrap_err().0, "foliage_field.max_draws");
}

#[test]
fn a_plants_transform_is_its_scale_then_yaw_then_root() {
    let plant = FieldInstance::new(Vec3::new(3.0, 1.0, -2.0), 64, 255, 9, 0);
    assert_eq!(plant.scale(), MAX_SCALE);
    assert_eq!(FieldInstance::new(Vec3::ZERO, 0, 0, 0, 0).scale(), MIN_SCALE);
    let expected = Mat4::from_scale_rotation_translation(
        Vec3::splat(2.0),
        glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        Vec3::new(3.0, 1.0, -2.0),
    );
    assert!(plant.world_from_object().abs_diff_eq(expected, 1e-6), "{}", plant.world_from_object());
    // Its bytes are the cooked instance's layout: position, then yaw, scale, tint and sink.
    let bytes = bytemuck::bytes_of(&plant);
    assert_eq!(&bytes[12..], &[64, 255, 9, 0]);
}

/// M6 G11: a chunk of the ring's grass is left out once its nearest root is past the ring across the ground, however
/// far below the eye it lies; one the ring still reaches, a kind not of the ring, and any with no ring draw.
#[test]
fn ring_grass_past_the_ring_draws_nothing() {
    let mut lists = lists(&[false, false], vec![kind(1), kind(1)]);
    lists.kinds[0].ring_grass = true;
    let (inside, past, other) =
        (chunk_plants(-4.0, -27.0, 8), chunk_plants(-4.0, -60.0, 8), chunk_plants(-4.0, -60.0, 5));
    lists.place([0, 0], &[chunk(0, &inside), chunk(0, &past), chunk(1, &other)]).unwrap();
    let camera = camera();
    let nearest = past.iter().map(|plant| Vec3::from(plant.position)).map(|at| at.x.hypot(at.z));
    let nearest = nearest.fold(f32::MAX, f32::min);
    let drawn = |lists: &mut FieldLists, grass_ring: u32| {
        cull(lists, &frame(&camera, FieldSettings { grass_ring, ..FieldSettings::default() }));
        lists.stats.plants_by_level.iter().sum::<u32>()
    };
    assert_eq!(drawn(&mut lists, nearest.ceil() as u32 + 1), 21, "the ring reaches it");
    assert_eq!(drawn(&mut lists, 30), 13, "past the ring, and the other kind's drawn");
    assert_eq!(lists.stats.chunks_culled, 1);
    assert_eq!(drawn(&mut lists, 0), 21, "no ring");
}

/// M6 G11c: a ring grass chunk reaching past the ring lists only its plants rooted inside it (and within the room past
/// it the vertex stage's sums may need), in runs of neighbours in their order, so each plant of the draw is one the
/// vertex stage stands; a chunk wholly inside lists all of its plants in one run.
#[test]
fn a_chunk_reaching_past_the_ring_lists_only_its_plants_inside_it() {
    let mut lists = lists(&[false], vec![kind(1)]);
    lists.kinds[0].ring_grass = true;
    // Across the ground from the eye at the origin, by x at 20 m down −Z: 20.0 to 22.4 m; the ring is 21 m.
    let xs = [-10.0, 0.0, 1.0, 10.0, 2.0, -9.0, 6.0, 6.5];
    let plants: Vec<FieldInstance> =
        xs.iter().map(|&x| FieldInstance::new(Vec3::new(x, 0.0, -20.0), 0, 127, 0, 0)).collect();
    let near = chunk_plants(-2.0, -10.0, 4);
    lists.place([0, 0], &[chunk(0, &plants), chunk(0, &near)]).unwrap();
    let camera = camera();
    cull(&mut lists, &frame(&camera, FieldSettings { grass_ring: 21, ..FieldSettings::default() }));
    // 6 m out stands at 20.88 m, 6.5 m at 21.03, past the ring by more than its room.
    let inside: Vec<[f32; 3]> = [0.0, 1.0, 2.0, 6.0].map(|x| [x, 0.0, -20.0]).into_iter().collect();
    assert_eq!(lists.stats.ring_plants_left_out, 4);
    assert_eq!(lists.stats.plants_by_level, [8, 0, 0, 0]);
    let draws = &lists.draws[lists.main.clone()];
    assert_eq!(draws.len(), 1, "one draw, its runs parted");
    let block = &lists.blocks[draws[0].block as usize];
    let found: Vec<[f32; 3]> = (0..draws[0].plants)
        .map(|index| lists.plants.image()[plant_of(&lists.runs, block, index) as usize].position)
        .collect();
    let near_roots: Vec<[f32; 3]> = near.iter().map(|plant| plant.position).collect();
    assert_eq!(
        found,
        [inside, near_roots].concat(),
        "the inside plants in their order, then the near chunk's"
    );
    // Runs: plants 1 and 2, 4, 6, then the near chunk's four, after plant 7 left out.
    assert_eq!(block.run_count, 4);
    // Every plant inside the ring's room: one run, nothing left out.
    cull(&mut lists, &frame(&camera, FieldSettings { grass_ring: 23, ..FieldSettings::default() }));
    assert_eq!((lists.stats.ring_plants_left_out, lists.stats.plants_by_level[0]), (0, 12));
    assert_eq!(lists.blocks[lists.draws[lists.main.clone()][0].block as usize].run_count, 1);
}

/// M6 G11c: under the grass levels a ring grass plant draws at its own level by its root's distance, each far level
/// its kind's one mesh level's first blades grown across the ground; the ring's last band thins its plants by their
/// hashes, all past the ring gone, and no draw shrinks toward the ring. Off, as it ships.
#[test]
fn the_grass_levels_draw_each_plant_at_its_own_level_and_thin_the_rings_edge() {
    let mut lists = lists(&[false, false], vec![kind(1), kind(1)]);
    lists.kinds[0].ring_grass = true;
    for resolved in &mut lists.resolved {
        resolved.dequantize.position_scale = [0.5, 0.25, 0.5];
        resolved.dequantize.position_offset = [-0.1, 0.0, 0.2];
    }
    // A row down −Z at x = 0: 4 m apart from 6 to 58 m, a plant every 0.25 m in the band from 52 to 60, more past it.
    let mut roots: Vec<f32> = (0..14).map(|i| 6.0 + 4.0 * i as f32).collect();
    roots.extend((0..48).map(|i| 52.0 + 0.25 * i as f32));
    let plants: Vec<FieldInstance> =
        roots.iter().map(|&z| FieldInstance::new(Vec3::new(0.0, 0.0, -z), 0, 127, 0, 0)).collect();
    // A stand's grass, no kind of the ring's: whole at its own level.
    let other = chunk_plants(-2.0, -30.0, 4);
    lists.place([0, 0], &[chunk(0, &plants), chunk(1, &other)]).unwrap();
    let camera = camera();
    let on = FieldSettings { grass_ring: 60, grass_levels: true, ..FieldSettings::default() };
    cull(&mut lists, &frame(&camera, on));
    // Each plant drawn once, at the level its distance says; none past the ring.
    let expected: Vec<(u8, u32)> = (0u32..)
        .zip(&plants)
        .filter_map(|(at, plant)| grass_level(plant, camera.position, 60.0).map(|level| (level, at)))
        .collect();
    assert!(expected.iter().all(|&(_, at)| roots[at as usize] < 60.0), "nothing past the ring");
    let band: Vec<&(u8, u32)> = expected.iter().filter(|&&(_, at)| roots[at as usize] >= 52.0).collect();
    let in_band = roots.iter().filter(|&&root| (52.0..60.0).contains(&root)).count();
    assert!(!band.is_empty() && band.len() < in_band, "the band thinned, {} of {in_band}", band.len());
    let levels = |near: f32, far: f32| {
        let picked = expected.iter().filter(|&&(_, at)| (near..far).contains(&roots[at as usize]));
        picked.map(|&(level, _)| level).collect::<Vec<_>>()
    };
    assert!(levels(0.0, 18.0).iter().all(|&level| level == 0), "near: whole clumps");
    assert!(levels(22.0, 38.0).iter().all(|&level| level == 1), "past 20 m: level 1");
    assert!(levels(42.0, 60.0).iter().all(|&level| level == 2), "past 40 m: level 2");
    let mut drawn: Vec<(u8, u32)> = Vec::new();
    for draw in &lists.draws[lists.main.clone()] {
        let block = &lists.blocks[draw.block as usize];
        // The ring's chunk was placed first: its plants are the buffer's first.
        let ats: Vec<usize> =
            (0..draw.plants).map(|index| plant_of(&lists.runs, block, index) as usize).collect();
        if ats.iter().all(|&at| at >= plants.len()) {
            // The stand's: as it ships.
            assert_eq!((block.position_scale, block.ring), ([0.5, 0.25, 0.5], 0.0));
            assert_eq!(draw.indices, 0..300);
            continue;
        }
        assert!(ats.iter().all(|&at| at < plants.len()), "a draw of one kind");
        drawn.extend(ats.iter().map(|&at| (draw.level, at as u32)));
        assert_eq!(block.ring, 0.0, "the ring's draws thin; none shrinks");
        let far = draw.level.checked_sub(1).map(|far| GRASS_LEVELS[usize::from(far)]);
        let (grow, blades) = far.map_or((1.0, 300), |far| (far.grow, grass_blades(300, far.blades)));
        assert_eq!(block.position_scale, [0.5 * grow, 0.25, 0.5 * grow], "level {}", draw.level);
        assert_eq!(block.position_offset, [-0.1 * grow, 0.0, 0.2 * grow], "about the root");
        assert_eq!(draw.indices, 0..blades, "its one mesh level's first blades");
    }
    drawn.sort_by_key(|&(_, at)| at);
    assert_eq!(drawn, expected);
    assert_eq!(lists.stats.ring_plants_left_out as usize, plants.len() - expected.len());
    assert_eq!(grass_blades(300, 0.5), 150);
    assert_eq!(grass_blades(300, 1.0 / 3.0), 96);
    // Off: one level, every plant inside the ring whole and shrinking toward it in the shader.
    cull(&mut lists, &frame(&camera, FieldSettings { grass_levels: false, ..on }));
    let inside = roots.iter().filter(|&&root| root < 60.0 + RING_ROOM).count() as u32;
    assert_eq!(lists.stats.plants_by_level, [inside + 4, 0, 0, 0]);
    let rings: Vec<f32> =
        lists.draws[lists.main.clone()].iter().map(|draw| lists.blocks[draw.block as usize].ring).collect();
    assert_eq!(rings, [60.0, 0.0], "the ring's grass shrinks toward it, the stand's doesn't");
}

#[test]
fn distant_grass_uses_a_mesh_draw_when_reserving_room_for_impostors() {
    let mut lists = lists(&[false, true], vec![kind(1), tree(4)]);
    lists.kinds[0].ring_grass = true;
    let grass = chunk_plants(0.0, -45.0, 1);
    let trees = chunk_plants(0.0, -200.0, 2);
    lists.place([0, 0], &[chunk(0, &grass), chunk(1, &trees)]).unwrap();
    let on = FieldSettings { grass_ring: 60, grass_levels: true, max_draws: 2, ..FieldSettings::default() };
    cull(&mut lists, &frame(&camera(), on));
    assert_eq!((lists.stats.impostors, lists.stats.plants_by_level), (2, [0, 0, 1, 0]));
    cull(&mut lists, &frame(&camera(), FieldSettings { max_draws: 1, ..on }));
    assert_eq!((lists.stats.impostors, lists.stats.plants_by_level), (2, [0; 4]));
    assert_eq!((lists.stats.impostor_draws, lists.stats.draws_over_cap), (1, 1));
}

#[test]
fn the_grass_levels_leave_out_a_kind_with_impostors_and_a_fade_held_from_before_them() {
    // M6 G11c's review: either listed a plant past the levels' table. One plant straight ahead, the camera `d` off.
    let at = |d: f32| {
        let z = d + 1.0;
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    let plants = chunk_plants(0.0, 0.0, 1);
    let settings = FieldSettings { grass_ring: 400, grass_levels: true, ..FieldSettings::default() };
    let [first, _, last] = settings.level_distances.map(|distance| distance as f32);
    // Each main-view draw: whether it's the impostor's, its level, crossfade word and its block's scale across.
    let main = |lists: &FieldLists| -> Vec<(bool, u8, u32, f32)> {
        (lists.draws[lists.main.clone()].iter())
            .map(|draw| {
                let block = &lists.blocks[draw.block as usize];
                (draw.impostor.is_some(), draw.level, draw.crossfade, block.position_scale[0])
            })
            .collect()
    };
    let grass = |resolved: KindDraws| {
        let mut grass = lists(&[false], vec![resolved]);
        grass.kinds[0].ring_grass = true;
        grass.resolved[0].dequantize.position_scale = [0.5, 0.25, 0.5];
        grass.place([0, 0], &[chunk(0, &plants)]).unwrap();
        grass
    };

    // A ring grass kind with impostors draws at the tier's levels and its cards, the grass levels aside.
    let mut trees = grass(tree(2));
    let pop = FieldSettings { crossfade: false, ..settings };
    cull(&mut trees, &CullFrame { time: 1.0, ..frame(&at(last + 5.0), pop) });
    let drawn: Vec<(bool, u8)> = main(&trees).iter().map(|&(cards, level, ..)| (cards, level)).collect();
    assert_eq!(drawn, [(true, 3)], "its impostor");
    cull(&mut trees, &CullFrame { time: 2.0, ..frame(&at(first + 5.0), pop) });
    assert_eq!(main(&trees), [(false, 1, 0, 0.5)], "its mesh's level 1, as without the grass levels");

    // A grass mesh of three levels held at its level 1 when the grass levels come on: no fade from it, its plant at
    // its own grass level (past 40 m, the second far one) on its first mesh level.
    let mut meadow = grass(kind(3));
    let off = FieldSettings { grass_levels: false, ..settings };
    cull(&mut meadow, &CullFrame { time: 10.0, ..frame(&at(first + 5.0), off) });
    assert_eq!(main(&meadow), [(false, 1, 0, 0.5)]);
    cull(&mut meadow, &CullFrame { time: 10.1, ..frame(&at(first + 5.0), settings) });
    let grown = 0.5 * GRASS_LEVELS[1].grow;
    assert_eq!((main(&meadow), meadow.stats.chunks_fading), (vec![(false, 2, 0, grown)], 0));
    let draw = &meadow.draws[meadow.main.clone()][0];
    assert_eq!(
        draw.indices,
        0..grass_blades(300, GRASS_LEVELS[1].blades),
        "its first mesh level's first blades"
    );
    // And off again: its mesh's level 1, fading in from the grass levels' level 0 (its first mesh level, whole).
    cull(&mut meadow, &CullFrame { time: 10.2, ..frame(&at(first + 5.0), off) });
    let levels: Vec<(u8, f32)> = main(&meadow).iter().map(|&(_, level, _, scale)| (level, scale)).collect();
    assert_eq!(levels, [(0, 0.5), (1, 0.5)]);
}

#[test]
fn chunks_out_of_view_draw_nothing_and_in_view_draw_once_a_kind_and_level() {
    let mut lists = lists(&[true, true], vec![kind(1), kind(1)]);
    let ahead = chunk_plants(-4.0, -20.0, 8);
    let behind = chunk_plants(-4.0, 30.0, 8);
    let beside = chunk_plants(200.0, -10.0, 8);
    let other = chunk_plants(-4.0, -24.0, 5);
    let chunks = [chunk(0, &ahead), chunk(0, &behind), chunk(0, &beside), chunk(1, &other)];
    lists.place([0, 0], &chunks).unwrap();
    let camera = camera();
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    let stats = lists.stats;
    assert_eq!((stats.chunks_tested, stats.chunks_culled, stats.chunks_drawn), (4, 2, 2));
    assert_eq!(stats.plants_by_level, [13, 0, 0, 0]);
    // One draw a kind at its level, each over its own chunk's plants.
    let draws = &lists.draws[lists.main.clone()];
    assert_eq!(draws.len(), 2);
    assert_eq!(draws.iter().map(|draw| draw.plants).collect::<Vec<_>>(), [8, 5]);
    assert_eq!(draws[0].indices, 0..300);
    assert_eq!((draws[0].first_vertex, draws[0].foliage), (11, 5));
    assert_eq!(lists.blocks[draws[0].block as usize].material, 7);
    // Nothing in view: no draws at all.
    let away =
        CameraData::look_at(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, 1.0), Vec3::Y, 0.3, 1.0, 0.1);
    lists.chunks_behind_only(&away);
}

impl FieldLists {
    /// Culls for `camera`, whose view holds only the chunk behind the first test's camera.
    fn chunks_behind_only(&mut self, camera: &CameraData) {
        cull(self, &frame(camera, FieldSettings::default()));
        assert_eq!((self.stats.chunks_drawn, self.stats.draws), (1, 1));
        self.cells.clear();
        self.repack();
        cull(self, &frame(camera, FieldSettings::default()));
        assert!(self.draws.is_empty() && self.stats.chunks_tested == 0);
    }
}

#[test]
fn every_plant_of_a_draw_is_found_by_halving_its_runs() {
    // One kind over three cells: neighbouring chunks in a cell merge into one run, the others don't.
    let mut lists = lists(&[true], vec![kind(1)]);
    let rows: Vec<Vec<FieldInstance>> =
        (0..7).map(|row| chunk_plants(-3.0, -10.0 - row as f32 * 2.0, 1 + row * 3)).collect();
    lists.place([0, 0], &[chunk(0, &rows[0]), chunk(0, &rows[1]), chunk(0, &rows[2])]).unwrap();
    lists.place([0, 1], &[chunk(0, &rows[3])]).unwrap();
    lists.place([1, 0], &[chunk(0, &rows[4]), chunk(0, &rows[5]), chunk(0, &rows[6])]).unwrap();
    let camera = camera();
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    let draws = &lists.draws[lists.main.clone()];
    assert_eq!(draws.len(), 1, "one kind at one level");
    let block = lists.blocks[draws[0].block as usize];
    // The cells lie one after another in the buffer, and so in one run.
    assert_eq!(block.run_count, 1);
    let total: u32 = rows.iter().map(|row| row.len() as u32).sum();
    assert_eq!(draws[0].plants, total);
    let found: Vec<u32> = (0..total).map(|index| plant_of(&lists.runs, &block, index)).collect();
    assert_eq!(found, (0..total).collect::<Vec<_>>());

    // Take the middle cell out of view: three runs, every plant still found, none of the hidden.
    lists.place([0, 1], &[chunk(0, &chunk_plants(-3.0, 40.0, 10))]).unwrap();
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    let draws = &lists.draws[lists.main.clone()];
    let block = lists.blocks[draws[0].block as usize];
    let hidden = lists.cells[&[0, 1]].chunks[0];
    assert_eq!(block.run_count, 2, "the first cell's run and the last's");
    let shown = total - rows[3].len() as u32;
    assert_eq!(draws[0].plants, shown);
    let mut found: Vec<u32> = (0..shown).map(|index| plant_of(&lists.runs, &block, index)).collect();
    found.dedup();
    assert_eq!(found.len() as u32, shown, "each plant once");
    assert!(found.iter().all(|&plant| !(hidden.first..hidden.first + hidden.count).contains(&plant)));
    let plants = lists.plants.image();
    assert!(found.iter().all(|&plant| plants[plant as usize].position[2] < 0.0), "only those ahead");
}

#[test]
fn levels_hold_by_chunk_and_a_cut_chooses_afresh() {
    let mut lists = lists(&[true], vec![kind(4)]);
    // Switches pop, so each frame draws one level (the crossfade has its own test).
    let settings = FieldSettings { crossfade: false, ..FieldSettings::default() };
    let first = settings.level_distances[0] as f32;
    // A chunk just past the first switch, straight ahead.
    let plants = chunk_plants(0.0, -(first + 2.0), 1);
    lists.place([0, 0], &[chunk(0, &plants)]).unwrap();
    let at = |z: f32| {
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    let level = |lists: &FieldLists| lists.draws[lists.main.clone()][0].level;
    cull(&mut lists, &frame(&at(0.0), settings));
    assert_eq!(level(&lists), 1);
    // Two metres nearer: within the band, it holds its level.
    cull(&mut lists, &frame(&at(-2.5), settings));
    assert_eq!(level(&lists), 1);
    // A cut at the same place chooses afresh.
    cull(&mut lists, &CullFrame { cut: true, ..frame(&at(-2.5), settings) });
    assert_eq!(level(&lists), 0);
    // And drawn at 0, it stays there going back out within the band.
    cull(&mut lists, &frame(&at(-0.5), settings));
    assert_eq!(level(&lists), 1, "past the switch, coarser at once");
}

#[test]
fn cascades_leave_out_the_kinds_that_cast_no_shadow() {
    // Trees cast; grass doesn't, on any tier.
    let mut lists = lists(&[true, false], vec![kind(1), kind(1)]);
    let trees = chunk_plants(-2.0, -12.0, 4);
    let grass = chunk_plants(-2.0, -14.0, 40);
    lists.place([0, 0], &[chunk(0, &trees), chunk(1, &grass)]).unwrap();
    let everything = |_: &Sphere| true;
    let nothing = |_: &Sphere| false;
    let camera = camera();
    let cascades = [
        Some(&everything as &dyn Fn(&Sphere) -> bool),
        Some(&nothing as &dyn Fn(&Sphere) -> bool),
        None,
        None,
    ];
    cull(&mut lists, &CullFrame { cascades, ..frame(&camera, FieldSettings::default()) });
    assert_eq!(lists.main.len(), 2, "the main view draws both");
    let cascade = &lists.draws[lists.cascades[0].clone()];
    assert_eq!(cascade.len(), 1);
    assert_eq!(cascade[0].plants, 4, "the trees alone");
    assert!(lists.cascades[1].is_empty() && lists.cascades[2].is_empty());
    assert_eq!(
        (lists.stats.caster_chunks, lists.stats.casters_left_out, lists.stats.caster_draws),
        (1, 1, 1)
    );
}

#[test]
fn draws_past_the_cap_are_left_out_coarsest_first() {
    let mut lists = lists(&[true, true, true], vec![kind(4), kind(4), kind(4)]);
    let settings = FieldSettings { max_draws: 2, ..FieldSettings::default() };
    let near = chunk_plants(-2.0, -10.0, 3);
    let far = chunk_plants(-2.0, -120.0, 3);
    lists.place([0, 0], &[chunk(0, &far), chunk(1, &near), chunk(2, &near)]).unwrap();
    cull(&mut lists, &frame(&camera(), settings));
    let levels: Vec<u8> = lists.draws[lists.main.clone()].iter().map(|draw| draw.level).collect();
    assert_eq!(levels, [0, 0]);
    assert_eq!(lists.stats.plants_by_level, [6, 0, 0, 0]);
    assert_eq!((lists.stats.draws, lists.stats.draws_over_cap), (2, 1));
}

#[test]
fn within_a_level_the_cap_leaves_out_the_farthest_group_and_counts_caster_drops() {
    // Three kinds at level 0, one, two and three plants, at 10, 30 and 20 m: the cap of 2 keeps the
    // nearest two groups, whatever their kinds' order, in the main view and in a cascade alike.
    let mut lists = lists(&[true, true, true], vec![kind(1), kind(1), kind(1)]);
    let settings = FieldSettings { max_draws: 2, ..FieldSettings::default() };
    let (near, far, middle) =
        (chunk_plants(-0.5, -10.0, 1), chunk_plants(-1.0, -30.0, 2), chunk_plants(-1.5, -20.0, 3));
    lists.place([0, 0], &[chunk(0, &near), chunk(1, &far), chunk(2, &middle)]).unwrap();
    let everything = |_: &Sphere| true;
    let cascades = [Some(&everything as &dyn Fn(&Sphere) -> bool), None, None, None];
    cull(&mut lists, &CullFrame { cascades, ..frame(&camera(), settings) });
    let plants = |range: Range<usize>| lists.draws[range].iter().map(|draw| draw.plants).collect::<Vec<_>>();
    assert_eq!(plants(lists.main.clone()), [1, 3]);
    assert_eq!(plants(lists.cascades[0].clone()), [1, 3]);
    assert_eq!((lists.stats.draws_over_cap, lists.stats.caster_draws_over_cap), (1, 1));
}

/// M6 S1g: a cascade culled to the receivers in view lists every chunk its fit holds, so the cap ranks and counts as
/// the fit's listing does, and draws only those the receivers can see: the fit's draws less what lies behind the eye.
/// Here the cap of 2 bites: the fit keeps the chunk 10 m behind the eye and the one 20 m ahead, and leaves out the one
/// 30 m ahead. Culled to the view, the one behind still takes its room and draws nothing, the one 20 m ahead draws
/// as before, and the one 30 m ahead, which the receivers would read, stays left out, as the fit leaves it.
#[test]
fn a_cascade_culled_to_the_view_draws_the_fits_capped_draws_less_those_no_receiver_reads() {
    let mut lists = lists(&[true, true, true], vec![kind(1), kind(1), kind(1)]);
    let settings = FieldSettings { max_draws: 2, ..FieldSettings::default() };
    let (behind, far, ahead) =
        (chunk_plants(-0.5, 10.0, 1), chunk_plants(-1.0, -30.0, 2), chunk_plants(-1.5, -20.0, 3));
    lists.place([0, 0], &[chunk(0, &behind), chunk(1, &far), chunk(2, &ahead)]).unwrap();
    let camera = camera();
    let mut region = crate::shadows::region::ReceiverRegion::default();
    assert!(region.of_view(&camera, 120.0, &crate::shadows::fit::LightSpace::new(Vec3::Y)));
    let culled = crate::shadows::region::CasterRegion { region: &region, margin: 0.5 };
    let everything = |_: &Sphere| true;
    let cascades = [Some(&everything as &dyn Fn(&Sphere) -> bool), None, None, None];
    let plants = |lists: &FieldLists| {
        lists.draws[lists.cascades[0].clone()].iter().map(|draw| draw.plants).collect::<Vec<_>>()
    };
    cull(&mut lists, &CullFrame { cascades, ..frame(&camera, settings) });
    assert_eq!(plants(&lists), [1, 3], "by the fit: behind and 20 m ahead");
    let by_fit = (
        lists.stats.caster_draws_over_cap,
        lists.cells[&[0, 0]].chunks.iter().map(|chunk| chunk.kept).collect::<Vec<_>>(),
    );
    let regions = [Some(culled), None, None, None];
    cull(&mut lists, &CullFrame { cascades, regions, ..frame(&camera, settings) });
    assert_eq!(plants(&lists), [3], "culled to the view: 20 m ahead alone, the far one still past the cap");
    assert_eq!(
        (
            lists.stats.caster_draws_over_cap,
            lists.cells[&[0, 0]].chunks.iter().map(|chunk| chunk.kept).collect::<Vec<_>>()
        ),
        by_fit,
        "the cap's count and what the map is judged to hold, the fit's"
    );
    assert_eq!((lists.stats.caster_chunks, lists.stats.caster_draws), (2, 1));
    // Ranked from another eye (a replayed map's, 40 m ahead), the far one takes the room the fit gave the one behind.
    let ahead_eye = Vec3::new(0.0, 2.0, -40.0);
    let replay_eyes = [Some(ahead_eye), None, None, None];
    cull(&mut lists, &CullFrame { cascades, regions, replay_eyes, ..frame(&camera, settings) });
    assert_eq!(plants(&lists), [2, 3], "ranked from the replayed eye");
}

#[test]
fn without_masks_a_casting_chunk_changing_level_leaves_every_cascade_stale() {
    // As before M6 W28c (`cast_masks` off, the sandbox's `--field-cast-masks off`).
    let mut lists = lists(&[true, false], vec![kind(4), kind(4)]);
    let settings = FieldSettings { cast_masks: false, ..FieldSettings::default() };
    let trees = chunk_plants(-0.5, -35.0, 1);
    let grass = chunk_plants(0.5, -35.0, 1);
    lists.place([0, 0], &[chunk(0, &trees), chunk(1, &grass)]).unwrap();
    cull(&mut lists, &frame(&walked(0.0), settings));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0, "placed: the plan forgets its maps then");
    cull(&mut lists, &frame(&walked(1.0), settings));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0, "the same level");
    // Ten metres back the trees cast a level coarser; the grass, which casts none, changes nothing.
    cull(&mut lists, &frame(&walked(10.0), settings));
    assert_eq!(std::mem::take(&mut lists.cast_changed), u8::MAX);
    let [trees, grass] = [0, 1].map(|index| lists.cells[&[0, 0]].chunks[index].cast);
    assert_eq!((trees, grass), (Some(1), None));
    // A frame that doesn't draw the field draws no casters either.
    lists.forget_levels((0, 0), false);
    assert_eq!(lists.cast_changed, u8::MAX);
}

/// The camera at the origin moved `z` metres back along +Z, 2 m up, looking down −Z.
fn walked(z: f32) -> CameraData {
    CameraData::look_at(Vec3::new(0.0, 2.0, z), Vec3::new(0.0, 2.0, z - 1.0), Vec3::Y, 1.0, 1.6, 0.1)
}

/// Four cascades' fits, each a test of a sphere by its centre's x: cascade 0 holds the left (x under 10), 1
/// everything, 2 the right (x over 10) and 3 nothing.
fn sided(sphere: &Sphere, index: usize) -> bool {
    match index {
        0 => sphere.center.x < 10.0,
        1 => true,
        2 => sphere.center.x > 10.0,
        _ => false,
    }
}

/// Each cascade's fit as [`sided`] holds it.
type SidedFits = [Box<dyn Fn(&Sphere) -> bool>; MAX_CASCADES];

fn sided_fits() -> SidedFits {
    std::array::from_fn(|index| Box::new(move |sphere: &Sphere| sided(sphere, index)) as Box<_>)
}

/// The cascades of `mask` drawn under [`sided`]'s fits, every one of which is kept.
fn sided_frame<'a>(
    camera: &CameraData,
    settings: FieldSettings,
    fits: &'a SidedFits,
    mask: u8,
) -> CullFrame<'a> {
    let kept = std::array::from_fn(|index| Some(&*fits[index]));
    let cascades = std::array::from_fn(|index| kept[index].filter(|_| mask & 1 << index != 0));
    CullFrame { cascades, kept, ..frame(camera, settings) }
}

/// M6 W28c: a chunk's change of casting level leaves stale only the kept maps it reaches: those whose map holds it
/// (at another level, or as it stops casting) and those whose fit holds it where the map lacks it (as it starts).
/// A map it doesn't reach, and one drawn this frame, stays as it is: drawn again, it would list the same casters.
#[test]
fn a_change_of_level_leaves_stale_only_the_kept_maps_it_reaches() {
    let fits = sided_fits();
    let settings = FieldSettings::default();
    let mut lists = lists(&[true, false], vec![kind(4), kind(4)]);
    // Trees on the left 35 m ahead, trees on the right off to the side (past 40 m at both places the camera
    // stands, so a level coarser), and grass, which casts none.
    let (left, right, grass) =
        (chunk_plants(-0.5, -35.0, 1), chunk_plants(30.0, -35.0, 1), chunk_plants(0.5, -35.0, 1));
    lists.place([0, 0], &[chunk(0, &left), chunk(1, &grass)]).unwrap();
    lists.place([1, 0], &[chunk(0, &right)]).unwrap();
    let kept = |lists: &FieldLists, cell: [i32; 2]| lists.cells[&cell].chunks[0].kept;

    // Every cascade drawn: each map holds what its fit holds, and none is left stale.
    cull(&mut lists, &sided_frame(&walked(0.0), settings, &fits, 0b1111));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0, "every map drawn with the levels it lists");
    assert_eq!(kept(&lists, [0, 0]), KeptChunk { maps: 0b0011, levels: [0; MAX_CASCADES] });
    assert_eq!(kept(&lists, [1, 0]), KeptChunk { maps: 0b0110, levels: [0, 1, 1, 0] });
    assert_eq!(lists.cells[&[0, 0]].chunks[1].kept, KeptChunk::default(), "grass is in no map");

    // Ten metres back, cascade 0 drawn: the left trees cast a level coarser. Cascade 1's map holds them at the
    // level they left; cascade 2's and 3's never held them, nor do their fits; cascade 0 lists them anew.
    cull(&mut lists, &sided_frame(&walked(10.0), settings, &fits, 0b0001));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0b0010, "inside a kept map: stale; outside: fresh");
    assert_eq!(kept(&lists, [0, 0]), KeptChunk { maps: 0b0011, levels: [1, 0, 0, 0] }, "cascade 0 drawn");
    // The same level again: nothing more.
    cull(&mut lists, &sided_frame(&walked(10.5), settings, &fits, 0b0001));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0);
    // Cascade 1 drawn on its turn: its map holds them at their new level.
    cull(&mut lists, &sided_frame(&walked(10.5), settings, &fits, 0b0010));
    assert_eq!(kept(&lists, [0, 0]), KeptChunk { maps: 0b0011, levels: [1, 1, 0, 0] });

    // Without the masks, the same change leaves every cascade stale, as before them.
    let off = FieldSettings { cast_masks: false, ..settings };
    cull(&mut lists, &sided_frame(&walked(0.0), off, &fits, 0b0001));
    assert_eq!(std::mem::take(&mut lists.cast_changed), u8::MAX);
    cull(&mut lists, &sided_frame(&walked(0.0), settings, &fits, 0b1111));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0);

    // A held map that can't tell (no fit kept for it: the plan drew it in turns) counts as holding the chunk.
    let unfitted = CullFrame {
        kept: [Some(&*fits[0]), None, None, None],
        ..sided_frame(&walked(10.0), settings, &fits, 0b0001)
    };
    cull(&mut lists, &unfitted);
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0b1110, "unknown fits: reached");

    // The same casting plants placed again, with grass: the maps hold them as they held the old chunks, so
    // casting the level they hold is no change, and a level they don't hold is.
    cull(&mut lists, &sided_frame(&walked(10.0), settings, &fits, 0b1111));
    std::mem::take(&mut lists.cast_changed);
    assert!(!lists.place([0, 0], &[chunk(0, &left), chunk(1, &grass), chunk(1, &grass)]).unwrap());
    assert_eq!(kept(&lists, [0, 0]), KeptChunk { maps: 0b0011, levels: [1, 1, 0, 0] }, "carried over");
    cull(&mut lists, &sided_frame(&walked(10.0), settings, &fits, 0b0001));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0, "placed again at the level its maps hold");
    // Within the return band the same tree holds level 1 across a grass change.
    let band = walked(5.0);
    cull(&mut lists, &sided_frame(&band, settings, &fits, 0b0001));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(1), "held in the band");
    assert!(!lists.place([0, 0], &[chunk(0, &left), chunk(1, &grass)]).unwrap());
    cull(&mut lists, &sided_frame(&band, settings, &fits, 0b0001));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(1), "the tree is unchanged");
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0);
    cull(&mut lists, &sided_frame(&walked(0.0), settings, &fits, 0b0001));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(0), "past the return band");
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0b0010, "cascade 1 holds it at level 1");
}

/// M6 S1g: a change of level on a frame that replays a cascade (drawn again only because the receivers left the region
/// its map was culled to, where the fits' cull keeps its map) leaves that cascade stale as it leaves the kept map it
/// stands in for, so the plan draws it again next frame as the fits' cull does, from that frame's eye; frame by
/// frame, the culled field's stale cascades are the fits'. A frame that doesn't draw the field likewise.
#[test]
fn a_change_of_level_on_a_replayed_frame_leaves_the_cascade_stale_as_the_fits_kept_map() {
    let fits = sided_fits();
    let settings = FieldSettings::default();
    let field = || {
        let mut lists = lists(&[true], vec![kind(4)]);
        lists.place([0, 0], &[chunk(0, &chunk_plants(-0.5, -35.0, 1))]).unwrap();
        lists
    };
    let (mut by_fit, mut culled) = (field(), field());
    // Each frame: (camera, the cascades the fits' cull draws, those the culled one replays besides).
    let frames = [(0.0, 0b1111, 0), (10.0, 0b0000, 0b0001), (10.0, 0b0001, 0), (10.5, 0b0000, 0b0001)];
    for (frame, &(z, drawn, replayed)) in frames.iter().enumerate() {
        let camera = walked(z);
        let replay_eyes =
            std::array::from_fn(|index| (replayed & 1 << index != 0).then_some(walked(0.0).position));
        cull(&mut by_fit, &sided_frame(&camera, settings, &fits, drawn));
        cull(
            &mut culled,
            &CullFrame { replay_eyes, ..sided_frame(&camera, settings, &fits, drawn | replayed) },
        );
        let [fit, view] = [&mut by_fit, &mut culled].map(|lists| std::mem::take(&mut lists.cast_changed));
        assert_eq!(view, fit, "frame {frame}: the stale cascades");
        if frame == 1 {
            assert_eq!(fit, 0b0011, "the level changed: both maps that hold the trees");
        }
    }
    // A frame that doesn't draw the field, replaying cascade 0: it holds none of the trees, as the fits' kept map
    // it stands in for does.
    by_fit.forget_levels((0, 0), true);
    culled.forget_levels((0b0001, 0b0001), true);
    assert_eq!(culled.cast_changed, by_fit.cast_changed);
    assert_eq!(by_fit.cast_changed, 0b0011);
}

/// M6 W28c: a chunk that starts casting (a vine coming within the tier's reach) leaves stale the kept maps whose
/// fit holds it, where without the masks (as before them) it leaves every map as it was; one that stops (the vine
/// past the reach again) those whose map holds it; a frame that doesn't draw the field leaves stale each kept map
/// that holds its plants, and the cascades it draws hold none.
#[test]
fn a_chunk_starting_or_stopping_casting_leaves_stale_the_kept_maps_it_enters_or_leaves() {
    let fits = sided_fits();
    let settings = FieldSettings { vine_reach: 30, ..FieldSettings::default() };
    let mut lists = lists(&[true], vec![kind(2)]);
    lists.kinds[0].vine = true;
    let vines = chunk_plants(-0.5, -35.0, 1);
    lists.place([0, 0], &[chunk(0, &vines)]).unwrap();
    let kept = |lists: &FieldLists| lists.cells[&[0, 0]].chunks[0].kept;
    // Past the reach: no map holds them.
    cull(&mut lists, &sided_frame(&walked(0.0), settings, &fits, 0b1111));
    assert_eq!((lists.cells[&[0, 0]].chunks[0].cast, kept(&lists).maps), (None, 0));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0);
    // Entering without the masks, cascade 2 drawn: as before them, a start leaves every kept map fresh, so the maps
    // whose fits hold the vines lack them until drawn again for another reason.
    let off = FieldSettings { cast_masks: false, ..settings };
    cull(&mut lists, &sided_frame(&walked(-10.0), off, &fits, 0b0100));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(1), "at their coarsest");
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0, "off: a start restales nothing");
    // Past the reach again, every cascade drawn: no map holds them.
    cull(&mut lists, &sided_frame(&walked(0.0), off, &fits, 0b1111));
    assert_eq!(std::mem::take(&mut lists.cast_changed), u8::MAX, "off: a stop restales every map");
    assert_eq!((lists.cells[&[0, 0]].chunks[0].cast, kept(&lists).maps), (None, 0));
    // Entering: within the reach, cascade 2 drawn. Cascades 0 and 1 hold them in their fits, so their maps lack a
    // caster; cascade 3's doesn't.
    cull(&mut lists, &sided_frame(&walked(-10.0), settings, &fits, 0b0100));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(1), "at their coarsest");
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0b0011, "entering: stale where the fit holds them");
    cull(&mut lists, &sided_frame(&walked(-10.0), settings, &fits, 0b0011));
    assert_eq!(kept(&lists), KeptChunk { maps: 0b0011, levels: [1, 1, 0, 0] });
    // Leaving: past the reach again, cascade 0 drawn: cascade 1's map holds them.
    cull(&mut lists, &sided_frame(&walked(0.0), settings, &fits, 0b0001));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0b0010, "leaving: stale where the map holds them");
    assert_eq!(kept(&lists).maps, 0b0010, "cascade 0 drawn without them");
    // Back in reach, all drawn; then a frame that doesn't draw the field, cascade 3 drawn.
    cull(&mut lists, &sided_frame(&walked(-10.0), settings, &fits, 0b1111));
    std::mem::take(&mut lists.cast_changed);
    lists.forget_levels((0b1000, 0), true);
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0b0011, "the maps holding them");
    lists.forget_levels((0b0001, 0), true);
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0, "no chunk casts any more");
    assert_eq!(kept(&lists).maps, 0b0010, "cascade 0 drawn without them");
}

#[test]
fn a_cell_is_refused_for_a_kind_it_lacks_or_a_box_inside_out() {
    let mut lists = lists(&[true], vec![kind(1)]);
    let plants = chunk_plants(0.0, 0.0, 2);
    let wrong = FieldChunk { kind: 1, ..chunk(0, &plants) };
    assert_eq!(lists.place([0, 0], &[wrong]), Err(FieldError::NoKind { chunk: 0, kind: 1, kinds: 1 }));
    let inside_out = FieldChunk { roots_min: Vec3::ONE, roots_max: Vec3::ZERO, ..chunk(0, &plants) };
    assert_eq!(lists.place([0, 0], &[inside_out]), Err(FieldError::BadBox { chunk: 0 }));
    assert!(lists.cells.is_empty());
    // Placing cells lays them out one after another; taking one out leaves the other's plants where they lie.
    lists.place([0, 0], &[chunk(0, &plants)]).unwrap();
    lists.place([5, 5], &[chunk(0, &chunk_plants(9.0, 0.0, 3))]).unwrap();
    lists.settle();
    assert_eq!((lists.plants.image().len(), lists.cells[&[5, 5]].chunks[0].first), (5, 2));
    assert!(lists.remove([0, 0]).is_some() && lists.remove([0, 0]).is_none());
    lists.settle();
    assert_eq!((lists.plants.image().len(), lists.plants.hole_bytes()), (5, 2 * 16), "a hole of two plants");
    assert_eq!(lists.cells[&[5, 5]].chunks[0].first, 2);
}

#[test]
fn a_frame_lays_the_plants_out_once_and_only_casting_plants_stale_the_cascades() {
    // Trees cast, grass doesn't.
    let mut lists = lists(&[true, false], vec![kind(1), kind(1)]);
    let (trees, grass, more_grass) =
        (chunk_plants(-0.5, -35.0, 2), chunk_plants(0.5, -35.0, 3), chunk_plants(0.5, -30.0, 4));
    let cells: Vec<[i32; 2]> = (0..64).map(|index| [index % 8, index / 8]).collect();
    for &cell in &cells {
        assert!(lists.place(cell, &[chunk(0, &trees)]).unwrap(), "new trees stale the cascades");
    }
    assert_eq!(lists.repacks, 0, "nothing laid out before the frame");
    let camera = camera();
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    assert_eq!((lists.repacks, lists.stats.plants), (1, 128), "64 cells, laid out once");
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    assert_eq!(lists.repacks, 1, "nothing changed: not laid out again");

    // The grass arriving re-sends each cell with its trees: the cascades keep their maps.
    for &cell in &cells {
        assert!(!lists.place(cell, &[chunk(0, &trees), chunk(1, &grass)]).unwrap());
        assert!(!lists.place(cell, &[chunk(0, &trees), chunk(1, &more_grass)]).unwrap());
    }
    assert!(lists.place([9, 9], &[chunk(1, &grass)]).is_ok_and(|cast| !cast), "a cell of grass alone");
    assert_eq!(lists.remove([9, 9]), Some(false));
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    assert_eq!((lists.repacks, lists.stats.plants), (2, 64 * 6), "the grass found no room: laid out once");
    // Trees moved, or taken out with their cell, do.
    assert!(lists.place([0, 0], &[chunk(0, &chunk_plants(-0.5, -34.0, 2))]).unwrap());
    assert!(lists.place([0, 0], &[]).unwrap());
    assert!(!lists.place([0, 0], &[]).unwrap());
    assert_eq!(lists.remove([1, 0]), Some(true));
    assert_eq!(lists.remove([1, 0]), None);
}

/// M6 S1g: the shadow plan draws the fresh cascades again while grass's trail moves a casting plant, as in the wind
/// (`FieldCasters::trailed`): the field names a chunk of a kind that casts, with plants that may, whose roots' box
/// meets where the trail moves one, this frame or as the last frame that ran left it (`GrassTrail::stirred`); never
/// one of a kind that casts nothing, nor a cell's far trees, which cast nothing.
#[test]
fn a_casting_chunk_rooted_where_the_trail_moves_a_plant_draws_the_fresh_cascades_again() {
    // Trees cast, grass doesn't: a row of trees from (-0.5, -35) to (0.5, -35), grass from (3, -35) to (5, -35).
    let mut lists = lists(&[true, false], vec![kind(1), kind(1)]);
    let (trees, grass, far_trees) =
        (chunk_plants(-0.5, -35.0, 2), chunk_plants(3.0, -35.0, 3), chunk_plants(10.0, -35.0, 2));
    let far = FieldChunk { far: true, ..chunk(0, &far_trees) };
    lists.place([0, 0], &[chunk(0, &trees), chunk(1, &grass), far]).expect("a cell");
    let at = |x: f32, z: f32| TrailArea::of(&[[x - 0.5, z - 0.5, x + 0.5, z + 0.5]]);
    assert!(!lists.casts_within(&TrailArea::NONE), "no trail");
    assert!(lists.casts_within(&at(0.0, -35.0)), "on the trees");
    assert!(lists.casts_within(&at(0.9, -35.4)), "within half a metre of a tree's root");
    assert!(!lists.casts_within(&at(1.6, -35.0)), "past them");
    assert!(!lists.casts_within(&at(4.0, -35.0)), "on the grass, which casts nothing");
    assert!(!lists.casts_within(&at(10.5, -35.0)), "on the far trees, which cast nothing");
    assert!(!lists.casts_within(&at(0.0, -30.0)), "beside them");
    // Either of two areas (this frame's and the last frame that ran's, joined).
    assert!(lists.casts_within(&TrailArea::of(&[[20.0, 20.0, 21.0, 21.0], [-1.0, -36.0, -0.4, -34.0]])));
    // Taken out, nothing casts there.
    lists.place([0, 0], &[chunk(1, &grass)]).expect("the grass alone");
    assert!(!lists.casts_within(&at(0.0, -35.0)));
}

/// A spot 5 m over the origin pointing straight down, its tile's view 60° across and 10 m deep.
fn spot_fit() -> SpotFit {
    SpotFit {
        position: Vec3::new(0.0, 5.0, 0.0),
        direction: Vec3::NEG_Y,
        tangent: 30f32.to_radians().tan(),
        far: 10.0,
        resolution: 512,
    }
}

#[test]
fn a_spot_tile_knows_its_field_casters_by_their_cells_placings_levels_and_textures() {
    // M6 G2d: the signature the shadow plan folds into the tile's, of the casting chunks its view holds.
    let mut lists = lists(&[true, false], vec![kind(2), kind(1)]);
    lists.cast_reach = vec![Some((1.0, false)), None];
    let (under, aside) = (chunk_plants(-1.0, 0.0, 2), chunk_plants(40.0, 0.0, 2));
    lists.place([0, 0], &[chunk(0, &under), chunk(1, &under)]).unwrap();
    lists.place([5, 0], &[chunk(0, &aside)]).unwrap();
    let fit = spot_fit();
    let (first, windy) = lists.spot_casters(&fit);
    assert!(first != 0 && !windy);
    assert_eq!(lists.spot_casters(&fit).0, first, "nothing changed");
    // The same casting chunk keeps its identity, until the tree itself changes.
    lists.place([0, 0], &[chunk(0, &under), chunk(1, &under)]).unwrap();
    assert_eq!(lists.spot_casters(&fit).0, first);
    lists.place([0, 0], &[chunk(0, &chunk_plants(-1.0, 0.0, 3)), chunk(1, &under)]).unwrap();
    let placed = lists.spot_casters(&fit).0;
    assert_ne!(placed, first);
    // A chunk casting at another level, and a texture its kind reads turning, each change it.
    lists.cells.get_mut(&[0, 0]).unwrap().chunks[0].cast = Some(1);
    let level = lists.spot_casters(&fit).0;
    assert_ne!(level, placed);
    lists.texture_turns += 1;
    assert_ne!(lists.spot_casters(&fit).0, level);
    // A casting kind in the wind draws the tile every frame.
    lists.cast_reach[0] = Some((1.0, true));
    assert!(lists.spot_casters(&fit).1);
    // The cell under the lamp gone: the one aside is outside the tile's view, and the kind that casts
    // nothing is never signed.
    lists.remove([0, 0]);
    assert_eq!(lists.spot_casters(&fit), (0, false));
    lists.place([0, 0], &[chunk(1, &under)]).unwrap();
    assert_eq!(lists.spot_casters(&fit), (0, false));
}

#[test]
fn a_spot_tile_lists_the_casting_chunks_its_view_holds() {
    let mut lists = lists(&[true, false], vec![kind(2), kind(1)]);
    let (under, aside) = (chunk_plants(-1.0, 0.0, 2), chunk_plants(40.0, 0.0, 2));
    lists.place([0, 0], &[chunk(0, &under), chunk(1, &under)]).unwrap();
    lists.place([5, 0], &[chunk(0, &aside)]).unwrap();
    let camera = camera();
    let mut spots = [None; MAX_SPOT_SHADOWS];
    spots[1] = Some(spot_fit());
    cull(&mut lists, &CullFrame { spots, ..frame(&camera, FieldSettings::default()) });
    assert_eq!(lists.stats.spot_chunks, 1, "the casting chunk under the lamp: {:?}", lists.stats);
    assert!(lists.spots[0].is_empty() && lists.spots[1].len() == 1, "{:?}", lists.spots);
    let draw = &lists.draws[lists.spots[1].start];
    assert_eq!((draw.plants, draw.level), (2, 0), "at the level it casts at in the cascades");
}

#[test]
fn each_chunk_drawn_takes_its_lights_and_runs_part_where_their_lists_differ() {
    // M6 G2d, the per-object path: a lamp by the first of three chunks in a cell, the other two out of its
    // reach and next to each other in the plant buffer.
    let mut lists = lists(&[true], vec![kind(1)]);
    let rows = [chunk_plants(-1.0, -10.0, 2), chunk_plants(-1.0, -20.0, 2), chunk_plants(-1.0, -22.0, 2)];
    lists.place([0, 0], &[chunk(0, &rows[0]), chunk(0, &rows[1]), chunk(0, &rows[2])]).unwrap();
    let lamp = crate::LocalLight {
        position: Vec3::new(0.0, 1.0, -10.0),
        color: Vec3::ONE,
        intensity: 1.0,
        range: 3.0,
        kind: crate::LightKind::Point,
    };
    let lamps = [crate::lights::GpuLight::new(&lamp).expect("a light")];
    let lit = |changed: bool, room: u32| RoomLights { lights: &lamps, changed, base: 100, room };
    let camera = camera();
    let runs =
        |lists: &FieldLists| -> Vec<[u32; 2]> { lists.runs.iter().map(|run| [run[1], run[2]]).collect() };

    cull(&mut lists, &CullFrame { lights: Some(lit(true, 8)), ..frame(&camera, FieldSettings::default()) });
    assert_eq!((lists.stats.lights_chosen, lists.stats.light_lists), (3, 2), "{:?}", lists.stats);
    let listed: Vec<Vec<u32>> = lists.light_lists.iter().map(ObjectLightList::lights).collect();
    assert_eq!(listed, [vec![], vec![0]], "the empty list first, then the lamp's");
    assert_eq!(runs(&lists), [[0, 101], [2, 100]], "the lamp's chunk alone, the other two merged");
    // Each chunk's list is the one an instance over its plants' bounds would take.
    let reach = lists.resolved[0].reach;
    for chunk in &lists.cells[&[0, 0]].chunks {
        let sphere = box_sphere(chunk.roots.0 - reach, chunk.roots.1 + reach);
        assert_eq!(chunk.lights, choose_lights(&lamps, &sphere));
    }

    // The same lights: nothing chosen again, the same lists.
    cull(&mut lists, &CullFrame { lights: Some(lit(false, 8)), ..frame(&camera, FieldSettings::default()) });
    assert_eq!((lists.stats.lights_chosen, lists.stats.light_lists), (0, 2));
    assert_eq!(runs(&lists), [[0, 101], [2, 100]]);

    // A gust brings only the middle chunk into the lamp's range, then moves away. The lamp stays put.
    for (z, reaches_lamp) in [(-20.0, true), (-40.0, false)] {
        lists.follow_air_by(|_| [1.0, 1.5], &push_at(Vec3::new(0.0, 0.0, z), 0.5, None));
        cull(
            &mut lists,
            &CullFrame { lights: Some(lit(false, 8)), ..frame(&camera, FieldSettings::default()) },
        );
        assert_eq!(lists.stats.lights_chosen, 1);
        assert_eq!(!lists.cells[&[0, 0]].chunks[1].lights.is_empty(), reaches_lamp);
    }

    // No room past the empty list: the lamp's chunk is lit by none, counted, and the three merge.
    cull(&mut lists, &CullFrame { lights: Some(lit(false, 1)), ..frame(&camera, FieldSettings::default()) });
    assert_eq!((lists.stats.light_lists, lists.stats.light_lists_over_room), (1, 1));
    assert_eq!(runs(&lists), [[0, 100]]);

    // The clustered path: every run 0, as before.
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    assert_eq!((lists.stats.lights_chosen, lists.stats.light_lists), (0, 0));
    assert_eq!(runs(&lists), [[0, 0]]);
}

#[test]
fn a_chunk_takes_the_four_lights_most_influential_on_it() {
    // M6 G2d: six lamps at one chunk, of six brightnesses out of order: it takes the four brightest, as an
    // instance over its plants would.
    let mut lists = lists(&[true], vec![kind(1)]);
    let row = chunk_plants(-1.0, -10.0, 2);
    lists.place([0, 0], &[chunk(0, &row)]).unwrap();
    let lamps: Vec<_> = [3.0, 6.0, 1.0, 5.0, 2.0, 4.0]
        .into_iter()
        .map(|intensity| {
            let lamp = crate::LocalLight {
                position: Vec3::new(0.0, 1.0, -10.0),
                color: Vec3::ONE,
                intensity,
                range: 8.0,
                kind: crate::LightKind::Point,
            };
            crate::lights::GpuLight::new(&lamp).expect("a light")
        })
        .collect();
    let camera = camera();
    let lit = RoomLights { lights: &lamps, changed: true, base: 0, room: 4 };
    cull(&mut lists, &CullFrame { lights: Some(lit), ..frame(&camera, FieldSettings::default()) });
    let mut taken = lists.cells[&[0, 0]].chunks[0].lights.lights();
    taken.sort_unstable();
    assert_eq!(taken, [0, 1, 3, 5], "the four brightest of six (3, 6, 5 and 4)");
}

/// A tree of `levels` levels with an impostor (M6 W16): its cards cut out, framed by a 6 m sphere.
fn tree(levels: usize) -> KindDraws {
    let cards = KindSubmesh {
        indices: (0, 300),
        material: MaterialHandle::from_raw(2),
        slot: 9,
        mesh_slot: 0,
        coverage: Coverage::AlphaTest,
        density: 1.0,
    };
    let frame = Sphere { center: Vec3::new(0.0, 4.0, 0.0), radius: 6.0 };
    KindDraws { impostor: Some((cards, frame)), ..kind(levels) }
}

#[test]
fn past_the_last_level_a_tree_draws_impostors_with_the_levels_hysteresis() {
    let mut lists = lists(&[true], vec![tree(4)]);
    // Switches pop, so each frame draws one side (the crossfade to the impostor has its own test).
    let settings = FieldSettings { crossfade: false, ..FieldSettings::default() };
    let last = settings.level_distances[2] as f32;
    // One tree straight ahead, its box a metre round its root: the camera stands `d` from its near side.
    let plants = chunk_plants(0.0, 0.0, 1);
    lists.place([0, 0], &[chunk(0, &plants)]).unwrap();
    let at = |d: f32| {
        let z = d + 1.0;
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    let main = |lists: &FieldLists| lists.draws[lists.main.clone()].to_vec();

    // Past the last switch: one impostor draw of its plant, in its cards' material, framed by its sphere, its
    // block carrying the frame's sink grid (M6 W16d).
    cull(&mut lists, &CullFrame { sink_grid: 0.05, ..frame(&at(last + 10.0), settings) });
    let draws = main(&lists);
    assert_eq!(draws.len(), 1);
    assert_eq!((draws[0].impostor, draws[0].plants, draws[0].indices.clone()), (Some(0), 1, 0..6));
    assert_eq!(draws[0].material, MaterialHandle::from_raw(2));
    let block = lists.blocks[draws[0].block as usize];
    assert_eq!((block.position_offset, block.position_scale[0], block.material), ([0.0, 4.0, 0.0], 6.0, 9));
    assert_eq!(block.position_scale[2], 0.05);
    assert_eq!(
        (lists.stats.impostors, lists.stats.impostor_draws, lists.stats.plants_by_level),
        (1, 1, [0; 4])
    );
    // It casts its mesh's coarsest level: an impostor casts nothing of its own.
    let cast = lists.cells[&[0, 0]].chunks[0].cast;
    assert_eq!(cast, Some(3));

    // Nearer than the switch but within its return share: still an impostor.
    cull(&mut lists, &frame(&at(last * LEVEL_RETURN + 2.0), settings));
    assert_eq!(main(&lists)[0].impostor, Some(0), "held within the band");
    // Past the band: the mesh's level 2.
    cull(&mut lists, &frame(&at(last * LEVEL_RETURN - 2.0), settings));
    let draws = main(&lists);
    assert_eq!((draws[0].impostor, draws[0].level), (None, 2));
    // With a sink grid, its block carries it and its run all of its sink past the ramp's end (M6 W16d), and none at
    // the switch to it; without one, neither.
    let [from, to] = [settings.level_distances[1] as f32, last * LEVEL_RETURN];
    for (d, share) in [(to + 1.0, 1.0), ((from + to) / 2.0 + 1.0, 0.5 + 1.0 / (to - from)), (from - 2.0, 0.0)]
    {
        cull(&mut lists, &CullFrame { sink_grid: 0.05, cut: true, ..frame(&at(d), settings) });
        let draws = main(&lists);
        assert_eq!(
            (draws[0].impostor, lists.blocks[draws[0].block as usize].sink_grid),
            (None, 0.05),
            "{d} m"
        );
        let run = lists.runs[lists.blocks[draws[0].block as usize].first_run as usize];
        assert!(
            (f32::from_bits(run[3]) - share).abs() < 1e-4,
            "{d} m: {} for {share}",
            f32::from_bits(run[3])
        );
    }
    cull(&mut lists, &CullFrame { cut: true, ..frame(&at(to + 1.0), settings) });
    let block = lists.blocks[main(&lists)[0].block as usize];
    assert_eq!((block.sink_grid, lists.runs[block.first_run as usize][3]), (0.0, 0));
    // Out again past the switch: an impostor at once; and a cut inside the band chooses afresh, level 2.
    cull(&mut lists, &frame(&at(last + 1.0), settings));
    assert_eq!(main(&lists)[0].impostor, Some(0));
    cull(&mut lists, &CullFrame { cut: true, ..frame(&at(last - 2.0), settings) });
    let draws = main(&lists);
    assert_eq!((draws[0].impostor, draws[0].level), (None, 2));

    // With impostors off (the probe's other arm), the coarsest level draws past the last switch.
    let off = FieldSettings { impostors: false, ..settings };
    cull(&mut lists, &CullFrame { cut: true, ..frame(&at(last + 10.0), off) });
    let draws = main(&lists);
    assert_eq!((draws[0].impostor, draws[0].level, lists.stats.impostors), (None, 3, 0));
    // It sinks none (M6 W16d): no card draws for its meshes to meet, however the frame's sink grid reads.
    cull(&mut lists, &CullFrame { sink_grid: 0.05, cut: true, ..frame(&at(last + 10.0), off) });
    let block = lists.blocks[main(&lists)[0].block as usize];
    assert_eq!((block.sink_grid, lists.runs[block.first_run as usize][3]), (0.0, 0), "impostors off");
}

#[test]
fn a_tree_of_fewer_levels_draws_its_coarsest_until_the_last_switch_then_impostors() {
    let mut lists = lists(&[true], vec![tree(2)]);
    let settings = FieldSettings::default();
    let [_, second, last] = settings.level_distances.map(|distance| distance as f32);
    let plants = chunk_plants(0.0, 0.0, 3);
    lists.place([0, 0], &[chunk(0, &plants)]).unwrap();
    let at = |d: f32| {
        let z = d + 1.0;
        CameraData::look_at(Vec3::new(1.0, 0.0, z), Vec3::new(1.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    // Past the second switch, below the last: its level 1, the mesh's coarsest.
    cull(&mut lists, &CullFrame { cut: true, ..frame(&at(second + 5.0), settings) });
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!((draws[0].impostor, draws[0].level, draws[0].plants), (None, 1, 3));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(1));
    // Past the last: impostors, casting its coarsest level still.
    cull(&mut lists, &CullFrame { cut: true, ..frame(&at(last + 5.0), settings) });
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!((draws[0].impostor, draws[0].plants), (Some(0), 3));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(1));
    // A tree whose impostor isn't drawable here (no pipeline, no atlas) keeps its coarsest level.
    lists.resolved[0].impostor = None;
    cull(&mut lists, &CullFrame { cut: true, ..frame(&at(last + 5.0), settings) });
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!((draws[0].impostor, draws[0].level), (None, 1));
}

/// With the tier's cap impostors off (M6 G2f's `off` arm, as before it), the cap leaves out impostors first.
#[test]
fn without_cap_impostors_the_cap_leaves_impostors_out_first() {
    let mut lists = lists(&[true, true], vec![tree(4), kind(4)]);
    let settings = FieldSettings { max_draws: 1, cap_impostors: false, ..FieldSettings::default() };
    let last = settings.level_distances[2] as f32;
    let far = chunk_plants(0.0, -(last + 20.0), 1);
    let farther = chunk_plants(0.0, -(last + 40.0), 1);
    lists.place([0, 0], &[chunk(0, &far), chunk(1, &farther)]).unwrap();
    cull(&mut lists, &frame(&camera(), settings));
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!(draws.len(), 1);
    assert_eq!(
        (draws[0].impostor, draws[0].level),
        (None, 3),
        "the other kind's coarsest level, though farther"
    );
    assert_eq!(lists.stats.draws_over_cap, 1);

    // With them on (every tier's), the impostor draw is kept and the kind without one is left out.
    cull(&mut lists, &frame(&camera(), FieldSettings { cap_impostors: true, ..settings }));
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!(draws.iter().map(|draw| draw.impostor).collect::<Vec<_>>(), [Some(0)]);
    assert_eq!((lists.stats.draws_over_cap, lists.stats.cap_impostors), (1, 0));
}

/// The far forest on Mobile-Low (M6 G2f): near cover fills the cap, and past it a tree kind with an impostor stands
/// at its level 2 and past its last switch, beside a young tree's kind without one. The cap keeps the near cover
/// and one impostor draw holding both of the tree kind's chunks, nearest plant first as the cells order them, and
/// leaves out the young tree's level alone; without cap impostors, the far tree's impostors went and its level 2
/// drew.
#[test]
fn a_far_forest_under_a_full_cap_keeps_its_horizon() {
    let mut lists =
        lists(&[false, false, false, true, true], vec![kind(1), kind(1), kind(1), tree(4), kind(4)]);
    let settings = FieldSettings { max_draws: 4, crossfade: false, ..FieldSettings::default() };
    let [_, second, last] = settings.level_distances.map(|distance| distance as f32);
    let cover = [chunk_plants(-0.5, -10.0, 2), chunk_plants(-0.5, -12.0, 2), chunk_plants(-0.5, -14.0, 2)];
    let (middle, horizon) = (chunk_plants(-1.0, -(second + 10.0), 3), chunk_plants(-1.0, -(last + 40.0), 5));
    let young = chunk_plants(1.0, -(second + 30.0), 4);
    let chunks = [
        chunk(0, &cover[0]),
        chunk(1, &cover[1]),
        chunk(2, &cover[2]),
        chunk(3, &middle),
        chunk(3, &horizon),
        chunk(4, &young),
    ];
    lists.place([0, 0], &chunks).unwrap();
    let main = |lists: &FieldLists| -> Vec<(Option<u32>, u8, u32)> {
        (lists.draws[lists.main.clone()].iter())
            .map(|draw| (draw.impostor, draw.level, draw.plants))
            .collect()
    };

    cull(&mut lists, &frame(&camera(), settings));
    assert_eq!(main(&lists), [(None, 0, 2), (None, 0, 2), (None, 0, 2), (Some(3), 3, 8)]);
    let stats = lists.stats;
    assert_eq!((stats.draws, stats.draws_over_cap), (4, 1), "the young tree's level 2 alone left out");
    assert_eq!((stats.impostors, stats.impostor_draws, stats.cap_impostors), (8, 1, 3));
    // The impostor draw's plants are the middle chunk's and then the horizon's, in the cells' order.
    let draw = &lists.draws[lists.main.end - 1];
    let block = lists.blocks[draw.block as usize];
    let cell = &lists.cells[&[0, 0]];
    let firsts = [cell.chunks[3].first, cell.chunks[4].first];
    let plants: Vec<u32> = (0..draw.plants).map(|index| plant_of(&lists.runs, &block, index)).collect();
    let expected: Vec<u32> = (firsts[0]..firsts[0] + 3).chain(firsts[1]..firsts[1] + 5).collect();
    assert_eq!(plants, expected);
    // The joining chunk keeps its level for its hysteresis and casts it: only its main-view draw joined.
    assert_eq!((cell.chunks[3].held, cell.chunks[3].cast), (Some(2), Some(2)));

    // A cap with room for every draw: the cut's memory was made under the old cap, so it's forgotten (it had outlived a
    // cap's change), the tree's level 2 draws as its mesh again, and nothing joins. (On a still frame under the same
    // cap it would stay joined until it had room twice: `the_cut_holds_a_tree_past_it_while_it_still_competes`.)
    cull(&mut lists, &frame(&camera(), FieldSettings { max_draws: 6, ..settings }));
    assert_eq!(main(&lists)[3..], [(None, 2, 3), (None, 2, 4), (Some(3), 3, 5)]);
    assert_eq!((lists.stats.draws_over_cap, lists.stats.cap_impostors), (0, 0));

    // Off (the probe's other arm), as before: the levels take the cap and the horizon's impostors are left out.
    cull(&mut lists, &frame(&camera(), FieldSettings { cap_impostors: false, ..settings }));
    assert_eq!(main(&lists), [(None, 0, 2), (None, 0, 2), (None, 0, 2), (None, 2, 3)]);
    assert_eq!((lists.stats.impostors, lists.stats.draws_over_cap), (0, 2));
}

/// A camera cut forgets the cap's cut (M6 G2f, a fix after its review): the groups it joined belong to the view before,
/// so a teleport, a cutscene's cut or a tier change into a view that fits exactly draws its trees as their meshes
/// rather than holding an unrelated view's joined groups as impostors for as long as it stays that full.
#[test]
fn a_camera_cut_forgets_the_cuts_memory() {
    let mut lists =
        lists(&[false, false, false, true, true], vec![kind(1), kind(1), kind(1), tree(4), kind(4)]);
    let settings = FieldSettings { max_draws: 4, crossfade: false, ..FieldSettings::default() };
    let [_, second, last] = settings.level_distances.map(|distance| distance as f32);
    let cover = [chunk_plants(-0.5, -10.0, 2), chunk_plants(-0.5, -12.0, 2), chunk_plants(-0.5, -14.0, 2)];
    let (middle, horizon) = (chunk_plants(-1.0, -(second + 10.0), 3), chunk_plants(-1.0, -(last + 40.0), 5));
    let young = chunk_plants(1.0, -(second + 30.0), 4);
    let chunks = [
        chunk(0, &cover[0]),
        chunk(1, &cover[1]),
        chunk(2, &cover[2]),
        chunk(3, &middle),
        chunk(3, &horizon),
        chunk(4, &young),
    ];
    lists.place([0, 0], &chunks).unwrap();
    let tree_mesh = |lists: &FieldLists| {
        lists.draws[lists.main.clone()]
            .iter()
            .any(|draw| draw.impostor.is_none() && draw.level == 2 && draw.plants == 3)
    };
    // Over a cap of 4 the tree's level 2 joins its impostors.
    cull(&mut lists, &frame(&camera(), settings));
    assert_eq!(lists.stats.cap_impostors, 3);
    // A cut to a cap of 6, which the view fits exactly: the tree draws its mesh, and still does frames later.
    let fits = FieldSettings { max_draws: 6, ..settings };
    cull(&mut lists, &CullFrame { cut: true, ..frame(&camera(), fits) });
    assert!(tree_mesh(&lists), "{:?}", lists.stats);
    assert_eq!((lists.stats.cap_impostors, lists.stats.draws_over_cap), (0, 0));
    for _ in 0..10 {
        cull(&mut lists, &frame(&camera(), fits));
    }
    assert!(tree_mesh(&lists) && lists.stats.cap_impostors == 0, "{:?}", lists.stats);
}

/// The cut (M6 G2f) is the latest where the groups before it and the impostor draws fit: a tree kind joining its
/// impostors past it takes a draw of the cap, and a group past it without an impostor takes what room is left.
#[test]
fn the_cap_cuts_where_the_levels_before_it_and_the_impostors_fit() {
    // A tree whose every level is its wood and its cards, two draws.
    let tree = || {
        let mut tree = tree(4);
        tree.levels.iter_mut().for_each(|level| level.push(level[0]));
        tree
    };
    // Cover at 10 m (a draw), trees of two kinds at 20 and 30 m (level 0), a third at 100 m (level 2), and a
    // young tree's kind without an impostor at 110 m (level 2, a draw).
    let mut lists = lists(&[false, true, true, true, true], vec![kind(1), tree(), tree(), tree(), kind(4)]);
    let settings = FieldSettings { max_draws: 5, crossfade: false, ..FieldSettings::default() };
    let at = |z: f32| chunk_plants(-0.5, z, 1);
    let plants = [at(-10.0), at(-20.0), at(-30.0), at(-100.0), at(-110.0)];
    let chunks: Vec<FieldChunk<'_>> =
        plants.iter().enumerate().map(|(kind, plants)| chunk(kind as u32, plants)).collect();
    lists.place([0, 0], &chunks).unwrap();
    // Eight draws for five: cutting after the first tree keeps three draws whole and two kinds' impostors (cutting
    // after the second would be five draws and one kind's impostors); the young tree has no room left.
    cull(&mut lists, &frame(&camera(), settings));
    let main: Vec<(Option<u32>, u8)> =
        lists.draws[lists.main.clone()].iter().map(|draw| (draw.impostor, draw.level)).collect();
    assert_eq!(main, [(None, 0), (None, 0), (None, 0), (Some(2), 3), (Some(3), 3)]);
    let stats = lists.stats;
    assert_eq!((stats.draws_over_cap, stats.impostors, stats.cap_impostors), (1, 2, 2));
    assert_eq!(stats.plants_by_level, [2, 0, 0, 0], "one cover plant and one two-draw tree");
}

/// A frame over the cap with a kind that draws impostors and a crossfade (the desktops, M6 G2f) ends its fades and
/// lists again, so a fading level never joins its impostors.
#[test]
fn a_crossfade_over_the_cap_with_impostors_ends_first() {
    let mut lists = lists(&[false, true], vec![kind(1), tree(4)]);
    let settings = FieldSettings { max_draws: 2, ..FieldSettings::default() };
    let first = settings.level_distances[0] as f32;
    let (cover, trees) = (chunk_plants(-0.5, -5.0, 1), chunk_plants(0.0, -(first - 2.0), 1));
    lists.place([0, 0], &[chunk(0, &cover), chunk(1, &trees)]).unwrap();
    let at = |z: f32| {
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    cull(&mut lists, &CullFrame { time: 10.0, ..frame(&at(0.0), settings) });
    assert_eq!(lists.stats.draws, 2, "the cover and the tree's level 0");
    // 4 m back the tree crosses its first switch: its two levels fading would make three draws.
    cull(&mut lists, &CullFrame { time: 10.1, ..frame(&at(4.0), settings) });
    let stats = lists.stats;
    assert_eq!((stats.chunks_fading, stats.fades_over_cap, stats.draws_over_cap), (0, 1, 0));
    let levels: Vec<(Option<u32>, u8)> =
        lists.draws[lists.main.clone()].iter().map(|draw| (draw.impostor, draw.level)).collect();
    assert_eq!(levels, [(None, 0), (None, 1)], "the new level steady, within the cap");
}

/// What a walk through a dense forest over its cap saw (M6 G2f): the times a tree chunk switched between its
/// level's mesh and its kind's impostors with its level unchanged (the cut moving), the most one chunk did, the
/// level switches, the most draws a frame made and the frames the cap joined trees to their impostors.
#[derive(Debug)]
struct CutWalk {
    flips: u32,
    worst: u32,
    switches: u32,
    most_draws: u32,
    joining: u32,
}

/// Walks 160 m through a field of six tree kinds with impostors (two submeshes a level), five young kinds
/// without (one) and four cover kinds (one, no shadow), `slots` tries at a kind a 32 m cell, on Mobile-Low's
/// distances and cap, in steps of `step` metres, the view swaying by up to `sway` radians.
fn cut_walk(step: f32, sway: f32, slots: u32) -> CutWalk {
    use std::collections::HashMap;
    let mature = || {
        let mut tree = tree(4);
        tree.levels.iter_mut().for_each(|level| level.push(level[0]));
        tree
    };
    let (mut resolved, mut casts) = (Vec::new(), Vec::new());
    for index in 0..15 {
        resolved.push(match index {
            0..6 => mature(),
            6..11 => kind(4),
            _ => kind(2),
        });
        casts.push(index < 11);
    }
    let mut lists = lists(&casts, resolved);
    let settings = FieldSettings {
        level_distances: [25, 55, 100],
        max_draws: 40,
        crossfade: false,
        ..FieldSettings::default()
    };
    let mix = |a: i32, b: i32, c: u32| {
        let mut h = (a as u32).wrapping_mul(0x9E37_79B1)
            ^ (b as u32).wrapping_mul(0x85EB_CA77)
            ^ c.wrapping_mul(0xC2B2_AE3D);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^ (h >> 12)
    };
    let mut cells = Vec::new();
    for x in -8..8 {
        for z in -14..3 {
            let mut chunks: Vec<(u32, Vec<FieldInstance>)> = Vec::new();
            for slot in 0..slots {
                let kind = mix(x, z, slot) % 15;
                if chunks.iter().all(|(other, _)| *other != kind) {
                    let at = |salt: u32| (mix(x, z, slot + salt) % 24) as f32;
                    chunks.push((kind, chunk_plants(x as f32 * 32.0 + at(10), z as f32 * 32.0 + at(20), 3)));
                }
            }
            cells.push(([x, z], chunks));
        }
    }
    for (cell, chunks) in &cells {
        let chunks: Vec<FieldChunk<'_>> = chunks.iter().map(|(kind, plants)| chunk(*kind, plants)).collect();
        lists.place(*cell, &chunks).unwrap();
    }
    let mut walk = CutWalk { flips: 0, worst: 0, switches: 0, most_draws: 0, joining: 0 };
    let (mut before, mut flips) = (HashMap::new(), HashMap::<_, u32>::new());
    for step_at in 0..(160.0 / step) as u32 {
        let yaw = (step_at as f32 * 0.05).sin() * sway;
        let eye = Vec3::new(0.0, 2.0, -(step_at as f32) * step);
        let camera = CameraData::look_at(
            eye,
            eye + Vec3::new(yaw.sin(), 0.0, -yaw.cos()),
            Vec3::Y,
            1.0,
            16.0 / 9.0,
            0.1,
        );
        cull(&mut lists, &CullFrame { time: f64::from(step_at) / 30.0, ..frame(&camera, settings) });
        walk.most_draws = walk.most_draws.max(lists.stats.draws);
        walk.joining += u32::from(lists.stats.cap_impostors > 0);
        let level_of =
            |first: u32| lists.listed.iter().find(|listed| listed.first == first).map(|listed| listed.level);
        let mut now = HashMap::new();
        for (cell, state) in &lists.cells {
            for (index, chunk) in state.chunks.iter().enumerate().filter(|(_, chunk)| chunk.kind < 6) {
                let Some(level) = level_of(chunk.first) else { continue };
                let joined = level == IMPOSTOR_LEVEL && chunk.held != Some((LEVELS - 1) as u8);
                now.insert((*cell, index), (chunk.held, joined));
            }
        }
        for (key, &(held, joined)) in &now {
            match before.get(key) {
                Some(&(was, _)) if was != held => walk.switches += 1,
                Some(&(_, was)) if was != joined => {
                    walk.flips += 1;
                    *flips.entry(*key).or_default() += 1;
                }
                _ => {}
            }
        }
        before = now;
    }
    walk.worst = flips.values().copied().max().unwrap_or(0);
    walk
}

/// The cut doesn't flicker (M6 G2f): a group the cap joined to its impostors the frame before ranks after every
/// other level group and comes back only with room for it twice, so on a slow, swaying walk through a dense
/// forest a chunk moves between its mesh and its impostors at most twice and half as often as chunks switch
/// levels, never past the cap (without it, 370 against 78 switches and one chunk 18 times on the denser walk).
#[test]
fn the_cut_holds_a_tree_past_it_while_it_still_competes() {
    for (step, sway, slots) in [(0.1, 0.15, 9), (0.1, 0.3, 12)] {
        let walk = cut_walk(step, sway, slots);
        assert!(
            walk.joining > 100 && walk.switches > 50,
            "the walk is over its cap with trees joining: {walk:?}"
        );
        assert!(walk.most_draws <= 40, "{walk:?}");
        assert!(walk.flips * 2 <= walk.switches && walk.worst <= 2, "{walk:?}");
    }
}

#[test]
fn an_impostor_chooses_no_lights_and_reads_no_texture() {
    // M6 W16 over G2d: a chunk drawn as impostors reads no local light and none of its mesh's textures (only
    // its atlas, whole), so on the per-object path it takes the empty list without choosing any, and it stays
    // out of the texture coverage; a lamp by it lights its mesh's levels once it's near enough to draw them.
    let mut lists = lists(&[true], vec![tree(4)]);
    let settings = FieldSettings::default();
    let last = settings.level_distances[2] as f32;
    let plants = chunk_plants(0.0, 0.0, 1);
    lists.place([0, 0], &[chunk(0, &plants)]).unwrap();
    let lamp = crate::LocalLight {
        position: Vec3::new(0.0, 1.0, 0.0),
        color: Vec3::ONE,
        intensity: 1.0,
        range: 3.0,
        kind: crate::LightKind::Point,
    };
    let lamps = [crate::lights::GpuLight::new(&lamp).expect("a light")];
    let lit = || RoomLights { lights: &lamps, changed: true, base: 100, room: 8 };
    let at = |d: f32| {
        let z = d + 1.0;
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };

    cull(&mut lists, &CullFrame { lights: Some(lit()), ..frame(&at(last + 10.0), settings) });
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!(draws.iter().map(|draw| draw.impostor).collect::<Vec<_>>(), [Some(0)]);
    assert_eq!(lists.stats.lights_chosen, 0, "an impostor chooses no lights: {:?}", lists.stats);
    assert!(lists.runs.iter().all(|run| run[2] == 100), "the empty list, at the base: {:?}", lists.runs);
    assert!(lists.main_reads.is_empty(), "an impostor reads none of its mesh's textures");

    // Near enough for its level 2: the lamp's list, and the cards' reads.
    cull(&mut lists, &CullFrame { lights: Some(lit()), cut: true, ..frame(&at(last - 20.0), settings) });
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert!(draws.iter().all(|draw| draw.impostor.is_none() && draw.level == 2), "{draws:?}");
    assert_eq!(lists.stats.lights_chosen, 1);
    assert!(lists.runs.iter().all(|run| run[2] == 101), "{:?}", lists.runs);
    assert_eq!(lists.main_reads.len(), draws.len());
}

fn far(kind: u32, plants: &[FieldInstance]) -> FieldChunk<'_> {
    FieldChunk { far: true, ..chunk(kind, plants) }
}

/// The plants each main-view impostor draw of `lists` draws, by value, in its order.
fn impostor_plants(lists: &FieldLists) -> Vec<(Option<u32>, Vec<FieldInstance>)> {
    let image = lists.plants.image();
    (lists.draws[lists.main.clone()].iter())
        .filter(|draw| draw.impostor.is_some())
        .map(|draw| {
            let block = lists.blocks[draw.block as usize];
            let plants = (0..draw.plants).map(|index| image[plant_of(&lists.runs, &block, index) as usize]);
            (draw.impostor, plants.collect())
        })
        .collect()
}

#[test]
fn far_trees_draw_as_impostors_at_any_distance_cast_nothing_and_take_no_light() {
    // M6 W16c: a cell's far trees stand in for its set while it isn't held, so a far chunk draws its kind's
    // impostors even nearer than the last switch (where a cell still loading can be), casts into no view and
    // chooses no light.
    let mut lists = lists(&[true], vec![tree(4)]);
    let settings = FieldSettings { crossfade: false, ..FieldSettings::default() };
    let plants = chunk_plants(-1.0, -30.0, 3);
    lists.place([0, 0], &[far(0, &plants)]).unwrap();
    let everything = |_: &Sphere| true;
    let cascades = [Some(&everything as &dyn Fn(&Sphere) -> bool), None, None, None];
    let lamp = crate::LocalLight {
        position: Vec3::new(0.0, 1.0, -30.0),
        color: Vec3::ONE,
        intensity: 1.0,
        range: 5.0,
        kind: crate::LightKind::Point,
    };
    let lamps = [crate::lights::GpuLight::new(&lamp).expect("a light")];
    let lit = RoomLights { lights: &lamps, changed: true, base: 100, room: 8 };
    let camera = camera();
    cull(&mut lists, &CullFrame { cascades, lights: Some(lit), ..frame(&camera, settings) });
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!(draws.iter().map(|draw| (draw.impostor, draw.plants)).collect::<Vec<_>>(), [(Some(0), 3)]);
    assert!(lists.cascades.iter().all(|cascade| cascade.is_empty()), "far trees cast nothing");
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, None);
    assert_eq!((lists.stats.caster_chunks, lists.stats.lights_chosen), (0, 0), "{:?}", lists.stats);
    assert!(lists.runs.iter().all(|run| run[2] == 100), "the empty list: {:?}", lists.runs);
    assert_eq!((lists.stats.far_trees, lists.stats.far_drawn, lists.stats.impostors), (3, 3, 3));
    // Nor count as a casting kind's plants placed, which would keep the fresh cascade stale in the wind.
    assert_eq!(lists.placed, [0], "far trees are no kind's casters");
    lists.place([2, 2], &[chunk(0, &plants)]).unwrap();
    lists.settle();
    assert_eq!(lists.placed, [3], "a set's are");
    lists.remove([2, 2]);

    // Nor into a spot's: far trees under a lamp's tile give it no casting chunk.
    let under = chunk_plants(-1.0, 0.0, 2);
    lists.place([1, 1], &[far(0, &under)]).unwrap();
    let mut spots = [None; MAX_SPOT_SHADOWS];
    spots[0] = Some(spot_fit());
    cull(&mut lists, &CullFrame { spots, cut: true, ..frame(&camera, settings) });
    assert_eq!(lists.stats.spot_chunks, 0, "{:?}", lists.stats);
    assert!(lists.spots.iter().all(|spot| spot.is_empty()));
    lists.remove([1, 1]);

    // Impostors off (the `tree-impostors` probe's other arm): its coarsest level, still casting nothing.
    let off = FieldSettings { impostors: false, ..settings };
    cull(&mut lists, &CullFrame { cascades, cut: true, ..frame(&camera, off) });
    let draws = lists.draws[lists.main.clone()].to_vec();
    assert_eq!(draws.iter().map(|draw| (draw.impostor, draw.level)).collect::<Vec<_>>(), [(None, 3)]);
    assert!(lists.cascades.iter().all(|cascade| cascade.is_empty()));
    // Far trees off (the probe's arm without them): the field holds them and draws none.
    let none = FieldSettings { far_trees: false, ..settings };
    cull(&mut lists, &CullFrame { cut: true, ..frame(&camera, none) });
    assert!(lists.main.is_empty());
    assert_eq!((lists.stats.far_trees, lists.stats.far_drawn), (3, 0));
}

#[test]
fn a_cells_set_taking_over_from_its_far_trees_draws_the_same_impostors() {
    // M6 W16c: past the last switch, a cell's far trees and its own set's trees of the same kinds draw the same
    // plants in the same order, so the frame doesn't move when the streamer hands one over for the other. Two
    // cells, the nearer's set held throughout and the farther's handed over; its set brings grass the far
    // list never had, drawn at its own level.
    let mut lists = lists(&[true, false], vec![tree(4), kind(1)]);
    let settings = FieldSettings { crossfade: false, ..FieldSettings::default() };
    let last = settings.level_distances[2] as f32;
    let near = [chunk_plants(-2.0, -(last + 20.0), 3), chunk_plants(1.0, -(last + 24.0), 2)];
    let (trees, grass) = (chunk_plants(-1.0, -(last + 60.0), 4), chunk_plants(0.0, -(last + 61.0), 9));
    lists.place([0, 0], &[chunk(0, &near[0]), chunk(0, &near[1])]).unwrap();
    lists.place([0, 1], &[far(0, &trees)]).unwrap();
    let camera = camera();
    cull(&mut lists, &frame(&camera, settings));
    let before = impostor_plants(&lists);
    assert_eq!(before.len(), 1, "one draw a kind");
    assert_eq!(before[0].1.len(), 9);

    lists.place([0, 1], &[chunk(0, &trees), chunk(1, &grass)]).unwrap();
    cull(&mut lists, &frame(&camera, settings));
    assert_eq!(impostor_plants(&lists), before);
    assert_eq!((lists.stats.far_trees, lists.stats.far_drawn), (0, 0));
    // And back: the set let go, its far trees again.
    lists.place([0, 1], &[far(0, &trees)]).unwrap();
    cull(&mut lists, &frame(&camera, settings));
    assert_eq!(impostor_plants(&lists), before);
}

/// A tree of 4 levels, each its wood (opaque) and its cards (alpha-tested), with a canopy proxy.
fn proxied_tree() -> KindDraws {
    let submesh = |first: u32, coverage| KindSubmesh {
        indices: (first, 100),
        material: MaterialHandle::from_raw(1),
        slot: 7,
        mesh_slot: 0,
        coverage,
        density: 1.0,
    };
    KindDraws {
        levels: (0..4)
            .map(|level| {
                vec![submesh(level * 200, Coverage::Opaque), submesh(level * 200 + 100, Coverage::AlphaTest)]
            })
            .collect(),
        proxy: Some(submesh(800, Coverage::Opaque)),
        ..kind(1)
    }
}

/// What each main-view draw of `lists` draws: its level and its first index.
fn main_draws(lists: &FieldLists) -> Vec<(u8, u32)> {
    lists.draws[lists.main.clone()].iter().map(|draw| (draw.level, draw.indices.start)).collect()
}

#[test]
fn a_previews_level_overrides_distance_clamped_to_the_kinds_last_in_both_views() {
    // A tree near and a bush of two levels near: the tier draws both at level 0.
    let mut lists = lists(&[true, true], vec![proxied_tree(), kind(2)]);
    let trees = chunk_plants(-2.0, -12.0, 4);
    let bushes = chunk_plants(-2.0, -14.0, 3);
    lists.place([0, 0], &[chunk(0, &trees), chunk(1, &bushes)]).unwrap();
    let everything = |_: &Sphere| true;
    let cascades = [Some(&everything as &dyn Fn(&Sphere) -> bool), None, None, None];
    let camera = camera();
    let tier = CullFrame { cascades, ..frame(&camera, FieldSettings::default()) };
    cull(&mut lists, &tier);
    assert_eq!(main_draws(&lists), [(0, 0), (0, 100), (0, 0)]);

    // Level 2 forced: the tree at its third level, the bush at its last, in the cascade too.
    let preview = FieldPreview { level: Some(2), proxies: false, still: false };
    cull(&mut lists, &CullFrame { preview, ..tier });
    assert_eq!(main_draws(&lists), [(1, 300), (2, 400), (2, 500)]);
    assert_eq!(lists.stats.plants_by_level, [0, 3, 4, 0]);
    let cascade = &lists.draws[lists.cascades[0].clone()];
    assert_eq!(cascade.iter().map(|draw| draw.level).collect::<Vec<_>>(), [1, 2, 2]);

    // Past every kind's last: each at its own last. Off again: the distances choose.
    cull(
        &mut lists,
        &CullFrame { preview: FieldPreview { level: Some(9), proxies: false, still: false }, ..tier },
    );
    assert_eq!(lists.stats.plants_by_level, [0, 3, 0, 4]);
    cull(&mut lists, &CullFrame { cut: true, ..tier });
    assert_eq!(lists.stats.plants_by_level, [7, 0, 0, 0]);
}

#[test]
fn a_previews_proxies_draw_the_main_view_as_the_cascades_cast_it_and_count_no_casters() {
    let mut lists = lists(&[true], vec![proxied_tree()]);
    let trees = chunk_plants(-2.0, -12.0, 4);
    lists.place([0, 0], &[chunk(0, &trees)]).unwrap();
    let everything = |_: &Sphere| true;
    let cascades = [Some(&everything as &dyn Fn(&Sphere) -> bool), None, None, None];
    let camera = camera();
    // A far cascade's, which casts the proxies.
    let cascade_starts = [34.0; MAX_CASCADES];
    let tier = CullFrame { cascades, cascade_starts, ..frame(&camera, FieldSettings::default()) };
    cull(&mut lists, &tier);
    let (cards, casters) = (main_draws(&lists), lists.draws[lists.cascades[0].clone()].to_vec());
    let counted = (lists.stats.proxy_casters, lists.stats.card_casters, lists.stats.caster_draws);
    assert_eq!(cards, [(0, 0), (0, 100)], "the wood and the cards");
    assert_eq!(counted, (4, 0, 2), "the cascade casts the wood and the proxy");

    let preview = FieldPreview { level: None, proxies: true, still: false };
    cull(&mut lists, &CullFrame { preview, ..tier });
    assert_eq!(main_draws(&lists), [(0, 0), (0, 800)], "the wood and the proxy, as cast");
    let cascade = lists.draws[lists.cascades[0].clone()].to_vec();
    assert_eq!(
        cascade.iter().map(|draw| (draw.level, draw.indices.clone())).collect::<Vec<_>>(),
        casters.iter().map(|draw| (draw.level, draw.indices.clone())).collect::<Vec<_>>(),
        "the cascade's list is the tier's"
    );
    assert_eq!((lists.stats.proxy_casters, lists.stats.card_casters, lists.stats.caster_draws), counted);

    // Proxies off on the tier: the cascade casts the cards, whatever the preview shows.
    let settings = FieldSettings { proxies: false, ..FieldSettings::default() };
    cull(&mut lists, &CullFrame { preview, cascades, cascade_starts, ..frame(&camera, settings) });
    assert_eq!(main_draws(&lists), [(0, 0), (0, 800)]);
    assert_eq!((lists.stats.proxy_casters, lists.stats.card_casters), (0, 4));
}

#[test]
fn a_cascade_casts_canopy_proxies_only_where_its_slice_begins_at_the_proxy_distance() {
    // Desktop-High's four cascades, all holding the stand: their slices begin at the game camera's 5 cm near plane
    // and at the practical split's 6.3, 14.0 and 31.7 m.
    let mut lists = lists(&[true], vec![proxied_tree()]);
    let trees = chunk_plants(-2.0, -12.0, 4);
    lists.place([0, 0], &[chunk(0, &trees)]).unwrap();
    let everything = |_: &Sphere| true;
    let cascades = [Some(&everything as &dyn Fn(&Sphere) -> bool); MAX_CASCADES];
    let cascade_starts = [0.05, 6.3, 14.0, 31.7];
    let camera = camera();
    let cast = |lists: &FieldLists, cascade: usize| {
        lists.draws[lists.cascades[cascade].clone()].iter().map(|draw| draw.indices.start).collect::<Vec<_>>()
    };

    // The tier's 20 m: the three near cascades cast the wood and the cards, the last the wood and the proxy.
    let tier = CullFrame { cascades, cascade_starts, ..frame(&camera, FieldSettings::default()) };
    cull(&mut lists, &tier);
    for cascade in 0..3 {
        assert_eq!(cast(&lists, cascade), [0, 100], "cascade {cascade} casts the cards");
    }
    assert_eq!(cast(&lists, 3), [0, 800], "the last cascade casts the proxy");
    assert_eq!((lists.stats.proxy_casters, lists.stats.card_casters), (4, 12));

    // At the slice's start exactly, the proxy; 0 casts it into every cascade, as G3 built them.
    let settings = FieldSettings { proxy_distance: 15, ..FieldSettings::default() };
    cull(
        &mut lists,
        &CullFrame { cascades, cascade_starts: [0.05, 6.3, 15.0, 31.7], ..frame(&camera, settings) },
    );
    assert_eq!((lists.stats.proxy_casters, lists.stats.card_casters), (8, 8));
    let settings = FieldSettings { proxy_distance: 0, ..FieldSettings::default() };
    cull(&mut lists, &CullFrame { cascades, cascade_starts, ..frame(&camera, settings) });
    assert_eq!((lists.stats.proxy_casters, lists.stats.card_casters), (16, 0));
    assert!((0..MAX_CASCADES).all(|cascade| cast(&lists, cascade) == [0, 800]));

    // Mobile-High's two cascades begin at 0.05 and 6.3 m from the game camera: both cast the cards.
    let phone = [Some(&everything as &dyn Fn(&Sphere) -> bool), Some(&everything), None, None];
    cull(&mut lists, &CullFrame { cascades: phone, cascade_starts: [0.05, 6.3, 50.0, 50.0], ..tier });
    assert_eq!((lists.stats.proxy_casters, lists.stats.card_casters), (0, 8));
}

#[test]
fn a_spot_tile_casts_the_cards_of_a_kind_with_a_canopy_proxy() {
    // M6 line 51: a lamp's ground is a few metres from its casters, so its tile casts the cards even where every
    // cascade would cast the proxy.
    let mut lists = lists(&[true], vec![proxied_tree()]);
    let under = chunk_plants(-1.0, 0.0, 2);
    lists.place([0, 0], &[chunk(0, &under)]).unwrap();
    let camera = camera();
    let mut spots = [None; MAX_SPOT_SHADOWS];
    spots[0] = Some(spot_fit());
    let settings = FieldSettings { proxy_distance: 0, ..FieldSettings::default() };
    cull(&mut lists, &CullFrame { spots, ..frame(&camera, settings) });
    let cast = lists.draws[lists.spots[0].clone()].iter().map(|draw| draw.indices.start).collect::<Vec<_>>();
    assert_eq!(cast, [0, 100], "the wood and the cards");
    assert_eq!((lists.stats.proxy_casters, lists.stats.card_casters), (0, 2));
}

/// `foliage.wgsl`'s `field_fade_rank`: a pixel's rank in the 4 × 4 ordered dither.
fn fade_rank(pixel: [u32; 2]) -> u32 {
    const RANKS: [u32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    RANKS[((pixel[1] % 4) * 4 + pixel[0] % 4) as usize]
}

/// `foliage.wgsl`'s `field_fade_covers`, operation for operation: whether a draw with fade word `fade`
/// covers `pixel`.
fn fade_covers(fade: u32, pixel: [u32; 2]) -> bool {
    let outgoing = (fade & 0x100) != 0;
    fade == 0 || ((fade_rank(pixel) < (fade & 0xff)) != outgoing)
}

#[test]
fn a_fading_chunks_two_levels_cover_each_pixel_once() {
    let mut ranks: Vec<u32> = (0..16).map(|at| fade_rank([at % 4, at / 4])).collect();
    ranks.sort_unstable();
    assert_eq!(ranks, (0..FADE_RANKS).collect::<Vec<_>>(), "each rank once in a tile");
    assert_eq!(FADE_OUT, 0x100, "foliage.wgsl's outgoing flag");
    for step in 1..FADE_RANKS {
        let (incoming, outgoing) = fade_words(step);
        let mut shown = 0;
        for pixel in (0..8).flat_map(|y| (0..8).map(move |x| [x, y])) {
            let (new, old) = (fade_covers(incoming, pixel), fade_covers(outgoing, pixel));
            assert!(new != old, "step {step}, pixel {pixel:?}: one level of the two");
            assert!(fade_covers(0, pixel), "a steady draw covers every pixel");
            shown += u32::from(new);
        }
        assert_eq!(shown, step * 4, "the incoming level's share, {step} of 16 in each of 4 tiles");
    }
}

#[test]
fn the_fades_share_grows_from_its_first_step_to_its_last_over_its_time() {
    assert_eq!(fade_step(-0.01), None, "before it starts");
    assert_eq!(fade_step(0.0), Some(1), "its first frame shows some of the incoming level");
    assert_eq!(fade_step(0.5), Some(8), "half way, half each");
    assert_eq!(fade_step(0.99), Some(15), "its last still some of the outgoing");
    assert_eq!(fade_step(1.0), None, "then it's over");
    let steps: Vec<u32> = (0..100).filter_map(|at| fade_step(f64::from(at) / 100.0)).collect();
    assert_eq!(steps.len(), 100);
    assert!(steps.windows(2).all(|pair| pair[0] <= pair[1]), "it never fades back");
}

#[test]
fn a_level_switch_crossfades_its_chunk_through_alpha_tested_draws_for_its_time() {
    let mut lists = lists(&[true], vec![kind(4)]);
    let settings = FieldSettings::default();
    let first = settings.level_distances[0] as f32;
    // Three plants whose nearest point is 3 m inside the first switch from the origin.
    let plants = chunk_plants(0.0, -(first - 2.0), 3);
    lists.place([0, 0], &[chunk(0, &plants)]).unwrap();
    let at = |z: f32| {
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    let view = |z: f32, time: f64| CullFrame { time, ..frame(&at(z), settings) };
    let drawn = |lists: &FieldLists| -> Vec<(u8, Coverage, u32)> {
        lists.draws[lists.main.clone()]
            .iter()
            .map(|draw| (draw.level, draw.coverage, draw.crossfade))
            .collect()
    };
    let steady = |level: u8| vec![(level, Coverage::Opaque, 0)];
    // Level 0 fading out and 1 fading in, or back, at `step`, finest first.
    let fading = |step: u32, outward: bool| {
        let (incoming, outgoing) = fade_words(step);
        let (zero, one) = if outward { (outgoing, incoming) } else { (incoming, outgoing) };
        vec![(0, Coverage::AlphaTest, zero), (1, Coverage::AlphaTest, one)]
    };
    cull(&mut lists, &view(0.0, 10.0));
    assert_eq!(drawn(&lists), steady(0), "a steady chunk keeps its opaque variant");
    // 4 m back, past the switch: level 0 fades out as 1 fades in, both alpha-tested.
    let start = 10.1;
    cull(&mut lists, &view(4.0, start));
    assert_eq!(drawn(&lists), fading(1, true));
    assert_eq!((lists.stats.chunks_fading, lists.stats.plants_by_level), (1, [0, 3, 0, 0]));
    cull(&mut lists, &view(4.0, start + CROSSFADE_SECONDS / 2.0));
    assert_eq!(drawn(&lists), fading(8, true), "half way");
    let main = &lists.draws[lists.main.clone()];
    let words: Vec<u32> = main.iter().map(|draw| lists.blocks[draw.block as usize].crossfade).collect();
    assert_eq!(words, [8 | FADE_OUT, 8], "the blocks carry the words to the shader");
    assert!(main.iter().all(|draw| draw.plants == 3), "each level draws every plant");
    cull(&mut lists, &view(4.0, start + CROSSFADE_SECONDS));
    assert_eq!((drawn(&lists), lists.stats.chunks_fading), (steady(1), 0), "over, steady again");

    // Back within the return share fades back; out again mid-fade fades afresh from the level held.
    cull(&mut lists, &view(-2.0, 20.0));
    assert_eq!(drawn(&lists), fading(1, false));
    cull(&mut lists, &view(4.0, 20.1));
    assert_eq!(drawn(&lists), fading(1, true));

    // A cut, the tier's crossfade off or a forced level pops.
    cull(&mut lists, &CullFrame { cut: true, ..view(-2.0, 30.0) });
    assert_eq!(drawn(&lists), steady(0), "a cut");
    let pop = FieldSettings { crossfade: false, ..settings };
    cull(&mut lists, &CullFrame { time: 30.1, ..frame(&at(4.0), pop) });
    assert_eq!((drawn(&lists), lists.stats.chunks_fading), (steady(1), 0), "crossfade off");
    let preview = FieldPreview { level: Some(0), proxies: false, still: false };
    cull(&mut lists, &CullFrame { preview, ..view(4.0, 30.2) });
    assert_eq!(drawn(&lists), steady(0), "a forced level");
    // An editor's still view at Auto: its clock stands, so a switch shows its new level steady.
    let still = FieldPreview { still: true, ..FieldPreview::default() };
    cull(&mut lists, &CullFrame { preview: still, cut: true, ..view(-2.0, 40.0) });
    cull(&mut lists, &CullFrame { preview: still, ..view(4.0, 40.0) });
    assert_eq!((drawn(&lists), lists.stats.chunks_fading), (steady(1), 0), "a still view");

    // Where a fade would take the main view past the cap, it ends: never one level of the two left out.
    let capped = FieldSettings { max_draws: 1, ..settings };
    cull(&mut lists, &CullFrame { time: 50.0, ..frame(&at(-2.0), capped) });
    cull(&mut lists, &CullFrame { time: 50.1, ..frame(&at(4.0), capped) });
    assert_eq!(drawn(&lists), steady(1), "the new level, steady");
    let stats = lists.stats;
    assert_eq!((stats.chunks_fading, stats.fades_over_cap, stats.draws_over_cap), (0, 1, 0));
    cull(&mut lists, &CullFrame { time: 50.15, ..frame(&at(4.0), capped) });
    assert_eq!((drawn(&lists), lists.stats.fades_over_cap), (steady(1), 0), "and it stays ended");
}

#[test]
fn a_trees_switch_to_its_impostor_crossfades_and_a_clamped_switch_draws_on() {
    // M6 G2c at its rebase onto W16: a tree of two levels and an impostor, its box a metre round its root.
    let mut lists = lists(&[true], vec![tree(2)]);
    let settings = FieldSettings::default();
    let [_, second, last] = settings.level_distances.map(|distance| distance as f32);
    let plants = chunk_plants(0.0, 0.0, 1);
    lists.place([0, 0], &[chunk(0, &plants)]).unwrap();
    let at = |d: f32| {
        let z = d + 1.0;
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    let view = |d: f32, time: f64| CullFrame { time, ..frame(&at(d), settings) };
    // Each main-view draw: whether it's the impostor's, its level, coverage and crossfade word.
    let drawn = |lists: &FieldLists| -> Vec<(bool, u8, Coverage, u32)> {
        (lists.draws[lists.main.clone()].iter())
            .map(|draw| (draw.impostor.is_some(), draw.level, draw.coverage, draw.crossfade))
            .collect()
    };
    let mesh = |word: u32| (false, 1, if word == 0 { Coverage::Opaque } else { Coverage::AlphaTest }, word);
    let impostor = |word: u32| (true, 3, Coverage::AlphaTest, word);

    // Its level 1 and then the tier's level 2 both draw its mesh's last level: no fade between them.
    cull(&mut lists, &view(second - 5.0, 10.0));
    assert_eq!(drawn(&lists), [mesh(0)]);
    cull(&mut lists, &view(second + 5.0, 10.1));
    assert_eq!((drawn(&lists), lists.stats.chunks_fading), (vec![mesh(0)], 0), "the same level drawn");

    // Past the last switch: its last level fades out as the impostor fades in, the level first.
    let start = 20.0;
    cull(&mut lists, &view(last + 5.0, start));
    let (incoming, outgoing) = fade_words(1);
    assert_eq!(drawn(&lists), [mesh(outgoing), impostor(incoming)]);
    assert_eq!(
        (lists.stats.chunks_fading, lists.stats.impostors, lists.stats.plants_by_level),
        (1, 1, [0; 4])
    );
    cull(&mut lists, &view(last + 5.0, start + CROSSFADE_SECONDS / 2.0));
    let (incoming, outgoing) = fade_words(8);
    assert_eq!(drawn(&lists), [mesh(outgoing), impostor(incoming)], "half way");
    let main = &lists.draws[lists.main.clone()];
    let words: Vec<u32> = main.iter().map(|draw| lists.blocks[draw.block as usize].crossfade).collect();
    assert_eq!(words, [8 | FADE_OUT, 8], "the impostor's block carries its word to the shader too");
    cull(&mut lists, &view(last + 5.0, start + CROSSFADE_SECONDS));
    assert_eq!((drawn(&lists), lists.stats.chunks_fading), (vec![impostor(0)], 0), "over");

    // Back past the return share: the impostor fades out as the level fades in.
    cull(&mut lists, &view(last * LEVEL_RETURN - 5.0, 30.0));
    let (incoming, outgoing) = fade_words(1);
    assert_eq!(drawn(&lists), [mesh(incoming), impostor(outgoing)]);

    // The tier's crossfade off (both phones): the switch pops.
    let pop = FieldSettings { crossfade: false, ..settings };
    cull(&mut lists, &CullFrame { time: 40.0, ..frame(&at(last * LEVEL_RETURN - 5.0), pop) });
    cull(&mut lists, &CullFrame { time: 40.1, ..frame(&at(last + 5.0), pop) });
    assert_eq!((drawn(&lists), lists.stats.chunks_fading), (vec![impostor(0)], 0), "a pop");
}

/// A wall stroke's vines (M6 G10): counted held and drawn (within the cap); with a reach, drawn and cast only
/// within it and at their coarsest level, on screen or off, and past it not at all, while the kind beside them
/// draws as before.
#[test]
fn vines_within_a_tiers_reach_draw_at_their_coarsest_and_none_past_it() {
    let mut lists = lists(&[true, true], vec![kind(4), kind(4)]);
    lists.kinds[1].vine = true;
    let near = chunk_plants(-4.0, -20.0, 6);
    let far = chunk_plants(-4.0, -50.0, 3);
    let bushes = chunk_plants(-4.0, -21.0, 5);
    let chunks = [chunk(1, &near), chunk(1, &far), chunk(0, &bushes)];
    lists.place([0, 0], &chunks).unwrap();
    let camera = camera();
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    assert_eq!((lists.stats.vines, lists.stats.vines_drawn), (9, 9), "no reach: every vine, by its distance");
    assert_eq!(lists.stats.plants_by_level, [11, 3, 0, 0]);
    let reach = FieldSettings { vine_reach: 30, ..FieldSettings::default() };
    assert!(reach.validate().is_ok());
    cull(&mut lists, &frame(&camera, reach));
    assert_eq!((lists.stats.vines, lists.stats.vines_drawn), (9, 6), "only the near vines");
    assert_eq!(
        lists.stats.plants_by_level,
        [5, 0, 0, 6],
        "the bushes as before, the vines at their coarsest"
    );
    assert_eq!(lists.stats.chunks_drawn, 2);
    // At the cap, the near vines rank with the finest: the nearer group stays, here the vines.
    let capped = FieldSettings { max_draws: 1, ..reach };
    cull(&mut lists, &frame(&camera, capped));
    assert_eq!(lists.stats.draws_over_cap, 1);
    let draws = &lists.draws[lists.main.clone()];
    assert_eq!(draws.iter().map(|draw| draw.plants).collect::<Vec<_>>(), [6], "the vines, not the bushes");
    assert_eq!(lists.stats.vines_drawn, 6);
    // Without a reach the cap keeps the nearest finest group, the near vines, and counts only what it kept.
    cull(&mut lists, &frame(&camera, FieldSettings { max_draws: 1, ..FieldSettings::default() }));
    assert_eq!((lists.stats.vines, lists.stats.vines_drawn), (9, 6), "the far vines left out by the cap");
    // Off screen, a near vine casts at its coarsest, as it would draw; without a reach, by its distance.
    let behind = chunk_plants(-4.0, 10.0, 2);
    lists.place([0, 0], &[chunk(1, &behind)]).unwrap();
    cull(&mut lists, &frame(&camera, reach));
    assert_eq!((lists.stats.chunks_drawn, lists.stats.vines_drawn), (0, 0), "behind the eye");
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(3));
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    assert_eq!(lists.cells[&[0, 0]].chunks[0].cast, Some(0));
}

/// A vine kind's chunk crossing a level switch with time running counts its vines once, at the incoming level
/// (M6 G10): a crossfade (M6 G2c) lists both levels, and a cap that leaves out a fading draw ends every fade and
/// lists the field a second time, which counts them afresh rather than on top.
#[test]
fn vines_fading_or_listed_again_count_once() {
    let mut lists2 = lists(&[true, true], vec![kind(4), kind(4)]);
    lists2.kinds[0].vine = true;
    let mut lists = lists(&[true, true], vec![kind(4), kind(4)]);
    lists.kinds[0].vine = true;
    let settings = FieldSettings::default();
    let first = settings.level_distances[0] as f32;
    let vines = chunk_plants(0.0, -(first - 2.0), 3);
    let far = chunk_plants(0.0, -(first + 30.0), 2);
    lists.place([0, 0], &[chunk(0, &vines), chunk(1, &far)]).unwrap();
    let at = |z: f32| {
        CameraData::look_at(Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, z - 1.0), Vec3::Y, 1.0, 1.0, 0.1)
    };
    let view = |z: f32, time: f64, s: FieldSettings| CullFrame { time, ..frame(&at(z), s) };
    cull(&mut lists, &view(0.0, 10.0, settings));
    assert_eq!(lists.stats.vines_drawn, 3);
    cull(&mut lists, &view(4.0, 10.1, settings));
    assert_eq!(lists.stats.chunks_fading, 1);
    assert_eq!(lists.stats.vines_drawn, 3, "fading: once");
    lists2.place([0, 0], &[chunk(0, &vines), chunk(1, &far)]).unwrap();
    let capped = FieldSettings { max_draws: 1, ..settings };
    cull(&mut lists2, &view(0.0, 10.0, capped));
    assert_eq!(lists2.stats.vines_drawn, 3);
    cull(&mut lists2, &view(4.0, 10.1, capped));
    assert_eq!(lists2.stats.fades_over_cap, 1, "the second listing ran");
    assert_eq!(lists2.stats.vines_drawn, 3, "listed again: once");
}

/// The main view's impostor counts are its last listing's (line 43's upkeep, on G2c and W16): a cap that ends the
/// fades lists the field again, which counts the impostors afresh rather than on top of the first listing's. A
/// tree held as impostors nearer than another crossing its last switch outward: the crossing tree's two levels and
/// the held impostors are three draws for a cap of 2, so the fades end (with cap impostors, M6 G2f, a frame over
/// the cap with impostors ends them; without, the cap left the crossing tree's incoming impostors out), and the
/// second listing draws both trees as impostors, a plant and a draw each.
#[test]
fn a_second_listing_counts_the_impostors_once() {
    let mut lists = lists(&[true, true], vec![tree(2), tree(2)]);
    let settings = FieldSettings { max_draws: 2, ..FieldSettings::default() };
    let last = settings.level_distances[2] as f32;
    // Two trees a row ahead, 120 m apart across the view: the camera slides from near the second to near the first.
    let (held, crossing) = (chunk_plants(-60.0, -150.0, 1), chunk_plants(60.0, -150.0, 1));
    lists.place([0, 0], &[chunk(0, &held), chunk(1, &crossing)]).unwrap();
    let at =
        |x: f32| CameraData::look_at(Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, -1.0), Vec3::Y, 2.0, 1.0, 0.1);
    let view = |x: f32, time: f64| CullFrame { time, ..frame(&at(x), settings) };
    let distance = |x: f32, tree: f32| ((tree - x).powi(2) + 150.0_f32.powi(2)).sqrt();
    // First the held tree is past the last switch (drawn as impostors), the crossing one short of it.
    assert!(distance(60.0, -60.0) > last && distance(60.0, 60.0) < last);
    cull(&mut lists, &view(60.0, 10.0));
    assert_eq!((lists.stats.impostors, lists.stats.impostor_draws, lists.stats.chunks_fading), (1, 1, 0));
    // Then the crossing tree passes the switch and fades to its impostors, while the held one, nearer now, stays
    // within the switch's return share.
    let x = -10.0;
    assert!(distance(x, -60.0) > last * LEVEL_RETURN && distance(x, -60.0) < distance(x, 60.0));
    assert!(distance(x, 60.0) > last + 2.0);
    cull(&mut lists, &view(x, 10.1));
    assert_eq!(lists.stats.fades_over_cap, 1, "the fades ended over the cap, so the field listed again");
    let main = &lists.draws[lists.main.clone()];
    assert_eq!(main.iter().filter(|draw| draw.impostor.is_some()).count(), 2, "{main:?}");
    assert_eq!((lists.stats.impostors, lists.stats.impostor_draws), (2, 2), "{:?}", lists.stats);
}

/// M6 G4b: a kind's palettes draw two bits a mesh slot, the first [`PALETTE_SLOTS`], and every later slot its first palette.
#[test]
fn a_kind_draws_its_palette_by_its_meshs_slot() {
    let kind = FieldKind {
        mesh: MeshHandle::from_raw(0),
        casts_shadows: false,
        ring_grass: false,
        impostor: None,
        vine: false,
        palettes: 1 << 2 | 3 << 30,
    };
    let drawn: Vec<u32> = [0, 1, 2, 15, 16, u32::MAX].iter().map(|&slot| kind.palette_of(slot)).collect();
    assert_eq!(drawn, [0, 1, 0, 3, 0, 0]);
}

/// M6 W16d: an impostor's sampler reads its views' levels while a cell is at least 8 texels: to level 4 of the
/// desktops' 2048² (a cell of 170 texels, 10.6 there), level 3 from Desktop-Low's top of it and of the phones'
/// 1024², and none past the base where a cell has fewer than 16.
#[test]
fn an_impostors_sampler_holds_to_the_last_level_a_cell_is_eight_texels() {
    assert_eq!(held_level(2048, 0), 4);
    assert_eq!(held_level(2048, 1), 3);
    assert_eq!(held_level(1024, 0), 3);
    assert_eq!(held_level(12 * 16, 0), 1);
    assert_eq!(held_level(12 * 15, 0), 0);
    assert_eq!(held_level(12, 0), 0);
}

/// M6 W28e: a draw's run table names, for each bucket of its plants, the runs between which halving finds the run
/// halving all of the draw's finds, the whole of it, over random runs: few or many, of one plant or many, after other
/// draws' runs. Under three runs, past a word's 16 bits of them, or with the half off, a draw has none.
#[test]
fn a_run_table_finds_the_run_halving_finds_over_random_runs() {
    let mut steps = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = |n: u32| {
        steps ^= steps << 13;
        steps ^= steps >> 7;
        steps ^= steps << 17;
        (steps % u64::from(n)) as u32
    };
    let (mut tabled, mut lookups) = (0, 0);
    for _ in 0..400 {
        let others = below(5) as usize;
        let many = below(4) == 0;
        let count = 1 + below(if many { 300 } else { 12 }) as usize;
        let mut buffer: Vec<Run> = (0..others).map(|i| [i as u32 * 7, 0, 0, 0]).collect();
        let mut plants = 0;
        for _ in 0..count {
            let size = if below(3) == 0 { 1 + below(200) } else { 1 + below(6) };
            buffer.push([below(100_000), plants, below(4), below(2)]);
            plants += size;
        }
        let (mut tables, mut made) = (Vec::new(), 0);
        let at = table_of(FieldVertex::LEAN, &buffer[others..], plants, &mut tables, &mut made);
        assert_eq!(at == NO_TABLE, count < TABLE_FROM as usize, "{count} runs");
        let shipped = table_of(FieldVertex::SHIPPED, &buffer[others..], plants, &mut Vec::new(), &mut 0);
        assert_eq!(shipped, NO_TABLE, "the work as shipped halves every run");
        let buckets = if at == NO_TABLE {
            NO_TABLE
        } else {
            tabled += 1;
            assert_eq!((tables.len() as u32, made), (plants.div_ceil(BUCKET).div_ceil(4), 1));
            buffer.len() as u32 + at
        };
        buffer.extend(tables);
        let block = FieldDrawBlock {
            first_run: others as u32,
            run_count: count as u32,
            buckets,
            ..FieldDrawBlock::default()
        };
        for index in 0..plants {
            let (found, halved) =
                (run_by_table(&buffer, &block, index), run_by_halving(&buffer, &block, index));
            assert_eq!(found, halved, "plant {index} of {plants} in {count} runs");
            lookups += 1;
        }
    }
    assert!(tabled > 100 && lookups > 10_000, "{tabled} tables, {lookups} lookups");
    // A word names 65,536 runs, a draw's first to its last; one more and the draw halves them all.
    for (count, tabled) in [(1 << 16, true), ((1 << 16) + 1, false)] {
        let runs: Vec<Run> = (0..count).map(|i| [3 * i, i, 0, 0]).collect();
        let mut tables = Vec::new();
        let at = table_of(FieldVertex::LEAN, &runs, count, &mut tables, &mut 0);
        assert_eq!(at != NO_TABLE, tabled, "{count} runs");
        if tabled {
            let buckets = count + at;
            let block = FieldDrawBlock { run_count: count, buckets, ..FieldDrawBlock::default() };
            let buffer: Vec<Run> = runs.iter().chain(&tables).copied().collect();
            for index in [0, 63, 64, 1000, count - 1] {
                assert_eq!(run_by_table(&buffer, &block, index), runs[index as usize]);
            }
        }
    }
}

/// M6 W28e: a group of three runs or more writes its table once, after the frame's runs, and each of its draws (a
/// submesh each) takes it; a plant found through it is the plant halving finds. As shipped, no draw has a table and
/// the draws, their blocks otherwise and the runs are the same.
#[test]
fn a_groups_draws_share_its_run_table() {
    let mut two = kind(1);
    let second = KindSubmesh { indices: (600, 300), ..two.levels[0][0] };
    two.levels[0].push(second);
    let rows: Vec<Vec<FieldInstance>> =
        (0..40).map(|i| chunk_plants(-4.0 + (i % 8) as f32, -10.0 - (i / 8) as f32 * 2.0, 5)).collect();
    let listed = |vertex: FieldVertex| {
        let mut lists = lists(&[false, false], vec![two.clone(), two.clone()]);
        // Two kinds' chunks in turn, so each kind's chunks part into runs of their own.
        let chunks: Vec<FieldChunk<'_>> =
            rows.iter().enumerate().map(|(i, row)| chunk(i as u32 % 2, row)).collect();
        lists.place([0, 0], &chunks).unwrap();
        cull(&mut lists, &frame(&camera(), FieldSettings { vertex, ..FieldSettings::default() }));
        lists
    };
    let (lean, shipped) = (listed(FieldVertex::LEAN), listed(FieldVertex::SHIPPED));
    let draws = &lean.draws[lean.main.clone()];
    assert_eq!(draws.len(), 4, "two kinds, two submeshes each");
    assert_eq!((lean.stats.runs, lean.stats.run_tables, lean.tables.len()), (40, 2, 2), "{:?}", lean.stats);
    let buffer = run_buffer(&lean);
    let mut tables = Vec::new();
    for draw in draws {
        let block = &lean.blocks[draw.block as usize];
        assert_eq!((block.run_count, draw.plants), (20, 100));
        assert!(block.buckets >= 40, "after the runs: {block:?}");
        tables.push(block.buckets);
        for index in 0..draw.plants {
            assert_eq!(plant_by_table(&buffer, block, index), plant_of(&lean.runs, block, index));
        }
    }
    assert_eq!(tables, [40, 40, 41, 41], "a table a group, its draws sharing it");
    assert_eq!((shipped.stats.run_tables, shipped.tables.len()), (0, 0));
    assert!(shipped.blocks.iter().all(|block| block.buckets == NO_TABLE));
    assert_eq!((&shipped.draws, &shipped.runs), (&lean.draws, &lean.runs));
    let untabled = |lists: &FieldLists| -> Vec<FieldDrawBlock> {
        lists.blocks.iter().map(|block| FieldDrawBlock { buckets: 0, ..*block }).collect()
    };
    assert_eq!(untabled(&shipped), untabled(&lean));
}

/// A frame with `trail`'s area, and its main view's chunks drawn and its first cascade's casters, `holds` its fit.
fn listed_by(
    resolved: KindDraws,
    plants: &[FieldInstance],
    frame: CullFrame<'_>,
    holds: Option<&dyn Fn(&Sphere) -> bool>,
) -> (u32, u32) {
    let mut lists = lists(&[true], vec![resolved]);
    lists.place([0, 0], &[chunk(0, plants)]).unwrap();
    let cascades = [holds, None, None, None];
    cull(&mut lists, &CullFrame { cascades, ..frame });
    (lists.stats.chunks_drawn, lists.stats.caster_chunks)
}

/// M6 W28e: a chunk's listing box grows across the ground by the trail's furthest push ([`trail_shift`]) where the
/// frame's trail can push its roots ([`TrailArea`]), in the main view and a cascade: a plant of the largest scale
/// just past the view's side, whose box at [`MAX_SCALE`] misses the view and a cascade's fit, is listed in both when a
/// body stands by it, and in neither when none does.
#[test]
fn a_chunk_the_trail_can_push_into_a_view_is_listed_there() {
    let camera = camera();
    let probe = frame(&camera, FieldSettings::default());
    let reach = kind(1).reach;
    let pushed = reach + trail_shift(reach);
    let misses = |root: Vec3, across: f32| {
        probe
            .frustum
            .excludes_box(root - Vec3::new(across, reach, across), root + Vec3::new(across, reach, across))
    };
    let x = (0..400)
        .map(|step| step as f32 * 0.05)
        .find(|&x| misses(Vec3::new(x, 0.0, -10.0), reach) && !misses(Vec3::new(x, 0.0, -10.0), pushed))
        .expect("a place past the view's side");
    let largest = [FieldInstance::new(Vec3::new(x, 0.0, -10.0), 0, 255, 0, 0)];
    // A cascade's fit that holds a sphere reaching 3 m left of the plant: its box at `MAX_SCALE` reaches √3 m.
    let holds = move |sphere: &Sphere| sphere.center.x - sphere.radius < x - 3.0;
    let with = |trail: &TrailArea| {
        let frame = CullFrame { trail, ..frame(&camera, FieldSettings::default()) };
        listed_by(kind(1), &largest, frame, Some(&holds))
    };
    assert_eq!(with(&TrailArea::NONE), (0, 0), "no trail by it");
    assert_eq!(
        with(&trail_by(Vec3::new(x + 2.0, 0.0, -10.0))),
        (0, 0),
        "a body 2 m off, pushing short of it"
    );
    assert_eq!(with(&trail_by(Vec3::new(x, 0.0, -10.0))), (1, 1), "a body by it");
}

/// M6 W28e: in the main view, an impostor kind's chunk's listing box grows down by how deep its plants sink this
/// frame at most, where the frame's ground sinks them: at a mesh level, its sink at its farthest ([`deepest_sink`])
/// times the ramp's share at its nearest (`sink_ramp`). A tree at a mesh level over the view's top, its box at
/// [`MAX_SCALE`] over it, is listed within the ramp when it sinks 16 m at its distance, and not nearer than the ramp
/// (which sinks it none), nor when it sinks nothing or the frame's ground none.
#[test]
fn a_sunk_tree_below_its_box_is_listed_in_the_main_view() {
    let camera = camera();
    let probe = frame(&camera, FieldSettings::default());
    let reach = tree(1).reach;
    let y = (0..400)
        .map(|step| step as f32 * 0.1)
        .find(|&y| {
            let root = Vec3::new(0.0, y, -10.0);
            probe.frustum.excludes_box(root - reach, root + reach)
                && !probe.frustum.excludes_box(root - Vec3::new(reach, reach + 1.0, reach), root + reach)
        })
        .expect("a place over the view's top");
    let plant = |sink: u8| [FieldInstance::new(Vec3::new(0.0, y, -10.0), 0, 255, 0, sink)];
    // Its nearest some 10.5 m off: in the ramp from 2 m to 0.9 · 40 m, about a quarter of its sink; nearer than
    // 90 m, the default ramp's start, none.
    let ramped = FieldSettings { level_distances: [1, 2, 40], ..FieldSettings::default() };
    let drawn = |sink: u8, sink_grid: f32, settings: FieldSettings| {
        let frame = CullFrame { sink_grid, ..frame(&camera, settings) };
        listed_by(tree(1), &plant(sink), frame, None).0
    };
    assert_eq!(impostor_sink(31, 10.0, 1.0), 16.0, "past its knee, 2 m");
    assert_eq!(drawn(31, 1.0, ramped), 1, "sunk 16 m times its ramp");
    assert_eq!(drawn(31, 1.0, FieldSettings::default()), 0, "nearer than the ramp: not sunk");
    assert_eq!(drawn(0, 1.0, ramped), 0, "not sunk");
    assert_eq!(drawn(31, 0.0, ramped), 0, "no ground to sink to");
}

/// M6 W28e: a chunk's worst sink byte read at its roots' farthest from the eye sinks no less than any of its
/// plants at its own distance, at any grid ([`worst_sink`], [`deepest_sink`]), and as deep as the deepest where its
/// plants share a knee and the deepest stands at the farthest corner.
#[test]
fn a_chunks_deepest_sink_bounds_each_plants() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut unit = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32
    };
    for _ in 0..2000 {
        let count = 1 + (unit() * 8.0) as usize;
        let plants: Vec<FieldInstance> = (0..count)
            .map(|_| {
                let at = Vec3::new(unit() * 60.0 - 30.0, unit() * 10.0, unit() * 60.0 - 30.0);
                FieldInstance::new(at, 0, 255, 0, (unit() * 256.0) as u8)
            })
            .collect();
        let placed = chunk(0, &plants);
        let roots = (placed.roots_min, placed.roots_max);
        let eye = Vec3::new(unit() * 400.0 - 200.0, unit() * 20.0, unit() * 400.0 - 200.0);
        let grid = unit() * 0.2;
        let worst = worst_sink(&plants);
        let deepest = deepest_sink(worst, roots, eye, grid);
        for plant in &plants {
            let at = Vec3::from(plant.position);
            let along = Vec2::new(at.x - eye.x, at.z - eye.z).length();
            let sunk = impostor_sink(plant.packed.to_le_bytes()[3], along, grid);
            assert!(sunk <= deepest * 1.0001 + 1e-6, "{sunk} past {deepest}: {plants:?} from {eye}");
        }
    }
    assert_eq!(worst_sink(&[]), 0);
    let flat = |sink: u8, x: f32| FieldInstance::new(Vec3::new(x, 0.0, 0.0), 0, 255, 0, sink);
    assert_eq!(worst_sink(&[flat(0, 0.0), flat(0xe0, 1.0)]), 0, "a step of 0 sinks none, whatever its knee");
    // Steps 7 and 31 at knees 8 m and 4 m: 31 at the knee of 4 m.
    let (deep, shallow) = (flat((2 << 5) | 7, 0.0), flat((1 << 5) | 31, 30.0));
    assert_eq!(worst_sink(&[deep, shallow]), (1 << 5) | 31);
    let roots = (Vec3::ZERO, Vec3::new(30.0, 0.0, 0.0));
    let at = Vec3::new(-2.0, 5.0, 0.0);
    assert_eq!(deepest_sink((1 << 5) | 31, roots, at, 0.1), impostor_sink((1 << 5) | 31, 32.0, 0.1));
}

/// M6 W28e: in the main view, an impostor kind's chunk drawn as its cards lists by their corners, half the square's
/// diagonal about its bounds' sphere at [`MAX_SCALE`] (√2 its radius): a tree past the view's side and past its last
/// level's distance, its mesh's box missing the view and its card's meeting it, is listed where the tier draws
/// impostors and not where it doesn't, which draws its mesh. At a mesh level, where the view is over its cap and the
/// cap turns its level group to cards ([`FieldSettings::cap_impostors`]), it joins them; where the cap draws its
/// mesh, or can't turn it, it doesn't.
#[test]
fn a_tree_whose_card_reaches_into_a_view_is_listed_there() {
    let camera = camera();
    let probe = frame(&camera, FieldSettings::default());
    let (cards, _) = tree(1).impostor.expect("a tree");
    // Bounds of a metre's radius about the root: the mesh reaches 2 m at the largest scale, the card 2√2 m.
    let resolved = KindDraws {
        impostor: Some((cards, Sphere { center: Vec3::ZERO, radius: 1.0 })),
        reach: 2.0,
        ..tree(1)
    };
    let card = 2.0 * std::f32::consts::SQRT_2;
    let misses = |root: Vec3, reach: f32| probe.frustum.excludes_box(root - reach, root + reach);
    let x = (0..400)
        .map(|step| step as f32 * 0.05)
        .find(|&x| misses(Vec3::new(x, 0.0, -10.0), 2.0) && !misses(Vec3::new(x, 0.0, -10.0), card))
        .expect("a place past the view's side");
    let largest = [FieldInstance::new(Vec3::new(x, 0.0, -10.0), 0, 255, 0, 0)];
    let drawn = |impostors: bool| {
        let settings = FieldSettings { impostors, level_distances: [1, 2, 3], ..FieldSettings::default() };
        listed_by(resolved.clone(), &largest, frame(&camera, settings), None).0
    };
    assert_eq!(drawn(true), 1, "drawn as cards");
    assert_eq!(drawn(false), 0, "no cards");
    // At a mesh level beside one in the view, two submeshes a level and room for one draw: the cap turns the
    // group to its cards, the edge tree's with it.
    let two = KindDraws { levels: vec![vec![resolved.levels[0][0]; 2]], ..resolved.clone() };
    let inside = [FieldInstance::new(Vec3::new(0.0, 0.0, -10.0), 0, 255, 0, 0)];
    let capped = |max_draws: u32, cap_impostors: bool| {
        let mut lists = lists(&[true], vec![two.clone()]);
        lists.place([0, 0], &[chunk(0, &inside), chunk(0, &largest)]).unwrap();
        let settings = FieldSettings { max_draws, cap_impostors, ..FieldSettings::default() };
        cull(&mut lists, &frame(&camera, settings));
        (lists.stats.cap_impostors, lists.stats.chunks_drawn)
    };
    assert_eq!(capped(1, true), (2, 2), "the edge tree joins its group's cards, drawn");
    assert_eq!(capped(2, true), (0, 1), "under the cap, its mesh: out of view");
    assert_eq!(capped(1, false), (0, 1), "no cap's cards");
}

/// M6 W28e over W28c: a chunk's change of casting level leaves stale a kept map whose fit holds its listing box as
/// a caster, the trail's push with it, as a drawn cascade lists it: a plant of the largest scale whose box at
/// [`MAX_SCALE`] the fit misses, missing from the map, which a body by it brings into the fit before it casts a
/// level coarser.
#[test]
fn a_change_of_level_the_trail_brings_into_a_kept_fit_leaves_it_stale() {
    let camera = camera();
    let reach = kind(4).reach;
    let x = 30.0;
    // A fit holding a sphere reaching 3 m left of the plant: its box at `MAX_SCALE` reaches √3 m, pushed 4.5 m.
    let holds = move |sphere: &Sphere| sphere.center.x - sphere.radius < x - 3.0;
    assert!(reach + trail_shift(reach) > 3.0);
    let largest = [FieldInstance::new(Vec3::new(x, 0.0, -10.0), 0, 255, 0, 0)];
    let mut lists = lists(&[true], vec![kind(4)]);
    lists.place([0, 0], &[chunk(0, &largest)]).unwrap();
    let none = |_: &Sphere| false;
    let kept = [Some(&holds as &dyn Fn(&Sphere) -> bool), Some(&none), Some(&none), Some(&none)];
    // Drawn with no trail: the map lacks it.
    let settings = FieldSettings::default();
    cull(&mut lists, &CullFrame { cascades: kept, kept, ..frame(&camera, settings) });
    assert_eq!((lists.stats.caster_chunks, lists.cells[&[0, 0]].chunks[0].kept.maps), (0, 0));
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0);
    // Kept, a body by it, and a level coarser: drawn again, the map would list it.
    let coarser = FieldSettings { level_distances: [1, 2, 3], ..settings };
    let trail = trail_by(Vec3::new(x, 0.0, -10.0));
    cull(&mut lists, &CullFrame { kept, trail: &trail, ..frame(&camera, coarser) });
    assert_eq!(std::mem::take(&mut lists.cast_changed), 0b0001, "{:?}", lists.cells[&[0, 0]].chunks[0]);
}

/// A ring grass chunk's ground word (M6 G4d): its colour's square root a byte a channel, as `pack4x8unorm` rounds
/// one, and 255 in A, so a black ground is still a ground; never 0, which says none.
#[test]
fn a_ground_word_holds_the_colours_square_root_and_says_it_is_one() {
    assert_eq!(ground_word([0.0; 3]), 0xff00_0000);
    assert_eq!(ground_word([1.0, 4.0, -1.0]), u32::from_le_bytes([255, 255, 0, 255]));
    let word = ground_word([0.25, 0.04, 0.36]).to_le_bytes();
    assert_eq!(word, [128, 51, 153, 255]);
}

/// The frame's wind with one draught of radius `radius` at `at`, as a desktop tier's culling takes it, beside the
/// last drawn frame's `before`.
fn push_at(at: Vec3, radius: f32, before: Option<&WindField>) -> WindPush {
    let settings = crate::RenderSettings::default();
    let mut field = WindField::CALM;
    assert!(field.push(crate::WindVolume::directional(at, radius, Vec3::X * 3.0)));
    let previous = before.map(|before| before.resolve(0.0));
    WindPush::new(&field, &settings).with_previous(previous.as_ref(), &settings)
}

/// A wind volume reaches only the chunks whose sampled box its sphere meets (M6 Y1c, `follow_air`): those take
/// its bit, for this frame and the last drawn one, and its reach on top of their kind's, which the draws' blocks
/// carry to the vertex stage; the rest take nothing, as with no volumes. Moving the volume moves them, the chunk
/// it left keeping the last frame's bit alone, and a frame without volumes clears every chunk.
#[test]
fn a_wind_volume_reaches_only_the_chunks_its_sphere_meets_and_their_draws_carry_it() {
    let mut lists = lists(&[true], vec![kind(1)]);
    let (near, far) = (chunk_plants(-3.0, -10.0, 3), chunk_plants(-3.0, -30.0, 3));
    lists.place([0, 0], &[chunk(0, &near)]).unwrap();
    lists.place([0, 1], &[chunk(0, &far)]).unwrap();
    let chunk_at = |lists: &FieldLists, cell: [i32; 2]| {
        let chunk = lists.cells[&cell].chunks[0];
        (chunk.air, chunk.wind)
    };
    // Each kind reaches 1 m past its roots and sways 0.5 m at unit wind.
    let reaches = |_| [1.0, 0.5];

    // A draught of 2 m over the near row, 1.5 m off its line: within the kind's reach of it, far from the other.
    let over_near = push_at(Vec3::new(-2.0, 0.0, -11.5), 2.0, None);
    lists.follow_air_by(reaches, &over_near);
    let (air, wind) = chunk_at(&lists, [0, 0]);
    assert_eq!(air, 0x0101, "this frame's bit, and the last frame's, which takes this one's before any");
    assert!(wind > 0.0, "padded by the draught: {wind}");
    assert_eq!(chunk_at(&lists, [0, 1]), (0, 0.0), "the far row: as with no volumes");
    let camera = camera();
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    let blocks: Vec<u32> =
        lists.draws[lists.main.clone()].iter().map(|draw| lists.blocks[draw.block as usize].air).collect();
    assert!(
        !blocks.is_empty() && blocks.iter().all(|&air| air == 0x0101),
        "every draw holds the near row: {blocks:?}"
    );

    // A material can stop swaying while the volume stays in place.
    lists.follow_air_by(|_| [1.0, 0.0], &over_near);
    assert_eq!(chunk_at(&lists, [0, 0]), (0, 0.0));
    lists.follow_air_by(reaches, &over_near);
    assert_eq!(chunk_at(&lists, [0, 0]), (air, wind));

    // Just out of reach of the near row's box (its roots 1 m out, then 2 m of sphere): nothing.
    lists.follow_air_by(reaches, &push_at(Vec3::new(-2.0, 0.0, -13.01), 2.0, None));
    assert_eq!(chunk_at(&lists, [0, 0]), (0, 0.0), "a sphere missing the box adds nothing");

    // The draught moves to the far row: it takes the bit, the near row keeps the last frame's alone.
    let before = {
        let mut field = WindField::CALM;
        assert!(field.push(crate::WindVolume::directional(Vec3::new(-2.0, 0.0, -11.5), 2.0, Vec3::X * 3.0)));
        field
    };
    lists.follow_air_by(reaches, &push_at(Vec3::new(-2.0, 0.0, -30.0), 2.0, Some(&before)));
    assert_eq!(chunk_at(&lists, [0, 0]).0, 0x0100, "the last frame's volume still reaches its velocity");
    assert_eq!(chunk_at(&lists, [0, 0]).1, 0.0, "but not this frame's pad");
    assert_eq!(chunk_at(&lists, [0, 1]).0, 0x0101);

    // No volume now or before: every chunk clears, and the next frame without walks none.
    lists.follow_air_by(reaches, &WindPush::new(&WindField::CALM, &crate::RenderSettings::default()));
    assert_eq!((chunk_at(&lists, [0, 0]), chunk_at(&lists, [0, 1])), ((0, 0.0), (0, 0.0)));
    assert!(!lists.air_held);
    cull(&mut lists, &frame(&camera, FieldSettings::default()));
    assert!(lists.draws[lists.main.clone()].iter().all(|draw| lists.blocks[draw.block as usize].air == 0));
}

/// M6 S1f: a balanced refit's halves share the casting chunks a whole draw of its new fit lists, each chunk whole in
/// one half: the first draws them in their order till half their triangles are drawn, those the trail can move
/// first; the second draws the rest at the levels the first listed them, the eye moved since, through the group that
/// holds the first half's wind.
#[test]
fn a_balanced_refits_halves_share_the_chunks_a_whole_draw_lists() {
    let settings = FieldSettings::default();
    // Eight chunks of one to three plants down the view, 20 to 41 m ahead: fifteen plants.
    let rows: Vec<Vec<FieldInstance>> =
        (0..8).map(|row| chunk_plants(-4.0, -20.0 - 3.0 * row as f32, 1 + row % 3)).collect();
    let placed = || {
        let mut lists = lists(&[true], vec![kind(4)]);
        lists.place([0, 0], &rows.iter().map(|plants| chunk(0, plants)).collect::<Vec<_>>()).unwrap();
        lists
    };
    let all = |_: &Sphere| true;
    let fit = CascadeFit::new(
        crate::shadows::fit::LightSpace::new(Vec3::Y),
        Sphere { center: Vec3::ZERO, radius: 100.0 },
        1024,
    );
    let drawn = |lists: &FieldLists| {
        let draws = &lists.draws[lists.cascades[1].clone()];
        draws.iter().map(|draw| (draw.level, draw.plants)).collect::<Vec<_>>()
    };
    let plants = |drawn: &[(u8, u32)]| drawn.iter().map(|(_, plants)| plants).sum::<u32>();
    let (near, far) = (camera(), walked(-12.0));
    let whole_frame =
        |camera| CullFrame { cascades: [None, Some(&all), None, None], ..frame(camera, settings) };
    let first_frame = |camera, reach| CullFrame {
        refit: BalancedHalves { first: Some((1, fit, 7)), second: None },
        first: Some(&all),
        trail_reach: reach,
        ..frame(camera, settings)
    };
    let second_frame = |camera| CullFrame {
        refit: BalancedHalves { first: None, second: Some((1, 7)) },
        ..whole_frame(camera)
    };

    // A whole draw at the first half's eye.
    let mut lists = placed();
    cull(&mut lists, &whole_frame(&near));
    let whole = drawn(&lists);
    assert_eq!(plants(&whole), 15);

    // The halves, the eye 12 m on by the second: the levels the first listed, every plant once.
    let mut lists = placed();
    cull(&mut lists, &first_frame(&near, None));
    let first = drawn(&lists);
    assert!(lists.kept_share && lists.held_cascade.is_none());
    assert_eq!(plants(&first), 9, "1 + 2 + 3 + 1 + 2: past half of 15, the chunk crossing the line taken");
    assert_eq!(lists.stats.card_casters, 9, "the plants it draws, not those it keeps");
    let kept: Vec<u32> = lists.share().expect("a share").rest.iter().map(|listed| listed.order).collect();
    assert_eq!(kept, [5, 6, 7]);
    cull(&mut lists, &second_frame(&far));
    assert_eq!(lists.held_cascade, Some(1));
    assert!(!lists.kept_share && lists.share().is_none());
    let second = drawn(&lists);
    assert_eq!(plants(&first) + plants(&second), plants(&whole));
    assert_eq!(lists.stats.card_casters, 6);
    let by_level = |drawn: &[(u8, u32)]| {
        let mut sums = [0u32; 4];
        drawn.iter().for_each(|&(level, plants)| sums[usize::from(level)] += plants);
        sums
    };
    assert_eq!(by_level(&[first, second].concat()), by_level(&whole), "at the first half's levels");
    // Drawn whole there, the nearer eye lists the farthest chunk a level finer.
    cull(&mut lists, &whole_frame(&far));
    assert_ne!(by_level(&drawn(&lists)), by_level(&whole));

    // The trail reaching the farthest chunk: the first half draws it, past its order.
    let mut lists = placed();
    cull(&mut lists, &first_frame(&near, Some([-5.0, -42.0, 5.0, -40.0])));
    let kept: Vec<u32> = lists.share().expect("a share").rest.iter().map(|listed| listed.order).collect();
    assert_eq!(kept, [3, 4, 5, 6], "2 (pushed) + 1 + 2 + 3: past half, then the rest");

    // A second half whose first doesn't match its serial draws nothing of the field's share.
    let mut lists = placed();
    cull(&mut lists, &first_frame(&near, None));
    let stray =
        CullFrame { refit: BalancedHalves { first: None, second: Some((1, 8)) }, ..whole_frame(&far) };
    cull(&mut lists, &stray);
    assert_eq!(lists.held_cascade, None);

    // Between the halves, a new cell placed before the kept ones in the cells' order leaves the field's turn, and
    // the second half draws its share as listed, the new cell's chunk not among it; the kept chunks' cell taken out
    // turns it (the plan then draws the refit whole).
    let mut lists = placed();
    cull(&mut lists, &first_frame(&near, None));
    let turn = lists.turn;
    let before = chunk_plants(-4.0, -30.0, 2);
    lists.place([-1, 0], &[chunk(0, &before)]).unwrap();
    assert_eq!(lists.turn, turn, "a new cell takes free ranges");
    cull(&mut lists, &second_frame(&near));
    assert_eq!((lists.held_cascade, plants(&drawn(&lists))), (Some(1), 6), "rows 5 to 7 as kept");
    let mut lists = placed();
    cull(&mut lists, &first_frame(&near, None));
    let turn = lists.turn;
    lists.place([5, 5], &[chunk(0, &before)]).unwrap();
    lists.remove([5, 5]);
    assert_eq!(lists.turn, turn, "nor one it doesn't list, placed and taken");
    lists.remove([0, 0]);
    assert_eq!(lists.turn, turn + 1, "the kept chunks' cell taken out");
}

#[test]
fn grass_arriving_before_a_tree_does_not_interrupt_its_fade_or_shadow() {
    let settings = FieldSettings::default();
    let z = -(settings.level_distances[0] as f32 - 2.0);
    let tree = chunk_plants(0.0, z, 3);
    let fit = SpotFit { position: Vec3::new(1.0, 5.0, z), ..spot_fit() };
    let view = |eye: f32, time: f64| CullFrame { time, ..frame(&walked(eye), settings) };
    let mut field = lists(&[true, false], vec![kind(4), kind(1)]);
    field.cast_reach = vec![Some((1.0, false)), None];
    field.kinds[1].ring_grass = true;
    field.place([0, 0], &[chunk(0, &tree)]).unwrap();
    cull(&mut field, &view(0.0, 10.0));
    cull(&mut field, &view(4.0, 10.1));
    assert_eq!(field.stats.chunks_fading, 1);
    let before = field.spot_casters(&fit).0;
    assert_ne!(before, 0);
    // Even identical instance bytes don't let a different kind take the tree's history.
    field.place([0, 0], &[chunk(1, &tree), chunk(0, &tree)]).unwrap();
    cull(&mut field, &view(4.0, 10.1 + CROSSFADE_SECONDS * 0.5));
    assert_eq!(field.stats.chunks_fading, 1);
    let fade = field.cells[&[0, 0]].chunks[1].fade.expect("tree still fading");
    assert_eq!(fade.since, 10.1);
    assert_eq!(field.spot_casters(&fit).0, before);
}
