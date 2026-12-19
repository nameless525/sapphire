//! The nature zone's documents, generated but not cooked: its simulation half is the code's, its ground flat
//! where the fight stands, its walks on land, and what each preset scatters.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use sapphire_synthetic_zone::nature::land::from_outline;
use sapphire_zone::terrain::{CookedTerrainField, TileFile};
use sapphire_zone::water::{WaterShape, WaterSurface};

use sapphire_zone::foliage::FoliageDocument;

use super::*;
use crate::zone::look_rule;

/// The repository's `bench/nature/`.
fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/nature")
}

fn document() -> BenchNature {
    read_document(&dir().join("nature.ron")).unwrap()
}

#[test]
fn sampled_land_keeps_exact_heights_and_gradients_across_edges() {
    let mut land = Land::DIRECT;
    let [w, h] = simulation::HALF_EXTENT;
    for at in [
        [-w, -h],
        [w, h],
        [-w, h],
        [w, -h],
        [w - 1.0, 0.0],
        [0.0, -h + 1.0],
        [w + 1.0, -h],
        [-w - 1.0, h],
        [0.0, h + 1.0],
        [0.0, -h - 1.0],
        [64.0_f32.next_down(), -0.125],
        [-w - 0.125, 4.5],
        [0.0, 0.0],
        [-0.0, 0.0],
        [584.0, 520.0],
    ] {
        let column = (at[0] / simulation::CELL_SIZE).floor() as i32;
        land.sample_column(column.clamp(land::CELLS.min[0], land::CELLS.max[0]), 8);
        assert_eq!(land.height(at).to_bits(), land::height(at).to_bits(), "{at:?}");
        assert_eq!(crown(&land, at).to_bits(), crown(&Land::DIRECT, at).to_bits(), "{at:?}");
        for step in [SPACING, 4.0, 8.0] {
            assert_eq!(
                land.normal(at, step).map(f32::to_bits),
                Land::DIRECT.normal(at, step).map(f32::to_bits),
                "{at:?} step {step}"
            );
        }
    }
}

#[test]
fn adjacent_columns_keep_the_full_reach_of_the_mesh_and_tint_at_their_seam() {
    for quads in [8, 16] {
        let mut land = Land::DIRECT;
        let step = simulation::CELL_SIZE / quads as f32;
        let reach = CURVE_REACH.max(step) as i32;
        for cell_x in [-1, 0] {
            land.sample_column(cell_x, quads);
            for x in -reach..=reach {
                assert!(land.columns.contains(&x));
                let half = simulation::HALF_EXTENT[1];
                for z in [-half, -1.0, 0.0, 35.0, half] {
                    let at = [x as f32, z];
                    assert_eq!(land.height(at).to_bits(), land::height(at).to_bits(), "{at:?}");
                }
            }
        }
    }
}

type Fixture = (BTreeMap<String, Source>, ZoneDocument);

/// Read-only checks share the repository's full terrain and zone for each preset. Tests of
/// repeatability use [`generate_fresh`] for an independent second run.
fn generated(preset: Preset) -> (&'static BTreeMap<String, Source>, &'static ZoneDocument) {
    static FIXTURES: [OnceLock<Fixture>; Preset::ALL.len()] = [const { OnceLock::new() }; Preset::ALL.len()];
    let (sources, zone) = FIXTURES[preset as usize].get_or_init(|| generate_fresh(preset));
    (sources, zone)
}

/// What a preset generates, by path, and its zone read back.
fn generate_fresh(preset: Preset) -> Fixture {
    let sources: BTreeMap<String, Source> = generate(&dir(), preset, Cook::Desktop)
        .unwrap()
        .into_iter()
        .map(|source| (source.path.clone(), source))
        .collect();
    let zone = sapphire_serialize::from_ron(std::str::from_utf8(&sources[ZONE].bytes).unwrap()).unwrap();
    (sources, zone)
}

/// The terrain's field a cook builds from the generated tiles: as `zone::terrain`'s cook does, each tile read
/// and checked, by ascending cell.
fn cooked_field(sources: &BTreeMap<String, Source>, zone: &ZoneDocument) -> CookedTerrainField {
    let by_id: BTreeMap<AssetId, &Source> =
        sources.values().map(|source| (asset_id(PART, &source.path), source)).collect();
    let document_id = zone.terrain.expect("the zone names its terrain");
    let text = std::str::from_utf8(&by_id[&document_id].bytes).unwrap();
    let document = TerrainDocument::from_ron(text).unwrap();
    let side = document.check_grid(zone.grid).unwrap();
    let tiles: Vec<_> = document
        .tiles_by_cell()
        .into_iter()
        .map(|(cell, id)| {
            let tile = TileFile::read(&by_id[&id].bytes).unwrap();
            // Six layers: the five grounds and the walks' worn path (M6 W22b).
            tile.check(side, zone.grid.cell_size, 6).unwrap();
            (cell, tile)
        })
        .collect();
    CookedTerrainField::of_tiles(side, document.heights, tiles.iter().map(|(cell, tile)| (*cell, tile)))
}

/// The generated document's simulation half is `sapphire_synthetic_zone::nature`'s at every preset, so one
/// replay of the clearing's fight plays on any: its document's fields, and the terrain's field a cook builds from
/// the generated tiles, the same bytes as the one the code builds (M6 W13a); and the IDs the code gives the files
/// the generator writes are the generator's.
#[test]
fn the_zones_simulation_is_the_codes() {
    let code = simulation::simulation();
    let field = code.terrain.clone().expect("the code's zone stands on terrain");
    for preset in [Preset::Ci, Preset::Budget] {
        let (sources, zone) = generated(preset);
        // The terrain's field is the cook's, and the surfaces (presentation) name its layers, so both go.
        let mut document =
            ZoneDocument { terrain: None, surfaces: None, ..zone.clone() }.simulation().unwrap();
        let cooked = cooked_field(sources, zone);
        assert!(cooked == field, "{preset}: the cook's field isn't the code's");
        document.terrain = Some(cooked);
        assert!(document == code, "{preset}: the simulation half isn't the code's");
        assert_eq!(sources[ENCOUNTER].bytes, document_bytes(&simulation::encounter()), "{preset}");
        assert_eq!(sources[COLLIDERS].bytes, document_bytes(&simulation::colliders()), "{preset}");
        assert_eq!(asset_id(PART, ENCOUNTER), simulation::encounter_id());
        assert_eq!(zone.colliders, Some(asset_id(PART, COLLIDERS)));
        assert_eq!(asset_id(PART, COLLIDERS), simulation::colliders_id());
    }
}

/// The ground is flat at 0 over the clearing's collided square, where the fight stands, and every water body's
/// surface lies over its bed: the terrain sinks under the lake, the river and the frozen pond.
/// The water's beds lie on the terrain now the zone names it (W3a's bed, W13a): on the colliders alone the lake's
/// info texture reads 10,556 of its 15,300 texels as deep (no floor), the clearing's box nowhere near the water;
/// on the terrain none of the lake's do, and of the river's and the frozen pond's at most one in a thousand (the
/// river's 8 of 55,695, where its ends meet the terrain's).
#[test]
fn the_waters_beds_lie_on_the_terrain() {
    use crate::cook::Cook;
    use crate::zone::water::{self as drawn, WaterGround};
    let bodies = simulation::water();
    let field = land::terrain_field();
    let sizes = drawn::sizes(&bodies, Cook::Desktop).unwrap();
    let deep = |ground: WaterGround<'_>, index: usize, sizes| {
        let mesh = drawn::cook(&bodies[index], ground, sizes).expect("cooks");
        let texels = &mesh.info.texels;
        (
            texels
                .iter()
                .filter(|texel| {
                    sapphire_zone::water::drawn::read(**texel)[0] == sapphire_zone::water::drawn::MAX_DEPTH
                })
                .count(),
            texels.len(),
        )
    };
    assert_eq!(bodies.len(), 4, "the lake, the river, the frozen pond and the sea");
    // The sea (M6 H1b) has no cooked mesh, so no bed: the grid draws it.
    assert!(sizes[3].is_none());
    for (index, body) in bodies.iter().enumerate().take(3) {
        let sizes = sizes[index].expect("every body but the sea has its sizes");
        let (before, texels) = deep(WaterGround::NONE, index, sizes);
        let (after, _) = deep(WaterGround { colliders: None, terrain: Some(&field) }, index, sizes);
        eprintln!(
            "body {index}'s deep texels: {before} of {texels} on the colliders alone, {after} on the terrain"
        );
        if matches!(body.shape, WaterShape::Lake { .. }) {
            assert!(before > texels / 2, "{before} of {texels} deep with no floor");
            assert_eq!(after, 0, "the lake: {after} of {before} still deep on the terrain");
        }
        assert!(after * 1_000 <= texels, "body {index}: {after} of {texels} still deep on the terrain");
    }
}

/// The info texture's texels are 8 bytes since M6 H8a (four half floats), twice W3a's, and every body still fits at
/// its cook's texel: the lake, the river and the frozen pond at 1 m on the desktops and 2 m on the phones (the river
/// once more where its length passes the most a side holds, as before), inside the zone's budget; the sea's coast in the room they leave, doubled only for its length, as before, which the counts' `water
/// info bytes` reads. Printed: each body's bytes on each cook, for the hand-back.
#[test]
fn every_body_keeps_its_texel_in_the_info_budget() {
    use crate::cook::Cook;
    use crate::zone::water::{self as drawn, WaterGround};
    let bodies = simulation::water();
    let field = land::terrain_field();
    let ground = WaterGround { colliders: None, terrain: Some(&field) };
    for cook in [Cook::Desktop, Cook::Mobile] {
        let sizes = drawn::sizes(&bodies, cook).unwrap();
        let mut total = 0;
        for (index, body) in bodies.iter().enumerate().take(3) {
            let sizes = sizes[index].expect("a lake or a river has its sizes");
            let info = drawn::cook(body, ground, sizes).expect("cooks").info;
            let bytes = info.texels.len() as u64 * drawn::TEXEL_BYTES;
            eprintln!(
                "{} on {cook:?}: {bytes} bytes at {} m, {} by {}",
                body.name, sizes.texel, info.width, info.height
            );
            // Only a side past the most a texture holds doubles a texel here, never the budget.
            let longest = info.width.max(info.height);
            assert!(
                sizes.texel == drawn::texel(cook)
                    || 2 * longest + 2 > sapphire_zone::water::drawn::MAX_INFO_SIDE,
                "{} on {cook:?} doubled for the budget: {} m",
                body.name,
                sizes.texel
            );
            total += bytes;
        }
        let room = drawn::sea_room(&bodies, cook).unwrap();
        let coast = drawn::cook_sea(&bodies[3], ground, cook, room).info;
        let bytes = coast.texels.len() as u64 * drawn::TEXEL_BYTES;
        eprintln!("the sea on {cook:?}: {bytes} bytes at {} m, in {room}", coast.texel);
        let longest = coast.width.max(coast.height);
        assert!(
            coast.texel == drawn::texel(cook) || 2 * longest + 2 > sapphire_zone::water::drawn::MAX_INFO_SIDE,
            "the coast doubled for the budget: {} m on {cook:?}",
            coast.texel
        );
        assert!(total + bytes <= drawn::info_budget(cook), "{total} and {bytes} on {cook:?}");
    }
}

#[test]
fn the_ground_is_flat_under_the_fight_and_sinks_under_the_water() {
    let land = Land::DIRECT;
    let [x, z] = simulation::CLEARING;
    let half = simulation::FLAT_HALF;
    for step in 0..=16 {
        for across in 0..=16 {
            let at = [x - half + step as f32 * half / 8.0, z - half + across as f32 * half / 8.0];
            assert_eq!(land.height(at), 0.0, "the clearing at {at:?}");
        }
    }
    let (lake, _) = simulation::LAKE;
    let (pond, _) = simulation::POND;
    for middle in [lake, pond, [300.0, -220.0], [380.0, -60.0]] {
        assert!(land.water_reach(middle) < 0.0, "{middle:?} is in water");
        assert!(land.height(middle) < simulation::WATER_HEIGHT - 1.0, "the bed at {middle:?}");
    }
    // The ground meets each lake's surface at its outline, the polygon its volume is (along its edges too, not
    // only at its corners), and rises past it: no trench under the drawn surface. Where the river runs into the
    // lake, the edge is the river's water, and the ground is under it.
    let mut shores = 0;
    for body in simulation::water() {
        let WaterShape::Lake { outline, height } = &body.shape else { continue };
        for (k, &corner) in outline.iter().enumerate() {
            let next = outline[(k + 1) % outline.len()];
            for at in [corner, [(corner[0] + next[0]) * 0.5, (corner[1] + next[1]) * 0.5]] {
                assert!(from_outline(at, outline).abs() < 1e-3, "{}: {at:?} is its edge", body.name);
                if land.water_reach(at) < -1e-3 {
                    continue;
                }
                assert!((land.height(at) - height).abs() < 1e-3, "{}: the shore at {at:?}", body.name);
                shores += 1;
            }
        }
    }
    assert!(shores > 50, "{shores} shore points");
}

/// Every walk stays on land, clear of every liquid body's edge, inside the zone; beside ice, which nobody wades
/// into, a walk may stand at the edge (the `pond` view, M6 V6); the nature walk ends in the clearing, where the
/// fight is; each rail is laid at most [`WALK_STEP`] apart at the terrain's height.
#[test]
fn the_walks_keep_to_land_and_the_nature_walk_ends_in_the_clearing() {
    let nature = document();
    let land = Land::DIRECT;
    let (_, zone) = generated(Preset::Ci);
    let bodies = simulation::water();
    let reach = |at: [f32; 2], frozen: bool| {
        bodies
            .iter()
            .filter(|body| (body.surface == WaterSurface::Frozen) == frozen)
            .map(|body| land::body_reach(at, body))
            .fold(f32::MAX, f32::min)
    };
    for walk in &nature.walks {
        let rail = &zone.splines.iter().find(|spline| spline.name == walk.name).unwrap().points;
        for pair in rail.windows(2) {
            let (a, b) = ([pair[0][0], pair[0][2]], [pair[1][0], pair[1][2]]);
            assert!(distance(a, b) <= WALK_STEP + 1e-3, "{}", walk.name);
            assert_eq!(pair[0][1], land.height(a) + walk.lift);
            for t in 0..=4 {
                let at = [a[0] + (b[0] - a[0]) * t as f32 / 4.0, a[1] + (b[1] - a[1]) * t as f32 / 4.0];
                assert!(reach(at, false) > WATER_CLEAR, "{} is in the water at {at:?}", walk.name);
                assert!(reach(at, true) > 0.0, "{} is on the ice at {at:?}", walk.name);
            }
        }
    }
    let end = *zone.splines.iter().find(|spline| spline.name == WALK).unwrap().points.last().unwrap();
    let [x, z] = simulation::CLEARING;
    assert!((end[0] - x).abs() < simulation::FLAT_HALF && (end[2] - z).abs() < simulation::FLAT_HALF);
    let length: f32 = nature.walks[0].points.windows(2).map(|leg| distance(leg[0], leg[1])).sum();
    assert!((700.0..900.0).contains(&length), "the nature walk is {length} m");
}

/// The named areas are the row's: a forest block of 1 to 2 km², the coast, the cave, the valley and the frozen
/// pond, which holds the frozen body; the forest keeps its marker, and the forest's trees stand only in the forest.
#[test]
fn the_named_areas_are_reserved() {
    let nature = document();
    let names: Vec<&str> = nature.areas.iter().map(|area| area.name.as_str()).collect();
    assert_eq!(names, ["forest", "coast", "cave", "valley", "frozen_pond"]);
    let forest = &nature.areas[0];
    let (min, max) = (forest.land().min, forest.land().max);
    let square_km = (max[0] - min[0]) * (max[1] - min[1]) / 1e6;
    assert!((1.0..=2.0).contains(&square_km), "the forest block is {square_km} km²");
    assert!(nature.areas.iter().filter(|area| area.forest).count() == 1 && forest.forest);
    let (pond, _) = simulation::POND;
    assert!(nature.areas[4].contains(pond));
    let (_, zone) = generated(Preset::Ci);
    let placed = |prefab: &str| {
        let id = asset_id(PART, prefab);
        zone.placements.iter().filter(move |placement| placement.prefab == id)
    };
    // The forest's marker alone, which G10's vines hang on (M6 W22: the coast's, the valley's and the pond's gone,
    // and the river's rock drawn as a stone); the cave's mound has the cave (M6 V3).
    let markers: Vec<_> = placed(MARKER_PREFAB).collect();
    assert_eq!(markers.len(), 1, "the forest's marker alone");
    assert!(nature.areas[0].contains([markers[0].at[0], markers[0].at[2]]));
    assert_eq!(placed(CAVE_PREFAB).count(), 1);
    // And the pit's lining under the terrain's cut (M6 W13c), in the cave's area.
    let lining: Vec<_> = placed(PIT_PREFAB).collect();
    assert_eq!(lining.len(), 1);
    assert!(nature.areas[2].contains([lining[0].at[0], lining[0].at[2]]));
    // Then the walk lamps (M6 V10b, V10c): a head, a post and a footing each; and the scale cues (M6 W22b), two ruins
    // and the fences' posts and rails.
    let cues =
        [cues::RUIN_WALL_PREFAB, cues::RUIN_ARCH_PREFAB, cues::FENCE_POST_PREFAB, cues::FENCE_RAILS_PREFAB]
            .map(|prefab| placed(prefab).count());
    assert_eq!(
        zone.placements.len() - 3 * placed(LAMP_PREFAB).count() - cues.iter().sum::<usize>(),
        3,
        "the forest's marker, the cave and the lining"
    );
    assert_eq!(cues[..2], [1, 1], "a ruin each");
}

/// The walk's lamps' heads (M6 V10b): one glowing cube about each walk lamp's light, its glow all the time of day's
/// emission key's, so the day's 0.08 keeps it under bloom's threshold (1.0 at 13:00, before exposure's -0.2) and
/// the night's 1 lifts it well past bloom's 0.75 at exposure +0.8: glare's star by night (M6 V15), none by day. Its
/// housing is dark, so by day it reads as a dark head with a dim glow, never a white square in the sun.
#[test]
fn each_walk_lamp_hangs_a_glowing_head_lit_by_night_alone() {
    let (sources, zone) = generated(Preset::Ci);
    let lamp = asset_id(PART, LAMP_PREFAB);
    let heads: Vec<[f32; 3]> = zone
        .placements
        .iter()
        .filter(|placement| placement.prefab == lamp)
        .map(|placement| placement.at)
        .collect();
    let lamps: Vec<[f32; 3]> =
        zone.lights.iter().filter(|light| light.at_night).map(|light| light.position).collect();
    assert!(lamps.len() > 4, "the walk's lamps: {}", lamps.len());
    assert_eq!(heads, lamps, "a head about each lamp's light");
    assert!(sources.contains_key(LAMP_PREFAB) && sources.contains_key(LAMP_HEAD_MATERIAL));
    let [(size, at, slot), ..] = lamp_pieces();
    assert_eq!((size, at, slot), ([LAMP_HEAD; 3], [0.0; 3], "glow"), "the head is the cube about the light");
    let material = lamp_head_material();
    material.validate().unwrap();
    assert_eq!(material.emission_steady, 0.0, "all of it keyed");
    assert!(
        material.base_color[..3].iter().all(|&channel| channel < 0.2),
        "a dark housing: {:?}",
        material.base_color
    );
    let brightest =
        |key: f32, stops: f32| material.emission.iter().fold(0.0_f32, |a, &b| a.max(b)) * key * stops.exp2();
    assert!(brightest(0.08, -0.2) < 0.5 * 1.0, "by day: {}", brightest(0.08, -0.2));
    assert!(brightest(1.0, 0.8) > 4.0 * 0.75, "by night: {}", brightest(1.0, 0.8));
}

/// Every walk lamp stands on something (M6 V10c; V10 hung lights with no post, and V10b's heads floated): an arm
/// reaches from over its head to the top of a post beyond the light from the walk, outside the spot's cone of V10's
/// inner 26° at the ground, which rises from under the land's height there (`land::height`, so a change to the land
/// moves it) to the arm; a footing about its foot shows above the ground at each corner, however it slopes. No lamp
/// stands on the clearing's fight ground, and no walk's rail passes within 1.5 m of a post, so none needs a collider;
/// none is dropped for it either (the ones there slide to a clear spot), and two with beams stand by the clearing,
/// the `all` walk's. Nothing
/// but the head's core glows.
#[test]
fn each_walk_lamp_stands_on_a_post_beyond_its_light_from_the_walk() {
    let (sources, zone) = generated(Preset::Ci);
    let nature = document();
    let land = Land::DIRECT;
    let rail = &nature.walks.iter().find(|walk| walk.name == WALK).unwrap().points;
    // The nearest any point of `points` is to `at`, seen from above.
    let off = |points: &[[f32; 2]], at: [f32; 2]| {
        points.windows(2).map(|leg| segment(at, leg[0], leg[1]).1).fold(f32::INFINITY, f32::min)
    };
    let pieces = lamp_pieces();
    assert!(pieces[1..].iter().all(|&(_, _, slot)| slot == "iron"), "iron but the core");
    let (arm, arm_at, _) = pieces[4];
    assert!(
        arm_at[0] - 0.5 * arm[0] <= 0.0 && arm_at[0] + 0.5 * arm[0] >= LAMP_POST_OUT,
        "the arm reaches the post"
    );
    assert!((arm_at[1] + 0.5 * arm[1] - LAMP_ARM_TOP).abs() < 1e-5, "the post ends at the arm's top");
    let [(post, post_at, _)] = lamp_post_pieces();
    assert_eq!((post_at[1] - 0.5 * post[1], post_at[1] + 0.5 * post[1]), (0.0, 1.0), "a metre from its foot");
    let [(footing, footing_at, _)] = lamp_foot_pieces();
    let of = |path: &str| {
        let id = asset_id(PART, path);
        zone.placements.iter().filter(move |placement| placement.prefab == id).collect::<Vec<_>>()
    };
    let (heads, posts, feet) = (of(LAMP_PREFAB), of(LAMP_POST_PREFAB), of(LAMP_FOOT_PREFAB));
    // A lamp every LAMP_SPACING of the walk, none dropped: those the clearing or another walk would meet slide to a
    // clear spot.
    let length: f32 = rail.windows(2).map(|leg| distance(leg[0], leg[1])).sum();
    let places = (length / LAMP_SPACING).floor() as usize + 1;
    assert!(
        heads.len() == places && posts.len() == places && feet.len() == places,
        "{} of {places}",
        heads.len()
    );
    // The clearing's edges keep their lamps, and their beams (the `all` walk's, M6 W1b).
    let by_the_clearing = zone
        .lights
        .iter()
        .filter(|light| {
            let [x, _, z] = light.position;
            let far = (x - simulation::CLEARING[0]).abs().max((z - simulation::CLEARING[1]).abs());
            light.beam.is_some() && far < simulation::FLAT_HALF + 12.0
        })
        .count();
    assert!(by_the_clearing >= 2, "{by_the_clearing} beams by the clearing");
    let inner = 26f32.to_radians().tan();
    for ((head, upright), footing_placed) in heads.iter().zip(&posts).zip(&feet) {
        let light = head.at;
        let [x, foot, z] = upright.at;
        let ground = land.height([x, z]);
        assert!(
            foot < ground - 0.1,
            "the post at {:?} meets the ground: its foot {foot}, the ground {ground}",
            [x, z]
        );
        let top = foot + upright.scale[1];
        assert!((top - (light[1] + LAMP_ARM_TOP)).abs() < 1e-3, "the post reaches the arm: {top}");
        assert_eq!((upright.scale[0], upright.scale[2]), (1.0, 1.0));
        // Where the head's turn takes the arm's far end: the post.
        let reach = head.orientation() * glam::Vec3::new(LAMP_POST_OUT, 0.0, 0.0);
        assert!((light[0] + reach.x - x).abs() < 1e-3 && (light[2] + reach.z - z).abs() < 1e-3);
        // Beyond the light from the walk, by about the arm's reach (less where the walk turns by a lamp), and
        // outside V10's inner cone on its way down to the ground.
        let (post_off, light_off) = (off(rail, [x, z]), off(rail, [light[0], light[2]]));
        assert!(
            post_off > light_off + 0.5 * LAMP_POST_OUT && post_off < light_off + LAMP_POST_OUT + 0.01,
            "the post {post_off} m from the walk, the light {light_off} m"
        );
        let near = distance([x, z], [light[0], light[2]]) - 0.5 * LAMP_POST_WIDTH;
        assert!(near > inner * (light[1] - ground), "the post at {near} m stands in the inner cone");
        // The footing about the foot, on the ground; at each of its corners the ground lies between its bottom and
        // a hand under its top, so it neither floats nor sinks from sight, however the ground slopes under it.
        assert_eq!(footing_placed.at, [x, ground, z]);
        let turned = footing_placed.orientation();
        let (bottom, top) = (footing_at[1] - 0.5 * footing[1], footing_at[1] + 0.5 * footing[1]);
        let half = 0.5 * footing[0];
        for [cx, cz] in [[-half, -half], [half, -half], [-half, half], [half, half]] {
            let corner = |y: f32| glam::Vec3::from(footing_placed.at) + turned * glam::Vec3::new(cx, y, cz);
            let (low, high) = (corner(bottom), corner(top));
            let under = land.height([high.x, high.z]);
            assert!(
                low.y < under - 0.05 && high.y > under + 0.15,
                "the footing at {:?}: a corner's ground {under} against {} to {}",
                [x, z],
                low.y,
                high.y
            );
        }
        let up = turned * glam::Vec3::Y;
        assert!(up.y > 0.95, "the footing leans {up}");
        // Off the fight's ground, and out of every walk's way.
        assert!(!on_the_clearing([x, z]) && !on_the_clearing([light[0], light[2]]));
        for walk in &nature.walks {
            assert!(
                off(&walk.points, [x, z]) > LAMP_WALK_CLEAR,
                "the {} walk passes the post at {:?}",
                walk.name,
                [x, z]
            );
        }
    }
    assert!(sources.contains_key(LAMP_IRON_MATERIAL));
    let iron = lamp_iron_material();
    iron.validate().unwrap();
    assert_eq!(iron.emission, [0.0; 3], "the iron doesn't glow");
}

/// The walk lamps' light (M6 V10c): about the district lanterns' brightness, warmer than V10's, and soft from near
/// its axis to the outer angle, its beams as bright as V10's at strength 1 (colour × intensity × strength by
/// luminance), so the beams' order for the cap is unchanged; its head glows its colour at V10b's luminance, so bloom
/// and glare see it as before; the pool's falloff is the renderer's GPU
/// test's (`terrain::the_walk_lamps_pool_fades_into_the_ground_warm`).
#[test]
fn the_walk_lamps_light_is_soft_warm_and_its_beams_as_bright_as_before() {
    let (_, zone) = generated(Preset::Ci);
    let lamps: Vec<_> = zone.lights.iter().filter(|light| light.at_night).collect();
    assert!(lamps.len() > 4);
    let v10 = luminance([8.0, 5.76, 3.36]);
    let glow = lamp_head_material().emission;
    assert!(
        (luminance(glow) / luminance([3.0, 2.16, 1.26]) - 1.0).abs() < 1e-5,
        "the head as bright: {glow:?}"
    );
    for light in lamps {
        let LightShape::Spot { inner_degrees, outer_degrees, shadow, .. } = light.shape else {
            panic!("a spot")
        };
        assert!(inner_degrees < 0.2 * outer_degrees && !shadow, "soft from near the axis: {inner_degrees}");
        let [r, g, b] = light.color;
        assert!(r > g && g > b && r / g > 2.4, "amber: {:?}", light.color);
        let tint = glow.map(|channel| channel / glow[0]);
        assert!(
            tint.iter().zip(light.color).all(|(a, b)| (a - b / r).abs() < 1e-5),
            "the head glows its light: {tint:?}"
        );
        assert!(light.intensity <= 2.5, "about a district lantern's: {}", light.intensity);
        if let Some(beam) = &light.beam {
            let now = luminance(light.color) * light.intensity * beam.strength;
            assert!((now / v10 - 1.0).abs() < 1e-5, "the beam's light {now} against V10's {v10}");
            assert!(beam.strength <= sapphire_zone::beams::MAX_STRENGTH);
        }
    }
}

/// What each preset scatters: the budget's denser than `ci`'s, every tree one of the trees part's models, and
/// a tile a cell; no tree stands in the water or on the clearing's flat ground.
#[test]
fn a_preset_scatters_trees() {
    let nature = document();
    let land = Land::DIRECT;
    let count = |zone: &ZoneDocument, mesh: &dyn Fn(AssetId) -> bool| {
        zone.instances.iter().filter(|i| mesh(i.mesh)).count()
    };
    let trees: Vec<AssetId> = nature
        .trees
        .iter()
        .flat_map(|kind| {
            kind.ages.iter().map(move |age| asset_id("trees", &format!("{0}/{0}_{age}.glb", kind.species)))
        })
        .collect();
    let mut counted = Vec::new();
    for preset in [Preset::Ci, Preset::Budget] {
        let (sources, zone) = generated(preset);
        let tiles =
            sources.keys().filter(|path| path.starts_with("terrain/") && path.ends_with(".glb")).count();
        assert_eq!(tiles, 32 * 20, "{preset}");
        let tree_count = count(zone, &|mesh| trees.contains(&mesh));
        let floating = zone.instances.iter().filter(|instance| instance.floats.is_some()).count();
        // The far ring's sectors and the rocks (M6 W22), each placed once.
        let ring = ring::pieces().len();
        let rocks = simulation::ROCKS.len();
        assert_eq!(
            zone.instances.len(),
            tiles + tree_count + floating + ring + rocks,
            "{preset}: nothing else"
        );
        for instance in zone.instances.iter().filter(|i| trees.contains(&i.mesh)) {
            let at = [instance.at[0], instance.at[2]];
            assert!(land.water_reach(at) > WATER_CLEAR, "{preset}: {at:?}");
            let [x, z] = simulation::CLEARING;
            assert!((at[0] - x).abs().max((at[1] - z).abs()) > simulation::FLAT_HALF, "{preset}: {at:?}");
            // The forest block's plants are its foliage document's (M6 G2b).
            assert!(!nature.areas.iter().any(|area| area.forest && area.contains(at)), "{preset}: {at:?}");
        }
        counted.push(tree_count);
    }
    let [ci_trees, budget_trees] = counted[..] else { unreachable!() };
    assert!(ci_trees > 300 && budget_trees > 2 * ci_trees, "{ci_trees} against {budget_trees}");
}

#[test]
fn shed_tints_start_at_the_atlas_fill_in_linear_light() {
    let nature = document();
    let forest = forest::document(&nature, *nature.presets.get(Preset::Ci));
    for species in ["broadleaf", "blossom", "conifer", "willow"] {
        let path = dir().join(format!("../trees/species/{species}.tree.ron"));
        let tree = tree::read(&path).unwrap();
        let tint = tree::color(&tree.leaves.fill).unwrap().to_array();
        let sheds = matches!(species, "broadleaf" | "blossom");
        let kinds = forest.kinds.iter().filter(|kind| kind.name.starts_with(species));
        let mut ages = 0;
        for kind in kinds {
            if sheds {
                assert_eq!(kind.shed.as_ref().unwrap().color, Some(tint), "{}", kind.name);
            } else {
                assert!(kind.shed.is_none(), "{}", kind.name);
            }
            ages += 1;
        }
        assert_eq!(ages, 3, "{species}");
    }
}

/// Every effect the forest's trees shed (M6 G5) is mesh particles in banded light and nothing else: the two families
/// a trip into a zone with plants warms before its foliage can be read, which names them (`Content::zone_draws`, M6
/// N16, line 51). A shed of sprites, strips, stateless particles, mesh layers, decals or bends would build on its first
/// fall after a trip; a load declares them by name.
#[test]
fn what_the_forest_sheds_is_banded_mesh_particles_alone() {
    let nature = document();
    let read = forest::document(&nature, *nature.presets.get(Preset::Ci));
    let library = sapphire_vfx::EffectLibrary::default_effects();
    let mut sheds: Vec<&str> =
        read.kinds.iter().filter_map(|kind| Some(kind.shed.as_ref()?.effect.as_str())).collect();
    sheds.sort_unstable();
    sheds.dedup();
    assert_eq!(sheds, ["falling_leaf", "petal"]);
    for name in sheds {
        let effect = library.find(name).and_then(|id| library.effect(id));
        let effect = effect.unwrap_or_else(|| panic!("{name} is shipped"));
        assert!(effect.meshes.is_empty() && effect.decals.is_empty(), "{name} has no layers");
        assert!(!effect.emitters.is_empty(), "{name}");
        for emitter in &effect.emitters {
            let banded_mesh = emitter.render.is_mesh() && emitter.light == sapphire_vfx::Light::Banded;
            assert!(banded_mesh && !emitter.is_stateless(), "{name}'s {}", emitter.name);
        }
    }
}

/// The forest block is a foliage document the zone names (M6 G2b): every species of the trees part at every age
/// the zone lists, as trees, and G6b's plants and grass clumps as cover, each a model the parts make; placed clear of
/// the walks and the water; checked as the cook checks it; the same bytes each time it's generated, and `budget`'s
/// cover four times `ci`'s, its grass the same (M6 G11: no cook holds it). The meadow's grass and flowers are grass
/// rules on its own layer.
#[test]
fn the_forest_is_a_foliage_document_the_zone_names() {
    use sapphire_zone::foliage::{Avoid, FoliageModel};
    let nature = document();
    let (sources, zone) = generated(Preset::Ci);
    assert_eq!(zone.foliage, Some(asset_id(PART, forest::FOREST)));
    let source = &sources[forest::FOREST];
    assert!(matches!(source.sidecar, Some((ImportSettings::Foliage(_), true))));
    assert_eq!(source.bytes, generate_fresh(Preset::Ci).0[forest::FOREST].bytes, "the same bytes again");
    let read: FoliageDocument =
        sapphire_serialize::from_ron(std::str::from_utf8(&source.bytes).unwrap()).unwrap();
    assert_eq!(read, forest::document(&nature, *nature.presets.get(Preset::Ci)));
    read.check().unwrap();
    let trees = read.kinds.iter().filter(|kind| matches!(kind.model, FoliageModel::Tree(_))).count();
    assert_eq!(trees, 12, "four species at three ages");
    assert_eq!(read.kinds.len(), 12 + 6 + 2 + 2 + 2, "with the meadow's two flowers and G10's two vines");
    // G10's vines, hung by two wall strokes on the forest's marker stone: none on the ground.
    let walls: Vec<(&str, &str, usize)> =
        read.walls.iter().map(|wall| (wall.name.as_str(), wall.kind.as_str(), wall.vines.len())).collect();
    assert_eq!(walls, [("forest_vine_long", "vine_long", 3), ("forest_vine_short", "vine_short", 3)]);
    assert!(read.rules.iter().all(|rule| !rule.kind.starts_with("vine")), "a vine hangs, never stands");
    // A tree kind stands in its species' groves and singly over the block (M6 G11).
    assert_eq!(read.rules.len(), 2 * 12 + 6);
    let grass: Vec<(&str, &str)> =
        read.grass.iter().map(|rule| (rule.on[0].as_str(), rule.kind.as_str())).collect();
    assert_eq!(
        grass,
        [
            ("forest", "meadow_grass_clump"),
            ("forest", "tall_grass_clump"),
            ("meadow", "meadow_grass_clump"),
            ("meadow", "tall_grass_clump"),
            ("meadow", "meadow_daisy"),
            ("meadow", "meadow_starflower"),
            ("clearing", "meadow_grass_clump"),
        ]
    );
    for kind in &read.kinds {
        let (part, mesh) = match kind.model {
            FoliageModel::Tree(mesh) => ("trees", mesh),
            FoliageModel::Cover(mesh) => ("cover", mesh),
        };
        let model = match kind.name.strip_prefix("meadow_") {
            Some(flower @ ("daisy" | "starflower")) => format!("{flower}_clump"),
            _ => kind.name.clone(),
        };
        let species = model.rsplit_once('_').unwrap().0;
        assert_eq!(mesh, asset_id(part, &format!("{species}/{model}.glb")), "{}", kind.name);
        let varies = part == "trees" || model.contains("grass");
        assert_eq!(kind.palette.as_deref(), varies.then_some("varied"), "{}", kind.name);
        assert!(kind.trunk.is_none(), "{}", kind.name);
    }
    let forest = nature.areas[0].land();
    assert_eq!(
        read.layers[usize::from(forest::FOREST_LAYER)].outlines,
        [vec![forest.min, [forest.max[0], forest.min[1]], forest.max, [forest.min[0], forest.max[1]]]]
    );
    let meadow = &read.layers[usize::from(forest::MEADOW_LAYER)];
    assert_eq!((meadow.name.as_str(), meadow.outlines.len()), ("meadow", 2 + nature.areas.len()));
    assert_eq!(read.layers[usize::from(forest::CLEARING_LAYER)].name, "clearing");
    for avoid in read.rules.iter().map(|rule| &rule.avoid).chain(read.grass.iter().map(|rule| &rule.avoid)) {
        assert!(avoid.iter().any(|avoid| matches!(avoid, Avoid::Water { .. })));
        assert!(
            avoid.iter().any(
                |avoid| matches!(avoid, Avoid::Splines { names, .. } if names.contains(&WALK.to_owned()))
            )
        );
    }
    // The rules keep off the marker and the meadow's instances (M6 G2c); the grass, placed at run time, can't
    // (M6 W15a), so it keeps off the walks and the water only.
    for rule in &read.rules {
        let off = rule.avoid.iter().any(|avoid| matches!(avoid, Avoid::Placements { .. }));
        assert!(off, "{} keeps off the marker", rule.name);
    }
    for grass in &read.grass {
        let off = grass.avoid.iter().any(|avoid| matches!(avoid, Avoid::Placements { .. }));
        assert!(!off, "{} is placed at run time", grass.name);
    }
    // No two trees stand inside each other, nor the cover in a tree: each keeps off the trees placed before it.
    let tree_names: Vec<&str> = read.kinds[..12].iter().map(|kind| kind.name.as_str()).collect();
    for (index, rule) in read.rules.iter().enumerate() {
        let clear: Vec<&str> = (rule.avoid.iter())
            .flat_map(|avoid| match avoid {
                Avoid::Kinds { kinds, distance } if *distance >= 2.0 => {
                    kinds.iter().map(String::as_str).collect()
                }
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(clear, tree_names[..(index / 2).min(12)], "{}", rule.name);
    }
    let budget = forest::document(&nature, *nature.presets.get(Preset::Budget));
    assert_eq!(budget.grass, read.grass, "placed at run time, so every preset's");
    assert!((budget.rules[24].per_100m2 - 4.0 * read.rules[24].per_100m2).abs() < 1e-4, "the cover");
    assert!(budget.rules[0].per_100m2 > 3.0 * read.rules[0].per_100m2, "the trees at 12 m against 24 m");
}

/// M6 G11: the forest's trees mass in groves of one species: none meets another, its band about its edge included,
/// or leaves the block, every species has some, and over the block the trees are as many as W1's one to a
/// `forest_spacing` square, most of them in the groves.
#[test]
fn the_forest_stands_in_groves() {
    use sapphire_zone::foliage::{GroundPoint, Region, Surroundings, place_rules};
    let nature = document();
    let land = nature.areas[0].land();
    let groves = forest::groves(&nature);
    assert!(groves.len() > 80, "{} groves", groves.len());
    for species in 0..nature.trees.len() {
        let stand = groves.iter().filter(|grove| grove.species == species).count();
        assert!(stand >= 10, "{}: {stand} groves", nature.trees[species].species);
    }
    let reach = |grove: &forest::Grove| grove.reaches.iter().copied().fold(0.0, f32::max) + 4.0;
    for (index, grove) in groves.iter().enumerate() {
        for axis in [0, 1] {
            let (low, high) = (grove.middle[axis] - reach(grove), grove.middle[axis] + reach(grove));
            assert!(land.min[axis] <= low && high <= land.max[axis], "grove {index} leaves the block");
        }
        for other in &groves[..index] {
            let apart = [0, 1]
                .map(|axis| (grove.middle[axis] - other.middle[axis]).abs() - reach(grove) - reach(other));
            assert!(apart[0].max(apart[1]) >= -1e-3, "two groves meet: {apart:?}");
        }
    }
    // Placed as the cook places them, on flat ground with nothing about.
    let scale = *nature.presets.get(Preset::Ci);
    let mut document = forest::document(&nature, scale);
    for rule in &mut document.rules {
        rule.avoid.retain(|avoid| matches!(avoid, sapphire_zone::foliage::Avoid::Kinds { .. }));
    }
    let flat = |_: f32, _: f32| Some(GroundPoint { height: 0.0, normal: [0.0, 1.0, 0.0] });
    let placed =
        place_rules(&document, &flat, &Surroundings::default(), Region { min: land.min, max: land.max });
    let trees: Vec<_> = placed.iter().filter(|plant| plant.kind < 12).collect();
    let square = (land.max[0] - land.min[0]) * (land.max[1] - land.min[1]);
    let even = square / (scale.forest_spacing * scale.forest_spacing);
    let share = trees.len() as f32 / even;
    assert!((0.8..1.1).contains(&share), "{} trees against {even}", trees.len());
    let grouped = (trees.iter())
        .filter(|tree| {
            let [x, _, z] = tree.instance.position;
            let species = tree.kind as usize / 3;
            (groves.iter().filter(|grove| grove.species == species)).any(|grove| {
                let [dx, dz] = [x - grove.middle[0], z - grove.middle[1]];
                (dx * dx + dz * dz).sqrt() < reach(grove)
            })
        })
        .count();
    assert!(grouped as f32 > 0.78 * trees.len() as f32, "{grouped} of {} in groves", trees.len());
}

/// M6 G11: the terrain's cover grows the meadow's grass: 60 to 90% of it over open ground but for bare patches, none
/// on a walk, by the water, on ground of 32 degrees or steeper or on another ground; 30 to 50% of the clearing's
/// short grass about its middle, the two layers mixing over the rim; the forest's whole; and a tile's edge holds
/// what its neighbour's does.
#[test]
fn the_meadows_cover_is_dense_and_keeps_clear() {
    let nature = document();
    let (sources, _) = generated(Preset::Ci);
    let read = |[x, z]: [i32; 2]| {
        let path = format!("{TERRAIN_DIR}/{PART}.{x}.{z}{TILE_SUFFIX}");
        TileFile::read(&sources[&path].bytes).expect("a tile reads")
    };
    let corridors = corridors(&nature);
    let (mut open, mut bare, mut within) = (0u32, 0u32, 0u32);
    let (mut clearing, mut thin, mut rim, mut steep) = (0u32, 0u32, [0u32; 2], 0u32);
    // The cells along the nature walk: the river, the open meadow, the lake and the clearing.
    for z in -7..6 {
        for x in 2..8 {
            let tile = read([x, z]);
            for j in (0..tile.side).step_by(4) {
                for i in (0..tile.side).step_by(4) {
                    let at = [x as f32 * 64.0 + i as f32 * SPACING, z as f32 * 64.0 + j as f32 * SPACING];
                    let [density, layer] = tile.cover[tile.index_of(i, j)];
                    let slope = Land::DIRECT.normal(at, SPACING)[1].acos().to_degrees();
                    // A named area grows none of the meadow's, though its ground be the meadow's (M6 W22's valley).
                    if !nature.dry_and_clear(at, &corridors)
                        || nature.ground_at(at) != nature.ground
                        || nature.areas.iter().any(|area| !area.forest && area.contains(at))
                        || slope >= forest::GRASS_SLOPE
                    {
                        assert_eq!(density, 0, "grass at {at:?}");
                        steep += u32::from(slope >= forest::GRASS_SLOPE);
                        continue;
                    }
                    let [x, z] = simulation::CLEARING;
                    let from = (at[0] - x).abs().max((at[1] - z).abs());
                    if from < 24.0 {
                        assert_eq!(layer, forest::CLEARING_LAYER, "{at:?}");
                        clearing += 1;
                        thin += u32::from((76..=128).contains(&density));
                        continue;
                    }
                    if from < simulation::FLAT_HALF + 8.0 {
                        rim[usize::from(layer == forest::MEADOW_LAYER)] += 1;
                        continue;
                    }
                    assert_eq!(layer, forest::MEADOW_LAYER);
                    // The band that thins it, 26 to 32 degrees, aside.
                    if slope > 25.9 {
                        continue;
                    }
                    open += 1;
                    bare += u32::from(density == 0);
                    within += u32::from((153..=230).contains(&density));
                }
            }
        }
    }
    let [bare, within] = [bare, within].map(|count| count as f32 / open as f32);
    assert!(open > 10_000, "{open} samples");
    assert!((0.02..0.2).contains(&bare), "{bare} bare");
    assert!(within > 0.75, "{within} at 60 to 90%");
    assert!(clearing > 100 && thin == clearing, "{thin} of {clearing} at 30 to 50% in the clearing");
    assert!(rim.iter().all(|&layer| layer > 100), "the rim mixes both layers: {rim:?}");
    assert!(steep > 0, "no steep ground sampled");
    let (west, east) = (read([4, 0]), read([5, 0]));
    for j in 0..west.side {
        let edge = [west.cover[west.index_of(west.side - 1, j)], east.cover[east.index_of(0, j)]];
        assert_eq!(edge[0], edge[1], "row {j}");
    }
    let middle = read([-8, -2]);
    assert!(middle.cover.iter().all(|&cover| cover == [255, forest::FOREST_LAYER]), "the forest's, whole");
}

/// The look: the day and the weather plan's states ride beside the zone, the plan rains from 19:00, the probe
/// grid sees the terrain and trees inside its box, and every water body's probe is placed but the sea's, which
/// has none (M6 H1b).
#[test]
fn the_zone_brings_its_day_weather_and_probes() {
    let (sources, zone) = generated(Preset::Ci);
    assert_eq!(zone.day.as_deref(), Some(DAY));
    let plan = zone.weather_plan.as_ref().unwrap();
    assert_eq!(plan.states, WEATHER);
    assert!(sources.contains_key(DAY) && sources.contains_key(WEATHER));
    let rain = plan.schedule.iter().find(|slot| slot.from == 19.0).unwrap();
    assert_eq!(rain.states[0].state, "rain");
    let grid: ProbeGridDocument =
        sapphire_serialize::from_ron(std::str::from_utf8(&sources[PROBES].bytes).unwrap()).unwrap();
    assert!(grid.meshes.iter().any(|mesh| mesh.mesh == asset_id(PART, "terrain/tile_21_14.glb")));
    assert!(grid.meshes.len() > 30, "{} meshes", grid.meshes.len());
    for body in &zone.water {
        let sea = body.name == simulation::SEA;
        assert_eq!(
            zone.reflections.iter().any(|probe| Some(&probe.name) == body.probe.as_ref()),
            !sea,
            "{}",
            body.name
        );
        // Each names its preset (M6 H8a): none draws with the renderer's own look.
        let material = match body.name.as_str() {
            "lake" => LAKE_MATERIAL,
            "river" => RIVER_MATERIAL,
            "frozen_pond" => POND_MATERIAL,
            simulation::SEA => SEA_MATERIAL,
            other => panic!("{other}"),
        };
        assert_eq!(body.material, Some(asset_id(PART, material)), "{}", body.name);
        assert!(sources.contains_key(material), "{material}");
    }
}

#[test]
fn a_wrong_document_is_an_error() {
    let nature = document();
    let scale = nature.presets.ci;
    assert!(check(&nature, scale).is_ok());
    assert!(
        check(&BenchNature { cell_size: 32.0, ..nature.clone() }, scale).is_err(),
        "not the code's cells"
    );
    let mut renamed = nature.clone();
    renamed.areas[3].name = "glade".to_owned();
    assert!(check(&renamed, scale).is_err(), "an area the land doesn't have");
    let mut reordered = nature.clone();
    reordered.areas.swap(0, 1);
    assert!(check(&reordered, scale).is_err(), "the land's areas in another order");
    let mut no_walk = nature.clone();
    no_walk.walks.retain(|walk| walk.name != WALK);
    assert!(check(&no_walk, scale).is_err(), "no nature walk");
    let mut no_probe = nature.clone();
    no_probe.reflections.retain(|probe| probe.name != "lake");
    assert!(check(&no_probe, scale).is_err(), "the lake reflects no probe");
    assert!(check(&nature, NatureScale { texture_size: 300, ..scale }).is_err(), "not a power of two");
    assert!(check(&nature, NatureScale { cover_spacing: 0.0, ..scale }).is_err(), "no spacing");
    assert!(check(&nature, NatureScale { tile_quads: 16, ..scale }).is_ok());
    assert!(check(&nature, NatureScale { tile_quads: 12, ..scale }).is_err(), "quads not whole metres");
}

/// The zone's weather states are a copy, so a part reads only its folder: they hold the shipped presets'
/// document (`content/weather/presets.weather.ron`) word for word below their own header. A change there fails
/// here until it's copied (and the zone re-pinned).
#[test]
fn the_weather_states_are_the_shipped_presets() {
    /// A document's text below its leading comment block.
    fn body(path: &Path) -> String {
        let text = fs::read_to_string(path).unwrap();
        text.lines().skip_while(|line| line.starts_with("//")).collect::<Vec<_>>().join("\n")
    }
    let presets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/weather/presets.weather.ron");
    assert_eq!(body(&dir().join(WEATHER)), body(&presets), "{WEATHER} isn't the shipped presets");
}

/// The units' hours (M6 W20): the nature day keys its own day, but its dusk and night keys, where every nature and
/// district unit stands (19:45 and 23:00), are the district day's (`bench/district/district_day.ron`) key for key,
/// so no unit's day moved with W20's and a nature unit and a district unit at one of those hours light alike.
#[test]
fn the_units_hours_are_the_districts() {
    let read = |path: &Path| sapphire_tod::TodTimeline::from_ron(&fs::read_to_string(path).unwrap()).unwrap();
    let nature = read(&dir().join(DAY));
    let district = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/district/district_day.ron"));
    for hours in [19.75, 23.0] {
        let key = |day: &sapphire_tod::TodTimeline| day.keys().iter().find(|key| key.time == hours).cloned();
        assert!(key(&nature).is_some(), "the nature day keys {hours}");
        assert_eq!(key(&nature), key(&district), "the key at {hours}");
    }
}

/// The nature day's air by day (M6 W20): it keeps the look rule every zone's day is held to (M6 W23,
/// [`look_rule`]), and past it, from sunrise to golden hour, every key's far fog is a pale sky blue (its tint on
/// the horizon bluest in blue) and it shows no stars or nebula. Its trees and cover lose no more colour with
/// distance than the rule gives open land, wherever theirs ends, so the fog carries depth.
#[test]
fn the_day_keys_blue_air_and_no_night_by_day() {
    let day = sapphire_tod::TodTimeline::from_ron(&fs::read_to_string(dir().join(DAY)).unwrap()).unwrap();
    let by_day: Vec<_> = day.keys().iter().filter(|key| look_rule::DAY.contains(&key.time)).collect();
    assert_eq!(by_day.iter().map(|key| key.time).collect::<Vec<_>>(), [6.0, 7.0, 9.0, 13.0, 16.0, 18.0]);
    assert_eq!(look_rule::day(&day), []);
    for key in by_day {
        let hours = key.time;
        let [r, g, b] = key.fog.as_ref().expect("fog").far.color;
        assert!(b == 1.0 && g <= b && r <= g && r < 1.0, "{hours}: far fog ({r}, {g}, {b})");
        assert_eq!(key.stars, Some(0.0), "{hours}: stars");
        assert!(key.nebula.as_ref().is_none_or(|nebula| *nebula == Default::default()), "{hours}: a nebula");
        assert!(key.shadow_tint.is_some(), "{hours}: a shadow tint");
    }
    const { assert!(tree::DESATURATION <= look_rule::OPEN_DESATURATION) };
}

/// The zone's own materials keep the look rule (M6 W23), its terrain's among them, so its cook warns of none.
#[test]
fn the_zones_materials_keep_the_look_rule() {
    let (sources, _) = generated(Preset::Ci);
    let materials: Vec<&Source> =
        sources.values().filter(|source| crate::material::is_source(Path::new(&source.path))).collect();
    let terrain = format!("{TERRAIN_DIR}/{PART}.ground.material.ron");
    assert!(materials.len() >= 6, "its grounds among {}", materials.len());
    assert!(materials.iter().any(|source| source.path == terrain), "the terrain's");
    for source in materials {
        let document = crate::material::read(&source.bytes).unwrap();
        assert_eq!(look_rule::material_warning(&document), None, "{}", source.path);
    }
}

/// M6 W13a: each tile names its cell's mesh as its stand-in, the mesh an instance stands in the middle of that
/// cell, and every cell mesh stands in for one tile.
#[test]
fn each_tile_names_its_cells_mesh_as_its_stand_in() {
    let (sources, zone) = generated(Preset::Ci);
    let by_id: BTreeMap<AssetId, &Source> =
        sources.values().map(|source| (asset_id(PART, &source.path), source)).collect();
    let text = std::str::from_utf8(&by_id[&zone.terrain.expect("terrain")].bytes).unwrap();
    let document = TerrainDocument::from_ron(text).unwrap();
    let cell = zone.grid.cell_size;
    let mut stood_in = Vec::new();
    for entry in &document.tiles {
        let stand_in = entry.stand_in.expect("every tile has one");
        let middle = entry.cell.map(|at| (at as f32 + 0.5) * cell);
        let placed = zone.instances.iter().find(|instance| instance.mesh == stand_in).expect("placed");
        assert_eq!([placed.at[0], placed.at[2]], middle, "{:?}", entry.cell);
        stood_in.push(stand_in);
    }
    let mut meshes: Vec<AssetId> = sources
        .keys()
        .filter(|path| path.starts_with("terrain/") && path.ends_with(".glb"))
        .map(|path| asset_id(PART, path))
        .collect();
    assert_eq!(meshes.len(), 32 * 20);
    stood_in.sort_unstable();
    meshes.sort_unstable();
    assert_eq!(stood_in, meshes);
}

/// The valley's mist (M6 V2): more fog volumes than any tier draws, each standing its `position.y` over the
/// terrain at its middle, all in the valley, with the `valley` walk going down into them; a zone with them keeps
/// its simulation half (`the_zones_simulation_is_the_codes`), since they are presentation alone.
#[test]
fn the_valley_holds_its_mist() {
    let nature = document();
    let land = Land::DIRECT;
    let (_, zone) = generated(Preset::Ci);
    let valley = land::AREAS.iter().find(|area| area.name == "valley").unwrap();
    assert_eq!(zone.fog_volumes.len(), nature.fog_volumes.len());
    let mist = nature.fog_volumes.iter().filter(|volume| volume.darkness == 0.0).count();
    assert!(mist > 8, "more than any tier draws: {mist}");
    for (placed, written) in zone.fog_volumes.iter().zip(&nature.fog_volumes) {
        let [x, lift, z] = written.position;
        assert_eq!(placed.position, [x, land.height([x, z]) + lift, z], "{}", written.name);
        let cave = land::AREAS.iter().find(|area| area.name == CAVE).unwrap();
        let home = if written.darkness > 0.0 { cave } else { valley };
        assert!(home.contains([x, z]), "{} is in the {}", written.name, home.name);
        assert!(!placed.id.is_empty(), "{} has an ID", written.name);
        let least = match placed.shape {
            ZoneShape::Sphere { radius } => radius,
            ZoneShape::Ellipsoid { radii, .. } => radii[0].min(radii[1]).min(radii[2]),
            ZoneShape::Box { half_extents, .. } => half_extents[0].min(half_extents[1]).min(half_extents[2]),
        };
        assert!(
            placed.edge <= least,
            "{}'s edge, {} m, is within its least extent, {least} m",
            written.name,
            placed.edge
        );
    }
    let rail = &zone.splines.iter().find(|spline| spline.name == "valley").unwrap().points;
    assert!(rail.iter().any(|point| valley.contains([point[0], point[2]])), "the walk goes into the valley");
}

/// The cave (M6 V3): its mound's marker is the cave's rock, a dark fog volume fills its tunnel and chamber, two
/// flickering torches light it, and the `cave` walk climbs the mound from the west and goes into the dark.
#[test]
fn the_cave_holds_its_dark_and_its_torches() {
    let nature = document();
    let land = Land::DIRECT;
    let (sources, zone) = generated(Preset::Ci);
    let cave = land::AREAS.iter().find(|area| area.name == CAVE).unwrap();
    let prefabs: Vec<AssetId> = zone.placements.iter().map(|placement| placement.prefab).collect();
    // The two areas' own placements come first, in the document's order: the forest's marker and the cave (M6
    // W22 took the other markers); the pit's lining (M6 W13c) and the lamps' heads follow them.
    let placed: Vec<&str> = (nature.areas.iter())
        .filter_map(|area| match area.name.as_str() {
            CAVE => Some(CAVE_PREFAB),
            MARKED => Some(MARKER_PREFAB),
            _ => None,
        })
        .collect();
    assert_eq!(placed.len(), 2);
    let ids: Vec<AssetId> = placed.iter().map(|path| asset_id(PART, path)).collect();
    assert_eq!(prefabs[..2], ids[..]);
    assert!(sources.contains_key(CAVE_PREFAB));
    let [dark] = zone.fog_volumes.iter().filter(|volume| volume.darkness > 0.0).collect::<Vec<_>>()[..]
    else {
        panic!("one dark volume");
    };
    assert!(dark.darkness >= sapphire_zone::CARRIED_DARKNESS, "dark enough to light the lead's lantern");
    assert!(cave.contains([dark.position[0], dark.position[2]]));
    // The torches are the document's lights, placed first; V10's lamps along the walk follow them.
    assert_eq!(nature.lights.len(), 2);
    for (placed, written) in zone.lights.iter().zip(&nature.lights) {
        let [x, lift, z] = written.position;
        assert_eq!(placed.position, [x, land.height([x, z]) + lift, z], "{}", written.id);
        assert!(placed.flicker.is_some() && !placed.at_night, "{} flickers day and night", written.id);
        let [cx, _, cz] = dark.position;
        assert!((x - cx).abs() < 14.0 && (z - cz).abs() < 8.0, "{} is inside the dark", written.id);
    }
    let rail = &zone.splines.iter().find(|spline| spline.name == "cave").unwrap().points;
    let (first, last) = (rail[0], *rail.last().unwrap());
    assert!(first[0] < dark.position[0] - 14.0, "the walk starts outside");
    assert!(
        (last[0] - dark.position[0]).abs() < 14.0 && (last[2] - dark.position[2]).abs() < 8.0,
        "and ends in"
    );
}

/// The exit run's day (M6 Y9, exit test 15): the `day` rail walked at 32 m/s from 07:00 at 600× (a game hour
/// 6 s, `--zone-walk day:32 --time-of-day 7 --day-length 144`) under `day.weather_plan.ron` goes down into the
/// valley's mist in the clear morning, into the cave's dark under the storm's slot, into the plan's snow region
/// once the day's clear again, beside the frozen pond's ice and past lit lamps to the lake's fireflies by night;
/// the sandstorm arm is the day with its blizzard's slot alone changed. Every walk's water and ice rule holds it
/// too (`the_walks_keep_to_land_and_the_nature_walk_ends_in_the_clearing`).
#[test]
fn the_day_walks_the_exit_runs_places_at_their_hours() {
    const SPEED: f32 = 32.0;
    const HOUR_SECONDS: f32 = 6.0;
    let nature = document();
    let (_, zone) = generated(Preset::Ci);
    let plan_of =
        |name: &str| ZoneWeatherPlan::from_ron(&fs::read_to_string(dir().join(name)).unwrap()).unwrap();
    let (day, sand) = (plan_of("day.weather_plan.ron"), plan_of("day_sandstorm.weather_plan.ron"));
    assert_eq!((day.states.as_str(), nature.weather_plan.states.as_str()), ("day.weather.ron", WEATHER));
    assert_eq!(day.seed, nature.weather_plan.seed);
    let named: Vec<(f32, &str)> =
        day.schedule.iter().map(|slot| (slot.from, slot.states[0].state.as_str())).collect();
    assert_eq!(
        named,
        [
            (7.0, "clear"),
            (8.0, "rain"),
            (10.0, "storm"),
            (14.0, "snow"),
            (15.5, "blizzard"),
            (17.5, "clear"),
            (21.5, "aurora")
        ]
    );
    let blizzard = day.schedule.iter().position(|slot| slot.states[0].state == "blizzard").unwrap();
    let mut arm = sand.clone();
    assert_eq!(arm.schedule[blizzard].states[0].state, "sandstorm");
    arm.schedule[blizzard] = day.schedule[blizzard].clone();
    assert_eq!(arm, day, "the arm differs in the blizzard's slot alone");
    // The hour the walker reaches each of the rail's points, laid every `WALK_STEP` metres: along the legs in all
    // three axes, over the ground's climbs, as the stage's walk steps them (`ZoneWalk::advance`).
    let rail = &zone.splines.iter().find(|spline| spline.name == "day").unwrap().points;
    let mut walked = 0.0;
    let hours: Vec<f32> = rail
        .iter()
        .enumerate()
        .map(|(n, point)| {
            if n > 0 {
                let leg = [0, 1, 2].map(|axis| point[axis] - rail[n - 1][axis]);
                walked += leg.iter().map(|d| d * d).sum::<f32>().sqrt();
            }
            7.0 + walked / SPEED / HOUR_SECONDS
        })
        .collect();
    let first = |inside: &dyn Fn([f32; 2]) -> bool| {
        rail.iter()
            .position(|point| inside([point[0], point[2]]))
            .map(|n| hours[n])
            .expect("the day reaches it")
    };
    let in_box = |middle: [f32; 3], half: [f32; 3]| {
        move |at: [f32; 2]| (at[0] - middle[0]).abs() < half[0] && (at[1] - middle[2]).abs() < half[2]
    };
    // The valley's mist, from its widest layer's middle third, by 09:00.
    let mist = nature.fog_volumes.iter().find(|volume| volume.name == "valley_mist").unwrap();
    let ZoneShape::Ellipsoid { radii, .. } = mist.shape else { panic!("the mist is an ellipsoid") };
    let misty = first(&in_box(mist.position, radii.map(|radius| radius / 3.0)));
    assert!(misty < 9.0, "the mist at {misty}");
    // The cave's dark, as the cave's own walk ends in it, under the storm: in its slot, or within the first hour of
    // the snow's, while the change to snow (30 s, five game hours at 600×) has barely begun.
    let dark = zone.fog_volumes.iter().find(|volume| volume.darkness > 0.0).unwrap();
    let caved = first(&in_box(dark.position, [14.0, 0.0, 8.0]));
    assert!((10.0..14.0).contains(&caved), "the cave at {caved}");
    // The snow region, once the schedule is clear again.
    let [region] = &day.regions[..] else { panic!("one region") };
    let ZoneShape::Box { half_extents, .. } = region.shape else { panic!("the region is a box") };
    let snowed = first(&in_box(region.position, half_extents));
    assert!((18.0..21.0).contains(&snowed), "the snow region at {snowed}");
    // Beside the ice, within a metre and a half of it.
    let pond = simulation::water().into_iter().find(|body| body.surface == WaterSurface::Frozen).unwrap();
    let iced = first(&|at| land::body_reach(at, &pond) < 1.5);
    assert!(snowed < iced, "beside the ice at {iced}");
    // Past a lit lamp, within its spot's reach under it, after the aurora's slot begins, and on to the lake's
    // fireflies (their volume's ellipsoid, without the ambience's own reach), arriving before the next morning.
    let lamped = first(&|at| {
        zone.lights
            .iter()
            .any(|light| light.at_night && distance(at, [light.position[0], light.position[2]]) < 6.0)
    });
    assert!(lamped > 21.0, "the lamps at {lamped}");
    let ([x, z], [across, along]) = simulation::LAKE;
    let end = *rail.last().unwrap();
    let (dx, dz) = ((end[0] - x) / (across + SHORE), (end[2] - z) / (along + SHORE));
    assert!(dx * dx + dz * dz < 0.9, "the day ends among the fireflies");
    let ended = *hours.last().unwrap();
    assert!(ended > lamped && ended < 7.0 + 24.0, "the walk ends at {ended}, before the next morning");
}

/// The every-feature walk (M6 W1b), the `all` rail: through the forest block, beside the frozen pond's ice, into the
/// cave's dark and the valley's mist, along the coast, and down the beach until the walker is 8 m under the sea, so
/// the camera behind it and over it (about 3 m, on the slope) goes 5 m under; laid at the terrain's height and
/// clearing nothing (`corridor: false`), so no tree or grass moves.
#[test]
fn the_every_feature_walk_crosses_every_area_and_ends_under_the_sea() {
    let nature = document();
    let (_, zone) = generated(Preset::Ci);
    let walk = nature.walks.iter().find(|walk| walk.name == "all").unwrap();
    assert!(!walk.corridor);
    let rail = &zone.splines.iter().find(|spline| spline.name == "all").unwrap().points;
    let on_rail = || rail.iter().map(|point| [point[0], point[2]]);
    for area in &nature.areas {
        assert!(on_rail().any(|at| area.contains(at)), "the walk misses the {}", area.name);
    }
    let in_box = |middle: [f32; 3], half: [f32; 3]| {
        move |at: [f32; 2]| (at[0] - middle[0]).abs() < half[0] && (at[1] - middle[2]).abs() < half[2]
    };
    let dark = zone.fog_volumes.iter().find(|volume| volume.darkness > 0.0).unwrap();
    assert!(on_rail().any(in_box(dark.position, [14.0, 0.0, 8.0])), "into the cave's dark");
    let mist = nature.fog_volumes.iter().find(|volume| volume.name == "valley_mist").unwrap();
    let ZoneShape::Ellipsoid { radii, .. } = mist.shape else { panic!("the mist is an ellipsoid") };
    assert!(on_rail().any(in_box(mist.position, radii.map(|radius| radius / 3.0))), "into the valley's mist");
    let pond = simulation::water().into_iter().find(|body| body.surface == WaterSurface::Frozen).unwrap();
    assert!(on_rail().any(|at| land::body_reach(at, &pond) < 1.5), "beside the ice");
    let end = rail.last().unwrap();
    assert!(
        end[1] < simulation::SEA_HEIGHT - 8.0,
        "the walk ends {} m under the sea",
        simulation::SEA_HEIGHT - end[1]
    );
    let length: f32 = walk.points.windows(2).map(|leg| distance(leg[0], leg[1])).sum();
    assert!((4_000.0..5_000.0).contains(&length), "the every-feature walk is {length} m");
}

/// The bench days' morning (M6 Y9, V10's known defect): a lamp lights by its zone's day's `day_night` (the stage's
/// darkness, `Scene::light_the_dark`), which the morning key at 07:00 brings to 0, so every lamp along the walk is
/// out from 07:00 to midday, 10:00 among them, where the night once blended into midday until 13:00 (they come on
/// from the golden hour after it); and lit at the night key. The nature day keeps that morning under W20's own
/// keys (the sunrise before it keys a little night, the look-dev's), and the district's day holds the same.
#[test]
fn the_lamps_are_out_by_morning() {
    let (_, zone) = generated(Preset::Ci);
    assert!(zone.lights.iter().filter(|light| light.at_night).count() > 10, "the walk's lamps");
    let day = sapphire_tod::TodTimeline::from_ron(&fs::read_to_string(dir().join(DAY)).unwrap()).unwrap();
    for quarter in 28..=52 {
        let hours = quarter as f32 / 4.0;
        assert_eq!(day.evaluate(hours).day_night, 0.0, "the lamps glow at {hours}");
    }
    assert_eq!(day.evaluate(10.0).day_night, 0.0);
    assert_eq!(day.evaluate(23.0).day_night, 1.0, "and light at night");
}

/// M6 W13c: the zone names a kind of ground for every layer of its terrain, among its kinds, and each layer is
/// the ground somewhere in its tiles, so a foot hears each kind on its own ground (`sapphire_cues`' step cue:
/// stone and grass by name, sand and snow its default); its terrain's field has the pit's cut, and only it.
#[test]
fn the_zone_names_a_kind_for_each_layer_its_ground_draws() {
    let (sources, zone) = generated(Preset::Ci);
    let surfaces = zone.surfaces.as_ref().expect("the zone names its surfaces");
    let by_id: BTreeMap<AssetId, &Source> =
        sources.values().map(|source| (asset_id(PART, &source.path), source)).collect();
    let text = std::str::from_utf8(&by_id[&zone.terrain.expect("terrain")].bytes).unwrap();
    let document = TerrainDocument::from_ron(text).unwrap();
    let table = TerrainLayersDocument::from_ron(std::str::from_utf8(&by_id[&document.layers].bytes).unwrap())
        .unwrap();
    let kinds: Vec<&str> = surfaces.kinds.iter().map(|kind| kind.name.as_str()).collect();
    let named: BTreeMap<&str, &str> =
        surfaces.layers.iter().map(|row| (row.layer.as_str(), row.surface.as_str())).collect();
    let mut ground = vec![0u32; table.layers.len()];
    for (_, id) in document.tiles_by_cell() {
        let tile = TileFile::read(&by_id[&id].bytes).unwrap();
        for j in 0..tile.side {
            for i in 0..tile.side {
                let control = tile.control(i, j);
                ground[usize::from(control.base)] += 1;
                // The worn path (M6 W22b) is drawn as an overlay along the walks, never a sample's base.
                if control.blend > 0 {
                    ground[usize::from(control.overlay)] += 1;
                }
            }
        }
    }
    for (layer, samples) in table.layers.iter().zip(&ground) {
        let kind = named.get(layer.name.as_str()).unwrap_or_else(|| panic!("no kind for `{}`", layer.name));
        assert!(kinds.contains(kind), "`{}`'s kind `{kind}` isn't the zone's", layer.name);
        assert!(*samples > 0, "`{}` is nowhere drawn", layer.name);
    }
    assert_eq!(named.len(), table.layers.len(), "a row names a layer the table lacks");
    assert_eq!((named["meadow"], named["rock"]), ("grass", "stone"));

    let field = cooked_field(sources, zone);
    let holes: u32 = field.cells.iter().flat_map(|cell| &cell.holes).map(|word| word.count_ones()).sum();
    assert_eq!(holes, 64, "the pit's 8 m square, and nothing else");
}

/// M6 W13c: the cut quads' mix is exact at its ends, so the bit-identity check below has power: the plain
/// `a + (b - a) * t` gives 0.099999905 for the first.
#[test]
fn the_cut_quads_lerp_is_exact_at_its_ends() {
    assert_eq!(lerp(3.0, 0.1, 1.0), 0.1);
    assert_eq!(lerp(0.1, 3.0, 0.0), 0.1);
    assert_eq!(lerp(-2.5, 0.75, 1.0), 0.75);
}

/// M6 W13c: the pit's cell mesh, the stand-in drawn where terrain isn't, leaves out the field's cut squares and
/// only them, on either preset's quads, so no body falls through ground it can see; and its rim is the field's
/// own heights, the lining's ground (each block topped `PIT_LIP` over the higher of its ends), so the lining
/// meets the stand-in's edge with no slit under it. Its rim is drawn a sample at a time, every edge along it a
/// metre long, and the mesh has no T-junction: no sample lies inside a triangle's edge, and the tile's own edges
/// hold only its quads' corners, which its neighbours' whole quads share; and every copy of a sample is the same
/// position to the bit.
#[test]
fn the_pits_cell_mesh_leaves_the_cut_out() {
    let middle = [608.0, 544.0];
    for quads in [8, 16] {
        let geometry = Land::DIRECT.tile_geometry(middle, 64.0, quads);
        let mut area = 0.0;
        for &[a, b, c] in geometry.indices.as_chunks::<3>().0 {
            let [a, b, c] = [a, b, c].map(|at| geometry.positions[at as usize]);
            let centroid = [middle[0] + (a[0] + b[0] + c[0]) / 3.0, middle[1] + (a[2] + b[2] + c[2]) / 3.0];
            assert!(
                !land::PIT.cuts(centroid.map(f32::floor)),
                "{quads}: a triangle over the cut at {centroid:?}"
            );
            area += ((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])).abs() * 0.5;
        }
        assert!((area - (64.0 * 64.0 - 64.0)).abs() < 0.01, "{quads}: {area} m² drawn");
        let pit = land::PIT;
        let rim = |at: [f32; 2]| {
            (at[0] == pit.min[0] || at[0] == pit.max[0]) && (pit.min[1]..=pit.max[1]).contains(&at[1])
                || (at[1] == pit.min[1] || at[1] == pit.max[1]) && (pit.min[0]..=pit.max[0]).contains(&at[0])
        };
        let mut seen = std::collections::BTreeSet::new();
        for &at in &geometry.indices {
            let [x, y, z] = geometry.positions[at as usize];
            let place = [middle[0] + x, middle[1] + z];
            if rim(place) {
                let ground = land::Pit::ground(place);
                assert!(
                    (y - ground).abs() < 1e-4,
                    "{quads}: the rim at {place:?} is {y}, the field's {ground}"
                );
                seen.insert(place.map(|axis| axis as i32));
            }
        }
        assert_eq!(seen.len(), 32, "{quads}: every sample of the rim is drawn");

        // Each edge along the rim is one sample long: no coarse edge runs beside the rim's samples.
        let place = |at: u32| {
            let [x, _, z] = geometry.positions[at as usize];
            [middle[0] + x, middle[1] + z]
        };
        let triangles = geometry.indices.as_chunks::<3>().0;
        let edges: Vec<[u32; 2]> = triangles.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]).collect();
        let mut along = 0;
        for &[a, b] in &edges {
            let [p, q] = [place(a), place(b)];
            let side = |axis: usize, at: f32| p[axis] == at && q[axis] == at;
            if rim(p)
                && rim(q)
                && (side(0, pit.min[0]) || side(0, pit.max[0]) || side(1, pit.min[1]) || side(1, pit.max[1]))
            {
                let length = (q[0] - p[0]).hypot(q[1] - p[1]);
                assert!(
                    (length - SPACING).abs() < 1e-4,
                    "{quads}: an edge of {length} m along the rim at {p:?}"
                );
                along += 1;
            }
        }
        assert!(along >= 32, "{quads}: {along} edges along the rim");

        // No T-junction: no drawn sample lies inside an edge, and the tile's edges hold only its quads' corners.
        let mut drawn: Vec<u32> = geometry.indices.clone();
        drawn.sort_unstable();
        drawn.dedup();
        // Every copy of a drawn sample, a cut quad's and its neighbour's, a fan's corner and a whole quad's, is the
        // same position to the bit: the surface is mixed exactly at its corners and edges.
        let mut copies = BTreeMap::new();
        for &at in &drawn {
            let position = geometry.positions[at as usize];
            let first = *copies.entry([position[0], position[2]].map(f32::to_bits)).or_insert(position);
            assert_eq!(
                first.map(f32::to_bits),
                position.map(f32::to_bits),
                "{quads}: two copies of the sample at {:?} differ",
                place(at)
            );
        }
        let step = 64.0 / quads as f32;
        for &at in &drawn {
            let [x, _, z] = geometry.positions[at as usize];
            if x.abs() == 32.0 || z.abs() == 32.0 {
                let corner = |axis: f32| ((axis + 32.0) / step).fract() == 0.0;
                assert!(
                    corner(x) && corner(z),
                    "{quads}: a sample at {:?} inside the tile's edge",
                    place(at)
                );
            }
        }
        for &[a, b] in &edges {
            let [p, q] = [place(a), place(b)].map(|at| at.map(f64::from));
            let along = [q[0] - p[0], q[1] - p[1]];
            let length = along[0] * along[0] + along[1] * along[1];
            for &at in &drawn {
                let v = place(at).map(f64::from);
                let to = [v[0] - p[0], v[1] - p[1]];
                let cross = along[0] * to[1] - along[1] * to[0];
                let dot = along[0] * to[0] + along[1] * to[1];
                assert!(
                    cross.abs() > 1e-6 || dot <= 1e-6 || dot >= length - 1e-6,
                    "{quads}: the sample at {v:?} lies inside the edge from {p:?} to {q:?}"
                );
            }
        }
    }
}

/// The floaters (M6 H5) are the same at every preset, each at its waterline over its body: the lake's lily pads,
/// crates and boat inside its shore, the river's crates on it with their tethers, and the buoys over the sea where it
/// is deep, more of them within the phones' and the desktops' streaming reach of the coast walk than either tier's
/// cap, so `nature-coast` rides the cap all the way; nothing but these floats.
#[test]
fn the_floaters_lie_on_their_water() {
    let bodies = simulation::water();
    let body = |name: &str| &bodies.iter().find(|body| body.name == name).expect("a body").shape;
    let (ci, budget) = (generated(Preset::Ci).1, generated(Preset::Budget).1);
    let floaters = |zone: &ZoneDocument| -> Vec<Instance> {
        // Their IDs count the instances before them, which a preset's scatter moves.
        let floating = zone.instances.iter().filter(|instance| instance.floats.is_some());
        floating.map(|instance| Instance { id: String::new(), ..instance.clone() }).collect()
    };
    assert_eq!(floaters(ci), floaters(budget), "every preset's");
    let floaters = floaters(ci);
    let on = |shape: &WaterShape, instance: &Instance| shape.column(instance.at[0], instance.at[2]);
    let mut counts = [0; 3];
    for instance in &floaters {
        let floats = instance.floats.expect("floats");
        let at = instance.at;
        if let Some((surface, flow)) = on(body("lake"), instance) {
            assert!((at[1] - surface).abs() < 0.2 && flow == [0.0; 2] && floats.tether == 0.0, "{at:?}");
            counts[0] += 1;
        } else if let Some((surface, flow)) = on(body("river"), instance) {
            assert!((at[1] - surface).abs() < 0.2 && flow != [0.0; 2] && floats.tether > 0.0, "{at:?}");
            counts[1] += 1;
        } else {
            assert!((at[1] - simulation::SEA_HEIGHT).abs() < 0.2, "{at:?} on the sea");
            assert!(land::height([at[0], at[2]]) < simulation::SEA_HEIGHT - 2.0, "{at:?} over deep water");
            counts[2] += 1;
        }
    }
    assert_eq!(counts[..2], [floaters::LILY_PADS + 4, 2]);
    let near = |reach: f32| {
        let [_, half_z] = simulation::HALF_EXTENT;
        (0..=20)
            .map(|step| {
                let eye = [900.0, -half_z + 80.0 + step as f32 * (2.0 * half_z - 160.0) / 20.0];
                let within = |instance: &&Instance| {
                    let (dx, dz) = (instance.at[0] - eye[0], instance.at[2] - eye[1]);
                    dx * dx + dz * dz < reach * reach
                };
                floaters.iter().filter(within).count()
            })
            .min()
            .expect("steps")
    };
    assert!(near(256.0) > 64 && near(128.0) > 32, "{} and {} at the fewest", near(256.0), near(128.0));
    assert!(counts[2] < 330, "{} buoys", counts[2]);
    // `lake_shore`'s end, where `water-floaters` looks from: on the shore, its lily pads within 13 m and its boat
    // within 30 m, so they're a real share of the frame.
    let eye = [409.0, 141.5];
    assert!(body("lake").column(eye[0], eye[1]).is_none(), "the walk stands on land");
    let distance = |at: [f32; 3]| (at[0] - eye[0]).hypot(at[2] - eye[1]);
    let lake: Vec<&Instance> =
        floaters.iter().filter(|instance| on(body("lake"), instance).is_some()).collect();
    let pads = &lake[..floaters::LILY_PADS];
    assert!(pads.iter().all(|pad| distance(pad.at) < 13.0), "the pads near");
    assert!(lake.iter().all(|floater| distance(floater.at) < 30.0), "the boat and crates in view");
}

/// The generated terrain's layer table and its tiles, by cell.
fn terrain_tiles(
    sources: &BTreeMap<String, Source>,
    zone: &ZoneDocument,
) -> (TerrainLayersDocument, BTreeMap<[i32; 2], TileFile>) {
    let by_id: BTreeMap<AssetId, &Source> =
        sources.values().map(|source| (asset_id(PART, &source.path), source)).collect();
    let text = std::str::from_utf8(&by_id[&zone.terrain.expect("terrain")].bytes).unwrap();
    let document = TerrainDocument::from_ron(text).unwrap();
    let table = TerrainLayersDocument::from_ron(std::str::from_utf8(&by_id[&document.layers].bytes).unwrap())
        .unwrap();
    let tiles = document
        .tiles
        .iter()
        .map(|entry| (entry.cell, TileFile::read(&by_id[&entry.tile].bytes).unwrap()))
        .collect();
    (table, tiles)
}

/// M6 W21: Mobile-Low's four layers are the meadow, sand, rock and snow, in the table's order, and the forest floor
/// and the walks' worn path (M6 W22b) past them stand in as the meadow, so the frozen pond's snow draws as snow
/// there; the rock repeats at its own 12 m, the slope rule names it on its 28 to 48 degree ramp, and the terrain
/// desaturates as the zone's other grounds do.
#[test]
fn mobile_lows_layers_keep_the_snow_and_the_forest_floor_stands_in_as_the_meadow() {
    let (sources, zone) = generated(Preset::Ci);
    let (table, _) = terrain_tiles(sources, zone);
    let names: Vec<&str> = table.layers.iter().map(|layer| layer.name.as_str()).collect();
    assert_eq!(names, ["meadow", "sand", "rock", "snow", "forest_floor", "path"]);
    let lows: Vec<Option<u8>> = table.layers.iter().map(|layer| layer.low).collect();
    assert_eq!(lows, [None, None, None, None, Some(0), Some(0)]);
    let tilings: Vec<f32> = table.layers.iter().map(|layer| layer.tiling).collect();
    assert_eq!(tilings, [4.0, 4.0, 12.0, 4.0, 4.0, 4.0]);
    let by_id: BTreeMap<AssetId, &Source> =
        sources.values().map(|source| (asset_id(PART, &source.path), source)).collect();
    let material = &by_id[&table.material.expect("a material")].bytes;
    let material: TerrainMaterial =
        sapphire_serialize::from_ron(std::str::from_utf8(material).unwrap()).unwrap();
    assert_eq!(material.slope, Some(TerrainSlope { layer: 2, start: 28.0, end: 48.0 }));
    assert_eq!(material.distance.desaturation, tree::DESATURATION);
}

/// M6 W21: the macro tint's range by ground: sand within ±3% of its pale middle, snow its brightest channel full and
/// its luminance within 1%, rock grey (no hue of the tint's), the meadow within ±15% of its middle and spreading
/// across most of it; warmer on the land's crowns than in its hollows.
#[test]
fn the_macro_tint_keeps_each_grounds_range() {
    let unit = |byte: u8| f32::from(byte) / 255.0;
    let mut spread = BTreeMap::<&str, (f32, f32)>::new();
    let (mut warm_crowns, mut warm_hollows) = ((0.0, 0), (0.0, 0));
    for step in 0..4_000 {
        let at = [-1000.0 + (step % 80) as f32 * 25.3, -620.0 + (step / 80) as f32 * 24.7];
        let crown = crown(&Land::DIRECT, at);
        for ground in ["meadow", "forest_floor", "rock", "sand", "snow"] {
            let [r, g, b, a] = macro_tint(at, ground, crown);
            assert_eq!(a, 255);
            let value = unit(g);
            let range = TintRange::of(ground);
            assert!(
                (value - range.middle).abs() <= range.value + 1.0 / 255.0,
                "{ground} at {at:?}: {value} out of {range:?}"
            );
            if ground == "rock" {
                assert!(r == g && g == b, "rock at {at:?}: {r} {g} {b}");
            }
            if ground == "snow" {
                assert_eq!(r.max(g).max(b), 255, "snow at {at:?}");
                let luminance = 0.2126 * unit(r) + 0.7152 * unit(g) + 0.0722 * unit(b);
                assert!(luminance >= 0.99, "snow at {at:?}: {luminance}");
            }
            let held = spread.entry(ground).or_insert((f32::MAX, f32::MIN));
            *held = (held.0.min(value), held.1.max(value));
            if ground == "meadow" {
                let warmth = unit(r) - unit(b);
                if crown > 0.5 {
                    warm_crowns = (warm_crowns.0 + warmth, warm_crowns.1 + 1);
                } else if crown < -0.5 {
                    warm_hollows = (warm_hollows.0 + warmth, warm_hollows.1 + 1);
                }
            }
        }
    }
    let (low, high) = spread["meadow"];
    assert!(high - low > 0.27, "the meadow's tint spans {low} to {high}");
    assert!(warm_crowns.1 > 20 && warm_hollows.1 > 20, "{warm_crowns:?} crowns, {warm_hollows:?} hollows");
    let mean = |(sum, count): (f32, u32)| sum / count as f32;
    assert!(mean(warm_crowns) > 0.015 && mean(warm_hollows) < -0.015, "{warm_crowns:?}, {warm_hollows:?}");
}

/// M6 W21: the macro tint is the place's, so each tile's edge holds its neighbour's tint there, byte for byte,
/// across every edge of the terrain's tiles.
#[test]
fn each_tiles_tint_agrees_with_its_neighbours_on_their_edge() {
    let (sources, zone) = generated(Preset::Ci);
    let (_, tiles) = terrain_tiles(sources, zone);
    let mut edges = 0;
    for (&[x, z], tile) in &tiles {
        let last = tile.side - 1;
        if let Some(east) = tiles.get(&[x + 1, z]) {
            for j in 0..tile.side {
                assert_eq!(
                    tile.tint[tile.index_of(last, j)],
                    east.tint[east.index_of(0, j)],
                    "({x}, {z}) east {j}"
                );
            }
            edges += 1;
        }
        if let Some(south) = tiles.get(&[x, z + 1]) {
            for i in 0..tile.side {
                assert_eq!(
                    tile.tint[tile.index_of(i, last)],
                    south.tint[south.index_of(i, 0)],
                    "({x}, {z}) south {i}"
                );
            }
            edges += 1;
        }
    }
    assert!(edges > 1_000, "{edges} edges");
}

/// Every walk is one of the land's paths, point for point (M6 W22, `land::PATHS`), so the land under it stands as
/// W13a made it and its rail, and what stands along it, hold.
#[test]
fn every_walk_is_one_of_the_lands_paths() {
    let nature = document();
    for walk in &nature.walks {
        let path = land::PATHS.iter().find(|(name, _)| *name == walk.name);
        assert_eq!(path.map(|(_, points)| points.to_vec()), Some(walk.points.clone()), "{}", walk.name);
    }
    assert_eq!(nature.walks.len(), land::PATHS.len());
}

/// Every walk clears every rock's collider by a metre (M6 W22): no rail runs into a box, nor within a metre of
/// one, at any height it stands at; a turned box by the circle about its corners.
#[test]
fn every_walk_clears_every_rock() {
    let (_, zone) = generated(Preset::Ci);
    let colliders = simulation::colliders();
    for (name, ..) in
        simulation::ROCKS.iter().filter(|rock| rock.collides).flat_map(simulation::Rock::colliders)
    {
        let entry = colliders.colliders.iter().find(|entry| entry.name == name).expect("its collider");
        let sapphire_colliders::ColliderShape::Box { half_extents } = entry.shape else { panic!("a box") };
        for spline in &zone.splines {
            for pair in spline.points.windows(2) {
                for t in 0..=8 {
                    let t = t as f32 / 8.0;
                    let at: [f32; 3] =
                        std::array::from_fn(|axis| pair[0][axis] + (pair[1][axis] - pair[0][axis]) * t);
                    let round = half_extents[0].hypot(half_extents[2]);
                    let across = distance([at[0], at[2]], [entry.position[0], entry.position[2]]);
                    let above = ((at[1] - entry.position[1]).abs() - half_extents[1]).max(0.0);
                    let gap = (across - round).max(0.0).max(above);
                    assert!(gap > 1.0, "{} passes {gap} m from {name}", spline.name);
                }
            }
        }
    }
}

/// Each of the river's rocks stands through its surface and makes rapids beside it (M6 W22): the river's cook
/// reads its collider as an obstacle, as H3b's block was.
#[test]
fn the_rivers_rocks_make_rapids() {
    use sapphire_zone::water::river::WaterSiteKind;
    let cooked = simulation::colliders().cook().unwrap().to_cooked().unwrap().into_vec();
    let ground = crate::zone::scatter::ColliderGround::from_cooked(&cooked).unwrap();
    let field = land::terrain_field();
    let river = simulation::water().into_iter().find(|body| body.name == "river").unwrap();
    let WaterShape::River { points } = river.shape else { panic!("a river") };
    let water = crate::zone::water::WaterGround { colliders: Some(&ground), terrain: Some(&field) };
    let read = crate::zone::river::cook(&points, water).unwrap();
    let rapids: Vec<[f32; 3]> = read
        .sites
        .iter()
        .filter(|site| site.kind == WaterSiteKind::Rapids)
        .map(|site| site.position)
        .collect();
    for rock in simulation::ROCKS.iter().filter(|rock| rock.wet.is_some()) {
        let [(_, middle, half, _)] = rock.colliders().try_into().unwrap();
        let surface = rock.wet.unwrap();
        assert!(
            middle[1] - half[1] < surface && middle[1] + half[1] > surface,
            "{} through the surface",
            rock.name
        );
        // A rock in the pool under the fall stands in its foot's spray, which speaks for it.
        let near = rapids.iter().any(|site| distance([site[0], site[2]], rock.at) < 8.0);
        let pool = distance(rock.at, land::CLIFF.pool) < land::CLIFF.pool_radius + 2.0;
        assert!(near || pool, "no rapids by {}: {rapids:?}", rock.name);
    }
    assert_eq!(read.falls.len(), 1, "the one fall");
}

/// Each rock is drawn as its cover species' variant (M6 W22), scaled to its width, each of its colliders' boxes
/// inside the drawn stone, turned as the collider turns: every corner behind every face's plane. And the cliff's
/// outcrops' boxes fill their stones better (line 47's review): at a body's knee, 0.4 m over the foot, the drawn
/// stone's face stands at most 2.05 m beyond the boxes in any direction on `cliff_west` and 1.23 m on `cliff_east`,
/// where the old cube, 0.12 of the width, left 2.93 and 1.64 m.
#[test]
fn each_rocks_collider_is_inside_its_stone() {
    let species =
        crate::bench::cover::species(&dir().parent().unwrap().join(crate::bench::cover::PART)).unwrap();
    for rock in simulation::ROCKS.iter().filter(|rock| rock.collides) {
        let kind = species.iter().find(|kind| kind.name == rock.species).unwrap();
        let variant = kind.variants.iter().position(|variant| variant.name == rock.variant).unwrap();
        let tree::cover::Form::Rock(form) = &kind.form else { panic!("{} is a rock", rock.name) };
        let size = kind.variants[variant].size;
        let geometry = tree::cover::build::rock(form, size, kind.variant_seed(variant));
        let faces: Vec<(glam::Vec3, glam::Vec3)> = geometry
            .indices
            .chunks(3)
            .map(|triangle| {
                let [a, b, c] = [0, 1, 2].map(|k| glam::Vec3::from(geometry.positions[triangle[k] as usize]));
                (a, (b - a).cross(c - a))
            })
            .filter(|(_, normal)| normal.length_squared() > 1e-12)
            .collect();
        let scale = rock.width / size;
        let foot = glam::Vec3::new(rock.at[0], rock.foot(), rock.at[1]);
        let (sin, cos) = det::sin_cos(rock.turn.to_radians());
        // Into the stone's own space: unplaced, unturned, unscaled.
        let local = |world: glam::Vec3| {
            let d = world - foot;
            glam::Vec3::new(cos * d.x - sin * d.z, d.y, sin * d.x + cos * d.z) / scale
        };
        let boxes = rock.colliders();
        for (name, middle, half, turn) in &boxes {
            let (box_sin, box_cos) = det::sin_cos(turn.to_radians());
            for corner in 0..8 {
                let sign = |bit: u32| if corner >> bit & 1 == 1 { 1.0 } else { -1.0 };
                // The box's own corner, turned about +Y as the collider's rotation turns it.
                let (x, z) = (sign(0) * half[0], sign(2) * half[2]);
                let world = glam::Vec3::new(
                    middle[0] + box_cos * x + box_sin * z,
                    middle[1] + sign(1) * half[1],
                    middle[2] - box_sin * x + box_cos * z,
                );
                let at = local(world);
                for (a, normal) in &faces {
                    assert!(normal.dot(at - *a) <= 1e-3, "{name}'s corner {corner} outside its stone");
                }
            }
        }
        if rock.species != OUTCROP {
            continue;
        }
        // Out from the stone's middle at a body's knee, every 10 degrees: where the stone's face stands, and how far
        // the furthest box reaches.
        let knee = foot + glam::Vec3::Y * 0.4;
        let mut widest = 0.0f32;
        for step in 0..36 {
            let (s, c) = det::sin_cos((step as f32 * 10.0).to_radians());
            let way = glam::Vec3::new(c, 0.0, s);
            let (from, toward) = (local(knee), (local(knee + way) - local(knee)).normalize());
            let face = faces
                .iter()
                .filter(|(_, normal)| normal.dot(toward) > 1e-6)
                .map(|(a, normal)| normal.dot(*a - from) / normal.dot(toward))
                .fold(f32::MAX, f32::min)
                * scale;
            let reach = boxes
                .iter()
                .filter(|(_, middle, half, _)| (knee.y - middle[1]).abs() < half[1])
                .map(|(_, middle, half, turn)| {
                    let (box_sin, box_cos) = det::sin_cos(turn.to_radians());
                    let d = knee - glam::Vec3::from(*middle);
                    // The way and the start in the box's own frame; the ray leaves its slab x or z first.
                    let own = |v: glam::Vec3| {
                        glam::Vec3::new(box_cos * v.x - box_sin * v.z, 0.0, box_sin * v.x + box_cos * v.z)
                    };
                    let (o, w) = (own(d), own(way));
                    let exit = |o: f32, w: f32, h: f32| {
                        if w.abs() < 1e-6 { f32::MAX } else { ((h * w.signum()) - o) / w }
                    };
                    exit(o.x, w.x, half[0]).min(exit(o.z, w.z, half[2])).max(0.0)
                })
                .fold(0.0, f32::max);
            widest = widest.max(face - reach);
        }
        assert!(widest < 2.1, "{}'s face stands {widest} m beyond its boxes", rock.name);
    }
}

/// Nothing grows in a rock (M6 W22b; Z3's foliage and world-look reads): on both presets no meadow tree stands within
/// its crown's reach of any rock's footprint (half its width about its middle), no plant the forest's rules place
/// within its footprint (a tree within its crown's reach, the cover within a metre), and the terrain's cover grows no
/// grass at a rock's middle or on its rim, 0.45 and 0.5 of its width out. The outcrops are backdrop instances, which
/// no rule's keep-off of the zone's instances sees, so the generator keeps the plants off them itself.
#[test]
fn no_tree_or_cover_stands_in_a_rock() {
    use sapphire_zone::foliage::{FoliageModel, GroundPoint, Region, Surroundings, place_rules};
    let nature = document();
    let ground = |x: f32, z: f32| {
        Some(GroundPoint { height: land::height([x, z]), normal: Land::DIRECT.normal([x, z], SPACING) })
    };
    for preset in [Preset::Ci, Preset::Budget] {
        let (sources, zone) = generated(preset);
        let trees: Vec<AssetId> = nature
            .trees
            .iter()
            .flat_map(|kind| {
                kind.ages
                    .iter()
                    .map(move |age| asset_id("trees", &format!("{0}/{0}_{age}.glb", kind.species)))
            })
            .collect();
        for rock in &simulation::ROCKS {
            let footprint = rock.width / 2.0;
            for tree in zone.instances.iter().filter(|instance| trees.contains(&instance.mesh)) {
                let off = distance([tree.at[0], tree.at[2]], rock.at) - footprint;
                assert!(off > ROCK_CROWN, "{preset}: a meadow tree {off} m off {}", rock.name);
            }
        }
        // The forest's plants about each rock, as the cook places them on the land.
        let document = forest::document(&nature, *nature.presets.get(preset));
        let mut seen = 0;
        for rock in &simulation::ROCKS {
            let footprint = rock.width / 2.0;
            let reach = footprint + 2.0 * ROCK_CROWN;
            let region = Region {
                min: [rock.at[0] - reach, rock.at[1] - reach],
                max: [rock.at[0] + reach, rock.at[1] + reach],
            };
            for plant in place_rules(&document, &ground, &Surroundings::default(), region) {
                let kind = &document.kinds[plant.kind as usize];
                let [x, _, z] = plant.instance.position;
                let off = distance([x, z], rock.at) - footprint;
                let clear = if matches!(kind.model, FoliageModel::Tree(_)) { ROCK_CROWN } else { ROCK_CLEAR };
                assert!(off > clear, "{preset}: {} {off} m off {}", kind.name, rock.name);
                seen += 1;
            }
        }
        assert!(seen > 0, "{preset}: no plant placed about the forest's rock");
        // The grass: the tile sample nearest each point.
        let cover = |at: [f32; 2]| {
            let cell = at.map(|v| (v / simulation::CELL_SIZE).floor() as i32);
            let path = format!("{TERRAIN_DIR}/{PART}.{}.{}{TILE_SUFFIX}", cell[0], cell[1]);
            let tile = TileFile::read(&sources[&path].bytes).expect("a tile reads");
            let [i, j] = [0, 1].map(|axis| {
                ((at[axis] - cell[axis] as f32 * simulation::CELL_SIZE) / SPACING).round() as u32
            });
            tile.cover[tile.index_of(i.min(tile.side - 1), j.min(tile.side - 1))][0]
        };
        for rock in simulation::ROCKS.iter().filter(|rock| rock.wet.is_none()) {
            let mut points = vec![rock.at];
            for share in [0.45, 0.5] {
                for step in 0..16 {
                    let (sin, cos) = det::sin_cos((step as f32 * 22.5).to_radians());
                    let out = share * rock.width;
                    points.push([rock.at[0] + cos * out, rock.at[1] + sin * out]);
                }
            }
            for at in points {
                assert_eq!(cover(at), 0, "{preset}: grass at {at:?} in {}", rock.name);
            }
        }
    }
}

/// Where a walk's worn path crosses an edge between grounds (M6 W22b), the control map's one overlay is whichever
/// blends in more, so the path's rim fades into the edge's blend: the overlay's share never drops below the edge's
/// as the path wears in from nothing, and the path holds the middle.
#[test]
fn the_worn_path_fades_into_an_edges_blend() {
    let edge = Some(("forest_floor", 100));
    assert_eq!(overlaid(edge, 0.0), edge, "no path, the edge");
    assert_eq!(overlaid(None, 0.0), None);
    assert_eq!(overlaid(None, 0.5), Some((PATH_GROUND, 128)));
    assert_eq!(overlaid(edge, 0.1), edge, "the path's rim, under the edge's blend");
    assert_eq!(overlaid(edge, 1.0), Some((PATH_GROUND, 255)), "the tread");
    let mut last = 0;
    for step in 0..=100 {
        let (_, blend) = overlaid(edge, step as f32 / 100.0).expect("an overlay");
        assert!(blend >= 100 && blend >= last, "step {step}: {blend} after {last}");
        last = blend;
    }
}

/// Mobile-Low draws fewer rocks (M6 W22b): every outcrop no body meets, the four landmarks, the valley's five and the
/// coast's three, is far dressing, which that tier leaves out, each 40 m or more from every walk, so no walk passes
/// one it leaves out; the falls' two, which collide, and the river's stones are every tier's.
#[test]
fn mobile_low_leaves_out_the_far_rocks() {
    let nature = document();
    let (_, zone) = generated(Preset::Ci);
    let mut far = Vec::new();
    for rock in &simulation::ROCKS {
        let instance = (zone.instances.iter())
            .find(|instance| [instance.at[0], instance.at[2]] == rock.at)
            .expect("each rock is an instance");
        assert_eq!(instance.far, rock.species == OUTCROP && !rock.collides, "{}", rock.name);
        if !instance.far {
            continue;
        }
        far.push(rock.name);
        for walk in &nature.walks {
            let off = from_polyline(rock.at, &walk.points);
            assert!(off >= 40.0, "{} is {off} m from `{}`", rock.name, walk.name);
        }
    }
    assert_eq!(far.len(), 12, "{far:?}");
    assert!(far.iter().filter(|name| name.starts_with("landmark_")).count() == 4, "{far:?}");
    assert!(zone.instances.iter().filter(|instance| instance.far).count() == far.len());
}

/// The scale cues (M6 W22b): both ruins stand, each on ground varying under 0.8 m across it, and each fence run's
/// posts, most of them, with a rail between each two that stand; every cue clears every walk's rail by a metre and
/// the lamps' lights and posts by [`cues::LAMP_CLEAR`], stands out of the water and off every rock, and far from the
/// falls' shelf (H8b's: its pool 7 m about (227.8, -424.4)); no meadow tree stands within [`CUE_TREE_CLEAR`] of
/// one; and each assembly builds at both details.
#[test]
fn the_scale_cues_stand_clear_of_the_walks_and_the_lamps() {
    let nature = document();
    let lamps = walk_lamps(&nature, &Land::DIRECT);
    let cues = scale_cues(&nature, &lamps);
    let spots: Vec<[f32; 2]> = lamps
        .iter()
        .flat_map(|lamp| {
            let [x, _, z] = lamp.light.position;
            let (sin, cos) = det::sin_cos(lamp.turn.to_radians());
            [[x, z], [x + cos * LAMP_POST_OUT, z - sin * LAMP_POST_OUT]]
        })
        .collect();
    let clear = |at: [f32; 2], reach: f32, what: &str| {
        for walk in &nature.walks {
            let off = from_polyline(at, &walk.points) - reach;
            assert!(off >= cues::CUE_CLEAR, "{what} {off} m from `{}`", walk.name);
        }
        for spot in &spots {
            assert!(distance(at, *spot) - reach >= cues::LAMP_CLEAR, "{what} at a lamp, {spot:?}");
        }
        assert!(Land::DIRECT.water_reach(at) > reach + WATER_CLEAR, "{what} in the water");
        assert!(from_rocks(at) > reach, "{what} in a rock");
        assert!(distance(at, [227.8, -424.4]) > 7.0 + reach + 20.0, "{what} on the falls' shelf");
    };
    assert_eq!(cues.ruins.len(), 2, "both ruins stand");
    for ruin in &cues.ruins {
        clear([ruin.at[0], ruin.at[2]], ruin.reach, ruin.prefab);
        let [high, low] = ruin.ground;
        assert!(high - low < 0.8, "{} on ground {} m uneven", ruin.prefab, high - low);
    }
    assert_eq!(cues.fences.len(), 3);
    for posts in &cues.fences {
        let standing = posts.iter().flatten().count();
        assert!(standing >= 10 && standing * 10 >= posts.len() * 8, "{standing} of {} posts", posts.len());
        for pair in posts.windows(2) {
            match pair {
                [Some(a), Some(b)] => {
                    for t in 0..=10 {
                        let t = t as f32 / 10.0;
                        let at = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                        clear(at, 0.06, "a fence");
                    }
                }
                [Some(a), None] | [None, Some(a)] => clear(*a, 0.06, "a post"),
                _ => {}
            }
        }
    }
    let trees: Vec<AssetId> = (nature.trees.iter())
        .flat_map(|kind| {
            kind.ages.iter().map(move |age| asset_id("trees", &format!("{0}/{0}_{age}.glb", kind.species)))
        })
        .collect();
    for preset in [Preset::Ci, Preset::Budget] {
        let (_, zone) = generated(preset);
        for tree in zone.instances.iter().filter(|instance| trees.contains(&instance.mesh)) {
            let off = cues.from([tree.at[0], tree.at[2]]);
            assert!(off > CUE_TREE_CLEAR, "{preset}: a tree {off} m from a cue");
        }
    }
    let mut sources = Vec::new();
    cue_sources(&mut sources, asset_id(PART, "materials/rock.material.ron"));
    for source in sources.iter().filter(|source| source.path.ends_with(".assembly.ron")) {
        let assembly = crate::assembly::read(&source.bytes).unwrap();
        for detail in [crate::assembly::Detail::Full, crate::assembly::Detail::Light] {
            let mesh =
                crate::assembly::assemble(&assembly, detail, &mut |file| panic!("no piece file: {file}"));
            assert!(mesh.is_ok(), "{}: {:?}", source.path, mesh.err());
        }
    }
}

#[test]
fn impostors_name_distinct_ages_of_their_tree() {
    let mut nature = document();
    let scale = *nature.presets.get(Preset::Ci);
    for age in ["matuer", "old"] {
        nature.trees[0].impostors[0] = age.into();
        let error = check(&nature, scale).unwrap_err();
        assert!(error.contains("broadleaf") && error.contains(age), "{error}");
    }
    nature.trees[0].impostors.remove(0);
    check(&nature, scale).unwrap();
    nature.trees[0].impostors.clear();
    check(&nature, scale).unwrap();
}
