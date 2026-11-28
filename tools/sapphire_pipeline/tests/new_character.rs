//! `new-character` (M6 C5) on the two characters an artist's would be like: C3's test character, a glTF the
//! Blender add-on exported, and the look-dev VRM, pixiv's VRoid Studio sample. Each scaffolds into a scratch
//! folder that a locked cook takes on both cooks with no hand edit (every sidecar there, every reference
//! whole), `check` judges at the role its preset casts, and a second run changes no byte. A skin and a
//! costume variant (M6 C9) of the test character, scaffolded by `new-character --variant`, cook on both cooks
//! too, and a bad slot or joint in one is refused by its field.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use sapphire_assets::mesh::Mesh;
use sapphire_assets::skeleton::Skeleton;
use sapphire_assets::variant::{AttachedDocument, CharacterVariant, SlotMaterialDocument, Variant};
use sapphire_pipeline::audit;
use sapphire_pipeline::check::{self, Rule};
use sapphire_pipeline::cook::{self, Cook, CookOptions};
use sapphire_pipeline::index::{self, AssetIndex};
use sapphire_pipeline::merge::Cooks;
use sapphire_pipeline::meta::{self, AssetMeta, IdSource, ImportSettings, MeshSettings};
use sapphire_pipeline::refusal::Refusal;
use sapphire_pipeline::scaffold::{self, NewCharacter, NewVariant, Part, VariantScaffold};
use sapphire_serialize::cooked::AlignedVec;

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_new_character_{name}_{}_{unique}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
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

/// Every file under `dir` with its bytes, by path relative to it.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(next) = dirs.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                found.insert(path.strip_prefix(dir).unwrap().to_owned(), fs::read(&path).unwrap());
            }
        }
    }
    found
}

/// Scaffolds `model` into `tree/character/`, runs it again, and cooks the tree, locked, on both cooks.
fn scaffold_and_cook(model: &Path, tree: &TestDir, out: &TestDir) -> scaffold::Scaffold {
    let request = NewCharacter {
        model: model.to_owned(),
        out: Some(tree.path().join("character")),
        ..NewCharacter::default()
    };
    let scaffold = scaffold::new_character(&request, &mut IdSource::seeded(3)).unwrap();
    let written = files(tree.path());
    let again = scaffold::new_character(&request, &mut IdSource::seeded(4)).unwrap();
    assert!(again.written.is_empty(), "a second run wrote {:?}", again.written);
    assert_eq!(files(tree.path()), written, "a second run changes no byte");

    for cook in [Cook::Desktop, Cook::Mobile] {
        let options = CookOptions { cook, cache: None, locked: true, editor: false };
        let report = cook::cook_dir(tree.path(), &out.path().join(cook.name()), &options)
            .unwrap_or_else(|error| panic!("the {} cook: {error:?}", cook.name()));
        assert!(!report.assets.is_empty());
    }
    assert_eq!(files(tree.path()), written, "a locked cook made no sidecar: the scaffold made them all");
    scaffold
}

#[test]
fn the_test_character_scaffolds_cooks_on_both_cooks_and_passes_its_check() {
    let (tree, out) = (TestDir::new("test_character"), TestDir::new("test_character_out"));
    let model = repository("tools/sapphire_pipeline/fixtures/character/test_character.glb");
    let scaffold = scaffold_and_cook(&model, &tree, &out);
    assert_eq!(scaffold.parts.len(), 4);

    let report = check::check(tree.path()).unwrap();
    assert!(report.passes(), "{:#?}", report.failures().collect::<Vec<_>>());
    let source = "character/test_character.glb";
    assert_eq!(report.of(source, Rule::UnboundSlot).count(), 0, "every slot bound");
}

#[test]
fn the_lookdev_vrm_scaffolds_cooks_on_both_cooks_and_checks_as_its_waivers_say() {
    let (tree, out) = (TestDir::new("lookdev"), TestDir::new("lookdev_out"));
    let scaffold = scaffold_and_cook(&repository("content/lookdev/character/character.vrm"), &tree, &out);
    let parts: BTreeMap<&str, Part> =
        scaffold.parts.iter().map(|(slot, part)| (slot.as_str(), *part)).collect();
    assert_eq!(parts["Face_00_SKIN"], Part::Face);
    assert_eq!((parts["Hair_00_HAIR"], parts["HairBack_00_HAIR"]), (Part::Hair, Part::Hair));
    assert_eq!((parts["Body_00_SKIN"], parts["Tops_01_CLOTH"]), (Part::Skin, Part::Cloth));
    for eye in [
        "EyeIris_00_EYE",
        "EyeWhite_00_EYE",
        "EyeHighlight_00_EYE",
        "FaceBrow_00_FACE",
        "FaceEyeline_00_FACE",
    ] {
        assert_eq!(parts[eye], Part::Eye, "{eye}");
    }
    assert_eq!(parts.values().filter(|&&part| part == Part::Face).count(), 1, "one face");

    // The shipped sidecar waives the hero row's slots (13 of 6) and mobile joints (155 of 140), with its
    // reasons: a new one has no waiver, so those, and only those, fail.
    let report = check::check(tree.path()).unwrap();
    let failed: BTreeSet<Rule> = report.failures().map(|finding| finding.rule).collect();
    assert_eq!(
        failed,
        BTreeSet::from([Rule::Joints, Rule::Slots]),
        "{:#?}",
        report.failures().collect::<Vec<_>>()
    );
}

fn aligned(bytes: &[u8]) -> AlignedVec {
    let mut aligned = AlignedVec::with_capacity(bytes.len());
    aligned.extend_from_slice(bytes);
    aligned
}

/// Starts the variant `name` of the scaffolded model, its ID from `seed`, checking a second run writes nothing.
fn new_variant(model: &Path, name: &str, seed: u64) -> VariantScaffold {
    let request = NewVariant { base: meta::sidecar_path(model), name: name.to_owned() };
    let scaffold = scaffold::new_variant(&request, &mut IdSource::seeded(seed)).unwrap();
    assert_eq!(scaffold.written.len(), 2, "the document and its sidecar");
    let again = scaffold::new_variant(&request, &mut IdSource::seeded(seed + 100)).unwrap();
    assert!(again.written.is_empty(), "a second run wrote {:?}", again.written);
    scaffold
}

fn edit(path: &Path, change: impl FnOnce(&mut CharacterVariant)) {
    let mut document = CharacterVariant::parse(&fs::read_to_string(path).unwrap()).unwrap();
    change(&mut document);
    fs::write(path, sapphire_serialize::to_ron(&document).unwrap()).unwrap();
}

/// Each cook of `tree`, locked: `Ok` with every file it wrote, or the refusal's field.
fn cook_tree(
    tree: &TestDir,
    out: &TestDir,
    cook: Cook,
) -> Result<BTreeMap<PathBuf, Vec<u8>>, Option<String>> {
    let dir = out.path().join(cook.name());
    let _ = fs::remove_dir_all(&dir);
    let cache = out.path().join("cache");
    let options = CookOptions { cook, cache: Some(&cache), locked: true, editor: false };
    match cook::cook_dir(tree.path(), &dir, &options) {
        Ok(_) => Ok(files(&dir)),
        Err(error) => {
            eprintln!("the {cook} cook refused: {error:?}");
            Err(Refusal::of_cook(&error).field)
        }
    }
}

/// A skin (one slot given another's material) and a costume (a slot hidden and the haze card, a static
/// mesh of the samples, attached at the head) of the test character cook on both cooks, locked, as the
/// runtime reads them: their slots and joint by index into what that cook made of the base. `check` judges
/// both as worn and passes them. A slot the base hasn't is refused by its field on both cooks, and so is a
/// joint its skeleton hasn't.
#[test]
fn a_skin_and_a_costume_of_the_test_character_cook_on_both_cooks() {
    let (tree, out) = (TestDir::new("variants"), TestDir::new("variants_out"));
    let model = repository("tools/sapphire_pipeline/fixtures/character/test_character.glb");
    let character = scaffold_and_cook(&model, &tree, &out);
    let slot = |part: Part| {
        character.parts.iter().find(|(_, of)| *of == part).map(|(slot, _)| slot.clone()).expect("a slot")
    };
    let (skin_slot, cloth_slot, hair_slot) = (slot(Part::Skin), slot(Part::Cloth), slot(Part::Hair));

    let summer = new_variant(&character.model, "summer", 5);
    let festival = new_variant(&character.model, "festival", 6);
    let started = CharacterVariant::parse(&fs::read_to_string(&summer.document).unwrap()).unwrap();
    assert_eq!(started.materials.len(), 4, "every slot the base binds: {started:?}");
    let skin = started.materials.iter().find(|entry| entry.slot == skin_slot).unwrap().material;
    edit(&summer.document, |document| {
        document.materials.iter_mut().find(|entry| entry.slot == cloth_slot).unwrap().material = skin;
    });
    let card = tree.path().join("character/haze_card.glb");
    fs::copy(repository("content/samples/environment/haze_card.glb"), &card).unwrap();
    let id = IdSource::seeded(7).next_id().unwrap();
    let sidecar = AssetMeta::new(id, ImportSettings::Gltf(MeshSettings::default()));
    fs::write(meta::sidecar_path(&card), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    edit(&festival.document, |document| {
        document.materials.retain(|entry| entry.slot != hair_slot);
        document.hidden = vec![hair_slot.clone()];
        document.attached = vec![AttachedDocument {
            mesh: id,
            joint: "head".to_owned(),
            offset: [0.0, 0.1, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
        }];
    });

    for cook in [Cook::Desktop, Cook::Mobile] {
        let files = cook_tree(&tree, &out, cook).unwrap_or_else(|field| panic!("the {cook} cook: {field:?}"));
        // The base's own cooked mesh and skeleton, beside the haze card's mesh.
        let one = |extension: &str| {
            let base = |path: &Path| {
                path.extension().is_some_and(|e| e == extension)
                    && path.file_stem().is_some_and(|stem| stem == "test_character")
            };
            let mut found = files.iter().filter(|(path, _)| base(path));
            let (_, bytes) = found.next().unwrap_or_else(|| panic!("test_character.{extension}"));
            assert!(found.next().is_none(), "one test_character.{extension}");
            aligned(bytes)
        };
        let mesh = Mesh::from_cooked(&one("smesh")).unwrap();
        let skeleton = Skeleton::from_cooked(&one("sskel")).unwrap();
        let index = |name: &str| mesh.materials.iter().position(|slot| slot.name == name).unwrap() as u32;
        let variant = |name: &str| {
            let file = format!("{name}.svariant");
            let (_, bytes) = files.iter().find(|(path, _)| path.ends_with(&file)).expect("cooked");
            let bytes = aligned(bytes);
            Variant::read(&bytes).unwrap().to_variant()
        };

        let summer = variant("summer");
        assert_eq!(summer.base, character_id(&character.model));
        let cloth = summer.materials.iter().find(|entry| entry.slot == index(&cloth_slot)).unwrap();
        assert_eq!(cloth.material, skin, "{cook}");
        assert!(summer.hidden.is_empty() && summer.attached.is_empty());

        let festival = variant("festival");
        assert_eq!(festival.hidden, [index(&hair_slot)], "{cook}");
        assert_eq!(festival.materials.len(), 3);
        assert_eq!(festival.attached.len(), 1);
        let head = skeleton.names.iter().position(|name| name == "head").unwrap();
        assert_eq!(usize::from(festival.attached[0].joint), head, "{cook}");
        assert_eq!(festival.attached[0].mesh, id);
    }
    let report = check::check(tree.path()).unwrap();
    assert!(report.passes(), "{:#?}", report.failures().collect::<Vec<_>>());
    let worn: Vec<&str> = report.meshes.iter().map(|judged| judged.source.as_str()).collect();
    assert!(
        worn.contains(&"character/festival.variant.ron") && worn.contains(&"character/summer.variant.ron")
    );
    // The cook's index records a passing variant's worn counts at its base's role.
    let dir = out.path().join("indexed");
    let options = CookOptions { cook: Cook::Mobile, cache: None, locked: true, editor: false };
    let cooked = cook::cook_dir(tree.path(), &dir, &options).unwrap();
    let audited = audit::write(tree.path(), &dir, Cook::Mobile, None, &cooked).unwrap();
    let indexed = index::write(tree.path(), &dir, Cook::Mobile, None, &cooked, &audited.audit).unwrap();
    let index = AssetIndex::read(&indexed.path).unwrap();
    let entry = index.assets.values().find(|asset| asset.source == "character/festival.variant.ron").unwrap();
    let check = entry.check.as_ref().expect("judged");
    assert_eq!((check.role.as_deref(), check.cooks.len()), (Some("hero"), 2), "{check:?}");

    // A bad slot, then a bad joint: each refused by its field on both cooks.
    let kept = fs::read(&festival.document).unwrap();
    edit(&festival.document, |document| document.hidden = vec!["Sleeve".to_owned()]);
    for cook in [Cook::Desktop, Cook::Mobile] {
        assert_eq!(cook_tree(&tree, &out, cook).unwrap_err().as_deref(), Some("hidden[0]"), "{cook}");
    }
    fs::write(&festival.document, &kept).unwrap();
    edit(&festival.document, |document| document.attached[0].joint = "tail".to_owned());
    for cook in [Cook::Desktop, Cook::Mobile] {
        assert_eq!(cook_tree(&tree, &out, cook).unwrap_err().as_deref(), Some("attached[0].joint"), "{cook}");
    }
}

fn character_id(model: &Path) -> sapphire_assets::AssetId {
    meta::read(&meta::sidecar_path(model)).unwrap().id
}

/// Aster's model and everything her look reads, copied from `content/combat/hero/` into `tree/hero/` (her kind,
/// moves, graph and motion left out: they name what isn't there).
fn aster(tree: &TestDir) -> PathBuf {
    let from = repository("content/combat/hero");
    let to = tree.path().join("hero");
    fs::create_dir_all(&to).unwrap();
    let kind = ["playable.ron", "moves.ron", "animgraph.ron", "motion.ron"];
    for entry in fs::read_dir(&from).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !kind.iter().any(|part| name.contains(part)) {
            fs::copy(&path, to.join(&name)).unwrap();
        }
    }
    to.join("hero.vrm")
}

/// Sets the merge group of `model`'s sidecar to merge on `cooks`.
fn merge_on(model: &Path, cooks: Cooks) {
    let sidecar = meta::sidecar_path(model);
    let mut meta = meta::read(&sidecar).unwrap();
    let ImportSettings::Vrm(settings) = &mut meta.importer else { panic!("a VRM") };
    settings.mesh.merge[0].cooks = cooks;
    fs::write(&sidecar, sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
}

/// A variant of Aster, whose sidecar merges her skin, top and gear into `body` on every cook, lists none of
/// those members, since they're one slot there, and cooks on both cooks as scaffolded. Hiding the group's slot
/// cooks; giving it a material is refused by its field, and so is a member of a group merged on one cook only.
#[test]
fn a_variant_of_a_merged_base_scaffolds_and_cooks_on_both_cooks() {
    let (tree, out) = (TestDir::new("merged"), TestDir::new("merged_out"));
    let model = aster(&tree);
    let look = new_variant(&model, "summer", 9);
    let started = CharacterVariant::parse(&fs::read_to_string(&look.document).unwrap()).unwrap();
    let listed: Vec<&str> = started.materials.iter().map(|entry| entry.slot.as_str()).collect();
    assert_eq!(listed, ["face", "hair", "skirt"], "the merged members left out");
    for cook in [Cook::Desktop, Cook::Mobile] {
        cook_tree(&tree, &out, cook).unwrap_or_else(|field| panic!("the {cook} cook: {field:?}"));
    }

    edit(&look.document, |document| document.hidden = vec!["body".to_owned()]);
    for cook in [Cook::Desktop, Cook::Mobile] {
        cook_tree(&tree, &out, cook)
            .unwrap_or_else(|field| panic!("hiding body, the {cook} cook: {field:?}"));
    }
    let skirt = started.materials[2].material;
    edit(&look.document, |document| {
        document.hidden.clear();
        document.materials.push(SlotMaterialDocument { slot: "body".to_owned(), material: skirt });
    });
    for cook in [Cook::Desktop, Cook::Mobile] {
        assert_eq!(cook_tree(&tree, &out, cook).unwrap_err().as_deref(), Some("materials[3].slot"), "{cook}");
    }

    // Merged on mobile alone: `top` is a slot on desktop only, and refused on both.
    merge_on(&model, Cooks::Mobile);
    edit(&look.document, |document| {
        document.materials.pop();
        document.hidden = vec!["top".to_owned()];
    });
    for cook in [Cook::Desktop, Cook::Mobile] {
        assert_eq!(cook_tree(&tree, &out, cook).unwrap_err().as_deref(), Some("hidden[0]"), "{cook}");
    }
}
