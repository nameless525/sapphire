//! The district's documents, generated but not cooked: what each preset makes, against the spec's budgets.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use sapphire_assets::{AssetBudgets, AssetKind};

use super::*;

/// The repository's `bench/district/`.
fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/district")
}

/// What a preset generates, read back.
struct Generated {
    district: BenchDistrict,
    plan: Plan,
    zone: ZoneDocument,
    sources: BTreeMap<String, Source>,
}

fn generated(preset: Preset) -> Generated {
    generated_for(preset, Cook::Desktop)
}

/// What a preset generates for `cook`, read back.
fn generated_for(preset: Preset, cook: Cook) -> Generated {
    let district: BenchDistrict = read_document(&dir().join("district.ron")).unwrap();
    let sources: BTreeMap<String, Source> = generate(&dir(), preset, cook)
        .unwrap()
        .into_iter()
        .map(|source| (source.path.clone(), source))
        .collect();
    let zone = sapphire_serialize::from_ron(std::str::from_utf8(&sources[ZONE].bytes).unwrap()).unwrap();
    let plan = Plan::new(&district, district.presets.get(preset).cells);
    Generated { district, plan, zone, sources }
}

/// The materials a source's sidecar binds.
fn bound(source: &Source) -> Vec<AssetId> {
    match &source.sidecar {
        Some((ImportSettings::Assembly(settings), _)) => settings.materials.values().copied().collect(),
        _ => Vec::new(),
    }
}

/// A lot's ground, as its turn lays its footprint.
fn lot_rect(district: &BenchDistrict, lot: &Lot) -> Rect {
    let [width, depth] = district.buildings.footprints[lot.footprint];
    let across = lot.turn == 90.0 || lot.turn == 270.0;
    Rect::about(lot.middle, if across { [depth * 0.5, width * 0.5] } else { [width * 0.5, depth * 0.5] })
}

/// Lights whose reach meets the view from `eye` along `forward` (unit), out to `far` metres: a
/// camera's frustum seen from above, 55° high at 16:9 (the zone walk's), so about 42.8° either side.
fn lights_in_view(lights: &[Light], eye: [f32; 2], forward: [f32; 2], far: f32) -> usize {
    const SIN: f32 = 0.6794;
    const COS: f32 = 0.7337;
    lights
        .iter()
        .filter(|light| {
            let to = [light.position[0] - eye[0], light.position[2] - eye[1]];
            let ahead = to[0] * forward[0] + to[1] * forward[1];
            let side = (to[0] * forward[1] - to[1] * forward[0]).abs();
            ahead > -light.range && ahead < far + light.range && side * COS - ahead * SIN <= light.range
        })
        .count()
}

/// Bytes a set's three maps take at `size` texels with every level: BC7 and BC5 are a byte a texel, in
/// 4 × 4 blocks, so a level under 4 texels still takes a block.
fn set_bytes(size: u32) -> u64 {
    let mut bytes = 0;
    let mut side = size;
    loop {
        let blocks = u64::from(side.div_ceil(4));
        bytes += blocks * blocks * 16;
        if side == 1 {
            break;
        }
        side /= 2;
    }
    3 * bytes
}

#[test]
fn the_budget_district_holds_the_specs_counts() {
    let Generated { district, plan, zone, sources } = generated(Preset::Budget);
    let grounds =
        zone.placements.iter().filter(|p| p.prefab == asset_id(PART, &prefab_path("ground"))).count();
    let cells: BTreeSet<_> = zone.placements.iter().map(|p| plan.cell_of([p.at[0], p.at[2]])).collect();
    assert_eq!((grounds, cells.len()), (64, 64), "8 × 8 cells, each with its ground");
    assert_eq!(zone.grid.cell_size, 32.0);

    let meshes: BTreeSet<_> = zone.instances.iter().map(|instance| instance.mesh).collect();
    let variants = sources.keys().filter(|path| path.starts_with("buildings/")).count();
    assert_eq!((meshes.len(), variants), (40, 40), "forty building variants, every one standing");
    assert_eq!(zone.instances.len(), plan.lots.len());

    let props = zone.placements.len() - grounds;
    eprintln!(
        "budget: {} cells, {} buildings of {} variants, {props} props {:?}, {} lights, {} closures",
        cells.len(),
        zone.instances.len(),
        meshes.len(),
        plan.prop_counts(),
        zone.lights.len(),
        plan.closures.len(),
    );
    assert!((6000..=10_000).contains(&props), "{props} props");
    assert!(zone.lights.iter().all(|light| light.at_night && light.shape == LightShape::Point));
    assert_eq!(zone.lights.len(), plan.lights.len());
    assert_eq!(zone.splines.iter().map(|spline| spline.name.as_str()).collect::<Vec<_>>(), [TOUR]);
    // Every variant's slots and every cell's palette within a cell's mesh's sixteen materials.
    assert!(zone.placements.iter().all(|placement| placement.materials.len() <= 3));
    assert_eq!(district.palette, 16);
    // The budget's desktop cells carry fewer (M5 B7), which holds the tour's worst frame at spec §3.4's 2,500
    // main draws: a cell's merged mesh draws a call a material.
    let palette = district.palette(district.presets.budget, Cook::Desktop);
    assert_eq!((district.presets.budget.palette, district.presets.ci.palette), (Some(palette), None));
    let most = cell_materials(&plan, &zone).values().map(BTreeSet::len).max().unwrap();
    assert_eq!(most, palette as usize, "a budget cell binds {most} sets");
}

#[test]
fn the_tour_passes_every_variant_and_every_set() {
    let both = |preset| [(preset, Cook::Desktop), (preset, Cook::Mobile)];
    for (preset, cook) in both(Preset::Ci).into_iter().chain(both(Preset::Budget)).chain(both(Preset::Double))
    {
        let Generated { district, plan, zone, sources } = generated_for(preset, cook);
        let sets = district.presets.get(preset).texture_sets;
        if preset != Preset::Ci {
            assert_eq!(sets, if preset == Preset::Budget { 160 } else { 320 });
        }
        // What a walk along it has in view close by.
        const NEAR: f32 = SEEN;
        let mut seen = BTreeSet::new();
        let mut standing = BTreeSet::new();
        for instance in &zone.instances {
            if plan.from_tour([instance.at[0], instance.at[2]]) <= NEAR {
                standing.insert(instance.mesh);
                let path = (0..district.buildings.variants)
                    .map(building_path)
                    .find(|path| asset_id(PART, path) == instance.mesh)
                    .unwrap();
                seen.extend(bound(&sources[&path]));
            }
        }
        let tour_cells = plan.tour_cells();
        for placement in &zone.placements {
            let ground = placement.prefab == asset_id(PART, &prefab_path("ground"));
            // A cell's ground is seen from anywhere in it.
            let at = if ground { plan.cell_of([placement.at[0], placement.at[2]]) } else { [u32::MAX; 2] };
            if plan.from_tour([placement.at[0], placement.at[2]]) <= NEAR || tour_cells.contains(&at) {
                seen.extend(placement.materials.values().copied());
            }
        }
        if preset != Preset::Ci {
            assert_eq!(
                standing.len(),
                district.buildings.variants as usize,
                "{preset} for {cook}: a variant stands away"
            );
        }
        for set in 0..sets {
            let id = asset_id(PART, &format!("materials/set_{set:03}.material.ron"));
            assert!(seen.contains(&id), "{preset} for {cook}: the tour doesn't pass set {set}");
        }
    }
}

#[test]
fn the_lights_meet_both_tiers_along_the_tour() {
    let Generated { plan, zone, .. } = generated(Preset::Budget);
    // The long view: west along the street from the district's east end, inside desktop's 256 m.
    let (eye, to) = (plan.tour[2], plan.tour[3]);
    let length = distance(eye, to);
    let forward = [(to[0] - eye[0]) / length, (to[1] - eye[1]) / length];
    let long = lights_in_view(&zone.lights, eye, forward, 256.0);
    // Along the tour, looking along it, inside mobile's 128 m: all but where a leg ends facing the boundary
    // wall or a block's side, a few metres from it.
    let (mut least, mut under, mut points) = ((usize::MAX, [0.0; 2]), 0, 0);
    for leg in plan.tour.windows(2) {
        let length = distance(leg[0], leg[1]);
        let forward = [(leg[1][0] - leg[0][0]) / length, (leg[1][1] - leg[0][1]) / length];
        let steps = (length / 2.0).ceil() as u32;
        for step in 0..steps {
            let along = step as f32 * 2.0;
            let eye = [leg[0][0] + forward[0] * along, leg[0][1] + forward[1] * along];
            let seen = lights_in_view(&zone.lights, eye, forward, 128.0);
            if seen < least.0 {
                least = (seen, eye);
            }
            points += 1;
            under += usize::from(seen < 8);
        }
    }
    eprintln!(
        "lights in view: {long} on the long view; along the tour at least {least:?}, under 8 at {under} of {points} \
         points, {} in all",
        zone.lights.len()
    );
    assert!(long >= 64, "the long view meets {long} lights, under desktop's 64");
    assert!(under * 50 <= points, "{under} of {points} points along the tour see under mobile's 8 lights");
}

#[test]
fn the_budgets_textures_fill_the_pool_and_double_twice() {
    let district: BenchDistrict = read_document(&dir().join("district.ron")).unwrap();
    let pool = AssetBudgets::DESKTOP.resident[AssetKind::Texture.index()];
    let bytes = |preset: Preset| {
        let scale = district.presets.get(preset);
        u64::from(scale.texture_sets) * set_bytes(scale.texture_size)
    };
    let (budget, double) = (bytes(Preset::Budget), bytes(Preset::Double));
    // Within a hundredth: a set's smallest levels round up to whole blocks.
    assert!(budget.abs_diff(pool) * 100 <= pool, "{budget} bytes against the pool's {pool}");
    assert!(double.abs_diff(2 * pool) * 100 <= 2 * pool, "{double} bytes against twice the pool");
    let sources = generated(Preset::Budget).sources;
    assert!(sources.keys().filter(|path| path.starts_with("materials/")).count() == 160);

    // On mobile the budget's sets store their level nearest the mobile pool (M5 M1): 1K, 640 MiB of maps
    // at full residency against 600.
    let mobile_pool = AssetBudgets::MOBILE.resident[AssetKind::Texture.index()];
    let scale = district.presets.get(Preset::Budget);
    let off = |size: u32| (u64::from(scale.texture_sets) * set_bytes(size)).abs_diff(mobile_pool);
    assert!(
        off(MOBILE_SET_SIZE) < off(MOBILE_SET_SIZE * 2) && off(MOBILE_SET_SIZE) < off(MOBILE_SET_SIZE / 2)
    );
    let capped = MaxSize { mobile: NonZeroU32::new(MOBILE_SET_SIZE), ..MaxSize::NONE };
    for (preset, sources) in [(Preset::Budget, sources), (Preset::Ci, generated(Preset::Ci).sources)] {
        let size = district.presets.get(preset).texture_size;
        let maps: Vec<MaxSize> = sources
            .values()
            .filter_map(|source| match &source.sidecar {
                Some((ImportSettings::ProceduralTexture(settings), _)) => Some(settings.max_size),
                _ => None,
            })
            .collect();
        let cap = if size > MOBILE_SET_SIZE { capped } else { MaxSize::NONE };
        assert!(!maps.is_empty() && maps.iter().all(|&max_size| max_size == cap), "{preset}: {size} texels");
    }
    eprintln!(
        "textures: budget {budget} bytes, double {double}, desktop pool {pool}; mobile {} bytes, mobile pool \
         {mobile_pool}",
        u64::from(scale.texture_sets) * set_bytes(MOBILE_SET_SIZE.min(scale.texture_size))
    );
}

#[test]
fn the_zones_simulation_is_the_codes() {
    let both = |preset| [(preset, Cook::Desktop), (preset, Cook::Mobile)];
    for (preset, cook) in both(Preset::Ci).into_iter().chain(both(Preset::Budget)) {
        let Generated { district, zone, sources, .. } = generated_for(preset, cook);
        let cells = district.presets.get(preset).cells;
        let code = simulation::simulation(cells);
        assert_eq!(zone.simulation().unwrap(), code, "{preset} for {cook}");
        assert_eq!(sources[ENCOUNTER].bytes, document_bytes(&simulation::encounter()), "{preset}");
        assert_eq!(sources[COLLIDERS].bytes, document_bytes(&simulation::colliders()), "{preset}");
        assert_eq!(zone.encounters, [asset_id(PART, ENCOUNTER)]);
        // The IDs the code gives what the generator writes are the generator's.
        assert_eq!(asset_id(PART, ENCOUNTER), simulation::encounter_id());
        assert_eq!(zone.colliders, Some(asset_id(PART, COLLIDERS)));
        assert_eq!(asset_id(PART, COLLIDERS), simulation::colliders_id());
    }
}

#[test]
fn the_fight_stands_clear_in_the_plaza() {
    for preset in [Preset::Ci, Preset::Budget] {
        let Generated { district, plan, zone, .. } = generated(preset);
        let mut taken: Vec<Rect> = plan.lots.iter().map(|lot| lot_rect(&district, lot)).collect();
        for prop in &plan.props {
            let [x, z] = district.props.get(&prop.prefab).map_or([0.0; 2], |prop| prop.clear);
            let across = prop.turn == 90.0 || prop.turn == 270.0;
            taken.push(Rect::about(prop.at, if across { [z, x] } else { [x, z] }));
        }
        let plaza = plan.plaza();
        for spawner in &zone.spawners {
            let at = [spawner.position[0], spawner.position[2]];
            // Half a metre about it, for a body.
            let body = Rect::about(at, [0.5, 0.5]);
            assert!(
                !taken.iter().any(|rect| rect.overlaps(&body)),
                "{preset}: {} stands in something",
                spawner.name
            );
            if spawner.name.starts_with("plaza_") {
                assert!(plaza.contains(at), "{preset}: {} stands outside the plaza", spawner.name);
            }
        }
        // The plaza's volume lies inside its paving, and holds nothing but its rim's furniture.
        let trigger = zone.triggers.iter().find(|trigger| trigger.name == "plaza").unwrap();
        let sapphire_zone::document::Volume::Box { half_extents } = trigger.volume else { panic!("a box") };
        let volume =
            Rect::about([trigger.position[0], trigger.position[2]], [half_extents[0], half_extents[2]]);
        assert!(
            plaza.contains(volume.min) && plaza.contains(volume.max),
            "{preset}: {volume:?} in {plaza:?}"
        );
        assert!(!plan.lots.iter().any(|lot| lot_rect(&district, lot).overlaps(&volume)));
    }
}

#[test]
fn the_ci_district_is_small_and_has_every_kind_of_thing() {
    let Generated { district, plan, zone, sources } = generated(Preset::Ci);
    let counts = plan.prop_counts();
    for name in district.props.keys().map(String::as_str).chain(["closure"]) {
        assert!(counts.get(name).is_some_and(|count| *count > 0), "ci places no `{name}`");
    }
    assert_eq!(
        zone.placements.iter().filter(|p| p.prefab == asset_id(PART, &prefab_path("ground"))).count(),
        16
    );
    assert!(!zone.instances.is_empty() && !zone.lights.is_empty());
    assert!(sources.contains_key(DAY) && sources[DAY].sidecar.is_none());
    eprintln!(
        "ci: {} buildings, {} props {counts:?}, {} lights, {} sources",
        zone.instances.len(),
        zone.placements.len() - 16,
        zone.lights.len(),
        sources.len()
    );
}

#[test]
fn a_wrong_document_is_an_error() {
    let district: BenchDistrict = read_document(&dir().join("district.ron")).unwrap();
    let scale = district.presets.budget;
    assert!(check(&district, scale).is_ok());
    assert!(check(&district, DistrictScale { cells: 7, ..scale }).is_err(), "odd");
    assert!(check(&district, DistrictScale { cells: 2, ..scale }).is_err(), "too few");
    assert!(
        check(&BenchDistrict { cell_size: 30.0, ..district.clone() }, scale).is_err(),
        "not the code's cells"
    );
    let mut same = district.clone();
    same.buildings.storeys = vec![1, 2, 3, 4, 5];
    assert!(check(&same, scale).is_err(), "variants that come out the same");
    let mut missing = district.clone();
    missing.dressing.frontage.push("fountain".to_owned());
    assert!(check(&missing, scale).is_err(), "a prop it doesn't hold");
    let phones = |phone_palette| BenchDistrict { phone_palette, ..district.clone() };
    assert!(check(&phones(0), scale).is_err(), "a phone cell binds no set");
    assert!(check(&phones(17), scale).is_err(), "more sets on the phones than the desktop");
    let own = |palette| DistrictScale { palette: Some(palette), ..scale };
    assert!(check(&district, own(district.phone_palette - 1)).is_err(), "a preset's under the phones'");
    assert!(check(&district, own(0)).is_err(), "a preset's cell binds no set");
    // Too many sets for the tour to pass.
    let plan = Plan::new(&district, 4);
    assert!(Assignment::new(&plan, &district.buildings, 1, 1000, &BTreeMap::new()).is_err());
}

/// The materials each cell's ground and props bind: what its merged mesh draws, a call each.
fn cell_materials(plan: &Plan, zone: &ZoneDocument) -> BTreeMap<[u32; 2], BTreeSet<AssetId>> {
    let mut cells: BTreeMap<[u32; 2], BTreeSet<AssetId>> = BTreeMap::new();
    for placement in &zone.placements {
        let cell = plan.cell_of([placement.at[0], placement.at[2]]);
        cells.entry(cell).or_default().extend(placement.materials.values().copied());
    }
    cells
}

/// The zone apart from the material choices allowed to differ between cooks and presets.
fn unbound(zone: &ZoneDocument) -> ZoneDocument {
    let mut zone = zone.clone();
    for placement in &mut zone.placements {
        placement.materials.clear();
    }
    zone
}

#[test]
fn doubling_the_texture_pool_preserves_the_budget_crowd_and_zone() {
    for cook in [Cook::Desktop, Cook::Mobile] {
        let budget = generated_for(Preset::Budget, cook);
        let double = generated_for(Preset::Double, cook);
        let people = double.zone.ambient.as_ref().expect("double also exercises the crowd");
        let walking: usize = people.walks.iter().map(|walk| walk.count as usize).sum();
        assert_eq!(people.posts.len() + walking, 720);
        assert!(unbound(&budget.zone) == unbound(&double.zone), "{cook}: only bindings may change");
    }
}

/// The phones' cells carry four materials where the desktop's carry sixteen (M5 B6), and nothing else differs:
/// every source but the zone is the desktop's byte for byte, and the zone differs only in its placements' binds.
#[test]
fn the_phones_cells_draw_four_materials_where_the_desktops_draw_sixteen() {
    for preset in [Preset::Ci, Preset::Budget, Preset::Double] {
        let desktop = generated_for(preset, Cook::Desktop);
        let phone = generated_for(preset, Cook::Mobile);
        assert_eq!((desktop.district.palette, desktop.district.phone_palette), (16, 4));
        // Grounds and props alike: a cell's placements bind no set outside its four.
        let most = |generated: &Generated| {
            cell_materials(&generated.plan, &generated.zone).values().map(BTreeSet::len).max().unwrap()
        };
        assert!(most(&phone) <= 4, "{preset}: a phone cell binds {} sets", most(&phone));
        if preset != Preset::Ci {
            assert!(most(&desktop) > 4, "{preset}: the desktop's cells keep their palette");
        }
        assert_eq!(desktop.sources.keys().collect::<Vec<_>>(), phone.sources.keys().collect::<Vec<_>>());
        for (path, source) in &desktop.sources {
            if path != ZONE {
                assert!(phone.sources[path] == *source, "{preset}: {path} differs on the phones");
            }
        }
        assert!(
            unbound(&desktop.zone) == unbound(&phone.zone),
            "{preset}: the zones differ past their binds"
        );
        assert!(desktop.zone.placements != phone.zone.placements, "{preset}: the binds are the phones' own");
    }
}

#[test]
fn district_probe_counts_are_bounded_before_generation() {
    let mut district: BenchDistrict = read_document(&dir().join("district.ron")).unwrap();
    let scale = *district.presets.get(Preset::Ci);
    let plan = Plan::new(&district, scale.cells);
    assert_eq!(reflection_probes(&plan, &district.reflections).len(), 24);
    for spacing in [0.0, -1.0, f32::NAN, f32::INFINITY, 1e-10] {
        district.reflections.avenue_spacing = spacing;
        assert!(check(&district, scale).unwrap_err().contains("avenue_spacing"));
    }
    district.reflections.avenue_spacing = 16.0;
    district.reflections.plaza = u32::MAX;
    assert!(check(&district, scale).unwrap_err().contains("plaza"));
}

#[test]
fn sparse_lanterns_can_leave_the_plaza_bare() {
    let mut district: BenchDistrict = read_document(&dir().join("district.ron")).unwrap();
    let scale = *district.presets.get(Preset::Ci);
    let width = Plan::new(&district, scale.cells).plaza().size(0);
    for spacing in [width * 0.5, width, width + 1.0, 64.0] {
        district.lanterns.spacing = spacing;
        check(&district, scale).unwrap();
        let plan = Plan::new(&district, scale.cells);
        if spacing >= width {
            assert!(plan.lights.iter().all(|&at| !plan.plaza().contains(at)));
        }
    }
}

#[test]
fn generated_probe_grids_must_pass_the_baker_for_both_cooks() {
    let Generated { district, plan, zone, .. } = generated(Preset::Ci);
    let mut grid = district.probe_grid;
    grid.spacing.mobile = 0.0;
    assert!(probe_grid(&grid, &plan, &zone).unwrap_err().contains("`probe_grid` for mobile"));
    grid = district.probe_grid;
    grid.floor = grid.top + 1.0;
    assert!(probe_grid(&grid, &plan, &zone).unwrap_err().contains("`probe_grid` for desktop"));
}

#[test]
fn a_district_refuses_an_oversized_crowd_before_making_posts() {
    let mut district: BenchDistrict = read_document(&dir().join("district.ron")).unwrap();
    let scale = district.presets.ci;
    let plan = Plan::new(&district, scale.cells);
    assert!(crowd(&district, scale, &plan).unwrap().is_some());
    district.crowd.as_mut().unwrap().posts_per_side = sapphire_zone::ambient::MAX_POSTS as u32 + 1;
    assert!(crowd(&district, scale, &plan).unwrap_err().contains("posts"));
    assert!(crowd(&district, DistrictScale { crowd: false, ..scale }, &plan).unwrap().is_none());
    let config = district.crowd.as_mut().unwrap();
    config.posts_per_side = 1;
    config.walkers_per_side = sapphire_zone::ambient::MAX_WALKERS;
    assert!(crowd(&district, scale, &plan).unwrap_err().contains("people"));
}

#[test]
fn the_tour_cannot_count_unused_variants_toward_texture_coverage() {
    let mut district: BenchDistrict = read_document(&dir().join("district.ron")).unwrap();
    district.buildings.variants = 60;
    district.buildings.gap = [5.0, 6.0];
    let plan = Plan::new(&district, district.presets.ci.cells);
    let slots = plan.props.iter().map(|prop| (prop.prefab.clone(), 4)).collect();
    let assign = |sets| Assignment::new(&plan, &district.buildings, 4, sets, &slots);
    let Err(error) = assign(300) else { panic!("the tour misses some building variants") };
    assert!(error.contains("texture sets missing") && error.contains("120"), "{error}");
    assert!(assign(4).is_ok());
}
