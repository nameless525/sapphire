use std::collections::BTreeSet;

use super::*;
use crate::ZoneDocument;
use crate::grid::Grid;

pub(super) const GROVE: &str = include_str!("../../testdata/grove.foliage.ron");

pub(super) fn grove() -> FoliageDocument {
    FoliageDocument::from_ron(GROVE).expect("the grove reads")
}

/// Gentle ground rising east, a steep bank past x = 24 and none at all south of z = −36.
pub(super) fn ground(x: f32, z: f32) -> Option<GroundPoint> {
    if z < -36.0 {
        return None;
    }
    let (height, normal) = if x > 24.0 {
        (0.05 * x + 0.02 * z + (x - 24.0), [-1.05, 1.0, -0.02])
    } else {
        (0.05 * x + 0.02 * z, [-0.05, 1.0, -0.02])
    };
    Some(GroundPoint { height, normal })
}

/// Every plant in `cells` of `grid`, as comparable values.
fn plants(foliage: &FoliageDocument, grid: Grid, cells: &[CellCoord]) -> BTreeSet<(u32, u64, [u32; 3], u32)> {
    let mut all = BTreeSet::new();
    for &cell in cells {
        let set = scatter_set(foliage, &ground, &Surroundings::default(), grid, cell, None).expect("places");
        for run in &set.runs {
            for chunk in &set.chunks[run.first_chunk as usize..(run.first_chunk + run.chunk_count) as usize] {
                for at in chunk.first as usize..(chunk.first + chunk.count) as usize {
                    let (instance, id) = (set.instances[at], set.ids[at]);
                    let plant = (run.kind, id, instance.position.map(f32::to_bits), instance.packed);
                    assert!(all.insert(plant), "placed twice");
                }
            }
        }
    }
    all
}

/// Every clump the grove's grass places, chunk by chunk over its layers (M6 W15a: grass is never in a set),
/// each chunk judged by what the rules placed round it.
pub(super) fn clumps(foliage: &FoliageDocument) -> Vec<Placed> {
    let (mut all, mut chunk) = (Vec::new(), Vec::new());
    for z in -3..3 {
        for x in -3..3 {
            let region = chunk_region([x, z]);
            let near =
                place_rules(foliage, &ground, &Surroundings::default(), region.grown(grass_reach(foliage)));
            place_grass_chunk(
                foliage,
                &ground,
                &NoCover,
                &Surroundings::default(),
                [x, z],
                1.0,
                &near,
                &mut chunk,
            );
            all.extend_from_slice(&chunk);
        }
    }
    all
}

pub(super) fn cells_of(foliage: &FoliageDocument, grid: Grid) -> Vec<CellCoord> {
    foliage.cells(grid).expect("cells")
}

#[test]
fn the_grove_reads_and_plans_the_cells_its_layers_reach() {
    let grove = grove();
    assert_eq!(grove.kinds.len(), 3);
    let cells = cells_of(&grove, Grid { cell_size: 32.0 });
    let expected: Vec<CellCoord> = (-2..=1).flat_map(|x| (-2..=1).map(move |z| CellCoord { x, z })).collect();
    assert_eq!(cells, expected, "−40 to 40 m on a 32 m grid");
}

/// The instance is what the GPU reads: 16 bytes, its scale and yaw from its bytes.
#[test]
fn an_instance_is_sixteen_bytes_and_unpacks() {
    let instance = ScatterInstance::new([1.0, 2.0, 3.0], 64, 255, 7, 0);
    assert_eq!(
        (instance.yaw_byte(), instance.scale_byte(), instance.tint(), instance.sink()),
        (64, 255, 7, 0)
    );
    // M6 W16d: the sink byte is the last, and writing it leaves the others.
    let sunk = instance.with_sink(0xa5);
    assert_eq!((sunk.yaw_byte(), sunk.scale_byte(), sunk.tint(), sunk.sink()), (64, 255, 7, 0xa5));
    assert_eq!(sunk.with_sink(0), instance);
    assert!((instance.yaw() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!((instance.scale() - MAX_SCALE).abs() < 1e-5);
    assert!((ScatterInstance::new([0.0; 3], 0, 0, 0, 0).scale() - MIN_SCALE).abs() < 1e-6);
    let set = ScatterSet::from_placed([0, 0], vec![Placed { kind: 0, id: 9, instance }]);
    let bytes = set.to_cooked().expect("writes");
    let read = ScatterSet::read(&bytes).expect("reads");
    assert_eq!(read.instance(0), instance);
    let instances = read.instances.as_ptr() as usize;
    assert_eq!(instances % 4, 0, "aligned as the GPU reads them");
}

/// The determinism the cook leans on: each cell's set the same bytes whichever thread places it, and the same
/// plants whichever grid cuts them, since every choice is keyed by world space.
#[test]
fn placement_is_the_same_at_one_and_eight_threads_and_under_any_cut() {
    let grove = grove();
    let grid = Grid { cell_size: 32.0 };
    let cells = cells_of(&grove, grid);
    let one: Vec<AlignedVec> = cells
        .iter()
        .map(|&cell| {
            scatter_set(&grove, &ground, &Surroundings::default(), grid, cell, None)
                .expect("places")
                .to_cooked()
                .expect("writes")
        })
        .collect();
    let eight: Vec<AlignedVec> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|worker| {
                let (grove, cells) = (&grove, &cells);
                scope.spawn(move || {
                    let mine = cells.iter().enumerate().filter(|(index, _)| index % 8 == worker);
                    let made = mine.map(|(index, &cell)| {
                        (
                            index,
                            scatter_set(grove, &ground, &Surroundings::default(), grid, cell, None)
                                .expect("places")
                                .to_cooked()
                                .expect("writes"),
                        )
                    });
                    made.collect::<Vec<_>>()
                })
            })
            .collect();
        let mut made: Vec<(usize, AlignedVec)> =
            workers.into_iter().flat_map(|worker| worker.join().expect("a worker")).collect();
        made.sort_by_key(|(index, _)| *index);
        made.into_iter().map(|(_, bytes)| bytes).collect()
    });
    assert_eq!(one.len(), 16);
    for (cell, (one, eight)) in cells.iter().zip(one.iter().zip(&eight)) {
        assert_eq!(one.as_slice(), eight.as_slice(), "cell {cell:?}");
    }

    let at_32 = plants(&grove, grid, &cells);
    let wide = Grid { cell_size: 64.0 };
    let at_64 = plants(&grove, wide, &cells_of(&grove, wide));
    let fine = Grid { cell_size: 12.5 };
    let at_12 = plants(&grove, fine, &cells_of(&grove, fine));
    assert!(at_32.len() > 500, "{} plants", at_32.len());
    assert_eq!(at_32, at_64, "a 64 m cut places what a 32 m one does");
    assert_eq!(at_32, at_12, "and so does a 12.5 m one");
}

/// What the rules say holds of what they place: the spacing, the avoided distances, the clearing, the slope and
/// height, the layers' hole and the ground's end.
#[test]
fn every_rule_holds_of_its_plants() {
    let grove = grove();
    let grid = Grid { cell_size: 32.0 };
    let all = plants(&grove, grid, &cells_of(&grove, grid));
    let of = |kind: u32| -> Vec<[f32; 3]> {
        all.iter().filter(|plant| plant.0 == kind).map(|plant| plant.2.map(f32::from_bits)).collect()
    };
    let (oaks, ferns) = (of(0), of(1));
    assert!(of(2).is_empty(), "no grass in a cooked set");
    let clumps: Vec<[f32; 3]> = clumps(&grove).iter().map(|clump| clump.instance.position).collect();
    assert!(
        oaks.len() > 20 && ferns.len() > 500 && clumps.len() > 500,
        "{} {} {}",
        oaks.len(),
        ferns.len(),
        clumps.len()
    );
    let apart = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]) * (a[0] - b[0]) + (a[2] - b[2]) * (a[2] - b[2]);
    for (index, a) in oaks.iter().enumerate() {
        for b in &oaks[index + 1..] {
            assert!(apart(*a, *b) >= 16.0, "two oaks within 4 m: {a:?} {b:?}");
        }
    }
    for fern in &ferns {
        assert!(oaks.iter().all(|oak| apart(*oak, *fern) > 1.5 * 1.5), "a fern by a trunk: {fern:?}");
        let clearing = apart(*fern, [-20.0, 0.0, 20.0]) + fern[1] * fern[1];
        assert!(clearing > 36.0, "a fern in the clearing: {fern:?}");
        assert!((-1.0..=3.0).contains(&fern[1]), "a fern at {} m", fern[1]);
    }
    for clump in &clumps {
        assert!(clump[0] < 0.0 && clump[2] < 0.0, "grass off its meadow: {clump:?}");
        assert!(oaks.iter().all(|oak| apart(*oak, *clump) > 0.8 * 0.8), "grass in a trunk: {clump:?}");
    }
    for plant in oaks.iter().chain(&ferns).chain(&clumps) {
        assert!(plant[2] >= -36.0, "a plant where there's no ground: {plant:?}");
        let in_pond = (8.0..16.0).contains(&plant[0]) && (8.0..16.0).contains(&plant[2]);
        assert!(!in_pond, "a plant in the pond: {plant:?}");
    }
    assert!(oaks.iter().all(|oak| oak[0] <= 24.0), "an oak on the bank, steeper than its 30°");
    // Each rule's scales stay within its own.
    for plant in all.iter().filter(|plant| plant.0 == 0) {
        let scale = ScatterInstance { position: [0.0; 3], packed: plant.3 }.scale();
        assert!((0.79..=1.31).contains(&scale), "an oak at {scale}");
    }
}

/// IDs are a rule's name and a lattice square's: a reseed moves its plants and keeps their IDs, another rule
/// leaves them alone, and a rename makes them new.
#[test]
fn ids_are_stable() {
    let grove = grove();
    let grid = Grid { cell_size: 32.0 };
    let cells = cells_of(&grove, grid);
    let ids = |foliage: &FoliageDocument, kind: u32| -> BTreeSet<u64> {
        plants(foliage, grid, &cells).iter().filter(|plant| plant.0 == kind).map(|plant| plant.1).collect()
    };
    let oaks = ids(&grove, 0);
    let mut without_ferns = grove.clone();
    without_ferns.rules.truncate(1);
    assert_eq!(ids(&without_ferns, 0), oaks, "the ferns' rule moves no oak");
    let mut renamed = grove.clone();
    renamed.rules[0].name = "old oaks".to_owned();
    assert!(ids(&renamed, 0).is_disjoint(&oaks), "a renamed rule is a new one");
    let mut reseeded = grove.clone();
    reseeded.rules[0].seed = 4;
    let moved = ids(&reseeded, 0);
    assert!(moved.intersection(&oaks).count() > 0, "a reseed keeps the lattice's IDs where plants are kept");
}

/// The bytes a cook writes for the grove's cells, pinned: placement is integer hashing and correctly rounded
/// arithmetic, so every architecture's CI must write these (cooker rule 8).
#[test]
fn the_groves_sets_are_the_same_bytes_on_every_architecture() {
    let grove = grove();
    let grid = Grid { cell_size: 32.0 };
    let mut digest = xxhash_rust::xxh3::Xxh3::new();
    for cell in cells_of(&grove, grid) {
        digest.update(
            scatter_set(&grove, &ground, &Surroundings::default(), grid, cell, None)
                .expect("places")
                .to_cooked()
                .expect("writes")
                .as_slice(),
        );
    }
    assert_eq!(digest.digest(), 0xc8df_6f20_923d_7fd6, "if placement changed on purpose, pin this");
}

#[test]
fn a_document_the_cook_cant_place_is_refused_by_its_field() {
    type Break = fn(&mut FoliageDocument);
    let cases: [(&str, Break); 32] = [
        ("kinds[1].name", |f| f.kinds[1].name = "oak".to_owned()),
        ("kinds[1].shed", |f| f.kinds[1].shed = f.kinds[0].shed.clone()),
        ("kinds[0].shed.effect", |f| f.kinds[0].shed.as_mut().expect("the oak sheds").effect.clear()),
        ("kinds[0].shed.per_second", |f| f.kinds[0].shed.as_mut().expect("the oak sheds").per_second = 0.0),
        ("kinds[0].shed.burst", |f| {
            f.kinds[0].shed.as_mut().expect("the oak sheds").burst = MAX_SHED_BURST + 1
        }),
        ("kinds[0].shed.color", |f| {
            f.kinds[0].shed.as_mut().expect("the oak sheds").color = Some([1.2, 0.5, 0.2])
        }),
        // An impostor is a tree's alone, and a zone holds at most six (M6 W16, spec §3.4).
        ("kinds[1].impostor", |f| f.kinds[1].impostor = true),
        ("kinds", |f| {
            let oak = f.kinds[0].clone();
            f.kinds.extend((0..6).map(|index| FoliageKind { name: format!("elm{index}"), ..oak.clone() }));
        }),
        ("kinds[1].trunk", |f| f.kinds[1].trunk = Some(Trunk { radius: 0.2, height: 1.0 })),
        ("kinds[0].trunk.radius", |f| f.kinds[0].trunk = Some(Trunk { radius: 0.01, height: 3.0 })),
        ("kinds[0].trunk.height", |f| f.kinds[0].trunk = Some(Trunk { radius: 0.5, height: 0.8 })),
        ("grass[0].kind", |f| {
            f.kinds[0].trunk = Some(Trunk { radius: 0.3, height: 4.0 });
            f.grass[0].kind = "oak".to_owned();
        }),
        ("rules[0].avoid[0].names[0]", |f| {
            f.rules[0].avoid = vec![Avoid::Splines { names: vec![String::new()], distance: 1.0 }];
        }),
        ("rules[0].avoid[0].distance", |f| f.rules[0].avoid = vec![Avoid::Water { distance: 0.0 }]),
        ("grass[0].avoid[1].distance", |f| f.grass[0].avoid.push(Avoid::Water { distance: 65.0 })),
        // M6 W15a: grass placed at run time can't keep off placements, and a rule's kind isn't grass.
        ("grass[0].avoid[1]", |f| f.grass[0].avoid.push(Avoid::Placements { distance: 1.0 })),
        ("grass[0].kind", |f| f.grass[0].kind = "fern".to_owned()),
        ("layers[0].outlines[1]", |f| f.layers[0].outlines[1].truncate(2)),
        ("layers[1].outlines[0][2]", |f| f.layers[1].outlines[0][2] = [f32::NAN, 0.0]),
        ("rules[0].kind", |f| f.rules[0].kind = "elm".to_owned()),
        ("rules[0].on[0]", |f| f.rules[0].on[0] = "moor".to_owned()),
        ("rules[0].on", |f| f.rules[0].on.clear()),
        ("rules[0].per_100m2", |f| f.rules[0].per_100m2 = 2.0),
        ("rules[0].spacing", |f| f.rules[0].spacing = 0.1),
        ("rules[0].slope_degrees", |f| f.rules[0].slope_degrees = [40.0, 30.0]),
        ("rules[0].cluster.contrast", |f| f.rules[0].cluster.as_mut().expect("there").contrast = 1.5),
        ("rules[0].scale", |f| f.rules[0].scale = [0.2, 1.0]),
        ("rules[0].avoid[0].kinds[0]", |f| {
            f.rules[0].avoid = vec![Avoid::Kinds { kinds: vec!["fern".to_owned()], distance: 1.0 }];
        }),
        ("rules[1].avoid[0].distance", |f| {
            f.rules[1].avoid[0] = Avoid::Kinds { kinds: vec!["oak".to_owned()], distance: 100.0 };
        }),
        ("rules[1].avoid[1].shape", |f| {
            f.rules[1].avoid[1] =
                Avoid::Area { position: [0.0; 3], shape: ZoneShape::Sphere { radius: 0.0 } };
        }),
        ("grass[0].per_m2", |f| f.grass[0].per_m2 = 100.0),
        ("grass[0].name", |f| f.grass[0].name = "oaks".to_owned()),
    ];
    for (field, mut_document) in cases {
        let mut broken = grove();
        mut_document(&mut broken);
        let message = broken.check().expect_err(field).to_string();
        assert!(message.contains(&format!("`{field}`")), "{field}: {message}");
    }
    let unknown = GROVE.replace("seed: 3,", "seed: 3, shade: 1.0,");
    assert!(FoliageDocument::from_ron(&unknown).is_err(), "an unknown field is an error");
}

/// A trunk is its tree's capsule from its radius under the root to its height over it, at the tree's scale, and
/// only a rule places one.
#[test]
fn a_trunk_stands_from_under_its_root_to_its_height() {
    let trunk = Trunk { radius: 0.3, height: 4.0 };
    let instance = ScatterInstance::new([5.0, 1.0, -2.0], 9, 200, 0, 0);
    let scale = instance.scale();
    let capsule = trunk.capsule(instance);
    assert_eq!(capsule.radius, 0.3 * scale);
    let bottom = capsule.centre[1] - capsule.half_height - capsule.radius;
    let top = capsule.centre[1] + capsule.half_height + capsule.radius;
    assert!((bottom - (1.0 - 0.3 * scale)).abs() < 1e-5, "{bottom}");
    assert!((top - (1.0 + 4.0 * scale)).abs() < 1e-5, "{top}");
    assert_eq!([capsule.centre[0], capsule.centre[2]], [5.0, -2.0]);
    assert_eq!(trunk_name(0xab), "foliage 00000000000000ab");

    let mut grove = grove();
    assert!(!grove.has_trunks(), "the grove's oaks have none");
    grove.kinds[0].trunk = Some(trunk);
    grove.check().expect("a tree may have one");
    assert!(grove.has_trunks());
    let text = sapphire_serialize::to_ron(&grove).expect("writes");
    assert_eq!(text.matches("trunk:").count(), 1, "only the oak writes one: {text}");
    assert_eq!(FoliageDocument::from_ron(&text).expect("reads"), grove);
}

/// A vector's length, by the square root alone.
fn length(x: f32, z: f32) -> f32 {
    (x * x + z * z).sqrt()
}

/// A zone of a path, a house, a pond, a river and a sea down a bank to the west, over flat ground.
fn surroundings(footprint: Footprint) -> Surroundings {
    let zone = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (
            grid: (cell_size: 32.0),
            splines: [
                (name: "path", points: [(-30.0, 0.0, -10.0), (0.0, 0.0, -14.0), (30.0, 0.0, -10.0)]),
                (name: "rail", points: [(-30.0, 9.0, 30.0), (30.0, 9.0, 30.0)]),
            ],
            water: [
                (name: "pond", shape: Lake(outline: [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)], height: 0.5)),
                (name: "brook", shape: River(points: [(at: (-20.0, 0.5, 20.0), width: 2.0), (at: (0.0, 0.5, 20.0), width: 4.0)])),
                (name: "sea", shape: Ocean(height: -1.0)),
            ],
        ))"#,
    )
    .expect("the zone reads");
    Surroundings::new(&zone, vec![footprint])
}

/// Level ground at nought, but west of x = −32, where a bank drops into the sea.
fn shore(x: f32, _: f32) -> Option<GroundPoint> {
    let height = if x < -32.0 { -4.0 } else { 0.0 };
    Some(GroundPoint { height, normal: [0.0, 1.0, 0.0] })
}

/// A rule's plants keep their distance off the zone's path (and not off the rail it doesn't name), a house's
/// footprint, a pond, a river and the sea's shore, and do stand there when it doesn't ask them to.
#[test]
fn a_rule_keeps_off_a_spline_a_placement_and_water() {
    let house = Footprint::placed([-3.0, 0.0, -2.0], [3.0, 4.0, 2.0], [-15.0, 0.0, 5.0], 30.0, [1.0; 3]);
    let around = surroundings(house);
    let mut foliage = grove();
    foliage.layers[0].outlines = vec![vec![[-40.0, -40.0], [40.0, -40.0], [40.0, 40.0], [-40.0, 40.0]]];
    foliage.rules.truncate(1);
    foliage.grass.clear();
    let rule = &mut foliage.rules[0];
    (rule.spacing, rule.per_100m2, rule.cluster, rule.slope_degrees) = (1.0, 6.0, None, [0.0, 90.0]);
    let region = Region { min: [-40.0, -40.0], max: [40.0, 40.0] };
    let roots = |foliage: &FoliageDocument| -> Vec<[f32; 2]> {
        foliage.check().expect("checks");
        let placed = place_rules(foliage, &shore, &around, region);
        placed.iter().map(|plant| [plant.instance.position[0], plant.instance.position[2]]).collect()
    };
    let near_path = |[x, z]: [f32; 2]| (-30.0..30.0).contains(&x) && (z + 12.0).abs() < 1.5;
    let in_house = |[x, z]: [f32; 2]| length(x + 15.0, z - 5.0) < 2.0;
    let in_pond = |[x, z]: [f32; 2]| (10.0..20.0).contains(&x) && (10.0..20.0).contains(&z);
    let in_brook = |[x, z]: [f32; 2]| (-20.0..0.0).contains(&x) && (z - 20.0).abs() < 1.0;
    let at_sea = |[x, _]: [f32; 2]| x < -32.0;
    let under_rail = |[x, z]: [f32; 2]| (x.abs() < 30.0) && (z - 30.0).abs() < 1.0;
    let free = roots(&foliage);
    for (what, test) in [
        ("the path", &near_path as &dyn Fn([f32; 2]) -> bool),
        ("the house", &in_house),
        ("the pond", &in_pond),
        ("the brook", &in_brook),
        ("the sea", &at_sea),
        ("the rail", &under_rail),
    ] {
        assert!(free.iter().any(|&root| test(root)), "with nothing to keep off, plants stand in {what}");
    }

    let (path, keep_house, wet) = (2.0, 1.0, 3.0);
    foliage.rules[0].avoid = vec![
        Avoid::Splines { names: vec!["path".to_owned()], distance: path },
        Avoid::Placements { distance: keep_house },
        Avoid::Water { distance: wet },
    ];
    let kept = roots(&foliage);
    assert!(kept.len() > free.len() / 2, "{} of {}", kept.len(), free.len());
    // Pinned, so what keeps plants off (a turned footprint, a curve, a lake, a river and a shore) places the same
    // plants on every architecture CI runs.
    let placed = place_rules(&foliage, &shore, &around, region);
    let digest = xxhash_rust::xxh3::xxh3_64(format!("{placed:?}").as_bytes());
    assert_eq!(digest, 0xb797_14ef_c68a_3957, "if keeping off changed on purpose, pin this");
    // Against each thing's own geometry: the path's curve bows up to 0.59 m off its two chords here.
    let off_segment = |[x, z]: [f32; 2], a: [f32; 2], b: [f32; 2]| {
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let t = (((x - a[0]) * dx + (z - a[1]) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
        length(x - a[0] - dx * t, z - a[1] - dz * t)
    };
    for &root in &kept {
        let to_path = off_segment(root, [-30.0, -10.0], [0.0, -14.0]).min(off_segment(
            root,
            [0.0, -14.0],
            [30.0, -10.0],
        ));
        assert!(to_path > path - 0.6, "{root:?} is {to_path} m off the path");
        // Within 2 m of its middle is inside the house, so within 3 m is within its distance.
        assert!(length(root[0] + 15.0, root[1] - 5.0) >= 2.0 + keep_house, "{root:?} is in the house's yard");
        let [x, z] = root;
        let to_pond = [(10.0 - x).max(x - 20.0).max(0.0), (10.0 - z).max(z - 20.0).max(0.0)];
        assert!(length(to_pond[0], to_pond[1]) >= wet - 1e-4, "{root:?} is by the pond");
        let to_brook = off_segment(root, [-20.0, 20.0], [0.0, 20.0]);
        assert!(to_brook >= 1.0 + wet - 1e-3, "{root:?} is by the brook, at least a metre wide");
        assert!(x >= -32.0 + wet, "{root:?} is by the sea");
    }
    assert!(kept.iter().any(|&root| under_rail(root)), "a spline it doesn't name is no business of it");

    // A spline the zone hasn't is the cook's to refuse, naming it.
    foliage.rules[0].avoid = vec![Avoid::Splines { names: vec!["lane".to_owned()], distance: 1.0 }];
    let message = around.check(&foliage).expect_err("no lane").to_string();
    assert!(message.contains("`lane`") && message.contains("rules[0].avoid[0].names[0]"), "{message}");
}

/// An oriented footprint (M6 G2c): a yaw alone is the turned box's, bit for bit, whether it's a `turn` or a
/// `rotation`; a box tipped on its side lies along the ground as long as it stood tall, about its own place.
#[test]
fn a_tipped_footprint_lies_along_the_ground() {
    let (min, max, at) = ([-1.0, 0.0, -0.5], [1.0, 4.0, 0.5], [10.0, 2.0, -6.0]);
    let turned = Footprint::placed(min, max, at, 30.0, [1.0; 3]);
    assert_eq!(Footprint::oriented(min, max, at, 30.0, None, [1.0; 3]), turned);
    assert_eq!(Footprint::oriented(min, max, at, 0.0, Some([0.0, 30.0, 0.0]), [1.0; 3]), turned);
    // Tipped a quarter about X, its height (8 m, scaled) lies along +Z by the right hand, its width along X.
    let tipped = Footprint::oriented(min, max, at, 0.0, Some([90.0, 0.0, 0.0]), [1.0, 2.0, 1.0]);
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
    assert!(near(tipped.half, [1.0, 4.0]), "{tipped:?}");
    assert!(near(tipped.centre, [10.0, -2.0]), "{tipped:?}");
    assert_eq!(tipped.turn, [1.0, 0.0]);
}

#[test]
fn cooked_kinds_read_back_and_refuse_what_the_document_would() {
    let id = AssetId::from_bytes([0x30; 16]);
    let cooked = grove().cook(id, no_palettes).expect("cooks");
    // A kind opted in (the grove's one tree) names its impostor atlas's two maps, sub-assets of the document
    // (M6 W16); cover names none.
    for (kind, source) in cooked.kinds.iter().zip(&grove().kinds) {
        assert_eq!(
            kind.impostor,
            source.impostor.then(|| ImpostorAtlas::of(id, &kind.name)),
            "{}",
            kind.name
        );
    }
    assert!(cooked.kinds.iter().any(|kind| kind.impostor.is_some()));
    let bytes = cooked.to_cooked().expect("writes");
    let read = Foliage::read(&bytes).expect("reads");
    assert_eq!(read.meshes(), grove().kinds.iter().map(|kind| kind.model.mesh()).collect::<Vec<_>>());
    assert_eq!(read.kinds[0].model.to_native(), grove().kinds[0].model);
    let mut twin = cooked.clone();
    twin.kinds[1] = twin.kinds[0].clone();
    assert!(Foliage::read(&twin.to_cooked().expect("writes")).is_err(), "two kinds alike");
    let mut renamed = cooked;
    renamed.kinds[0].name = "elm".to_owned();
    assert!(Foliage::read(&renamed.to_cooked().expect("writes")).is_err(), "an ID that isn't its name's");
}

/// M6 G5: a tree's shed cooks beside its kind and reads back; a version 2 document, which can't name one, reads as
/// before with no kind shedding; and cooked kinds refuse a shed the document would.
#[test]
fn a_kinds_shed_cooks_and_a_document_without_one_reads_as_before() {
    let (grove, id) = (grove(), AssetId::from_bytes([0x30; 16]));
    let shed = Shed { effect: "falling_leaf".to_owned(), per_second: 0.4, burst: 6, color: None };
    assert_eq!(grove.kinds[0].shed, Some(shed.clone()), "the grove's oaks shed");
    assert!(grove.kinds[1..].iter().all(|kind| kind.shed.is_none()));
    let bytes = grove.cook(id, no_palettes).expect("cooks").to_cooked().expect("writes");
    let read = Foliage::read(&bytes).expect("reads");
    assert_eq!(read.kinds[0].shed.as_ref().map(ArchivedShed::to_native), Some(shed));
    assert!(read.kinds[1].shed.is_none());
    let older = GROVE.replace("version: 5,", "version: 2,").replace(
        r#"Tree("2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21"), shed: Some((effect: "falling_leaf", per_second: 0.4, burst: 6))"#,
        r#"Tree("2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21")"#,
    );
    assert!(!older.contains("shed"), "the oak's shed is taken out");
    let older = FoliageDocument::from_ron(&older).expect("a version 2 document reads");
    assert!(older.kinds.iter().all(|kind| kind.shed.is_none()));
    assert_eq!(older.rules, grove.rules, "and places as it did");
    let mut cooked = grove.cook(id, no_palettes).expect("cooks");
    cooked.kinds[1].shed = cooked.kinds[0].shed.clone();
    assert!(Foliage::read(&cooked.to_cooked().expect("writes")).is_err(), "ground cover that sheds");
    cooked.kinds[1].shed = None;
    cooked.kinds[0].shed.as_mut().expect("sheds").per_second = f32::NAN;
    assert!(Foliage::read(&cooked.to_cooked().expect("writes")).is_err(), "a rate that isn't a number");
    cooked.kinds[0].shed = grove.kinds[0].shed.clone();
    cooked.kinds[0].shed.as_mut().expect("sheds").color = Some([0.4, f32::NAN, 0.2]);
    assert!(Foliage::read(&cooked.to_cooked().expect("writes")).is_err(), "a colour that isn't a number");
}

#[test]
fn a_set_another_cook_wouldnt_write_is_refused() {
    let grove = grove();
    let set = scatter_set(
        &grove,
        &ground,
        &Surroundings::default(),
        Grid { cell_size: 32.0 },
        CellCoord { x: -1, z: -1 },
        None,
    )
    .expect("places");
    assert!(
        set.runs.len() == 2 && set.chunks.len() > 2,
        "{} runs, {} chunks",
        set.runs.len(),
        set.chunks.len()
    );
    ScatterSet::read(&set.to_cooked().expect("writes")).expect("reads");
    type Tamper = fn(&mut ScatterSet);
    let cases: [(&str, Tamper); 7] = [
        ("an ID short", |set| {
            set.ids.pop();
        }),
        ("an ID twice", |set| {
            let chunk = *set.chunks.iter().find(|chunk| chunk.count > 1).expect("a chunk of two");
            set.ids[chunk.first as usize + 1] = set.ids[chunk.first as usize];
        }),
        ("runs out of order", |set| set.runs.swap(0, 1)),
        ("a root out of its chunk", |set| set.instances[0].position[0] += CHUNK_SIZE),
        ("a root past its bounds", |set| set.chunks[0].roots_max[1] = set.chunks[0].roots_min[1] - 1.0),
        ("a chunk short", |set| set.chunks[0].count -= 1),
        ("a root not finite", |set| set.instances[1].position[2] = f32::NAN),
    ];
    for (what, tamper) in cases {
        let mut tampered = set.clone();
        tamper(&mut tampered);
        assert!(ScatterSet::read(&tampered.to_cooked().expect("writes")).is_err(), "{what}");
    }
}

/// A 64 m cell of grass at 16 a square metre, with oaks and ferns on top: about 65,000 plants, every ID
/// unique within the set (32-bit IDs would expect about half a match here), and the set reads. Grass isn't
/// cooked (M6 W15a), but a cell's worth of it in one set is what an editor's preview may hold.
#[test]
fn a_dense_cells_ids_are_unique() {
    let dense = GROVE
        .replace(
            "(name: \"meadow\", outlines: [[(-40.0, -40.0), (0.0, -40.0), (0.0, 0.0), (-40.0, 0.0)]]),",
            "(name: \"meadow\", outlines: [[(0.0, 0.0), (64.0, 0.0), (64.0, 64.0), (0.0, 64.0)]]),",
        )
        .replace("per_m2: 1.5,", "per_m2: 16.0,")
        .replace("cluster: Some((scale: 6.0, contrast: 0.8)),", "");
    let dense = FoliageDocument::from_ron(&dense).expect("the dense grove reads");
    let flat = |_: f32, _: f32| Some(GroundPoint { height: 0.0, normal: [0.0, 1.0, 0.0] });
    let around = Surroundings::default();
    let region = Region { min: [0.0, 0.0], max: [64.0, 64.0] };
    let mut placed = place_rules(&dense, &flat, &around, region.grown(grass_reach(&dense)));
    let mut grass = Vec::new();
    place_grass(&dense, 0, &flat, &NoCover, &around, region, 1.0, &placed, &mut grass);
    placed.retain(|plant| region.holds(plant.instance.position[0], plant.instance.position[2]));
    placed.append(&mut grass);
    let set = ScatterSet::from_placed([0, 0], placed);
    assert!(set.ids.len() > 60_000, "{} plants", set.ids.len());
    let unique: BTreeSet<u64> = set.ids.iter().copied().collect();
    assert_eq!(unique.len(), set.ids.len(), "IDs repeat");
    ScatterSet::read(&set.to_cooked().expect("writes")).expect("reads");
}

/// A model's foliage materials' palettes, for a cook of kinds that name none (M6 G4b): never asked.
pub(super) fn no_palettes(model: FoliageModel) -> Vec<Vec<String>> {
    panic!("no kind names a palette, so none of {model:?}'s is asked for")
}

/// M6 G4b: a kind's palette cooks, slot by slot, to where it stands in each of its model's materials, so two
/// materials holding it at different places each draw it, and a material without it (a trunk's bark, a slot of
/// another family) draws its first, whatever it holds at the name's place elsewhere; a name none holds, or one held
/// past the slots a kind resolves, is refused, naming the field; and a version 4 document, which can't name one,
/// reads with none.
#[test]
fn a_kinds_palette_cooks_to_its_place_in_each_material_and_a_bad_one_is_refused() {
    let id = AssetId::from_bytes([0x30; 16]);
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    let mut grove = grove();
    grove.kinds[1].palette = Some("autumn".to_owned());
    let fern = grove.kinds[1].model;
    // The bark holds a second palette, `dry`, where the fronds hold `autumn`: it must draw its first, not `dry`.
    let palettes = |model: FoliageModel| {
        assert_eq!(model, fern, "only the kind naming a palette asks");
        vec![names(&["default", "dry"]), names(&["default", "dry", "autumn"]), Vec::new(), names(&["autumn"])]
    };
    let cooked = grove.cook(id, palettes).expect("cooks");
    assert_eq!(cooked.kinds.iter().map(|kind| kind.palettes).collect::<Vec<_>>(), [0, 2 << 2, 0]);
    let fronds = &cooked.kinds[1];
    let drawn: Vec<u8> = (0..5).map(|slot| fronds.palette_of(slot)).collect();
    assert_eq!(
        drawn,
        [0, 2, 0, 0, 0],
        "the bark and the stone their first, the fronds and the blooms `autumn`"
    );
    let read = Foliage::read(&cooked.to_cooked().expect("writes")).expect("reads").kinds[1].palettes;
    assert_eq!(read, 2 << 2);
    assert_eq!(palette_of(u32::MAX, PALETTE_SLOTS), 0, "a slot past the sixteen draws its first");

    let refused = |materials: Vec<Vec<String>>| {
        let error = grove.cook(id, |_| materials.clone()).expect_err("refused").to_string();
        assert!(error.contains("kinds[1].palette"), "{error}");
        error
    };
    assert!(refused(vec![names(&["default", "dry"])]).contains("isn't a palette"));
    let mut far = vec![Vec::new(); PALETTE_SLOTS];
    far.push(names(&["default", "autumn"]));
    assert!(refused(far).contains("past the 16"));
    let error = refused(vec![names(&["a", "b", "c", "d", "autumn"])]);
    assert!(error.contains("past the 4"), "{error}");

    let older =
        FoliageDocument::from_ron(&GROVE.replace("version: 5,", "version: 4,")).expect("version 4 reads");
    assert!(older.kinds.iter().all(|kind| kind.palette.is_none()));
}

#[test]
fn cooked_kinds_need_dedicated_vines_and_a_bounded_number_of_tree_impostors() {
    let id = AssetId::from_bytes([0x30; 16]);
    let mut cooked = grove().cook(id, no_palettes).expect("cooks");
    let valid = |foliage: &Foliage| Foliage::read(&foliage.to_cooked().expect("writes")).is_ok();
    cooked.kinds[0].vine = true;
    assert!(!valid(&cooked));
    cooked.kinds[0].vine = false;
    cooked.kinds[1].vine = true;
    assert!(valid(&cooked));
    cooked.kinds[1].grass = true;
    assert!(!valid(&cooked));
    cooked.kinds[1].grass = false;
    cooked.kinds[1].impostor = Some(ImpostorAtlas::of(id, "fern"));
    assert!(!valid(&cooked));
    cooked.kinds.truncate(1);
    for index in 1..=MAX_IMPOSTOR_KINDS {
        let mut tree = cooked.kinds[0].clone();
        tree.name = format!("oak_{index}");
        tree.id = Name::new(&tree.name).as_u64();
        tree.impostor = Some(ImpostorAtlas::of(id, &tree.name));
        cooked.kinds.push(tree);
        assert_eq!(valid(&cooked), index < MAX_IMPOSTOR_KINDS);
    }
}

#[test]
fn point_bounds_are_finite_and_chunk_order_restarts_only_between_kinds() {
    let plant =
        |kind, id, x| Placed { kind, id, instance: ScatterInstance::new([x, 0.0, 0.0], 0, 128, 0, 0) };
    let set =
        ScatterSet::from_placed([0, 0], vec![plant(0, 1, 0.0), plant(0, 2, CHUNK_SIZE), plant(1, 3, 0.0)]);
    let valid = |set: &ScatterSet| ScatterSet::read(&set.to_cooked().expect("writes")).is_ok();
    assert!(valid(&set));
    let mut bad = set.clone();
    bad.chunks[0].roots_min[0] = f32::NEG_INFINITY;
    assert!(!valid(&bad));
    let mut bad = set.clone();
    bad.chunks[0].roots_max[0] = f32::INFINITY;
    assert!(!valid(&bad));
    for x in [0.0, -CHUNK_SIZE] {
        let mut bad = set.clone();
        let pos = [x, 0.0, 0.0];
        bad.instances[1].position = pos;
        bad.chunks[1].roots_min = pos;
        bad.chunks[1].roots_max = pos;
        bad.chunks[1].coord = chunk_of(pos);
        assert!(!valid(&bad));
    }
    let mut bad = set;
    bad.chunks[0].coord[0] = i32::MIN;
    assert!(!valid(&bad));
}
