//! A key holds everything its bytes were made from (M6 Z3): no source reads as two versions in one cook, and what
//! a cooked format holds is in its key. The reads of one kind of asset are tested beside that kind
//! (`zone_tests`, `move_tests`); these save a file between two assets that read it.

use std::cell::Cell;

use sapphire_assets::character_maps::{MaterialId, ilm};
use sapphire_assets::material::{AnimeCharacterMaterial, CharacterRegion, EnvironmentMaterial};
use sapphire_assets::pack::PackReader;
use sapphire_assets::variant::CharacterVariant;

use super::clip_tests::{Tree, by_id, clips_on, move_hips};
use super::zone_tests::{
    FOLIAGE, GRID, LAMP, STONE, WOOD, ZONE, add_probe_grid, foliage_tree, piece_glb, placements, prefab,
    read_zone, tree, weather_states, write_zone,
};
use super::*;
use crate::audit;
use crate::clip::ClipSettings;
use crate::gltf_writer::GltfWriter;
use crate::import::gltf::clips::tests::{Track, animate, figure};
use crate::import::vrm::samples;
use crate::material::MaterialSettings;
use crate::meta::{AssetMeta, sidecar_path};
use crate::pack::pack_cooked;
use crate::skeleton::JointCap;
use crate::texture::{ColorSettings, IlmSettings, TextureClass, TextureSettings};

const IMAGE: AssetId = AssetId::from_bytes([0x41; 16]);
const COPY: AssetId = AssetId::from_bytes([0x42; 16]);
const BODY: AssetId = AssetId::from_bytes([0x43; 16]);
const VARIANT: AssetId = AssetId::from_bytes([0x44; 16]);

/// Cooks `tree`, saving `bytes` to its file `relative` at the first stage `when` picks, and holds the cook to
/// refusing that file by its name.
fn refused(tree: &Tree, relative: &str, bytes: &[u8], when: impl Fn(CookStage) -> bool) {
    let saved = Cell::new(false);
    let result = tree.try_cook_through(&|stage| {
        if !saved.get() && when(stage) {
            tree.write(relative, bytes);
            saved.set(true);
        }
    });
    assert!(saved.get(), "the cook reached the save: {:?}", result.map(|_| ()));
    let text = match &result {
        Err(error @ CookError::SourceChanged { path }) if path.ends_with(relative) => error.to_string(),
        _ => panic!("{relative}: {:?}", result.map(|_| "it cooked")),
    };
    assert!(names(&text, relative) && text.contains("cook again"), "{text}");
}

/// Whether a refusal's `text` names the file at `relative` (written with `/`), whichever separator the OS gave it.
fn names(text: &str, relative: &str) -> bool {
    text.replace('\\', "/").contains(relative)
}

/// The bytes of `tree`'s every asset, cooked into another folder from nothing kept.
fn uncached(tree: &Tree) -> Vec<(AssetId, Vec<u8>)> {
    let options = CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false };
    let out = tree.dir.path().join("uncached");
    let _ = fs::remove_dir_all(&out);
    products(&cook_dir(&tree.content(), &out, &options).unwrap())
}

fn products(report: &CookReport) -> Vec<(AssetId, Vec<u8>)> {
    report.assets.iter().map(|asset| (asset.id, fs::read(&asset.output).unwrap())).collect()
}

/// The next cook of `tree` writes what one that keeps nothing writes, asset by asset.
fn cooks_as_uncached(tree: &Tree) {
    let (kept, made) = (products(&tree.cook()), uncached(tree));
    assert_eq!(kept.len(), made.len());
    for ((id, kept), (_, made)) in kept.iter().zip(&made) {
        assert!(kept == made, "{id} is another version's");
    }
}

fn image(seed: u8) -> Vec<u8> {
    let image = ::image::RgbaImage::from_fn(16, 16, |x, y| {
        ::image::Rgba([(x * 16) as u8 ^ seed, (y * 16) as u8, seed, 255])
    });
    png(&image)
}

/// A control map of two regions, one value each, the second's G `bias`.
fn control(bias: u8) -> Vec<u8> {
    let image = ::image::RgbaImage::from_fn(16, 16, |x, _| {
        let region = (x / 8) as u8;
        let [r, g, b] = if region == 0 { [200, 150, 100] } else { [50, bias, 220] };
        let id = ilm::encode_material_id(MaterialId::new(region).unwrap());
        ::image::Rgba([r, g, b, (id * 255.0).round() as u8])
    });
    png(&image)
}

fn png(image: &::image::RgbaImage) -> Vec<u8> {
    let mut bytes = io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, ::image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// A character material whose control map folds into it (M6 K4).
fn folding(name: &str) -> Tree {
    let tree = Tree::new(name);
    let map = tree.write("body/control.png", &control(100));
    let settings = TextureSettings::from(TextureClass::Ilm(IlmSettings::default()));
    tree.sidecar(&map, IMAGE, ImportSettings::Texture(settings));
    let body = AnimeCharacterMaterial {
        control_map: Some(IMAGE),
        regions: vec![CharacterRegion::default(); 2],
        ..AnimeCharacterMaterial::default()
    };
    let path = tree.write("body/body.material.ron", sapphire_serialize::to_ron(&body).unwrap().as_bytes());
    tree.sidecar(&path, BODY, ImportSettings::Material(MaterialSettings::default()));
    tree
}

/// A glTF's clips cook from one import, its buffers' bytes in it, and each clip's key hashes the buffers
/// as they stand.
#[test]
fn a_buffer_saved_between_two_clips_of_its_gltf_fails_the_cook() {
    let walk = |reach: f32| -> GltfWriter {
        let values = [0.0, 0.25, 0.0, 1.0, 0.25, reach];
        let mut writer = figure();
        for name in ["Walk", "Run"] {
            animate(&mut writer, Some(name), &[Track { values: &values, ..move_hips() }]);
        }
        writer
    };
    let tree = Tree::new("held-clip-buffer");
    let (before, after) = (walk(3.0), walk(5.0));
    let document = serde_json::to_vec(&before.document(Some("walk.bin"))).unwrap();
    assert!(
        document == serde_json::to_vec(&after.document(Some("walk.bin"))).unwrap(),
        "the buffer alone moves"
    );
    let source = tree.write("walk.gltf", &document);
    tree.sidecar(&source, BODY, clips_on(ClipSettings::default()));
    tree.write("walk.bin", before.bin());
    let clips: Vec<AssetId> = (tree.cook().assets.iter())
        .filter(|asset| asset.output.extension().is_some_and(|extension| extension == CLIP_EXTENSION))
        .map(|asset| asset.id)
        .collect();
    assert_eq!(clips.len(), 2);

    // Both clips cook again, the buffer having moved before the cook, and once more between them.
    tree.write("walk.bin", walk(4.0).bin());
    refused(
        &tree,
        "walk.bin",
        after.bin(),
        |stage| matches!(stage, CookStage::Cooked(id) if clips.contains(&id)),
    );
    cooks_as_uncached(&tree);
}

/// Which cells have a shelter is planned from the weather's states, and the `.szone` that lists them is
/// keyed by the states' file.
#[test]
fn weather_states_saved_once_a_zone_is_planned_fail_the_cook() {
    let dry = weather_states(&["clear", "rain"]);
    let wet = dry
        .replace(r#"(name: "rain")"#, r#"(name: "rain", precipitation: Some((kind: Rain, density: 0.7)))"#);
    assert_ne!(dry, wet);
    let plan = r##"weather_plan: Some((states: "weather.ron", schedule: [(from: 6.0, states: [(state: "clear"), (state: "rain")])])),"##;
    for (name, first, then, sheltered) in [("rains", &dry, &wet, true), ("dries", &wet, &dry, false)] {
        let tree = tree(&format!("held-weather-{name}"));
        tree.write("weather.ron", first.as_bytes());
        write_zone(&tree, &format!("{} {plan}", placements()));
        refused(&tree, "weather.ron", then.as_bytes(), |stage| stage == CookStage::Planned);
        let report = tree.cook();
        let shelter = Zone::read(&read_zone(&report)).unwrap().presentation.shelter.is_some();
        assert_eq!(shelter, sheltered, "{name}: as its states say");
        cooks_as_uncached(&tree);
    }
}

/// A far proxy draws each instance through its assembly's sidecar, so swapping two slots' materials, which
/// leaves the palette, the document and its pieces as they were, recooks it.
#[test]
fn swapping_an_instanced_assemblys_materials_recooks_its_proxy() {
    let tree = far_lamp("held-proxy-bindings");
    let proxy = ZONE.sub_asset(&zone::proxy_name(CellCoord { x: 2, z: 0 }));
    let before = fs::read(&by_id(&tree.cook(), proxy).output).unwrap();

    bind_lamp(&tree, [("post", WOOD), ("glass", STONE)]);
    let after = fs::read(&by_id(&tree.cook(), proxy).output).unwrap();
    assert!(before != after, "its two boxes trade colours");
    cooks_as_uncached(&tree);
}

/// A zone with far proxies, of its cells and of a lamp it instances.
fn far_lamp(name: &str) -> Tree {
    let tree = tree(name);
    let environment = |name: &str, base_color: [f32; 4]| {
        let text =
            sapphire_serialize::to_ron(&EnvironmentMaterial { base_color, ..Default::default() }).unwrap();
        tree.write(&format!("materials/{name}.material.ron"), text.as_bytes());
    };
    environment("wood", [0.5, 0.25, 0.125, 1.0]);
    environment("stone", [0.25, 0.25, 0.25, 1.0]);
    bind_lamp(&tree, [("post", STONE), ("glass", WOOD)]);
    let instanced = format!(r##"{} instances: [(mesh: "{LAMP}", at: (40.0, 0.0, 8.0))],"##, placements());
    let path = write_zone(&tree, &instanced);
    let level = optimize::LodLevel { triangle_ratio: 0.5, max_error: 0.2 };
    let proxies = Some(optimize::LodSettings::new(vec![level], 0).unwrap());
    tree.sidecar(&path, ZONE, ImportSettings::Zone(zone::ZoneSettings { proxies, ..Default::default() }));
    tree
}

/// Writes the lamp [`far_lamp`]'s zone instances, its slots bound to `bindings`.
fn bind_lamp(tree: &Tree, bindings: [(&str, AssetId); 2]) {
    let place = r##"(piece: "#box", at: (0.0, 1.0, 0.0), slot: Some("post")),
        (piece: "#box", at: (0.0, 3.0, 0.0), slot: Some("glass"))"##;
    prefab(tree, "lamp", LAMP, &["post", "glass"], place, &bindings);
    // It cooks a mesh of its own, so a zone may instance it.
    let path = tree.content().join("prefabs/lamp.assembly.ron");
    let meta = meta::read(&sidecar_path(&path)).unwrap();
    tree.sidecar(&path, LAMP, meta.importer);
}

/// An impostor atlas's level names its texture, whose ID is its document's, so a copy of the document
/// doesn't take the first's levels.
#[test]
fn a_copied_foliage_documents_impostor_levels_name_their_own_textures() {
    let (tree, _, foliage) = foliage_tree("held-impostor-copy", &placements());
    tree.cook();
    let copy = tree.write("copy.foliage.ron", &fs::read(&foliage).unwrap());
    tree.sidecar(&copy, COPY, ImportSettings::Foliage(Default::default()));
    let names_its_own = |report: &CookReport| {
        for id in [FOLIAGE, COPY] {
            let oak = sapphire_zone::foliage::ImpostorAtlas::of(id, "oak");
            for texture in [oak.albedo, oak.surface] {
                let Some(level) = report.assets.iter().find(|asset| asset.id == TextureLevel::id(texture, 0))
                else {
                    continue;
                };
                let bytes = crate::test_util::read_aligned(&level.output);
                assert_eq!(
                    TextureLevel::read(&bytes).unwrap().texture(),
                    texture,
                    "{}",
                    level.output.display()
                );
            }
        }
    };
    names_its_own(&tree.cook());

    // The first gone, the copy alone packs.
    for file in [foliage.clone(), sidecar_path(&foliage), tree.content().join("town.zone.ron")] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_file(sidecar_path(&tree.content().join("town.zone.ron"))).unwrap();
    let report = tree.cook();
    names_its_own(&report);
    let packed = pack_cooked(&report, &tree.dir.path().join("packs"), None).unwrap();
    let oak = sapphire_zone::foliage::ImpostorAtlas::of(COPY, "oak");
    let held = packed.packs.iter().any(|pack| {
        let bytes = fs::read(&pack.path).unwrap();
        PackReader::new(&bytes).unwrap().toc().entries().iter().any(|entry| entry.id == oak.albedo)
    });
    assert!(held, "its atlas ships");
}

/// A `.szone` names its parts by IDs made from the zone's, so a copy of its document doesn't take the first one's:
/// where the key holds that ID through nothing else (a light and shelter tiles), and with plants and trunks.
#[test]
fn a_copied_zones_szone_names_its_own_parts() {
    let light = r##"shelter: true, lights: [(position: (40.0, 3.0, 8.0), color: (1.0, 1.0, 1.0), intensity: 1.0, range: 1.0)],"##;
    let lit = tree("held-zone-copy");
    write_zone(&lit, light);
    let (planted, _, _) = foliage_tree("held-zone-copy-planted", &placements());
    for tree in [lit, planted] {
        tree.cook();
        let zone = fs::read(tree.content().join("town.zone.ron")).unwrap();
        let copy = tree.write("village.zone.ron", &zone);
        tree.sidecar(&copy, COPY, ImportSettings::Zone(Default::default()));
        cooks_as_uncached(&tree);
    }
}

/// A material folds its control map's source, and its key holds the map as cooked.
#[test]
fn a_control_map_saved_once_it_has_cooked_fails_its_material() {
    let tree = folding("held-control-map");
    refused(&tree, "body/control.png", &control(180), |stage| stage == CookStage::ClipsCooked);
    cooks_as_uncached(&tree);
    // Put back, it's the fold of that file.
    tree.write("body/control.png", &control(100));
    cooks_as_uncached(&tree);
}

/// A probe grid whose lamp draws a material with a colour map.
fn lit(name: &str) -> Tree {
    let tree = tree(name);
    let map = tree.write("materials/stone.png", &image(1));
    let settings = TextureSettings::from(TextureClass::Color(ColorSettings::default()));
    tree.sidecar(&map, IMAGE, ImportSettings::Texture(settings));
    tree.write("materials/stone.material.ron", stone([1.0; 4]).as_bytes());
    add_probe_grid(&tree);
    tree
}

fn stone(base_color: [f32; 4]) -> String {
    let stone = EnvironmentMaterial { base_color, base_color_map: Some(IMAGE), ..Default::default() };
    sapphire_serialize::to_ron(&stone).unwrap()
}

#[test]
fn a_moved_texture_keeps_its_key_only_with_the_same_decoder() {
    let tree = lit("held-texture-decoder");
    let rename = |from: &Path, to: &Path| {
        fs::rename(from, to).unwrap();
        fs::rename(sidecar_path(from), sidecar_path(to)).unwrap();
    };
    tree.cook();
    let png = tree.content().join("materials/renamed.PNG");
    rename(&tree.content().join("materials/stone.png"), &png);
    let moved = tree.cook();
    assert_eq!(by_id(&moved, IMAGE).status, CookStatus::Cached);
    assert_eq!(by_id(&moved, STONE).status, CookStatus::UpToDate);

    // Same bytes and sidecar, but the PNG can't be decoded as another format or with no decoder.
    for extension in ["tga", "exr", "glb"] {
        let invalid = png.with_extension(extension);
        rename(&png, &invalid);
        let error = tree.try_cook(false).unwrap_err();
        assert!(matches!(&error, CookError::Texture { path, .. } if *path == invalid), "{error:?}");
        rename(&invalid, &png);
    }
}

/// A bake reads its meshes' materials' documents and colour maps for itself, and its key holds them as
/// cooked.
#[test]
fn a_material_or_its_map_saved_once_it_has_cooked_fails_a_bake_that_reads_it() {
    let tree = lit("held-bake-map");
    refused(&tree, "materials/stone.png", &image(200), |stage| stage == CookStage::ClipsCooked);
    cooks_as_uncached(&tree);
    tree.write("materials/stone.png", &image(1));
    cooks_as_uncached(&tree);

    let tree = lit("held-bake-material");
    let red = stone([1.0, 0.0, 0.0, 1.0]);
    refused(&tree, "materials/stone.material.ron", red.as_bytes(), |stage| stage == CookStage::Cooked(STONE));
    cooks_as_uncached(&tree);
    assert!(tree.cook().assets.iter().any(|asset| asset.id == GRID));
}

/// What a cut drops of a character's joints is asked of its own source, long after it has cooked.
#[test]
fn a_character_saved_once_it_has_cooked_fails_a_variant_held_to_its_joints() {
    let tree = Tree::new("held-joint-cap");
    let body = tree.write("body.vrm", &samples::vrm1().to_glb());
    let mut importer = ImportSettings::for_new_sidecar(&body).unwrap();
    let ImportSettings::Vrm(settings) = &mut importer else { panic!("a VRM") };
    let cap = std::num::NonZeroU16::new(500);
    settings.joints = JointCap { desktop: cap, mobile: cap };
    tree.sidecar(&body, BODY, importer);
    let document =
        CharacterVariant { base: BODY, materials: Vec::new(), hidden: Vec::new(), attached: Vec::new() };
    let variant = tree.write("summer.variant.ron", sapphire_serialize::to_ron(&document).unwrap().as_bytes());
    tree.sidecar(&variant, VARIANT, ImportSettings::for_source(&variant).unwrap());
    let mut taller = samples::vrm1();
    taller.document["nodes"][samples::node::SPINE]["translation"] = serde_json::json!([0.0, 0.2, 0.0]);
    refused(&tree, "body.vrm", &taller.to_glb(), |stage| stage == CookStage::ClipsCooked);
    cooks_as_uncached(&tree);
}

/// A foliage kind's palette is resolved against its model's materials' documents.
#[test]
fn a_material_saved_once_it_has_cooked_fails_the_foliage_that_names_its_palette() {
    use crate::bench::asset_id;
    use crate::bench::trees::{self, PART};
    let tree = Tree::new("held-foliage-palette");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/trees");
    let species = trees::species(&dir).unwrap();
    let broadleaf = species.iter().find(|species| species.name == "broadleaf").expect("the broadleaf");
    let mut sources = Vec::new();
    trees::species_sources(broadleaf, 64, &mut sources).unwrap();
    let (mut model, mut leaves) = (None, None);
    for source in &sources {
        let path = tree.write(&source.path, &source.bytes);
        let id = asset_id(PART, &source.path);
        if let Some((importer, cook)) = &source.sidecar {
            let meta =
                AssetMeta { id, importer: importer.clone(), cook: *cook, budget: source.budget.clone() };
            fs::write(sidecar_path(&path), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        }
        if source.path.ends_with(".glb") && model.is_none() {
            model = Some(id);
        }
        if source.path.ends_with("leaves.material.ron") {
            leaves = Some((source.path.clone(), id));
        }
    }
    let (model, (leaves, leaves_id)) = (model.expect("a model"), leaves.expect("the leaves' material"));
    let document = format!(
        r##"(type: "sapphire::zone::FoliageDocument", version: 5, data: (
            kinds: [(name: "broad", model: Tree("{model}"), palette: Some("varied"))],
        ))"##
    );
    let foliage = tree.write("broad.foliage.ron", document.as_bytes());
    tree.sidecar(&foliage, FOLIAGE, ImportSettings::Foliage(Default::default()));
    let text = fs::read_to_string(tree.content().join(&leaves)).unwrap();
    // Another palette before the one the kind names, which is kept by its place among them.
    let at = text.find("name: \"varied\"").expect("the leaves name `varied`");
    let from = text[..at].rfind('(').expect("a palette");
    let mut open = 0;
    let end = text[from..].find(|c| {
        open += i32::from(c == '(') - i32::from(c == ')');
        open == 0
    });
    let varied = &text[from..=from + end.expect("a whole one")];
    let first = varied.replacen("varied", "autumn", 1);
    let swapped = text.replacen(varied, &format!("{first}, {varied}"), 1);
    refused(&tree, &leaves, swapped.as_bytes(), |stage| stage == CookStage::Cooked(leaves_id));
    tree.write(&leaves, text.as_bytes());
    cooks_as_uncached(&tree);
}

/// The audit keeps what it finds under the cook's keys, so what it reads must be what the cook read.
#[test]
fn a_source_saved_between_a_cook_and_its_audit_leaves_no_record() {
    let tree = folding("held-audit");
    let cache = tree.dir.path().join("cache");
    let audited = |report: &CookReport, cache: Option<&Path>| {
        audit::write(&tree.content(), &tree.out(), Cook::Desktop, cache, report)
    };
    // The whole document and its map, each saved to say something else.
    let document = fs::read_to_string(tree.content().join("body/body.material.ron")).unwrap();
    let opted_out = AnimeCharacterMaterial {
        control_map: Some(IMAGE),
        regions: vec![CharacterRegion::default(); 3],
        control_fold: false,
        ..AnimeCharacterMaterial::default()
    };
    let saves: [(&str, Vec<u8>, Vec<u8>); 2] = [
        ("body/control.png", control(100), control(180)),
        (
            "body/body.material.ron",
            document.into_bytes(),
            sapphire_serialize::to_ron(&opted_out).unwrap().into_bytes(),
        ),
    ];
    for (file, as_cooked, saved) in saves {
        let _ = fs::remove_dir_all(&cache);
        let report = tree.cook();
        tree.write(file, &saved);
        let refused = audited(&report, Some(&cache)).map(|_| "it audited").expect_err(file);
        let text = refused.to_string();
        assert!(names(&text, file) && text.contains("cook again"), "{text}");
        tree.write(file, &as_cooked);
        let report = tree.cook();
        let kept = audited(&report, Some(&cache)).unwrap().audit;
        assert_eq!(kept, audited(&report, None).unwrap().audit, "{file}: what a fresh audit finds");
    }
}

/// A proxy is made of the assembly importer's triangles, as its cell is.
#[test]
fn a_proxys_stage_carries_the_assembly_importers_version() {
    let carried = zone::proxy::PROXY_IMPORTER.version & ((1 << 28) - 1);
    assert_eq!(carried, assembly::IMPORTER.version);
}

/// What `tree`'s zone `town.zone.ron` cooks to besides its `.szone`, with its plan left in `zones`.
fn plan_zone(
    tree: &Tree,
    sources: &[SourceAsset],
    zones: &mut HashMap<PathBuf, ZonePlan>,
) -> Vec<PlannedPart> {
    let zone = sources.iter().find(|asset| asset.path.ends_with("town.zone.ron")).unwrap();
    let by_id = sources.iter().map(|asset| (asset.meta.id, asset.clone())).collect();
    let (prefabs, root) = (zone::prefab_sources(sources.iter()), tree.content());
    let files = Sources::default();
    sub_assets(zone, &prefabs, &by_id, zones, &root, None, &files, Cook::Desktop, false).unwrap()
}

fn planned_parts(tree: &Tree) -> Vec<Part> {
    let sources = resolve_tree(&tree.content(), &Sources::default()).unwrap().assets;
    plan_zone(tree, &sources, &mut HashMap::new()).into_iter().map(|planned| planned.part).collect()
}

/// What the key of `part` of `tree`'s zone holds besides its document, the tree cooked.
fn zone_key_holds(tree: &Tree, part: &Part) -> Vec<Dependency> {
    let report = tree.cook();
    let files = Sources::default();
    let sources = resolve_tree(&tree.content(), &files).unwrap().assets;
    let mut zones = HashMap::new();
    let parts = plan_zone(tree, &sources, &mut zones);
    let zone = sources.iter().find(|asset| asset.path.ends_with("town.zone.ron")).unwrap();
    let own = sources.iter().map(|asset| {
        let recipe = Recipe::for_settings(&asset.meta.importer);
        (asset, PlannedPart { id: asset.meta.id, part: Part::Own, recipe })
    });
    let plan: Vec<Planned> = own
        .chain(parts.into_iter().map(|part| (zone, part)))
        .map(|(asset, PlannedPart { id, part, recipe })| Planned {
            asset: asset.clone(),
            id,
            part,
            skeleton: None,
            recipe,
            output: PathBuf::new(),
        })
        .collect();
    let by_id: HashMap<AssetId, usize> =
        plan.iter().enumerate().map(|(index, planned)| (planned.id, index)).collect();
    let cooked: Vec<Option<CookedAsset>> = (plan.iter())
        .map(|planned| report.assets.iter().find(|asset| asset.id == planned.id).cloned())
        .collect();
    let tree = PlannedTree {
        plan: &plan,
        by_id: &by_id,
        sources: &sources.iter().map(|asset| (asset.meta.id, asset)).collect(),
        zones: &zones,
        cache: None,
        files: &files,
        cook: Cook::Desktop,
        memory: &CookMemory::new(COOK_MEMORY),
        fluent: &FluentFiles::new(),
        flags: &Registry::default(),
        screens: &OnceLock::new(),
        clocks: &AssetClocks::new(plan.len()),
        reads: &KeyReads::default(),
    };
    zone_dependencies(&zone.path, part, &tree.assets(&cooked, &Remembered::default())).unwrap()
}

/// Holds the key of `part` of `tree`'s zone to having `dependency`.
fn holds(tree: &Tree, part: &Part, dependency: &Dependency) {
    let held = zone_key_holds(tree, part);
    assert!(held.contains(dependency), "{part:?}: {dependency:?} isn't in {held:?}");
}

fn hash(dependency: Dependency) -> blake3::Hash {
    match dependency {
        Dependency::File { hash, .. } => hash,
        Dependency::Asset { .. } => panic!("a file's"),
    }
}

fn bumped(stage: Stage) -> Stage {
    Stage { version: stage.version + 1, ..stage }
}

#[test]
fn a_sheet_key_includes_its_shared_decoder_and_encoder() {
    let stages = [image::IMPORTER, texture::COOKER];
    let settings = ImportSettings::EffectSheet(effect_sheet::EffectSheetSettings::default());
    let held = part_dependencies(Path::new("puff.sheet.ron"), &Part::Own, None, &settings);
    assert!(held.contains(&sheet_stages(stages)));
    for index in 0..stages.len() {
        let mut moved = stages;
        moved[index] = bumped(moved[index]);
        assert!(!held.contains(&sheet_stages(moved)), "{}", stages[index].name);
    }
}

#[test]
fn a_palette_tracks_its_maps_importer_but_ignores_its_waivers() {
    use crate::check::{Budget, Rule, Waiver};

    let tree = far_lamp("palette-waiver");
    let map = tree.write("materials/wood.png", &image(23));
    let wood = EnvironmentMaterial { base_color_map: Some(IMAGE), ..Default::default() };
    tree.write("materials/wood.material.ron", sapphire_serialize::to_ron(&wood).unwrap().as_bytes());
    let save = |mips, budget| {
        let color = TextureClass::Color(ColorSettings { mips, ..Default::default() });
        let mut meta = AssetMeta::new(IMAGE, ImportSettings::Texture(color.into()));
        meta.budget = budget;
        tree.write_at(&sidecar_path(&map), sapphire_serialize::to_ron(&meta).unwrap().as_bytes());
        let report = tree.cook();
        [IMAGE, ZONE.sub_asset("proxy/color")].map(|id| by_id(&report, id).status)
    };
    let waiver = Waiver { rule: Rule::DuplicateTexture, cook: None, why: "Shared wood colour".into() };
    let budget = Some(Budget { role: None, waive: vec![waiver] });
    assert_eq!(save(true, None), [CookStatus::Cooked; 2]);
    assert_eq!(save(true, budget.clone()), [CookStatus::UpToDate; 2]);
    assert_eq!(save(false, budget), [CookStatus::Cooked; 2]);
}

/// A palette's key holds each stage that reads its maps, and a bump to any of them moves it.
#[test]
fn a_bump_to_a_stage_that_reads_a_palettes_maps_moves_its_key() {
    let stages = [procedural::IMPORTER, image::IMPORTER, texture::COOKER];
    let far = far_lamp("held-palette-key");
    for map in zone::proxy::PaletteMap::ALL {
        holds(&far, &Part::ProxyMap(map), &palette_stages(stages));
    }
    let as_is = hash(palette_stages(stages));
    for index in 0..stages.len() {
        let mut moved = stages;
        moved[index] = bumped(moved[index]);
        assert_ne!(hash(palette_stages(moved)), as_is, "{}", stages[index].name);
    }
}

/// A `.szone`'s key holds its zone's ID and what its terrain's and its shelter's cookers make of its tiles, which its
/// bytes hold: a bump to either moves it.
#[test]
fn a_bump_to_a_tile_cooker_moves_its_szones_key() {
    // The hills under cells (0, 0) to (1, 1), and a light in cell (2, 0) that has a shelter tile.
    let hills = sapphire_zone::terrain::CellRange { min: [0, 0], max: [1, 1] };
    let files = terrain::generate("hills", sapphire_zone::grid::Grid { cell_size: 16.0 }, hills).unwrap();
    let ground = files.iter().find(|file| file.path.ends_with(".terrain.ron")).unwrap().sidecar.0;
    let data = format!(
        r##"terrain: Some("{ground}"), shelter: true,
            lights: [(position: (40.0, 3.0, 8.0), color: (1.0, 1.0, 1.0), intensity: 1.0, range: 1.0)],"##
    );
    let (tiled, _, _) = foliage_tree("held-tiles-key", &data);
    terrain::write(&tiled.content().join("ground"), &files).unwrap();
    let cells = |part: fn(&Part) -> Option<CellCoord>| -> Vec<CellCoord> {
        planned_parts(&tiled).iter().filter_map(part).collect()
    };
    let grounds = cells(|part| if let Part::Terrain(cell) = part { Some(*cell) } else { None });
    let sheltered = cells(|part| if let Part::Shelter(cell) = part { Some(*cell) } else { None });
    assert!(grounds.len() == 4 && !sheltered.is_empty(), "{grounds:?}, {sheltered:?}");
    let cookers = [
        ("terrain", zone::terrain::TERRAIN_COOKER, grounds),
        ("shelter", zone::shelter::SHELTER_COOKER, sheltered),
    ];
    for (kind, cooker, cells) in cookers {
        let written = |cooker, cells: &[CellCoord]| tiles_written(kind, cooker, cells.iter().copied());
        holds(&tiled, &Part::Own, &written(cooker, &cells));
        assert_ne!(hash(written(cooker, &cells)), hash(written(bumped(cooker), &cells)), "{kind}");
        assert_ne!(hash(written(cooker, &cells)), hash(written(cooker, &cells[1..])), "{kind}: a tile gone");
    }
    holds(&tiled, &Part::Own, &zone_marker(ZONE));
}

/// An enemy is compiled from its moves document, which its key reads too: one saved between the two, keeping its size
/// and time, fails the cook and leaves nothing under the first one's key.
#[test]
fn moves_replaced_between_an_enemys_key_and_its_cook_are_seen() {
    let dir = crate::test_util::TempDir::new("held-enemy");
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/combat/enemy");
    let text = fs::read_to_string(content.join("warrior.enemy.ron")).unwrap();
    // With empty hands, so the model's joints aren't asked for.
    let held = r#"held: Some((mesh: "1a612690-4615-4346-86f0-c903784d2db5", joint: "handslot.r")),"#;
    assert!(text.contains(held));
    let text = text.replace(held, "held: None,");
    let enemy_path = dir.path().join("warrior.enemy.ron");
    fs::write(&enemy_path, &text).unwrap();

    // Two of its moves trade names, so the document keeps its size and makes another enemy.
    let moves = fs::read_to_string(content.join("warrior.moves.ron")).unwrap();
    let name = |name: &str| format!("(name: \"{name}\", buffer");
    let swapped = (moves.replacen(&name("swipe"), &name("?????"), 1))
        .replacen(&name("lunge"), &name("swipe"), 1)
        .replacen(&name("?????"), &name("lunge"), 1);
    assert!(swapped.len() == moves.len() && swapped != moves);
    let moves_path = dir.path().join("warrior.moves.ron");
    let enemy_of = |moves: &str| enemy::cook(text.as_bytes(), &moves_path, moves.as_bytes()).unwrap();
    assert!(enemy_of(&moves) != enemy_of(&swapped));
    let save = |text: &str| {
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::new(1_000_000, 9);
        fs::write(&moves_path, text).unwrap();
        fs::File::options().write(true).open(&moves_path).unwrap().set_modified(long_ago).unwrap();
    };
    save(&moves);

    let document = enemy::read(text.as_bytes()).unwrap();
    let planned = |id: AssetId, path: PathBuf| {
        let importer = ImportSettings::for_source(&path).unwrap();
        let recipe = Recipe::for_settings(&importer);
        let output = dir.path().join("out").join(id.to_string()).with_extension(recipe.extension);
        let asset = SourceAsset { path, meta: AssetMeta::new(id, importer) };
        Planned { id, asset, part: Part::Own, skeleton: None, recipe, output }
    };
    let plan = [
        planned(BODY, enemy_path),
        planned(document.moves, moves_path.clone()),
        planned(document.look.mesh, content.join("warrior.glb")),
        planned(document.look.graph, content.join("warrior.animgraph.ron")),
    ];
    let by_id: HashMap<AssetId, usize> =
        plan.iter().enumerate().map(|(index, planned)| (planned.id, index)).collect();
    let cache = Cache::new(dir.path().join("cache"));
    let files = Sources::new(cache.stats());
    let tree = PlannedTree {
        plan: &plan,
        by_id: &by_id,
        sources: &HashMap::new(),
        zones: &HashMap::new(),
        cache: Some(&cache),
        files: &files,
        cook: Cook::Desktop,
        memory: &CookMemory::new(COOK_MEMORY),
        fluent: &FluentFiles::new(),
        flags: &Registry::default(),
        screens: &OnceLock::new(),
        clocks: &AssetClocks::new(plan.len()),
        reads: &KeyReads::default(),
    };
    let keyed = tree.key(0, &tree.assets(&[], &Remembered::default())).unwrap();
    let key = keyed.key;
    save(&swapped);
    let cooked = tree.finish(0, keyed, &tree.assets(&[], &Remembered::default()));
    assert!(cooked.is_err(), "it cooked");
    assert_eq!(files.changed(), Some(moves_path.as_path()));
    assert!(cache.get(&key).unwrap().is_none(), "nothing is kept under the first one's key");
}

/// A refusal costs one more cook, whichever way the next one comes: the watch's and the editor's cooks are this one,
/// run again. Nothing the refused cook had stored is wrong, so the next has only the rest to do.
#[test]
fn the_cook_after_a_refused_one_finishes_it() {
    let tree = folding("held-recovers");
    refused(&tree, "body/control.png", &control(180), |stage| stage == CookStage::ClipsCooked);
    // No further save: what's there now is whole.
    assert!(tree.cook().assets.iter().any(|asset| asset.status != CookStatus::UpToDate));
    assert!(tree.cook().assets.iter().all(|asset| asset.status == CookStatus::UpToDate));
    cooks_as_uncached(&tree);
    // Saved again with the bytes it had, mid-cook, it's no change.
    let (same, saved) = (control(180), Cell::new(false));
    tree.write(
        "body/body.material.ron",
        fs::read(tree.content().join("body/body.material.ron")).unwrap().as_slice(),
    );
    let _ = fs::remove_dir_all(tree.dir.path().join("cache"));
    let report = tree.try_cook_through(&|stage| {
        if stage == CookStage::ClipsCooked {
            tree.write("body/control.png", &same);
            saved.set(true);
        }
    });
    assert!(report.is_ok() && saved.get(), "{:?}", report.map(|_| ()));
}

/// A file replaced between two cooks by one of its size and time is what its stat can't show. One whose bytes a key
/// reads is hashed all the same, each cook: the cook makes the new one's product, or refuses once and the next does.
#[test]
fn a_replacement_keeping_size_and_time_is_seen_where_a_key_reads_the_file() {
    let tree = lit("held-same-stat");
    let long_ago = std::time::UNIX_EPOCH + std::time::Duration::new(1_000_000, 9);
    let save = |file: &str, bytes: &[u8]| {
        let path = tree.write(file, bytes);
        fs::File::options().write(true).open(path).unwrap().set_modified(long_ago).unwrap();
    };
    let (dark, light) = (stone([0.25, 0.5, 0.5, 1.0]), stone([0.75, 0.5, 0.5, 1.0]));
    let files = [
        ("materials/stone.material.ron", dark.into_bytes(), light.into_bytes()),
        ("kit/crate.glb", piece_glb(1.0), piece_glb(2.0)),
    ];
    for (file, first, second) in files {
        assert!(first.len() == second.len() && first != second, "{file}: one size");
        save(file, &first);
        // Twice, so its stat is kept.
        tree.cook();
        tree.cook();
        save(file, &second);
        match tree.try_cook(false) {
            Ok(report) => assert!(products(&report) == uncached(&tree), "{file}: the new one's"),
            Err(CookError::SourceChanged { path }) => assert!(path.ends_with(file), "{}", path.display()),
            Err(error) => panic!("{file}: {error:?}"),
        }
        cooks_as_uncached(&tree);
    }
}

/// Saves at any moment, one source of each kind a cook reads twice in turn: a cook either refuses or keeps what it
/// made under the right key. So the next cook of the new version, and of the old one put back, write what a tree that
/// nobody saves in meanwhile cooks to.
#[test]
fn a_save_at_any_moment_keeps_no_stale_product() {
    let density = |n: u32| {
        let wet = format!(r#"(name: "rain", precipitation: Some((kind: Rain, density: 0.{:03})))"#, 100 + n);
        weather_states(&["clear", "rain"]).replace(r#"(name: "rain")"#, &wet).into_bytes()
    };
    let walk = |n: u32| {
        let values = [0.0, 0.25, 0.0, 1.0, 0.25, 1.0 + n as f32 * 0.01];
        let mut writer = figure();
        for name in ["Walk", "Run"] {
            animate(&mut writer, Some(name), &[Track { values: &values, ..move_hips() }]);
        }
        writer
    };
    let plan = r##"weather_plan: Some((states: "weather.ron", schedule: [(from: 6.0, states: [(state: "clear"), (state: "rain")])])),"##;
    let made = |name: &str| {
        let (tree, _, _) = foliage_tree(name, &format!("{} {plan}", placements()));
        tree.write("weather.ron", &density(0));
        let map = tree.write("materials/stone.png", &image(0));
        tree.sidecar(
            &map,
            IMAGE,
            ImportSettings::Texture(TextureSettings::from(TextureClass::Color(ColorSettings::default()))),
        );
        tree.write("materials/stone.material.ron", stone([1.0; 4]).as_bytes());
        add_probe_grid(&tree);
        let source =
            tree.write("walk.gltf", &serde_json::to_vec(&walk(0).document(Some("walk.bin"))).unwrap());
        tree.sidecar(&source, BODY, clips_on(ClipSettings::default()));
        tree.write("walk.bin", walk(0).bin());
        tree.cook();
        tree
    };
    let (tree, clean) = (made("held-race"), made("held-race-clean"));

    /// A file, and its bytes at a version.
    type Saved<'a> = (&'a str, &'a dyn Fn(u32) -> Vec<u8>);
    let kinds: [Saved<'_>; 5] = [
        ("kit/crate.glb", &|n| piece_glb(1.0 + n as f32 * 0.01)),
        ("materials/stone.png", &|n| image(n as u8)),
        ("materials/stone.material.ron", &|n| stone([1.0 - n as f32 * 0.002, 1.0, 1.0, 1.0]).into_bytes()),
        ("weather.ron", &density),
        ("walk.bin", &|n| walk(n).bin().to_vec()),
    ];
    let (mut kept, mut refused, mut length) = (0, 0, std::time::Duration::ZERO);
    for round in 0..RACES {
        let (file, version) = kinds[round as usize % kinds.len()];
        let (old, new) = (version(2 * round + 1), version(2 * round + 2));
        tree.write(file, &old);
        let cooked = thread::scope(|scope| {
            let (tree, new, wait) = (&tree, &new, length * (round * 37 % 100) / 100);
            scope.spawn(move || {
                thread::sleep(wait);
                let written = tree.write(".saving", new);
                fs::rename(written, tree.content().join(file)).unwrap();
            });
            let watch = Stopwatch::start();
            let cooked = tree.try_cook(false);
            // The longest so far, since a refused cook ends early.
            length = length.max(watch.elapsed());
            cooked
        });
        match cooked {
            Ok(_) => kept += 1,
            Err(CookError::SourceChanged { path }) if path.ends_with(file) => refused += 1,
            Err(error) => panic!("{file}, round {round}: {error:?}"),
        }
        for version in [&new, &old] {
            tree.write(file, version);
            clean.write(file, version);
            assert!(
                products(&tree.cook()) == products(&clean.cook()),
                "{file}, round {round}: a stale product"
            );
        }
    }
    eprintln!("{kept} cooks kept, {refused} refused, the longest {length:?}");
}

/// Enough for each kind at several moments of a cook; run more to look harder.
const RACES: u32 = 30;
