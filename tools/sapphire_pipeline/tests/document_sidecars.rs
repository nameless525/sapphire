//! The editor's sidecars and the cooker's are one thing: `sapphire_document` writes the bytes a cook would, a
//! cook keeps the ID it wrote, and both refuse the same files. Neither crate may depend on the other's
//! insides, so this is what holds them together.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use sapphire_document::identity::{self, sidecar_path};
use sapphire_document::{DocumentSet, IdentityError, Kind, SetError, kinds, registry_of};
use sapphire_moves::MoveSetDocument;
use sapphire_pipeline::effects::{self, EffectsSettings};
use sapphire_pipeline::meta::{self, AssetMeta, ImportSettings, MetaError, SourceTree};
use sapphire_serialize::to_ron;

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_sidecars_{name}_{}_{unique}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repository(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("tools/<crate>").join(relative)
}

/// The cooker's view of one file.
fn resolve(root: &Path, locked: bool) -> Result<meta::Resolved, MetaError> {
    meta::resolve(&SourceTree::scan(root)?, locked)
}

#[test]
fn a_sidecar_from_either_side_is_the_same_bytes() {
    let id = meta::new_id().expect("an ID");
    for (name, importer) in [
        ("a.moves.ron", "MoveSet(())"),
        ("a.animgraph.ron", "AnimGraph(())"),
        ("a.cue.ron", "Cue(())"),
        ("a.ui.ron", "Ui(())"),
    ] {
        let settings = ImportSettings::for_new_sidecar(Path::new(name)).expect("a source");
        let cooker = to_ron(&AssetMeta::new(id, settings)).expect("writes");
        assert_eq!(identity::sidecar_text(id, Some(importer)), cooker, "{name}");
        assert_eq!(identity::parse_id(&cooker).expect("reads"), id);
    }
}

#[test]
fn the_kinds_say_the_importer_a_cook_would_give_them() {
    for (name, importer) in [
        ("a.moves.ron", kinds::moves().importer),
        ("a.animgraph.ron", kinds::graph().importer),
        ("a.cue.ron", kinds::cue().importer),
        ("a.ui.ron", kinds::ui().importer),
        ("a.timeline.ron", kinds::timeline().importer),
        ("a.zone.ron", kinds::zone().importer),
        ("a.material.ron", kinds::material().importer),
        ("a.material.ron", kinds::environment_material().importer),
        ("a.ramp.ron", kinds::ramp().importer),
        ("a.assembly.ron", kinds::assembly().importer),
        ("a.encounter.ron", kinds::encounter().importer),
        ("a.dialogue.ron", kinds::dialogue().importer),
        ("a.colliders.ron", kinds::colliders().importer),
        ("a.foliage.ron", kinds::foliage().importer),
        ("a.terrain.ron", kinds::terrain().importer),
        ("a.effects.ron", kinds::effects().importer),
        ("a.probes.ron", kinds::probe_grid().importer),
    ] {
        let id = meta::new_id().expect("an ID");
        let settings = ImportSettings::for_new_sidecar(Path::new(name)).expect("a source");
        let cooker = to_ron(&AssetMeta::new(id, settings)).expect("writes");
        assert_eq!(identity::sidecar_text(id, importer), cooker, "{name}");
    }
    // The binary kinds (M6 T13a): a foliage tile (G7).
    for kind in kinds::binary() {
        let name = format!("a{}", kind.suffix);
        let id = meta::new_id().expect("an ID");
        let settings = ImportSettings::for_new_sidecar(Path::new(&name)).expect("a source");
        let cooker = to_ron(&AssetMeta::new(id, settings)).expect("writes");
        assert_eq!(identity::sidecar_text(id, kind.importer), cooker, "{name}");
    }
    // A day, a library of light rigs, a weather library and a zone's layer (M6 T8b) are read by what names them or
    // compiles them in, never cooked alone.
    for (name, importer) in [
        ("a_day.ron", kinds::day().importer),
        ("a_rigs.ron", kinds::light_rigs().importer),
        ("a.weather.ron", kinds::weather().importer),
        ("a.zonelayer.ron", kinds::zone_layer().importer),
    ] {
        assert_eq!(importer, None, "{name}");
        assert!(ImportSettings::for_new_sidecar(Path::new(name)).is_none(), "{name}");
    }
}

#[test]
fn a_cook_keeps_the_id_the_editor_gave_locked_or_not() {
    let dir = TestDir::new("keeps");
    let source = fs::read_to_string(repository("content/combat/player/player.moves.ron")).expect("reads");
    let path = dir.0.join("a.moves.ron");
    fs::write(&path, &source).expect("written");
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    let id = set.open(&path, kinds::moves(), Arc::new(registry_of::<MoveSetDocument>())).expect("opens");
    let sidecar = fs::read(sidecar_path(&path)).expect("reads");

    for locked in [true, false] {
        let resolved = resolve(&dir.0, locked).expect("resolves");
        assert_eq!(resolved.assets[0].meta.id, id, "locked: {locked}");
        assert_eq!(resolved.created, Vec::<PathBuf>::new());
    }
    assert_eq!(fs::read(sidecar_path(&path)).expect("reads"), sidecar, "and leaves it as it is");
}

#[test]
fn the_editor_reads_the_id_a_cook_gave() {
    let dir = TestDir::new("reads");
    let source = fs::read_to_string(repository("content/combat/player/player.moves.ron")).expect("reads");
    let path = dir.0.join("a.moves.ron");
    fs::write(&path, &source).expect("written");
    let cooked = resolve(&dir.0, false).expect("resolves").assets[0].meta.id;
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    let id = set.open(&path, kinds::moves(), Arc::new(registry_of::<MoveSetDocument>())).expect("opens");
    assert_eq!(id, cooked);
}

#[test]
fn both_refuse_two_claims_on_one_id_and_a_move_without_its_sidecar() {
    let dir = TestDir::new("refuses");
    let source = fs::read_to_string(repository("content/combat/player/player.moves.ron")).expect("reads");
    let (a, b) = (dir.0.join("a.moves.ron"), dir.0.join("b.moves.ron"));
    fs::write(&a, &source).expect("written");
    resolve(&dir.0, false).expect("resolves");

    fs::write(&b, &source).expect("written");
    fs::copy(sidecar_path(&a), sidecar_path(&b)).expect("copied");
    assert!(matches!(resolve(&dir.0, false), Err(MetaError::DuplicateId { .. })));
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    let registry = Arc::new(registry_of::<MoveSetDocument>());
    let refused = set.open(&a, kinds::moves(), registry.clone()).expect_err("two claims");
    assert!(matches!(refused, SetError::Identity(IdentityError::Duplicate { .. })), "{refused}");
    fs::remove_file(sidecar_path(&b)).expect("deleted");
    fs::remove_file(&b).expect("deleted");

    fs::rename(&a, &b).expect("moved");
    assert!(matches!(resolve(&dir.0, false), Err(MetaError::Moved { .. })));
    let refused = set.open(&b, kinds::moves(), registry).expect_err("a move");
    assert!(matches!(refused, SetError::Identity(IdentityError::Moved { .. })), "{refused}");
}

/// An effects library opens as one exactly where it cooks as one (M6 N1, one rule both read): the compiled-in
/// library and the fixtures at every older version open as `Effects`, read, get an `Effects` sidecar from
/// either side and cook; the world's screen effects, whose name only ends `_effects.ron`, do neither.
#[test]
fn an_effects_library_opens_as_one_where_it_cooks_as_one() {
    let libraries = [
        "crates/sapphire_vfx/default_effects.ron",
        "crates/sapphire_vfx/testdata/v1.effects.ron",
        "crates/sapphire_vfx/testdata/v2.effects.ron",
        "crates/sapphire_vfx/testdata/v3.effects.ron",
        "crates/sapphire_vfx/testdata/v4.effects.ron",
    ];
    for relative in libraries {
        let path = repository(relative);
        let text = fs::read_to_string(&path).expect("reads");
        assert_eq!(Kind::of(&path), Some(Kind::Effects), "{relative} opens");
        Kind::Effects.read(&text).unwrap_or_else(|error| panic!("{relative} reads as its kind: {error}"));
        let settings = ImportSettings::for_new_sidecar(&path);
        assert_eq!(settings, Some(ImportSettings::Effects(EffectsSettings::default())), "{relative} cooks");
        let id = meta::new_id().expect("an ID");
        let cooker = to_ron(&AssetMeta::new(id, settings.expect("a source"))).expect("writes");
        assert_eq!(identity::sidecar_text(id, kinds::effects().importer), cooker, "{relative}'s sidecar");
        effects::cook(text.as_bytes()).unwrap_or_else(|error| panic!("{relative} cooks: {error}"));
    }
    let screen = repository("crates/sapphire_world/default_screen_effects.ron");
    assert_eq!(Kind::of(&screen), None, "the screen effects open as no kind");
    assert_eq!(ImportSettings::for_new_sidecar(&screen), None, "and no cook takes them");
}

#[test]
fn a_cook_leaves_a_document_with_no_importer_alone() {
    let dir = TestDir::new("alone");
    let path = dir.0.join("effects.ron");
    fs::copy(repository("crates/sapphire_vfx/default_effects.ron"), &path).expect("copied");
    let sidecar = sidecar_path(&path);
    fs::copy(repository("crates/sapphire_vfx/default_effects.ron.meta"), &sidecar).expect("copied");
    let before = fs::read(&sidecar).expect("reads");
    for locked in [true, false] {
        let resolved = resolve(&dir.0, locked).expect("resolves");
        assert_eq!(resolved.assets, Vec::new());
        assert_eq!(resolved.orphaned, Vec::<PathBuf>::new());
    }
    assert_eq!(fs::read(&sidecar).expect("reads"), before);
}

/// The editor's kind of a file is the cook's, kind by kind, case and all: for every kind the cook has a rule of
/// its own for, `Kind::of_text` names a file that kind exactly when that rule takes it, over every kind's name in
/// lower, upper and mixed case and bare. A day, a library of light rigs and a cue table have no rule of the cook's
/// own, so the editor's is the only one.
#[test]
fn the_editor_knows_a_file_by_its_name_as_the_cook_does() {
    use sapphire_pipeline::character_maps::MapKind;
    use sapphire_pipeline::{
        anim_graph, assembly, audio, colliders, dialogue, encounter, foliage, material, moves, probes,
        terrain, timeline, ui, zone,
    };
    type Rule = fn(&Path) -> bool;
    let rules: [(Kind, &str, Rule); 19] = [
        (Kind::Moves, ".moves.ron", moves::is_source),
        (Kind::Graph, ".animgraph.ron", anim_graph::is_source),
        (Kind::Cue, ".cue.ron", audio::is_cue_source),
        (Kind::Timeline, ".timeline.ron", timeline::is_source),
        (Kind::Ui, ".ui.ron", ui::is_source),
        (Kind::Zone, ".zone.ron", zone::is_source),
        // A zone's layer is the zone's to read (M6 T8b), by the rule its check holds the zone's `layers` to.
        (Kind::ZoneLayer, ".zonelayer.ron", |path| {
            path.file_name().and_then(|name| name.to_str()).is_some_and(sapphire_zone::layers::is_layer_file)
        }),
        (Kind::Ramp, ".ramp.ron", |path| MapKind::for_path(path) == Some(MapKind::Ramp)),
        (Kind::Assembly, ".assembly.ron", assembly::is_source),
        (Kind::Encounter, ".encounter.ron", encounter::is_source),
        (Kind::Dialogue, ".dialogue.ron", dialogue::is_source),
        (Kind::Colliders, ".colliders.ron", colliders::is_source),
        (Kind::Foliage, ".foliage.ron", foliage::is_source),
        (Kind::Terrain, ".terrain.ron", terrain::is_document_source),
        (Kind::Effects, ".effects.ron", effects::is_source),
        (Kind::ProbeGrid, ".probes.ron", probes::is_source),
        // The materials share a suffix and are told apart by their envelope, read below.
        (Kind::Material, ".material.ron", material::is_source),
        (Kind::EnvironmentMaterial, ".material.ron", material::is_source),
        (Kind::WaterMaterial, ".material.ron", material::is_source),
    ];
    let mixed = |suffix: &str| -> String {
        suffix
            .chars()
            .enumerate()
            .map(|(at, c)| if at % 2 == 0 { c.to_ascii_uppercase() } else { c })
            .collect()
    };
    let names: Vec<String> = rules
        .iter()
        .flat_map(|(_, suffix, _)| {
            let lower = suffix.to_string();
            let upper = suffix.to_ascii_uppercase();
            let mixed = mixed(suffix);
            [
                format!("a{lower}"),
                format!("A{upper}"),
                format!("Town{mixed}"),
                format!("town{}", &suffix[..suffix.len() - 4]) + ".RON",
                lower,
                upper,
            ]
        })
        .collect();
    for name in &names {
        let path = Path::new("content").join(name);
        let named = Kind::of_text(&path, || None);
        // A material is a material by its name, and which by its envelope, here one that doesn't read.
        let material =
            Kind::why_none(&path, || Err("no text".to_owned())).contains("a material whose envelope");
        for (kind, _, rule) in &rules {
            let editor = match kind {
                Kind::Material | Kind::EnvironmentMaterial | Kind::WaterMaterial => material,
                _ => named == Some(*kind),
            };
            assert_eq!(editor, rule(&path), "{kind:?} of {name}: the editor says {editor}");
        }
    }
}
