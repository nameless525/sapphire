use std::collections::BTreeMap;

use sapphire_assets::material::{BandDiffuse, CharacterRegion, EyeShading};

use super::*;
use crate::import::vrm::samples;
use crate::meta::AssetMeta;
use crate::test_util::TempDir;

/// C3's test character, built by the Blender add-on: slots `Cloth` (two regions), `Face`, `Hair` and
/// `Skin`.
fn test_character() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/character/test_character.glb")
}

fn request(out: &Path) -> NewCharacter {
    NewCharacter { model: test_character(), out: Some(out.to_owned()), ..NewCharacter::default() }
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

#[test]
fn parts_come_from_the_importer_then_vroids_names_then_words() {
    let body = AnimeCharacterMaterial::default();
    let part = |name| Part::of(name, &body);
    assert_eq!(part("Face_00_SKIN"), Part::Face);
    assert_eq!(part("N00_000_00_Body_00_SKIN (Instance)"), Part::Skin);
    assert_eq!(part("HairBack_00_HAIR"), Part::Hair);
    assert_eq!(part("Hair_00_HAIR_01"), Part::Hair);
    assert_eq!(part("FaceMouth_00_FACE"), Part::Skin, "the mouth's inside is on the face, not its skin");
    assert_eq!(part("Tops_01_CLOTH"), Part::Cloth);
    assert_eq!(part("Shoes_01_CLOTH"), Part::Cloth);
    assert_eq!(
        (part("Face"), part("hair_front"), part("Skin"), part("body")),
        (Part::Face, Part::Hair, Part::Skin, Part::Skin)
    );
    assert_eq!((part("Cloth"), part("Belt"), part("#0")), (Part::Cloth, Part::Cloth, Part::Cloth));
    // Whole words in any case, outside VRoid's names: never a word inside another.
    assert_eq!((part("FACE"), part("x_EYE"), part("HairFront")), (Part::Face, Part::Eye, Part::Hair));
    assert_eq!((part("Surface"), part("Hairpin"), part("Bodysuit")), (Part::Cloth, Part::Cloth, Part::Cloth));
    let eye = AnimeCharacterMaterial {
        surface: CharacterSurface::Eye(EyeShading::default()),
        ..AnimeCharacterMaterial::default()
    };
    assert_eq!(Part::of("FaceBrow_00_FACE", &eye), Part::Eye, "the importer's eyes stay eyes");
    assert_eq!("face".parse::<Part>().unwrap(), Part::Face);
    assert_eq!(
        "Face".parse::<Part>().unwrap_err().to_string(),
        "\"Face\" isn't a part: skin, face, hair, eye or cloth"
    );
}

#[test]
fn a_ramp_starts_as_the_tint_the_band_mode_gave() {
    let region = |shade: [f32; 3], deep: [f32; 3]| CharacterRegion {
        shade_color: shade,
        deep_shade_color: deep,
        ..CharacterRegion::default()
    };
    let mut material = AnimeCharacterMaterial {
        regions: vec![region([1.0, 0.5, 0.0], [0.2, 0.2, 0.2])],
        ..AnimeCharacterMaterial::default()
    };
    material.light_split.threshold = 0.0;
    let colors = |ramp: &RampMap, i: usize| match &ramp.materials[i].day {
        Ramp::Stops(stops) => stops.stops.iter().map(|stop| (stop.at, stop.color.0)).collect::<Vec<_>>(),
        Ramp::Image(_) => panic!("stops"),
    };
    let two = ramp("Skin", &material, None);
    assert_eq!(two.materials[0].name, "Skin");
    // Linear 1, 0.5 and 0 are sRGB 255, 188 and 0.
    assert_eq!(colors(&two, 0), [(0.0, [255, 188, 0, 255]), (1.0, [255, 188, 0, 255])]);

    // A deep band below the split's input at -0.5 ends halfway along a ramp from -1 to the threshold, 0.
    let three = ramp("Skin", &material, Some(-0.5));
    let deep = [124, 124, 124, 255];
    assert_eq!(
        colors(&three, 0),
        [(0.0, deep), (0.5, deep), (0.5, [255, 188, 0, 255]), (1.0, [255, 188, 0, 255])],
        "a hard edge where the deep band ended"
    );
    material.regions.push(material.regions[0]);
    let rows = ramp("Cloth", &material, None);
    assert_eq!(rows.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Cloth 0", "Cloth 1"]);
    assert_eq!(material.diffuse, DiffuseMode::Bands(BandDiffuse::default()), "the material is untouched");
}

#[test]
fn the_test_character_scaffolds_every_slot_by_its_part() {
    let dir = TempDir::new("scaffold_parts");
    let scaffold = new_character(&request(dir.path()), &mut IdSource::seeded(1)).unwrap();
    let parts: BTreeMap<&str, Part> =
        scaffold.parts.iter().map(|(slot, part)| (slot.as_str(), *part)).collect();
    assert_eq!(
        parts,
        BTreeMap::from([
            ("Cloth", Part::Cloth),
            ("Face", Part::Face),
            ("Hair", Part::Hair),
            ("Skin", Part::Skin)
        ])
    );
    assert_eq!(scaffold.unbound_ilm, ["Cloth"], "the cloth's vertices pick its two regions");

    let meta = meta::read(&meta::sidecar_path(&scaffold.model)).unwrap();
    assert_eq!(
        meta.budget.as_ref().and_then(|budget| budget.role),
        Some(Role::Hero),
        "the glTF character preset's"
    );
    let bindings = &meta.importer.mesh().unwrap().materials;
    assert_eq!(bindings.len(), 4, "every slot bound");
    let document = |slot: &str| {
        let path = dir.path().join(format!("test_character/materials/{slot}.material.ron"));
        let material = crate::material::read(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(meta::read(&meta::sidecar_path(&path)).unwrap().id, bindings[slot]);
        let sapphire_assets::material::AnyMaterialDocument::AnimeCharacter(material) = material else {
            panic!("{slot}")
        };
        material
    };
    let wet = |slot: &str| document(slot).regions.iter().any(|region| region.wet_skin);
    assert_eq!(
        (wet("Skin"), wet("Cloth"), wet("Hair")),
        (true, false, false),
        "only skin takes the rain as skin"
    );
    let id_of = |name: &str| {
        meta::read(&meta::sidecar_path(&dir.path().join(format!("test_character/shading/{name}"))))
            .unwrap()
            .id
    };

    let face = document("Face");
    let CharacterSurface::Face(shading) = &face.surface else { panic!("a face: {:?}", face.surface) };
    assert_eq!(shading.shadow_map, id_of("Face.facesdf.ron"));
    assert_eq!(face.diffuse, DiffuseMode::Ramp(RampDiffuse { map: id_of("Face.ramp.ron"), mix: 1.0 }));
    assert_eq!(face.control_map, Some(id_of("Face.ilm.ron")));
    assert_eq!(face.layer_mask, None, "a body's alone");
    assert!(!dir.path().join("test_character/shading/Face.layers.ron").exists());
    assert_eq!(document("Skin").layer_mask, Some(id_of("Skin.layers.ron")));
    for angle in face::ANGLES {
        let mask = dir.path().join(format!("test_character/shading/Face{}", face::mask_suffix(angle)));
        assert!(
            mask.is_file() && !meta::sidecar_path(&mask).exists(),
            "{}: an input, no asset",
            mask.display()
        );
    }
    assert!(matches!(document("Hair").surface, CharacterSurface::Hair(_)));
    assert_eq!(document("Skin").surface, CharacterSurface::Body);
    let cloth = document("Cloth");
    assert_eq!((cloth.surface.clone(), cloth.control_map), (CharacterSurface::Body, None));
    assert!(dir.path().join("test_character/shading/Cloth.ilm.ron").is_file(), "written, to paint");
}

/// A character scaffolded from a preset that casts it in no role (C5 makes `budget` optional) meets `check` as
/// made: `uncapped-map` holds every map a character material names to 1K on mobile, whatever its role, so its
/// maps start capped there (M6 Z3).
#[test]
fn a_character_in_no_role_meets_uncapped_map_as_made() {
    let dir = TempDir::new("scaffold_no_role");
    let mut sample = samples::vrm1();
    let albedo = sample.add_png_texture("albedo_2k", &samples::png(2048, |_, _| [200, 150, 120, 255]));
    sample.document["materials"][samples::material::SKIN]["pbrMetallicRoughness"]["baseColorTexture"]["index"] =
        albedo.into();
    let character = dir.path().join("content/sample.vrm");
    fs::create_dir_all(character.parent().unwrap()).unwrap();
    fs::write(&character, sample.to_glb()).unwrap();
    let shipped = include_str!("../../presets/vrm-character.preset.ron");
    let no_role = shipped.replace("        budget: (\n            role: Hero,\n        ),\n", "");
    assert_ne!(no_role, shipped, "the shipped preset casts a hero");
    let preset = dir.path().join("no_role.preset.ron");
    fs::write(&preset, no_role).unwrap();

    let request = NewCharacter { model: character, preset: Some(preset), ..NewCharacter::default() };
    new_character(&request, &mut IdSource::seeded(1)).unwrap();
    let report = check::check(&dir.path().join("content")).unwrap();
    assert!(report.meshes.is_empty() && report.character_maps > 0, "{report}");
    let uncapped: Vec<&str> = (report.findings.iter())
        .filter(|finding| finding.rule == check::Rule::UncappedMap)
        .map(|finding| finding.source.as_str())
        .collect();
    assert!(uncapped.is_empty(), "{uncapped:?}: {report}");
}

#[test]
fn a_second_run_changes_nothing_and_a_seed_repeats_every_byte() {
    let (first, second) = (TempDir::new("scaffold_again_a"), TempDir::new("scaffold_again_b"));
    let made = new_character(&request(first.path()), &mut IdSource::seeded(5)).unwrap();
    let written = files(first.path());
    assert_eq!(made.written.len(), written.len(), "each file listed once: {:?}", made.written);
    let again = new_character(&request(first.path()), &mut IdSource::seeded(6)).unwrap();
    assert_eq!(again.written, Vec::<PathBuf>::new());
    assert_eq!(again.kept.len(), 4);
    assert_eq!(files(first.path()), written, "every byte as it was");

    new_character(&request(second.path()), &mut IdSource::seeded(5)).unwrap();
    assert_eq!(files(second.path()), written, "the same seed, the same tree");

    // A slot whose binding is deleted binds its documents again, as they are.
    let sidecar = meta::sidecar_path(&first.path().join("test_character.glb"));
    let mut meta: AssetMeta = meta::read(&sidecar).unwrap();
    meta.importer.mesh_mut().unwrap().materials.remove("Face");
    meta::rewrite(&sidecar, &meta).unwrap();
    let rebound = new_character(&request(first.path()), &mut IdSource::seeded(7)).unwrap();
    assert_eq!(rebound.written, [sidecar]);
    assert_eq!(files(first.path()), written);
}

#[test]
fn a_clash_names_the_file_and_writes_nothing_of_its_own() {
    let dir = TempDir::new("scaffold_clash");
    // Another model under the model's name.
    fs::write(dir.path().join("test_character.glb"), b"not the model").unwrap();
    let error = new_character(&request(dir.path()), &mut IdSource::seeded(1)).unwrap_err().to_string();
    assert!(error.contains("test_character.glb is another file than"), "{error}");
    assert_eq!(files(dir.path()).len(), 1);
    fs::remove_file(dir.path().join("test_character.glb")).unwrap();

    // A texture where the last slot's ramp goes, the hair's: every slot before it would be written
    // first, but the run is planned whole before its first write.
    let ramp = dir.path().join("test_character/shading/Hair.ramp.ron");
    fs::create_dir_all(ramp.parent().unwrap()).unwrap();
    fs::write(&ramp, b"").unwrap();
    let texture =
        AssetMeta::new(IdSource::seeded(9).next_id().unwrap(), ImportSettings::Texture(Default::default()));
    meta::create(&meta::sidecar_path(&ramp), &texture).unwrap();
    let before = files(dir.path());
    let error = new_character(&request(dir.path()), &mut IdSource::seeded(1)).unwrap_err().to_string();
    assert!(
        error.contains("Hair.ramp.ron is already there as a texture source, where a ramp source would be"),
        "{error}"
    );
    assert_eq!(files(dir.path()), before, "no model, sidecar or slot written");
}

fn external_fbx(dir: &Path, fixture: &str) -> NewCharacter {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/fbx");
    let model = dir.join("crate.fbx");
    fs::copy(fixtures.join(fixture), &model).unwrap();
    fs::create_dir(dir.join("textures")).unwrap();
    for name in ["textures/checker.png", "textures/bumps.png"] {
        fs::copy(fixtures.join(name), dir.join(name)).unwrap();
    }
    NewCharacter { model, ..NewCharacter::default() }
}

#[test]
fn authored_face_masks_use_lod_zero_in_both_node_orders() {
    use crate::gltf_writer::{Geometry, GltfWriter};
    use crate::optimize::LodSettings;
    use serde_json::json;

    let export = |order: &[u32]| {
        let mut writer = GltfWriter::default();
        let face = writer.add_material(json!({"name": "Face"}));
        for &level in order {
            let z = level as f32 * 0.002;
            let normal = if level == 0 { Vec3::Z } else { Vec3::NEG_Z };
            let triangle = Geometry {
                positions: vec![[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]],
                normals: vec![normal.to_array(); 3],
                uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                indices: vec![0, 1, 2],
                ..Geometry::default()
            };
            let mesh = writer.add_mesh("Face", &[(&triangle, Some(face))]);
            let node = writer.add_node(json!({"name": format!("Face_LOD{level}"), "mesh": mesh}));
            writer.add_root(node);
        }
        writer.to_glb()
    };
    let masks = |order: &[u32], existing: bool| {
        let dir = TempDir::new("scaffold_face_lods");
        let model = dir.path().join("head.glb");
        fs::write(&model, export(order)).unwrap();
        let mut ids = IdSource::seeded(12);
        if existing {
            let mut meta = AssetMeta::new(ids.next_id().unwrap(), ImportSettings::Gltf(Default::default()));
            meta.importer.mesh_mut().unwrap().lods = LodSettings::authored(1);
            meta::create(&meta::sidecar_path(&model), &meta).unwrap();
        }
        let multiple = order.len() > 1;
        let request = NewCharacter { model, authored_lods: multiple && !existing, ..Default::default() };
        let scaffold = new_character(&request, &mut ids).unwrap();
        assert!(!scaffold.unselected_levels);
        let meta = meta::read(&meta::sidecar_path(&request.model)).unwrap();
        assert_eq!(meta.importer.mesh().unwrap().lods.is_authored(), multiple);
        let path = |angle| dir.path().join(format!("head/shading/Face{}", face::mask_suffix(angle)));
        let masks = face::ANGLES.map(|angle| fs::read(path(angle)).unwrap());
        fs::write(path(0.0), b"paint").unwrap();
        assert!(new_character(&request, &mut ids).unwrap().written.is_empty());
        assert_eq!(fs::read(path(0.0)).unwrap(), b"paint");
        masks
    };
    let reference = masks(&[0], false);
    assert!(masks(&[0, 1], false) == reference);
    assert!(masks(&[1, 0], true) == reference);
}

#[test]
fn an_fbx_level_group_is_reported_unless_authored_levels_are_selected() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/levels/levelled_limb.fbx");
    for authored_lods in [false, true] {
        let dir = TempDir::new("scaffold_fbx_lods");
        let model = dir.path().join("limb.fbx");
        fs::copy(&fixture, &model).unwrap();
        let request = NewCharacter { model, authored_lods, ..Default::default() };
        let scaffold = new_character(&request, &mut IdSource::seeded(2)).unwrap();
        assert_eq!(scaffold.unselected_levels, !authored_lods);
        assert_eq!(scaffold.parts.len(), 2);
    }
}

#[test]
fn a_scaffold_reports_the_fbx_texture_use_left_unbound() {
    let dir = TempDir::new("scaffold_fbx_sharing");
    let request = external_fbx(dir.path(), "textured_shared.fbx");
    let result = new_character(&request, &mut IdSource::seeded(8)).unwrap();
    assert_eq!(
        result.conflicts,
        [extract::RoleConflict {
            slot: "Lacquer".into(),
            image: fs::canonicalize(dir.path().join("textures/checker.png")).unwrap(),
            used_as: "normal",
            keeps: "color",
        }]
    );
}

#[test]
fn a_refused_fbx_scaffold_leaves_sidecars_alone_and_success_preserves_notes() {
    let dir = TempDir::new("scaffold_fbx_edit");
    let request = external_fbx(dir.path(), "textured_external.fbx");
    let model = meta::sidecar_path(&request.model);
    let bumps = meta::sidecar_path(&dir.path().join("textures/bumps.png"));
    let mut ids = IdSource::seeded(42);
    let mesh = AssetMeta::new(ids.next_id().unwrap(), ImportSettings::Fbx(Default::default()));
    let texture = AssetMeta::new(ids.next_id().unwrap(), ImportSettings::Texture(Default::default()));
    let model_text =
        sapphire_serialize::to_ron(&mesh).unwrap().replace("materials: {", "materials: { /* paint notes */");
    fs::write(&model, model_text).unwrap();
    fs::write(&bumps, format!("// texture notes\n{}", sapphire_serialize::to_ron(&texture).unwrap()))
        .unwrap();

    let ramp = dir.path().join("crate/shading/Stone.ramp.ron");
    fs::create_dir_all(ramp.parent().unwrap()).unwrap();
    let clash = meta::sidecar_path(&ramp);
    let other = AssetMeta::new(ids.next_id().unwrap(), ImportSettings::Texture(Default::default()));
    meta::create(&clash, &other).unwrap();
    let before = files(dir.path());
    let error = new_character(&request, &mut ids).unwrap_err().to_string();
    assert!(error.contains("Stone.ramp.ron"), "{error}");
    assert_eq!(files(dir.path()), before);

    fs::remove_file(clash).unwrap();
    let result = new_character(&request, &mut ids).unwrap();
    let bumps = fs::canonicalize(bumps).unwrap();
    assert_eq!(result.written.iter().filter(|path| **path == bumps).count(), 1);
    assert!(fs::read_to_string(&model).unwrap().contains("/* paint notes */"));
    assert!(fs::read_to_string(&bumps).unwrap().starts_with("// texture notes"));
    let updated = meta::read(&bumps).unwrap();
    assert_eq!(updated.id, texture.id);
    assert!(matches!(
        updated.importer,
        ImportSettings::Texture(crate::texture::TextureSettings {
            class: crate::texture::TextureClass::Normal(_),
            ..
        })
    ));
    let after = files(dir.path());
    assert!(new_character(&request, &mut ids).unwrap().written.is_empty());
    assert_eq!(files(dir.path()), after);
}

#[test]
fn a_model_naming_files_beside_it_is_refused_before_a_copy() {
    let (dir, out) = (TempDir::new("scaffold_external"), TempDir::new("scaffold_external_out"));
    let model = dir.path().join("hero.gltf");
    let json = r#"{"asset": {"version": "2.0"}, "buffers": [{"uri": "hero.bin", "byteLength": 4}],
        "images": [{"uri": "data:image/png;base64,AAAA"}, {"uri": "skin.png"}]}"#;
    fs::write(&model, json).unwrap();
    let asked = NewCharacter { model, out: Some(out.path().join("hero")), ..NewCharacter::default() };
    let error = new_character(&asked, &mut IdSource::seeded(1)).unwrap_err().to_string();
    assert!(error.contains("leave behind (hero.bin, skin.png)"), "{error}");
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0, "nothing written, not even a folder");
    let glb = fs::read(test_character()).unwrap();
    assert_eq!(external_files(Path::new("a.glb"), &glb), Vec::<String>::new(), "the add-on's GLB holds all");
}

#[test]
fn parts_named_on_the_command_line_win_and_must_name_slots() {
    let (dir, other) = (TempDir::new("scaffold_named"), TempDir::new("scaffold_named_other"));
    let mut asked = request(other.path());
    asked.parts.insert("Belt".into(), Part::Cloth);
    let error = new_character(&asked, &mut IdSource::seeded(1)).unwrap_err().to_string();
    assert_eq!(error, "--part names slot \"Belt\", but the model's slots are Skin, Cloth, Face, Hair");
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0, "nothing written: no model, sidecar or slot");

    let mut asked = request(dir.path());
    asked.parts.insert("Hair".into(), Part::Cloth);
    asked.role = Some(Role::Enemy);
    let scaffold = new_character(&asked, &mut IdSource::seeded(1)).unwrap();
    assert!(scaffold.parts.contains(&("Hair".to_owned(), Part::Cloth)));
    let meta = meta::read(&meta::sidecar_path(&scaffold.model)).unwrap();
    assert_eq!(meta.budget.and_then(|budget| budget.role), Some(Role::Enemy));
}

/// The bind of `slot` in the character scaffolded into `dir`.
fn bind(dir: &Path, slot: &str) -> BindIlm {
    BindIlm { model: test_character(), out: Some(dir.to_owned()), slot: slot.to_owned() }
}

/// The ID in the sidecar of the scaffolded document `relative` under `dir`'s character.
fn id_in(dir: &Path, relative: &str) -> sapphire_assets::AssetId {
    meta::read(&meta::sidecar_path(&dir.join("test_character").join(relative))).unwrap().id
}

/// Paints `slot`'s material IDs as the recipe says an artist does: an image beside its ILM, two regions as gray
/// levels 0 and 1/7, named in place of the constant, and the constants' `size` taken out, the image's being the
/// map's.
fn paint_ids(dir: &Path, slot: &str) {
    let ids = image::GrayImage::from_fn(64, 64, |x, _| image::Luma([if x < 32 { 0 } else { 36 }]));
    paint(dir, slot, Some(ids), true);
}

/// Names `slot`'s ID image in its ILM in place of the constant, taking out its `size` if `size_out`, and writes
/// `ids` as that image, if given.
fn paint(dir: &Path, slot: &str, ids: Option<image::GrayImage>, size_out: bool) {
    let shading = dir.join("test_character/shading");
    let ilm = shading.join(format!("{slot}.ilm.ron"));
    let text = fs::read_to_string(&ilm).unwrap();
    let (constant, size) = ("material_id: Constant(0)", "    size: Some((4, 4)),\n");
    assert!(text.contains(constant) && text.contains(size), "the scaffold's constant and size: {text}");
    let mut painted = text.replace(constant, &format!("material_id: Image(path: \"{slot}_ids.png\")"));
    if size_out {
        painted = painted.replace(size, "");
    }
    fs::write(&ilm, painted).unwrap();
    if let Some(ids) = ids {
        ids.save(shading.join(format!("{slot}_ids.png"))).unwrap();
    }
}

#[test]
fn a_painted_ilm_binds_with_no_id_typed_cooks_on_both_cooks_and_binds_once() {
    use crate::cook::{CookOptions, cook_dir};

    let dir = TempDir::new("scaffold_bind");
    let content = dir.path().join("content");
    let scaffold = new_character(&request(&content), &mut IdSource::seeded(1)).unwrap();
    assert_eq!(scaffold.unbound_ilm, ["Cloth"]);
    paint_ids(&content, "Cloth");
    let material = content.join("test_character/materials/Cloth.material.ron");
    let before = fs::read_to_string(&material).unwrap();
    let ilm = id_in(&content, "shading/Cloth.ilm.ron");

    let bound = bind_ilm(&bind(&content, "Cloth")).unwrap();
    assert_eq!((bound.id, bound.written), (ilm, true));
    // Bound, and kept from the cook's fold, which would unbind a map whose R, G and B hold one value a region.
    let expected = before.replace(
        "control_map: None,\n",
        &format!("control_map: Some(\"{ilm}\"),\n        control_fold: false,\n"),
    );
    assert_ne!(expected, before);
    assert_eq!(fs::read_to_string(&material).unwrap(), expected, "the control map and fold alone changed");

    let tree = files(&content);
    let again = bind_ilm(&bind(&content, "Cloth")).unwrap();
    assert_eq!((again.id, again.written), (ilm, false));
    assert_eq!(files(&content), tree, "a second run writes nothing");
    let face = bind_ilm(&bind(&content, "Face")).unwrap();
    assert!(!face.written, "one region: the scaffold bound its ILM");

    // A locked cook, as CI's: the painted image is part of its document's asset, and gets no sidecar.
    let cloth = meta::read(&meta::sidecar_path(&material)).unwrap().id;
    for cook in [Cook::Desktop, Cook::Mobile] {
        let options = CookOptions { cook, cache: None, locked: true, editor: false };
        let report = cook_dir(&content, &dir.path().join(format!("loose_{cook}")), &options).unwrap();
        let cooked =
            report.assets.iter().find(|asset| asset.id == cloth).expect("the cloth's material cooked");
        let cooked =
            sapphire_assets::material::Material::from_cooked(&crate::test_util::read_aligned(&cooked.output))
                .unwrap();
        assert_eq!(
            cooked.textures[AnimeCharacterMaterial::CONTROL].texture,
            Some(ilm),
            "{cook}: the material cooks with its ILM in the control slot, unfolded"
        );
        assert!(report.assets.iter().any(|asset| asset.id == ilm), "{cook}: the ILM cooked");
    }
    assert_eq!(files(&content), tree, "the cooks made no sidecar");
}

#[test]
fn a_bind_refuses_an_unpainted_ilm_or_a_slot_bound_elsewhere_naming_the_slot() {
    let dir = TempDir::new("scaffold_bind_refused");
    new_character(&request(dir.path()), &mut IdSource::seeded(1)).unwrap();
    let tree = files(dir.path());
    let error = bind_ilm(&bind(dir.path(), "Cloth")).unwrap_err().to_string();
    assert!(
        error.starts_with("slot \"Cloth\"'s ILM ")
            && error.contains("Cloth.ilm.ron still gives every texel material ID 0: paint its IDs first")
            && error.ends_with("it would override the regions its vertices pick"),
        "{error}"
    );
    assert_eq!(files(dir.path()), tree, "nothing written");

    // Bound to another map: the skin's ILM, by hand.
    paint_ids(dir.path(), "Cloth");
    let material = dir.path().join("test_character/materials/Cloth.material.ron");
    let skin = id_in(dir.path(), "shading/Skin.ilm.ron");
    let text = fs::read_to_string(&material).unwrap();
    fs::write(&material, text.replace("control_map: None,", &format!("control_map: Some(\"{skin}\"),")))
        .unwrap();
    let tree = files(dir.path());
    let error = bind_ilm(&bind(dir.path(), "Cloth")).unwrap_err().to_string();
    assert!(
        error.starts_with(&format!("slot \"Cloth\" is bound to another control map already ({skin} in "))
            && error.ends_with(&format!("to bind its ILM, {}", id_in(dir.path(), "shading/Cloth.ilm.ron"))),
        "{error}"
    );
    assert_eq!(files(dir.path()), tree, "nothing written");

    // Bound to its own painted ILM by hand, the fold left on: the bind turns the fold off.
    let cloth = id_in(dir.path(), "shading/Cloth.ilm.ron");
    fs::write(&material, text.replace("control_map: None,", &format!("control_map: Some(\"{cloth}\"),")))
        .unwrap();
    assert!(bind_ilm(&bind(dir.path(), "Cloth")).unwrap().written);
    assert!(fs::read_to_string(&material).unwrap().contains("control_fold: false,"));
}

#[test]
fn a_bind_refuses_an_ilm_the_cook_would_refuse_picks_one_region_or_paints_past_them() {
    let dir = TempDir::new("scaffold_bind_cook");
    new_character(&request(dir.path()), &mut IdSource::seeded(1)).unwrap();
    let ilm = dir.path().join("test_character/shading/Cloth.ilm.ron");
    let scaffolded = fs::read(&ilm).unwrap();
    let refusal = |what: &str| {
        let tree = files(dir.path());
        let error = bind_ilm(&bind(dir.path(), "Cloth")).unwrap_err();
        assert_eq!(files(dir.path()), tree, "{what}: nothing written");
        fs::write(&ilm, &scaffolded).unwrap();
        error
    };

    // No image where the document names one: refused with the cook's own error as its source.
    paint(dir.path(), "Cloth", None, true);
    let error = refusal("no image");
    let BindError::Map { source, .. } = &error else { panic!("{error}") };
    assert!(
        error.to_string().starts_with("slot \"Cloth\"'s ILM ")
            && source.to_string().contains("Cloth_ids.png"),
        "{error}: {source}"
    );

    // A painted image of its own size, the constants' `size` left in.
    let ids = image::GrayImage::from_fn(64, 64, |x, _| image::Luma([if x < 32 { 0 } else { 36 }]));
    paint(dir.path(), "Cloth", Some(ids), false);
    let error = refusal("size").to_string();
    assert!(
        error
            .contains("Cloth_ids.png is 64x64, but the document's `size` says 4x4: take the `size` line out"),
        "{error}"
    );

    // An ID past the material's two regions (gray 73 is ID 2), which the shader would clamp to another region.
    let ids = image::GrayImage::from_fn(64, 64, |x, _| image::Luma([if x < 32 { 0 } else { 73 }]));
    paint(dir.path(), "Cloth", Some(ids), true);
    let error = refusal("past the regions").to_string();
    assert!(
        error.starts_with("slot \"Cloth\"'s ILM ")
            && error
                .contains("Cloth.ilm.ron paints material ID 2, past its material's 2 regions (IDs 0 to 1)"),
        "{error}"
    );

    // One ID everywhere, as a bake gives a material slot.
    paint(dir.path(), "Cloth", Some(image::GrayImage::from_pixel(64, 64, image::Luma([36]))), true);
    let error = refusal("one region").to_string();
    assert!(
        error.starts_with("slot \"Cloth\"'s ILM ")
            && error.contains(
                "Cloth.ilm.ron picks region 1 of its material's 2 everywhere: paint each region's ID"
            ),
        "{error}"
    );
}

/// "An authored character", step 4, with baked masks (M6 Z3): the face's document pointed at masks baked into
/// `shading/bake/`, and the scaffold's own masks deleted, as the step says, checks clean; left, they are named
/// by nothing, so the locked check stops on them. A second scaffold doesn't write them back.
#[test]
fn a_face_pointed_at_baked_masks_checks_once_the_scaffold_s_are_deleted() {
    let dir = TempDir::new("scaffold_baked_face");
    new_character(&request(dir.path()), &mut IdSource::seeded(1)).unwrap();
    assert!(check::check(dir.path()).unwrap().passes(), "as scaffolded");
    let shading = dir.path().join("test_character/shading");
    let masks = shading.join("bake/masks");
    fs::create_dir_all(&masks).unwrap();
    let scaffolded: Vec<PathBuf> = fs::read_dir(&shading)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.file_name().unwrap().to_str().unwrap().starts_with("Face_threshold_"))
        .collect();
    assert_eq!(scaffolded.len(), 13);
    for mask in &scaffolded {
        let angle =
            mask.file_name().unwrap().to_str().unwrap().trim_start_matches("Face_threshold_").to_owned();
        fs::copy(mask, masks.join(format!("h_{angle}"))).unwrap();
    }
    let document = shading.join("Face.facesdf.ron");
    let text = fs::read_to_string(&document).unwrap();
    fs::write(&document, text.replace("path: \"Face_threshold_", "path: \"bake/masks/h_")).unwrap();

    let error = check::check(dir.path()).unwrap_err();
    let mut chain = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(next) = source {
        chain = format!("{chain}: {next}");
        source = next.source();
    }
    assert!(chain.contains("Face_threshold_000.png"), "{chain}");
    for mask in &scaffolded {
        fs::remove_file(mask).unwrap();
    }
    let report = check::check(dir.path()).unwrap();
    assert!(report.passes(), "{report}");
    new_character(&request(dir.path()), &mut IdSource::seeded(2)).unwrap();
    assert!(!scaffolded[0].exists(), "a second scaffold writes no mask back");
    assert!(check::check(dir.path()).unwrap().passes());
}

/// A one-region slot, whose ILM the scaffold bound, painted with its one ID: it needs no bind, and binding it is
/// no refusal, since it has no second region to paint (M6 Z3).
#[test]
fn a_one_region_slot_painted_with_its_id_needs_no_bind() {
    let dir = TempDir::new("scaffold_bind_one_region");
    new_character(&request(dir.path()), &mut IdSource::seeded(1)).unwrap();
    paint(dir.path(), "Skin", Some(image::GrayImage::from_pixel(64, 64, image::Luma([0]))), true);
    let tree = files(dir.path());
    let bound = bind_ilm(&bind(dir.path(), "Skin")).unwrap();
    assert_eq!((bound.id, bound.written), (id_in(dir.path(), "shading/Skin.ilm.ron"), false));
    assert_eq!(files(dir.path()), tree, "nothing written");
}

#[test]
fn a_bind_refuses_a_slot_with_no_ilm_naming_the_slot() {
    let dir = TempDir::new("scaffold_bind_no_ilm");
    let mut asked = request(dir.path());
    asked.parts.insert("Hair".into(), Part::Eye);
    new_character(&asked, &mut IdSource::seeded(1)).unwrap();
    let tree = files(dir.path());
    let error = bind_ilm(&bind(dir.path(), "Hair")).unwrap_err().to_string();
    assert!(
        error.starts_with("slot \"Hair\" has no ILM to bind: `new-character` wrote none at ")
            && error.contains("Hair.ilm.ron (it writes none for an eye"),
        "{error}"
    );
    let error = bind_ilm(&bind(dir.path(), "Belt")).unwrap_err().to_string();
    assert!(
        error.starts_with("--bind names slot \"Belt\", but ")
            && error.ends_with("binds Cloth, Face, Hair, Skin"),
        "{error}"
    );
    assert_eq!(files(dir.path()), tree, "nothing written");
}

#[test]
fn a_bind_refuses_a_folder_new_character_did_not_write() {
    // The model alone, with no sidecar.
    let dir = TempDir::new("scaffold_bind_foreign");
    fs::copy(test_character(), dir.path().join("test_character.glb")).unwrap();
    let error = bind_ilm(&bind(dir.path(), "Cloth")).unwrap_err().to_string();
    assert!(
        error.starts_with("can't bind slot \"Cloth\": ")
            && error.contains("isn't a character `new-character` scaffolded: ")
            && error.ends_with("test_character.glb.meta isn't there"),
        "{error}"
    );
    assert_eq!(files(dir.path()).len(), 1, "nothing written");

    // A scaffold whose slot's material isn't where it wrote it.
    let scaffolded = TempDir::new("scaffold_bind_moved");
    new_character(&request(scaffolded.path()), &mut IdSource::seeded(1)).unwrap();
    paint_ids(scaffolded.path(), "Cloth");
    let materials = scaffolded.path().join("test_character/materials");
    fs::rename(&materials, scaffolded.path().join("elsewhere")).unwrap();
    let tree = files(scaffolded.path());
    let error = bind_ilm(&bind(scaffolded.path(), "Cloth")).unwrap_err().to_string();
    assert!(
        error.starts_with("can't bind slot \"Cloth\": ")
            && error.contains("its sidecar binds slot \"Cloth\" to ")
            && error.contains(", which no document under "),
        "{error}"
    );
    assert_eq!(files(scaffolded.path()), tree, "nothing written");
}
