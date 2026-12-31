use std::fs;
use std::num::NonZeroU32;

use sapphire_assets::effect_sheet::SheetTiming;
use sapphire_assets::material::AnimeCharacterMaterial;
use serde_json::json;

use super::*;
use crate::character_maps::{MapKind, MapSettings, RampBakeSettings};
use crate::cook::{CookOptions, CookReport, CookStatus, cook_dir};
use crate::effect_sheet::EffectSheetSettings;
use crate::effects::EffectsSettings;
use crate::gltf_writer::{Geometry, GltfWriter, InfluenceSet};
use crate::import::vrm::{VrmSettings, VrmVersion, samples};
use crate::meta::{self, AssetMeta, MeshSettings};
use crate::test_util::{TempDir, png_header};
use crate::texture::{ColorSettings, MaxSize, TextureClass};

/// A source tree being written.
struct Tree(TempDir);

impl Tree {
    fn new(name: &str) -> Self {
        Self(TempDir::new(&format!("check_{name}")))
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    /// Writes `path` (under the root) with a sidecar holding `importer` and `budget`; returns its ID.
    fn source(&self, path: &str, bytes: &[u8], importer: ImportSettings, budget: Option<Budget>) -> AssetId {
        let id = meta::new_id().unwrap();
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        let sidecar = AssetMeta { budget, ..AssetMeta::new(id, importer) };
        fs::write(meta::sidecar_path(&path), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
        id
    }

    /// A PNG texture of one colour, `size` a side.
    fn texture(&self, path: &str, size: u32, max_size: MaxSize, budget: Option<Budget>) -> AssetId {
        let png = samples::png(size, |_, _| [200, 120, 80, 255]);
        let settings = TextureSettings { class: TextureClass::Color(ColorSettings::default()), max_size };
        self.source(path, &png, ImportSettings::Texture(settings), budget)
    }

    /// An anime character material whose base colour is `map`.
    fn material(&self, path: &str, map: AssetId) -> AssetId {
        let document = AnyMaterialDocument::AnimeCharacter(AnimeCharacterMaterial {
            base_color_map: Some(map),
            ..AnimeCharacterMaterial::default()
        });
        let importer = ImportSettings::for_source(Path::new(path)).unwrap();
        self.source(path, document.to_ron().unwrap().as_bytes(), importer, None)
    }

    /// Gives the sidecar of `path` the budget `budget`, keeping everything else.
    fn set_budget(&self, path: &str, budget: Option<Budget>) {
        let sidecar = meta::sidecar_path(&self.root().join(path));
        let meta = AssetMeta { budget, ..meta::read(&sidecar).unwrap() };
        fs::write(sidecar, sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
    }

    fn check(&self) -> Report {
        check(self.root()).unwrap()
    }
}

#[test]
fn only_a_missing_source_makes_its_sidecar_an_orphan_warning() {
    use crate::content_check::{Options, content_check};

    let tree = Tree::new("orphan");
    tree.texture("maps/a.png", 4, MaxSize::NONE, None);
    // Another importer owns this source and its sidecar.
    fs::write(tree.root().join("other.unknown"), b"source").unwrap();
    fs::write(tree.root().join("other.unknown.meta"), b"metadata").unwrap();
    assert!(tree.check().findings.is_empty());

    fs::remove_file(tree.root().join("maps/a.png")).unwrap();
    let report = tree.check();
    assert!(report.passes());
    assert_eq!(found(&report), [("maps/a.png.meta", Rule::OrphanedSidecar, None, false)]);
    assert!(report.to_string().contains("warning[orphaned-sidecar] maps/a.png.meta"));

    let out = TempDir::new("orphan_cook");
    let options =
        Options { source: tree.root(), out: out.path(), cook: Cook::Desktop, cache: None, locked: true };
    let checked = content_check(&options, &[]).unwrap();
    assert!(checked.passes(), "{checked:?}");
    assert_eq!(checked.notes.len(), 1);
    assert_eq!(checked.notes[0].document, tree.root().join("maps/a.png.meta"));
}

fn role(role: Role) -> Option<Budget> {
    Some(Budget { role: Some(role), waive: Vec::new() })
}

fn waiving(rule: Rule, why: &str) -> Option<Budget> {
    Some(Budget { role: None, waive: vec![Waiver { rule, cook: None, why: why.to_owned() }] })
}

/// Each finding as (source, rule, cook, waived).
fn found(report: &Report) -> Vec<(&str, Rule, Option<Cook>, bool)> {
    report
        .findings
        .iter()
        .map(|finding| (finding.source.as_str(), finding.rule, finding.cook, finding.waived.is_some()))
        .collect()
}

/// A skinned glTF: a grid of `side` × `side` quads in the XY plane, split across `slots` materials
/// (`slot0`, `slot1`, …) by rows, every vertex on the first of a chain of `joints` joints. The chain hangs
/// under a `root` node, which the cooked skin keeps as a joint: it measures `joints + 1`.
fn figure(side: u32, slots: usize, joints: usize) -> Vec<u8> {
    let mut writer = GltfWriter::default();
    let materials: Vec<usize> =
        (0..slots).map(|slot| writer.add_material(json!({ "name": format!("slot{slot}") }))).collect();
    let rows_per_slot = side.div_ceil(slots as u32);
    let parts: Vec<Geometry> = (0..slots as u32)
        .map(|slot| {
            let rows = (slot * rows_per_slot)..((slot + 1) * rows_per_slot).min(side);
            let mut geometry = Geometry::default();
            let mut set = InfluenceSet::default();
            for y in rows.start..=rows.end {
                for x in 0..=side {
                    let at = [x as f32 / side as f32, y as f32 / side as f32];
                    geometry.positions.push([at[0], at[1], 0.0]);
                    geometry.normals.push([0.0, 0.0, 1.0]);
                    geometry.uvs.push(at);
                    set.joints.push([0; 4]);
                    set.weights.push([1.0, 0.0, 0.0, 0.0]);
                }
            }
            let width = side + 1;
            for row in 0..rows.len() as u32 {
                for x in 0..side {
                    let corner = row * width + x;
                    let quad =
                        [corner, corner + 1, corner + width, corner + 1, corner + width + 1, corner + width];
                    geometry.indices.extend(quad);
                }
            }
            geometry.influences.push(set);
            geometry
        })
        .collect();
    let primitives: Vec<(&Geometry, Option<usize>)> =
        parts.iter().zip(&materials).map(|(geometry, &material)| (geometry, Some(material))).collect();
    let mesh = writer.add_mesh("figure", &primitives);
    // The chain from its tip: each joint the parent of the one added before it.
    let mut chain: Vec<usize> = Vec::with_capacity(joints);
    for joint in (0..joints).rev() {
        let mut node = json!({ "name": format!("joint{joint}"), "translation": [0.0, 0.01, 0.0] });
        if let Some(&child) = chain.last() {
            node["children"] = json!([child]);
        }
        chain.push(writer.add_node(node));
    }
    chain.reverse();
    let skin = writer.add_skin(&chain, None);
    let body = writer.add_node(json!({ "name": "body", "mesh": mesh, "skin": skin }));
    let root = writer.add_node(json!({ "name": "root", "children": [chain[0], body] }));
    writer.add_root(root);
    writer.to_glb()
}

#[test]
fn malformed_materials_do_not_hide_independent_budget_findings() {
    use crate::content_check::{Options, content_check};

    let tree = Tree::new("bad_material");
    tree.source(
        "a.glb",
        &figure(4, 1, 70),
        ImportSettings::Gltf(MeshSettings::default()),
        role(Role::Ambient),
    );
    let texture = tree.texture("map.png", 4, MaxSize::NONE, None);
    let source = "panel.material.ron";
    tree.material(source, texture);
    let path = tree.root().join(source);
    let good = fs::read(&path).unwrap();
    fs::write(&path, "(").unwrap();
    let report = tree.check();
    assert_eq!(report.of(source, Rule::MaterialDocument).count(), 1);
    assert_eq!(report.of("a.glb", Rule::Joints).count(), 2);
    let out = TempDir::new("material_check_out");
    let options =
        Options { source: tree.root(), out: out.path(), cook: Cook::Desktop, cache: None, locked: true };
    let checked = content_check(&options, &[]).unwrap();
    assert!(checked.problems.iter().any(|problem| problem.document.ends_with(source)));
    assert!(
        checked
            .problems
            .iter()
            .any(|problem| problem.document.ends_with("a.glb") && problem.message.contains("joints"))
    );
    fs::write(&path, good).unwrap();
    let repaired = tree.check();
    assert_eq!(repaired.of(source, Rule::MaterialDocument).count(), 0);
    assert_eq!(repaired.of("a.glb", Rule::Joints).count(), 2);
}

#[test]
fn scratch_mesh_facts_replace_only_the_matching_target_import() {
    let tree = Tree::new("reuse_cooked_role");
    let id = tree.source(
        "a.glb",
        &figure(4, 1, 70),
        ImportSettings::Gltf(MeshSettings::default()),
        role(Role::Ambient),
    );
    let expected = tree.check();
    assert_eq!(expected.of("a.glb", Rule::Joints).count(), 2);
    let out = TempDir::new("role_check_out");
    for cook in Cook::ALL {
        let options = CookOptions { cook, cache: None, locked: true, editor: false };
        let cooked = cook_dir(tree.root(), &out.path().join(cook.name()), &options).unwrap();
        let (report, work) = after_cook(tree.root(), cook, &cooked).unwrap();
        assert_eq!(report, expected);
        assert_eq!(work.meshes.anew, 1);
        let mesh = cooked.assets.iter().find(|asset| asset.id == id).unwrap();
        fs::write(&mesh.output, b"changed").unwrap();
        let (report, work) = after_cook(tree.root(), cook, &cooked).unwrap();
        assert_eq!(report, expected);
        assert_eq!(work.meshes.anew, 2);
    }
}

#[test]
fn a_figure_over_its_role_s_row_fails_each_row_by_name_on_each_cook() {
    let tree = Tree::new("rows");
    // 2 × 46² = 4,232 triangles, over the ambient row's 4,000 on desktop; 71 joints (the chain's 70 and
    // its root), over its 64; 3 slots, over its 2 and 1; and a 2048 map, over its 1024 and 512.
    let map = tree.texture("figure/figure_palette.png", 2048, MaxSize::NONE, None);
    let material = tree.material("figure/figure.material.ron", map);
    let mut settings = MeshSettings::default();
    settings.materials.insert("slot0".to_owned(), material);
    tree.source("figure/figure.glb", &figure(46, 3, 70), ImportSettings::Gltf(settings), role(Role::Ambient));

    let report = tree.check();
    let mesh = "figure/figure.glb";
    let (desktop, mobile) = (Some(Cook::Desktop), Some(Cook::Mobile));
    let errors: Vec<_> =
        report.failures().map(|finding| (finding.source.as_str(), finding.rule, finding.cook)).collect();
    assert_eq!(
        errors,
        [
            (mesh, Rule::Triangles, desktop),
            (mesh, Rule::Joints, desktop),
            (mesh, Rule::Joints, mobile),
            (mesh, Rule::Slots, desktop),
            (mesh, Rule::Slots, mobile),
            (mesh, Rule::MapSize, desktop),
            (mesh, Rule::MapSize, mobile),
            ("figure/figure_palette.png", Rule::UncappedMap, mobile),
        ],
        "{report}"
    );
    // Each says what to do, by the sidecar field that does it, and that a waiver may stand instead (M6 Z3).
    for (rule, field) in [
        (Rule::Triangles, "`waive: [(rule: Triangles, …)]`"),
        (Rule::Joints, "`joints: (desktop: "),
        (Rule::Slots, "`merge`"),
        (Rule::MapSize, "`max_size: (desktop: "),
    ] {
        for finding in report.of(mesh, rule) {
            let message = &finding.message;
            assert!(message.contains(field) && message.contains("or waive it"), "{rule}: {message}");
        }
    }
    let joints = report.of(mesh, Rule::Joints).find(|finding| finding.cook == mobile).unwrap();
    assert!(joints.message.contains("`joints: (desktop: …, mobile: Some(64))`"), "{}", joints.message);
    let map = report.of(mesh, Rule::MapSize).find(|finding| finding.cook == mobile).unwrap();
    assert!(
        map.message.contains("figure/figure_palette.png's sidecar")
            && map.message.contains("mobile: Some(512)"),
        "{}",
        map.message
    );
    // The two slots no document is bound to draw what the importer made.
    assert_eq!(report.of(mesh, Rule::UnboundSlot).count(), 2, "{report}");
    assert!(!report.passes());

    let [desktop, mobile] = [&report.meshes[0].cooks[0], &report.meshes[0].cooks[1]];
    assert_eq!((desktop.triangles, desktop.joints, desktop.slots, desktop.map), (4_232, 71, 3, 2048));
    assert!(mobile.triangles < desktop.triangles, "the mobile cook skips LOD0: {mobile:?}");
    assert_eq!((mobile.joints, mobile.slots, mobile.map), (71, 3, 2048));
    assert_eq!(report.character_maps, 1);
}

/// What a phone can't load (M6 Z3): an 8192 texture with no `max_size` passes, since every cook caps it at
/// what its devices load; one whose `max_size` asks a cook for more than that is named, by the field and the
/// limit; and a ramp wider than a phone's 4096, which has no mips to drop to it, is named on mobile.
#[test]
fn a_map_past_what_a_cook_s_devices_load_is_named_by_device_size() {
    let tree = Tree::new("device_size");
    let color = TextureSettings::from(TextureClass::Color(ColorSettings::default()));
    tree.source("sky/sky.png", &png_header(8192, 8192), ImportSettings::Texture(color), None);
    let asked =
        TextureSettings { max_size: MaxSize { desktop: None, mobile: NonZeroU32::new(8192) }, ..color };
    tree.source("sky/asked.png", &png_header(8192, 4096), ImportSettings::Texture(asked), None);
    let ramp = "(type: \"sapphire::pipeline::RampMap\", version: 1, data: (materials: [(day: (stops: [(at: 0.0, \
                color: \"#808080\"), (at: 1.0, color: \"#ffffff\")]))]))";
    let wide = MapSettings::Ramp(RampBakeSettings { width: 4100, ..RampBakeSettings::default() });
    tree.source(
        "skin/skin.ramp.ron",
        ramp.as_bytes(),
        ImportSettings::CharacterMap(wide, MaxSize::NONE),
        None,
    );
    // A map document's cap has no field name: the remedy gives it in its place (M6 Z3).
    let ilm = r#"(type: "sapphire::pipeline::IlmMap", version: 1, data: (size: Some((4, 4))))"#;
    let capped = MaxSize { desktop: None, mobile: NonZeroU32::new(8192) };
    tree.source(
        "skin/skin.ilm.ron",
        ilm.as_bytes(),
        ImportSettings::CharacterMap(MapKind::Ilm.default_settings(), capped),
        None,
    );

    let report = tree.check();
    let mobile = Some(Cook::Mobile);
    assert_eq!(
        found(&report),
        [
            ("skin/skin.ilm.ron", Rule::DeviceSize, mobile, false),
            ("skin/skin.ramp.ron", Rule::DeviceSize, mobile, false),
            ("sky/asked.png", Rule::DeviceSize, mobile, false)
        ],
        "{report}"
    );
    let message = |source| report.of(source, Rule::DeviceSize).next().unwrap().message.clone();
    let asked = message("sky/asked.png");
    assert!(asked.contains("asks the mobile cook for 8192 a side, over 4096"), "{asked}");
    assert!(asked.contains("(`max_size: (desktop: …, mobile: Some(4096))`)"), "{asked}");
    let document = message("skin/skin.ilm.ron");
    assert!(
        document
            .contains("the cap after its map settings, `CharacterMap(…, (desktop: …, mobile: Some(4096)))`")
            && !document.contains("max_size"),
        "{document}"
    );
    let wide = message("skin/skin.ramp.ron");
    assert!(wide.starts_with("4100 × ") && wide.contains("is over 4096 a side"), "{wide}");
}

#[test]
fn a_figure_within_its_row_passes_and_its_map_cap_counts() {
    let tree = Tree::new("within");
    // At the hero's row, a 2048 map capped to 1024 on mobile fits both cooks.
    let map = tree.texture(
        "hero/palette.png",
        2048,
        MaxSize { desktop: None, mobile: NonZeroU32::new(1024) },
        None,
    );
    let material = tree.material("hero/hero.material.ron", map);
    let mut settings = MeshSettings::default();
    settings.materials.insert("slot0".to_owned(), material);
    tree.source("hero/hero.glb", &figure(8, 1, 3), ImportSettings::Gltf(settings), role(Role::Hero));
    let report = tree.check();
    assert!(report.passes() && report.findings.is_empty(), "{report}");
    let maps: Vec<u32> = report.meshes[0].cooks.iter().map(|measured| measured.map).collect();
    assert_eq!(maps, [2048, 1024]);
}

#[test]
fn a_vrm_s_unrecognized_vroid_names_and_shared_chain_names_warn() {
    let tree = Tree::new("vroid");
    let mut vrm = samples::vrm1();
    // Named as VRoid Studio names its parts, but an eye part the importer doesn't know, and skin whose group
    // isn't written as VRoid writes it.
    vrm.document["materials"][samples::material::HAIR]["name"] = json!("EyeExtra_00_EYE");
    vrm.document["materials"][samples::material::SKIN]["name"] = json!("Body_00_skin");
    // A second chain, under the first's name.
    let springs = &mut vrm.document["extensions"]["VRMC_springBone"]["springs"];
    let mut second = springs[0].clone();
    second["joints"] = json!([{ "node": samples::node::HAIR_SIDE }]);
    springs.as_array_mut().unwrap().push(second);
    let importer =
        ImportSettings::Vrm(VrmSettings { version: Some(VrmVersion::V1), ..VrmSettings::default() });
    tree.source("character/a.vrm", &vrm.to_glb(), importer, None);

    let report = tree.check();
    let source = "character/a.vrm";
    assert_eq!(
        found(&report),
        [
            (source, Rule::VroidEyeLayer, None, false),
            (source, Rule::VroidRegionLight, None, false),
            (source, Rule::DuplicateSpringName, None, false),
        ],
        "{report}"
    );
    // Warnings, all: no role, so no row and no unbound slots.
    assert!(report.passes() && report.meshes.is_empty(), "{report}");
    assert!(report.findings.iter().all(|finding| finding.severity == Severity::Warning));
}

#[test]
fn paths_copies_misplaced_roles_and_waivers_are_found_by_name() {
    let tree = Tree::new("hygiene");
    tree.texture("maps/a.png", 4, MaxSize::NONE, None);
    // The same bytes again: once waived, once not.
    tree.texture("maps/b.png", 4, MaxSize::NONE, waiving(Rule::DuplicateTexture, "the ward's own copy"));
    tree.texture("maps/c.png", 4, MaxSize::NONE, None);
    tree.texture("maps/\u{82b1}.png", 8, MaxSize::NONE, None);
    tree.texture("maps/hero.png", 16, MaxSize::NONE, role(Role::Hero));
    // A waiver nothing needs, and one without its reason.
    tree.texture("maps/stale.png", 32, MaxSize::NONE, waiving(Rule::MapSize, "too big"));
    tree.texture("maps/unexplained.png", 32, MaxSize::NONE, waiving(Rule::DuplicateTexture, " "));

    let report = tree.check();
    assert_eq!(
        found(&report),
        [
            ("maps/b.png", Rule::DuplicateTexture, None, true),
            ("maps/c.png", Rule::DuplicateTexture, None, false),
            ("maps/hero.png", Rule::MisplacedRole, None, false),
            ("maps/stale.png", Rule::StaleWaiver, None, false),
            ("maps/unexplained.png", Rule::DuplicateTexture, None, true),
            ("maps/unexplained.png", Rule::UnexplainedWaiver, None, false),
            ("maps/\u{82b1}.png", Rule::NonAsciiPath, None, false),
        ],
        "{report}"
    );
    for copy in ["maps/b.png", "maps/c.png"] {
        assert!(report.of(copy, Rule::DuplicateTexture).next().unwrap().message.contains("maps/a.png"));
    }
    let failing: Vec<Rule> = report.failures().map(|finding| finding.rule).collect();
    assert_eq!(
        failing,
        [Rule::MisplacedRole, Rule::StaleWaiver, Rule::UnexplainedWaiver, Rule::NonAsciiPath]
    );
    let misplaced = report.of("maps/hero.png", Rule::MisplacedRole).next().unwrap();
    assert!(misplaced.message.contains("remove `budget.role` from its sidecar"), "{}", misplaced.message);
}

#[test]
fn a_waived_row_passes_and_a_cook_lists_the_waiver() {
    let tree = Tree::new("waived");
    let budget = Budget {
        role: Some(Role::Ambient),
        waive: vec![Waiver { rule: Rule::Joints, cook: None, why: "a test of seventy".to_owned() }],
    };
    tree.source("a/a.glb", &figure(4, 1, 70), ImportSettings::Gltf(MeshSettings::default()), Some(budget));
    let report = tree.check();
    let waived: Vec<_> =
        report.findings.iter().filter(|finding| finding.waived.is_some()).map(|f| (f.rule, f.cook)).collect();
    assert_eq!(waived, [(Rule::Joints, Some(Cook::Desktop)), (Rule::Joints, Some(Cook::Mobile))], "{report}");
    assert!(report.passes(), "{report}");
    assert!(report.to_string().contains(
        "waived[joints] a/a.glb (mobile): 71 joints, over the ambient row's 64: reduce the skin's joints (a VRM's \
         sidecar cuts them with `joints: (desktop: …, mobile: Some(64))`), or waive it\n  waived: a test of seventy"
    ));

    let out = TempDir::new("check_waived_out");
    let options = CookOptions { cook: Cook::Desktop, cache: None, locked: true, editor: false };
    let cooked = cook_dir(tree.root(), out.path(), &options).unwrap();
    assert_eq!(
        cooked.waivers,
        [Waived {
            source: tree.root().join("a/a.glb"),
            rule: Rule::Joints,
            why: "a test of seventy".to_owned()
        }]
    );
}

#[test]
fn the_first_waiver_keeps_its_reason_and_a_later_one_can_cover_another_cook() {
    let tree = Tree::new("waiver_overlap");
    let desktop = Some(Cook::Desktop);
    let reason = |cook, why: &str| Waiver { rule: Rule::Joints, cook, why: why.to_owned() };
    let budget = Budget {
        role: Some(Role::Ambient),
        waive: vec![reason(desktop, "first"), reason(desktop, "duplicate"), reason(None, "remaining")],
    };
    tree.source("a.glb", &figure(4, 1, 70), ImportSettings::Gltf(MeshSettings::default()), Some(budget));
    let report = tree.check();
    let reasons: Vec<_> = report.of("a.glb", Rule::Joints).map(|f| (f.cook, f.waived.as_deref())).collect();
    assert_eq!(reasons, [(desktop, Some("first")), (Some(Cook::Mobile), Some("remaining"))]);
    let stale: Vec<_> = report.of("a.glb", Rule::StaleWaiver).collect();
    assert_eq!(stale.len(), 1);
    assert!(stale[0].message.contains("already covers"));
}

/// A waiver that names a cook waives that cook's findings alone: the phones' waiver of a figure's joints leaves
/// its desktop joints failing, and only the mobile cook lists it. One that finds nothing on its cook is stale,
/// and so is one that names a cook for a rule that depends on none.
#[test]
fn a_mobile_waiver_leaves_the_desktop_finding_standing() {
    let tree = Tree::new("waived_by_cook");
    let on = |rule, cook| Waiver { rule, cook: Some(cook), why: "the phones' cut".to_owned() };
    let budget = Budget {
        role: Some(Role::Ambient),
        waive: vec![on(Rule::Joints, Cook::Mobile), on(Rule::Triangles, Cook::Desktop)],
    };
    tree.source("a/a.glb", &figure(4, 1, 70), ImportSettings::Gltf(MeshSettings::default()), Some(budget));
    tree.texture("maps/a.png", 4, MaxSize::NONE, None);
    let copy = Some(Budget { role: None, waive: vec![on(Rule::DuplicateTexture, Cook::Mobile)] });
    tree.texture("maps/b.png", 4, MaxSize::NONE, copy);

    let report = tree.check();
    let (desktop, mobile) = (Some(Cook::Desktop), Some(Cook::Mobile));
    let joints: Vec<_> = report.of("a/a.glb", Rule::Joints).map(|f| (f.cook, f.waived.is_some())).collect();
    assert_eq!(joints, [(desktop, false), (mobile, true)], "{report}");
    let failing: Vec<_> =
        report.failures().map(|finding| (finding.source.as_str(), finding.rule, finding.cook)).collect();
    assert_eq!(
        failing,
        [
            ("a/a.glb", Rule::Joints, desktop),
            ("a/a.glb", Rule::StaleWaiver, desktop),
            ("maps/b.png", Rule::StaleWaiver, mobile),
        ],
        "{report}"
    );
    let stale = |source| report.of(source, Rule::StaleWaiver).next().unwrap().message.clone();
    assert_eq!(
        stale("a/a.glb"),
        "waives `triangles` on the desktop cook, which finds nothing there: remove the waiver"
    );
    assert!(stale("maps/b.png").contains("finds this on no cook in particular"), "{report}");
    assert_eq!(report.of("maps/b.png", Rule::DuplicateTexture).next().unwrap().waived, None);

    let listed = |cook| {
        let out = TempDir::new(&format!("check_waived_by_cook_{cook}"));
        let options = CookOptions { cook, cache: None, locked: true, editor: false };
        let report = cook_dir(tree.root(), out.path(), &options).unwrap();
        report.waivers.iter().map(|waived| (waived.rule, waived.source.clone())).collect::<Vec<_>>()
    };
    let (glb, png) = (tree.root().join("a/a.glb"), tree.root().join("maps/b.png"));
    assert_eq!(listed(Cook::Desktop), [(Rule::Triangles, glb.clone())]);
    assert_eq!(listed(Cook::Mobile), [(Rule::Joints, glb), (Rule::DuplicateTexture, png)]);

    // Written only when set, as `cook: Some(Mobile)`, and read back.
    let meta = AssetMeta {
        budget: Some(Budget { role: None, waive: vec![on(Rule::Joints, Cook::Mobile)] }),
        ..AssetMeta::new(meta::new_id().unwrap(), ImportSettings::Gltf(MeshSettings::default()))
    };
    let text = sapphire_serialize::to_ron(&meta).unwrap();
    assert!(text.contains("cook: Some(Mobile)"), "{text}");
    assert_eq!(sapphire_serialize::from_ron::<AssetMeta>(&text).unwrap(), meta);
}

/// A sidecar's `budget` is the check's alone: it's written only when set, reads back as it was written, and
/// changes no cook key and no cooked byte, so committed sidecars key as they did before it existed.
#[test]
fn a_budget_changes_no_key_and_no_cooked_byte() {
    let id = meta::new_id().unwrap();
    let plain = AssetMeta::new(id, ImportSettings::Gltf(MeshSettings::default()));
    assert!(!sapphire_serialize::to_ron(&plain).unwrap().contains("budget"));
    let budget = Budget {
        role: Some(Role::Enemy),
        waive: vec![Waiver { rule: Rule::Slots, cook: None, why: "a reason".to_owned() }],
    };
    let with = AssetMeta { budget: Some(budget), ..plain.clone() };
    let text = sapphire_serialize::to_ron(&with).unwrap();
    assert!(text.contains("budget: Some((\n            role: Some(Enemy),"), "{text}");
    assert_eq!(sapphire_serialize::from_ron::<AssetMeta>(&text).unwrap(), with);

    // A tree cooked, then given budgets on a mesh, a material and a map: the second cook, on the same
    // cache, keys every asset as the first did and cooks nothing.
    let tree = Tree::new("keys");
    let map = tree.texture("a/palette.png", 64, MaxSize::NONE, None);
    let material = tree.material("a/a.material.ron", map);
    let mut settings = MeshSettings::default();
    settings.materials.insert("slot0".to_owned(), material);
    tree.source("a/a.glb", &figure(4, 1, 3), ImportSettings::Gltf(settings), None);
    let (out, cache) = (TempDir::new("check_keys_out"), TempDir::new("check_keys_cache"));
    let cook = || {
        let options =
            CookOptions { cook: Cook::Desktop, cache: Some(cache.path()), locked: true, editor: false };
        cook_dir(tree.root(), out.path(), &options).unwrap()
    };
    let keys = |report: &CookReport| -> Vec<_> {
        report.assets.iter().map(|asset| (asset.output.clone(), asset.key, asset.output_hash)).collect()
    };
    let first = cook();
    let reason = |rule| {
        Some(Budget { role: None, waive: vec![Waiver { rule, cook: None, why: "a reason".to_owned() }] })
    };
    tree.set_budget("a/a.glb", Some(Budget { role: Some(Role::Hero), waive: Vec::new() }));
    tree.set_budget("a/a.material.ron", reason(Rule::StaleWaiver));
    tree.set_budget("a/palette.png", reason(Rule::DuplicateTexture));
    let second = cook();
    assert_eq!(keys(&second), keys(&first));
    assert!(second.assets.iter().all(|asset| asset.status == CookStatus::UpToDate), "{:?}", second.assets);
    assert_eq!(second.waivers.len(), 2);
}

/// A sheet's document and painting, `columns` × `rows` cells of `frames`, its painting `side` a side.
fn sheet(tree: &Tree, name: &str, (columns, rows, frames): (u32, u32, u32), side: u32) -> AssetId {
    let image = format!("{name}.sheet.png");
    fs::create_dir_all(tree.root().join("fx")).unwrap();
    fs::write(tree.root().join("fx").join(&image), samples::png(side, |_, _| [9, 9, 9, 255])).unwrap();
    let document = EffectSheetDocument { image, columns, rows, frames, timing: SheetTiming::Life };
    let ron = sapphire_serialize::to_ron(&document).unwrap();
    let importer = ImportSettings::EffectSheet(EffectSheetSettings::default());
    tree.source(&format!("fx/{name}.sheet.ron"), ron.as_bytes(), importer, None)
}

/// An effects library whose emitters each name one of `sheets`.
fn library(tree: &Tree, path: &str, sheets: &[AssetId]) {
    let emitters: Vec<String> = (sheets.iter().enumerate())
        .map(|(i, sheet)| {
            format!(
                "(name: \"e{i}\", spawn: Burst(count: 1), lifetime: (1.0, 1.0), size: [(0.0, 0.1)], \
                 color: [(0.0, (1.0, 1.0, 1.0))], sheet: Some(\"{sheet}\"))"
            )
        })
        .collect();
    let ron = format!(
        "(type: \"sapphire::vfx::EffectLibrary\", version: 5, data: (effects: [(name: \"fx\", emitters: [{}])]))",
        emitters.join(", ")
    );
    tree.source(path, ron.as_bytes(), ImportSettings::Effects(EffectsSettings::default()), None);
}

/// A sheet's wrong field and wrong painting are each named, an emitter naming what's no sheet is found on its
/// library, and a library whose sheets pass the desktops' atlas but not the phones' is over on the mobile
/// cook alone; one of more layers than a device's texture array holds (M6 N4b) is over on both, though its bytes
/// fit the desktops'.
#[test]
fn sheets_are_checked_by_field_and_libraries_by_their_atlas() {
    let tree = Tree::new("sheets");
    let good = sheet(&tree, "good", (2, 2, 4), 512);
    let bad = sheet(&tree, "bad", (2, 2, 9), 512);
    sheet(&tree, "small", (2, 2, 4), 256);
    let many = sheet(&tree, "many", (8, 8, 64), 2048);
    let more = sheet(&tree, "more", (8, 8, 64), 2048);
    let map = tree.texture("maps/a.png", 4, MaxSize::NONE, None);
    library(&tree, "fx/fine.effects.ron", &[good, bad]);
    library(&tree, "fx/stray.effects.ron", &[good, map]);
    library(&tree, "fx/full.effects.ron", &[many, more, good]);
    let deeper: Vec<AssetId> = (0..3).map(|n| sheet(&tree, &format!("deep{n}"), (8, 8, 64), 2048)).collect();
    library(&tree, "fx/deep.effects.ron", &[many, more, deeper[0], deeper[1], deeper[2]]);
    let importer = ImportSettings::Effects(EffectsSettings::default());
    tree.source(
        "fx/broken.effects.ron",
        b"(type: \"sapphire::vfx::EffectLibrary\", version: 5, data: (",
        importer,
        None,
    );

    let report = tree.check();
    assert_eq!(
        found(&report),
        [
            ("fx/bad.sheet.ron", Rule::Sheet, None, false),
            ("fx/broken.effects.ron", Rule::Sheet, None, false),
            ("fx/deep.effects.ron", Rule::AtlasBudget, Some(Cook::Desktop), false),
            ("fx/deep.effects.ron", Rule::AtlasBudget, Some(Cook::Mobile), false),
            ("fx/full.effects.ron", Rule::AtlasBudget, Some(Cook::Mobile), false),
            ("fx/small.sheet.ron", Rule::Sheet, None, false),
            ("fx/stray.effects.ron", Rule::Sheet, None, false),
        ],
        "{report}"
    );
    let message = |source: &str, rule: Rule| report.of(source, rule).next().unwrap().message.clone();
    assert!(message("fx/bad.sheet.ron", Rule::Sheet).starts_with("`frames`"), "{report}");
    assert!(message("fx/small.sheet.ron", Rule::Sheet).contains("256 × 256"), "{report}");
    assert!(
        message("fx/stray.effects.ron", Rule::Sheet).contains(&format!("`fx/e1` names {map}")),
        "{report}"
    );
    assert!(message("fx/full.effects.ron", Rule::AtlasBudget).contains("132 frames"), "{report}");
    assert!(message("fx/broken.effects.ron", Rule::Sheet).contains("doesn't read"), "{report}");
    let deep = message("fx/deep.effects.ron", Rule::AtlasBudget);
    assert!(deep.contains("320 frames are more layers"), "{report}");
}

/// A static glTF plant: a unit square of two triangles, with no skin.
fn plant() -> Vec<u8> {
    let mut writer = GltfWriter::default();
    let square = Geometry {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Geometry::default()
    };
    let mesh = writer.add_mesh("Plant", &[(&square, None)]);
    let node = writer.add_node(json!({ "mesh": mesh }));
    writer.add_root(node);
    writer.to_glb()
}

fn plant_importer(tree: &Tree) -> ImportSettings {
    let path = "plants/leaf.material.ron";
    let material = sapphire_assets::material::FoliageMaterial::default();
    let id = tree.source(
        path,
        sapphire_serialize::to_ron(&material).unwrap().as_bytes(),
        ImportSettings::Material(Default::default()),
        None,
    );
    let mut settings = MeshSettings { foliage: Some(Default::default()), ..Default::default() };
    settings.materials.insert("#default".into(), id);
    ImportSettings::Gltf(settings)
}

/// A foliage document (M6 G1a) that doesn't read, or names what isn't a static mesh (a texture, a skinned
/// mesh), or a stroke tile that isn't one of the tree's, doesn't read, isn't its entry's cell's or is named by
/// another document too (M6 G7), is refused by its field as the cook refuses it, and one that's right passes.
#[test]
fn a_malformed_foliage_document_is_refused_by_its_field() {
    let tree = Tree::new("foliage");
    let gltf = plant_importer(&tree);
    let meshes: Vec<AssetId> =
        (0..3).map(|n| tree.source(&format!("plants/{n}.glb"), &plant(), gltf.clone(), None)).collect();
    let bare = tree.source("plants/bare.glb", &plant(), ImportSettings::Gltf(MeshSettings::default()), None);
    let skinned = tree.source("plants/rigged.glb", &figure(2, 1, 1), gltf, None);
    let map = tree.texture("maps/leaf.png", 4, MaxSize::NONE, None);
    let grove = include_str!("../../../../crates/sapphire_zone/testdata/grove.foliage.ron");
    let ids = [
        "2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21",
        "8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10",
        "4d2c6b8a-1e3f-4a5b-9c7d-0e1f2a3b4c5d",
    ];
    let grove = ids
        .into_iter()
        .zip(&meshes)
        .fold(grove.to_owned(), |text, (from, to)| text.replace(from, &to.to_string()));
    let importer = || ImportSettings::Foliage(foliage::FoliageDocumentSettings::default());
    tree.source("wood/grove.foliage.ron", grove.as_bytes(), importer(), None);
    let leafy = grove.replace(&meshes[2].to_string(), &map.to_string());
    tree.source("wood/leafy.foliage.ron", leafy.as_bytes(), importer(), None);
    let rigged = grove.replace(&meshes[1].to_string(), &skinned.to_string());
    tree.source("wood/rigged.foliage.ron", rigged.as_bytes(), importer(), None);
    let unbaked = grove.replace(&meshes[1].to_string(), &bare.to_string());
    tree.source("wood/unbaked.foliage.ron", unbaked.as_bytes(), importer(), None);
    let steep = grove.replace("slope_degrees: (0.0, 30.0)", "slope_degrees: (30.0, 0.0)");
    tree.source("wood/steep.foliage.ron", steep.as_bytes(), importer(), None);
    let tile = || ImportSettings::FoliageTile(foliage::FoliageTileSettings::default());
    let cell = sapphire_zone::grid::CellCoord { x: 0, z: 0 };
    let new = sapphire_zone::foliage::edit::new_tile(sapphire_zone::grid::Grid { cell_size: 32.0 }, cell);
    let good = tree.source("wood/grove.0.0.foliagetile", &new, tile(), None);
    let broken = tree.source("wood/grove.1.0.foliagetile", b"not a tile", tile(), None);
    let strokes = |entries: &str| {
        grove.replace("        kinds: [", &format!("        strokes: [{entries}],\n        kinds: ["))
    };
    let stroked = strokes(&format!("(cell: (0, 0), tile: \"{good}\")"));
    tree.source("wood/stroked.foliage.ron", stroked.as_bytes(), importer(), None);
    let stray = strokes(&format!(
        "(cell: (1, 0), tile: \"{broken}\"), (cell: (2, 0), tile: \"{}\"), (cell: (4, 0), tile: \"{good}\")",
        meshes[0]
    ));
    tree.source("wood/stray.foliage.ron", stray.as_bytes(), importer(), None);

    let report = tree.check();
    let foliage: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::FoliageDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    assert_eq!(foliage.len(), 8, "{report}");
    assert_eq!(foliage[0].0, "wood/leafy.foliage.ron");
    assert!(foliage[0].1.contains("kinds[2].model"), "{}", foliage[0].1);
    assert_eq!(foliage[1].0, "wood/rigged.foliage.ron");
    assert!(foliage[1].1.contains("kinds[1].model"), "{}", foliage[1].1);
    assert_eq!(foliage[2].0, "wood/steep.foliage.ron");
    assert!(foliage[2].1.contains("rules[0].slope_degrees"), "{}", foliage[2].1);
    // The rest, whatever their order: the stray document's three, and the tile it shares with the stroked one,
    // found in whichever of the two names it second.
    let has = |document: &str, field: &str, says: &str| {
        foliage
            .iter()
            .any(|(path, message)| *path == document && message.contains(field) && message.contains(says))
    };
    assert!(has("wood/unbaked.foliage.ron", "kinds[1].model", "baked"), "{report}");
    let stray = "wood/stray.foliage.ron";
    // Files by their content path, as a finding's source is, on every platform.
    assert!(has(stray, "strokes[0].tile", "tile`: wood/grove.1.0.foliagetile: "), "{report}");
    assert!(has(stray, "strokes[0].tile", "header"), "{report}");
    assert!(has(stray, "strokes[1].tile", "isn't a foliage tile"), "{report}");
    assert!(
        has(stray, "strokes[2].tile", "tile`: wood/grove.0.0.foliagetile is cell (0, 0)'s, not (4, 0)'s"),
        "{report}"
    );
    let shared =
        |document: &str, field: &str, other: &str| has(document, field, &format!("named by {other} too"));
    assert!(
        shared(stray, "strokes[2].tile", "wood/stroked.foliage.ron")
            || shared("wood/stroked.foliage.ron", "strokes[0].tile", stray),
        "{report}"
    );
    assert!(report.failures().all(|finding| finding.rule == Rule::FoliageDocument), "{report}");
}

/// Strokes a tile holds of a kind that grass alone places (M6 G8), which no cook reads, are a warning by the tile and
/// the kind, never a refusal; a rule's kind's beside them and a slot back to as placed say nothing.
#[test]
fn a_tiles_strokes_of_grass_are_said_to_do_nothing() {
    use sapphire_zone::foliage::StrokeTile;
    use sapphire_zone::foliage::edit::{self, Stroke};
    let tree = Tree::new("idle_strokes");
    let gltf = plant_importer(&tree);
    let grove = include_str!("../../../../crates/sapphire_zone/testdata/grove.foliage.ron");
    let ids = [
        "2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21",
        "8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10",
        "4d2c6b8a-1e3f-4a5b-9c7d-0e1f2a3b4c5d",
    ];
    let grove = ids.into_iter().enumerate().fold(grove.to_owned(), |text, (n, from)| {
        let mesh = tree.source(&format!("plants/{n}.glb"), &plant(), gltf.clone(), None);
        text.replace(from, &mesh.to_string())
    });
    let grid = sapphire_zone::grid::Grid { cell_size: 32.0 };
    let tile = |x: i32, strokes: &[(&str, u8)]| {
        let mut bytes = edit::new_tile(grid, sapphire_zone::grid::CellCoord { x, z: 0 });
        for &(kind, density) in strokes {
            let at = [x as f32 * 32.0 + 8.0, 8.0];
            let stroke = Stroke { from: at, to: at, radius: 4.0, density };
            let writes = edit::paint(&StrokeTile::read(&bytes).unwrap(), grid, kind, &stroke).unwrap();
            edit::apply(&mut bytes, &writes);
        }
        let settings = ImportSettings::FoliageTile(foliage::FoliageTileSettings::default());
        tree.source(&format!("wood/grove.{x}.0.foliagetile"), &bytes, settings, None)
    };
    let (old, fine) = (tile(0, &[("oak", 0), ("clump", 0)]), tile(1, &[("fern", 0)]));
    let cleared = tile(2, &[("clump", 0), ("clump", 255)]);
    let strokes = format!(
        "        strokes: [(cell: (0, 0), tile: \"{old}\"), (cell: (1, 0), tile: \"{fine}\"), (cell: (2, 0), tile: \
         \"{cleared}\")],\n        kinds: ["
    );
    let text = grove.replace("        kinds: [", &strokes);
    let importer = ImportSettings::Foliage(foliage::FoliageDocumentSettings::default());
    tree.source("wood/grove.foliage.ron", text.as_bytes(), importer, None);

    let report = tree.check();
    let idle: Vec<&str> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::IdleStrokes)
        .map(|finding| finding.message.as_str())
        .collect();
    let [message] = idle.as_slice() else { panic!("one tile's: {report}") };
    assert!(message.starts_with("`strokes[0].tile`: its strokes of `clump` do nothing"), "{message}");
    assert!(report.passes(), "a warning, so the document stays as it is: {report}");
}

/// A zone's atmosphere volume (M6 V1) naming a look that's missing, isn't a day or keys `grade`, or with a
/// negative blend, is refused by its field as the cook refuses it, and a zone whose volume names a day passes.
#[test]
fn a_zone_s_bad_atmosphere_volume_is_refused_by_its_field() {
    let tree = Tree::new("zone_volumes");
    let day = |group: &str| {
        format!(r#"(type: "sapphire::world::TodTimeline", version: 1, data: (keys: [(time: 0.0, {group})]))"#)
    };
    fs::create_dir_all(tree.root().join("looks")).unwrap();
    fs::write(tree.root().join("looks/cave_day.ron"), day("exposure: 1.0")).unwrap();
    fs::write(tree.root().join("looks/graded_day.ron"), day("grade: (saturation: 1.2)")).unwrap();
    fs::write(tree.root().join("looks/notes.ron"), "(not: \"a day\")").unwrap();
    let text = |look: &str, blend: &str| {
        format!(
            r##"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 16.0), volumes: [
                (name: "grotto", position: (0.0, 1.0, 0.0), shape: Sphere(radius: 2.0), look: "{look}", blend: {blend}),
            ]))"##
        )
    };
    let importer = || ImportSettings::Zone(zone::ZoneSettings::default());
    for (name, look, blend) in [
        ("cave", "../looks/cave_day.ron", "2.0"),
        ("graded", "../looks/graded_day.ron", "2.0"),
        ("missing", "../looks/gone_day.ron", "2.0"),
        ("notes", "../looks/notes.ron", "2.0"),
        ("steep", "../looks/cave_day.ron", "-1.0"),
    ] {
        tree.source(&format!("zones/{name}.zone.ron"), text(look, blend).as_bytes(), importer(), None);
    }

    let report = tree.check();
    let zones: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::ZoneDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    let expected = [
        ("zones/graded.zone.ron", "volumes[0].look", "keys `grade`"),
        ("zones/missing.zone.ron", "volumes[0].look", "can't be read"),
        ("zones/notes.zone.ron", "volumes[0].look", "doesn't read as a day"),
        ("zones/steep.zone.ron", "volumes[0].blend", ""),
    ];
    assert_eq!(zones.len(), expected.len(), "{report}");
    for (&(source, message), (want, field, says)) in zones.iter().zip(expected) {
        assert_eq!(source, want);
        assert!(message.contains(field) && message.contains(says), "{source}: {message}");
    }
    assert!(report.failures().all(|finding| finding.rule == Rule::ZoneDocument), "{report}");
}

/// A zone's prop (M7 D3b) naming a kind that's missing or doesn't read as one is refused by its field as the cook
/// refuses it, and a zone whose prop names one that does passes.
#[test]
fn a_zone_s_bad_prop_kind_is_refused_by_its_field() {
    let tree = Tree::new("zone_props");
    let kind = |mass: &str| {
        format!(
            r#"(type: "sapphire::zone::PropKind", version: 1, data: (mesh: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", shape: Sphere(radius: 0.2), mass: {mass}))"#
        )
    };
    fs::create_dir_all(tree.root().join("props")).unwrap();
    fs::write(tree.root().join("props/ball.prop.ron"), kind("20.0")).unwrap();
    fs::write(tree.root().join("props/air.prop.ron"), kind("0.0")).unwrap();
    for name in ["ball", "air", "gone"] {
        let text = format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 3, data: (grid: (cell_size: 16.0), props: [(name: "a", kind: "../props/{name}.prop.ron", position: (0.0, 1.0, 0.0))]))"#
        );
        let importer = ImportSettings::Zone(zone::ZoneSettings::default());
        tree.source(&format!("zones/{name}.zone.ron"), text.as_bytes(), importer, None);
    }
    let report = tree.check();
    let found: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::ZoneDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    let [("zones/air.zone.ron", air), ("zones/gone.zone.ron", gone)] = found[..] else { panic!("{report}") };
    assert!(air.contains("`props[0].kind`") && air.contains("mass"), "{air}");
    assert!(gone.contains("`props[0].kind`") && gone.contains("can't be read"), "{gone}");
}

/// A zone's layers (M6 T8b) are read and appended as a cook appends them: one that can't be read, one outside the
/// content tree, one named twice, one that isn't a layer, one sharing an ID with the zone and one naming colliders the
/// zone has none of are each refused by the zone's field naming the layer, and a zone whose layers are good passes.
#[test]
fn a_zone_s_bad_layer_is_refused_by_the_field_naming_it() {
    let tree = Tree::new("zone_layers");
    let prefab = "1ff3290e-5fa9-4f61-b891-2ca6d76b285f";
    let layer = |data: &str| format!(r#"(type: "sapphire::zone::ZoneLayer", version: 1, data: ({data}))"#);
    let placement = |id: &str, more: &str| format!(r#"placements: [(id: "{id}", prefab: "{prefab}"{more})]"#);
    let write = |relative: &str, text: &str| {
        let path = tree.root().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("zones/dressing/good.zonelayer.ron", &layer(&placement("good", "")));
    write("zones/dressing/taken.zonelayer.ron", &layer(&placement("taken", "")));
    write("zones/dressing/claims.zonelayer.ron", &layer(&placement("claims", r#", colliders: ["wall"]"#)));
    write("zones/dressing/spawners.zonelayer.ron", &layer("spawners: []"));
    let text = |layers: &str| {
        format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0),
                lights: [(id: "taken", position: (0.0, 2.0, 0.0), color: (1.0, 1.0, 1.0), intensity: 1.0, range: 4.0)],
                layers: [{layers}]))"#
        )
    };
    let importer = || ImportSettings::Zone(zone::ZoneSettings::default());
    for (name, layers) in [
        ("claims", r#""dressing/claims.zonelayer.ron""#),
        ("good", r#""dressing/good.zonelayer.ron""#),
        ("missing", r#""dressing/good.zonelayer.ron", "dressing/gone.zonelayer.ron""#),
        ("outside", r#""../../outside.zonelayer.ron""#),
        ("spawners", r#""dressing/spawners.zonelayer.ron""#),
        ("taken", r#""dressing/taken.zonelayer.ron""#),
        ("twice", r#""dressing/good.zonelayer.ron", "./dressing/good.zonelayer.ron""#),
    ] {
        tree.source(&format!("zones/{name}.zone.ron"), text(layers).as_bytes(), importer(), None);
    }

    let report = tree.check();
    let zones: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::ZoneDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    let expected = [
        ("zones/claims.zone.ron", "`layers[0]`", "`placements[0].colliders`"),
        ("zones/missing.zone.ron", "`layers[1]`", "can't be read"),
        ("zones/outside.zone.ron", "`layers[0]`", "outside the content tree"),
        ("zones/spawners.zone.ron", "`layers[0]`", "spawners"),
        ("zones/taken.zone.ron", "`layers[0]`", "the zone's `lights[0]`"),
        ("zones/twice.zone.ron", "`layers[1]`", "is `layers[0]` too"),
    ];
    assert_eq!(zones.len(), expected.len(), "{report}");
    for (&(source, message), (want, field, says)) in zones.iter().zip(expected) {
        assert_eq!(source, want);
        assert!(message.contains(field) && message.contains(says), "{source}: {message}");
    }
    assert!(report.failures().all(|finding| finding.rule == Rule::ZoneDocument), "{report}");
}

/// A zone's sounds (M6 U7) with a field out of range, or one it doesn't know, are refused by their field as the cook
/// refuses them, and a zone with good ones passes.
#[test]
fn a_zone_s_bad_sounds_are_refused_by_their_field() {
    let tree = Tree::new("zone_sounds");
    let cue = "5c0e0000-0000-4000-8000-0000000000a1";
    let text = |sounds: &str| {
        format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), sounds: Some(({sounds}))))"#
        )
    };
    let bed = |more: &str| {
        format!(
            r#"beds: [(name: "air", position: (0.0, 2.0, 0.0), shape: Sphere(radius: 8.0), cue: "{cue}", {more})]"#
        )
    };
    let importer = || ImportSettings::Zone(zone::ZoneSettings::default());
    for (name, sounds) in [
        ("good", bed("edge: 2.0")),
        ("edge", bed("edge: -1.0")),
        ("hours", bed("edge: 2.0, hours: Some((from: 3.0, to: 25.0))")),
        (
            "every",
            format!(
                r#"scatterers: [(name: "birds", position: (0.0, 3.0, 0.0), shape: Sphere(radius: 6.0), every: 0.0, cue: "{cue}")]"#
            ),
        ),
        (
            "shape",
            format!(
                r#"beds: [(name: "air", position: (0.0, 2.0, 0.0), shape: Sphere(radius: -8.0), edge: 2.0, cue: "{cue}")]"#
            ),
        ),
        ("unknown", bed("edge: 2.0, loudness: 3.0")),
    ] {
        tree.source(&format!("zones/{name}.zone.ron"), text(&sounds).as_bytes(), importer(), None);
    }

    let report = tree.check();
    let zones: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::ZoneDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    let expected = [
        ("zones/edge.zone.ron", "sounds.beds[0].edge"),
        ("zones/every.zone.ron", "sounds.scatterers[0].every"),
        ("zones/hours.zone.ron", "sounds.beds[0].hours"),
        ("zones/shape.zone.ron", "sounds.beds[0].shape"),
        ("zones/unknown.zone.ron", "loudness"),
    ];
    assert_eq!(zones.len(), expected.len(), "{report}");
    for (&(source, message), (want, field)) in zones.iter().zip(expected) {
        assert_eq!(source, want);
        assert!(message.contains(field), "{source}: {message}");
    }
    assert!(report.failures().all(|finding| finding.rule == Rule::ZoneDocument), "{report}");
}

/// A zone's wind volume (M6 Y1b) that's a box or an ellipsoid, under the field's least radius, with a falloff
/// outside 0 to 1, a vortex that blows nothing, one sharing another's ID, or a ninth, is refused by its field as the
/// cook refuses it, and a zone placing one of each kind passes.
#[test]
fn a_zone_s_bad_wind_volume_is_refused_by_its_field() {
    let tree = Tree::new("zone_wind");
    let entry = |id: &str, shape: &str, more: &str| {
        format!(r#"(id: "{id}", name: "{id}", position: (0.0, 1.0, 0.0), shape: {shape}, {more})"#)
    };
    let draught = |id: &str| entry(id, "Sphere(radius: 2.0)", "kind: Directional(velocity: (1.0, 0.0, 0.0))");
    let text = |volumes: &[String]| {
        format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), wind_volumes: [{}]))"#,
            volumes.join(", ")
        )
    };
    let kinds = vec![
        draught("canyon"),
        entry(
            "eddy",
            "Sphere(radius: 3.0)",
            "falloff: 0.25, kind: Vortex(axis: (0.0, 1.0, 0.0), speed: 2.0, inflow: 0.4)",
        ),
        entry("vent", "Sphere(radius: 1.0)", "kind: Burst(speed: 1.5)"),
    ];
    let zones: Vec<(&str, Vec<String>)> = vec![
        ("each_kind", kinds),
        ("boxed", vec![entry("box", "Box(half_extents: (1.0, 1.0, 1.0))", "kind: Burst(speed: 1.0)")]),
        ("oval", vec![entry("oval", "Ellipsoid(radii: (2.0, 1.0, 2.0))", "kind: Burst(speed: 1.0)")]),
        ("tiny", vec![entry("tiny", "Sphere(radius: 0.005)", "kind: Burst(speed: 1.0)")]),
        ("soft", vec![entry("soft", "Sphere(radius: 2.0)", "falloff: 2.0, kind: Burst(speed: 1.0)")]),
        (
            "still",
            vec![entry("still", "Sphere(radius: 2.0)", "kind: Vortex(axis: (0.0, 0.0, 0.0), speed: 1.0)")],
        ),
        ("twins", vec![draught("twin"), draught("twin").replace(r#"name: "twin""#, r#"name: "other""#)]),
        ("namesakes", vec![draught("twin"), draught("twin").replace(r#"id: "twin""#, r#"id: "other""#)]),
        ("nan", vec![entry("nan", "Sphere(radius: NaN)", "kind: Burst(speed: 1.0)")]),
        ("crowded", (0..9).map(|index| draught(&format!("draught_{index}"))).collect()),
    ];
    let importer = || ImportSettings::Zone(zone::ZoneSettings::default());
    for (name, volumes) in &zones {
        tree.source(&format!("zones/{name}.zone.ron"), text(volumes).as_bytes(), importer(), None);
    }

    let report = tree.check();
    let found: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::ZoneDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    let expected = [
        ("zones/boxed.zone.ron", "wind_volumes[0].shape", "spheres"),
        ("zones/crowded.zone.ron", "`wind_volumes`", "more than the 8"),
        ("zones/namesakes.zone.ron", "wind_volumes[1].name", "earlier"),
        ("zones/nan.zone.ron", "wind_volumes[0].shape", ""),
        ("zones/oval.zone.ron", "wind_volumes[0].shape", "spheres"),
        ("zones/soft.zone.ron", "wind_volumes[0].falloff", "from 0 to 1"),
        ("zones/still.zone.ron", "wind_volumes[0].kind.axis", "blows nothing"),
        ("zones/tiny.zone.ron", "wind_volumes[0].shape", "under the 0.01 m"),
        ("zones/twins.zone.ron", "wind_volumes[1].id", "ID of `wind_volumes[0]`"),
    ];
    assert_eq!(found.len(), expected.len(), "{report}");
    for (&(source, message), (want, field, says)) in found.iter().zip(expected) {
        assert_eq!(source, want);
        assert!(message.contains(field) && message.contains(says), "{source}: {message}");
    }
    assert!(report.failures().all(|finding| finding.rule == Rule::ZoneDocument), "{report}");
}

/// A zone's fog volume (M6 V2) with a bad shape, a density, colour, falloff or edge out of its range, a name
/// another has, or a 65th, is refused by its field as the cook refuses it, and a zone placing one of each shape
/// passes.
#[test]
fn a_zone_s_bad_fog_volume_is_refused_by_its_field() {
    let tree = Tree::new("zone_fog");
    let entry = |id: &str, shape: &str, more: &str| {
        format!(
            r#"(id: "{id}", name: "{id}", position: (0.0, 1.0, 0.0), shape: {shape}, density: 0.05{more})"#
        )
    };
    let mist = |id: &str| entry(id, "Sphere(radius: 4.0)", "");
    let text = |volumes: &[String]| {
        format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), fog_volumes: [{}]))"#,
            volumes.join(", ")
        )
    };
    let shapes = vec![
        mist("pond"),
        entry(
            "haze",
            "Box(half_extents: (4.0, 2.0, 6.0), yaw: 30.0)",
            ", color: (0.3, 0.3, 0.35), edge: 1.0",
        ),
        entry("valley", "Ellipsoid(radii: (40.0, 6.0, 24.0), yaw: 15.0)", ", falloff: 0.3, edge: 6.0"),
    ];
    let zones: Vec<(&str, Vec<String>)> = vec![
        ("each_shape", shapes),
        ("flat", vec![entry("flat", "Box(half_extents: (1.0, 0.0, 1.0))", "")]),
        ("thick", vec![mist("thick").replace("density: 0.05", "density: 2.0")]),
        ("glaring", vec![entry("glaring", "Sphere(radius: 4.0)", ", color: (0.3, 20.0, 0.3)")]),
        ("steep", vec![entry("steep", "Sphere(radius: 4.0)", ", falloff: 12.0")]),
        ("inside_out", vec![entry("inside_out", "Sphere(radius: 4.0)", ", edge: -1.0")]),
        ("namesakes", vec![mist("twin"), mist("twin").replace(r#"id: "twin""#, r#"id: "other""#)]),
        ("crowded", (0..65).map(|index| mist(&format!("mist_{index}"))).collect()),
    ];
    let importer = || ImportSettings::Zone(zone::ZoneSettings::default());
    for (name, volumes) in &zones {
        tree.source(&format!("zones/{name}.zone.ron"), text(volumes).as_bytes(), importer(), None);
    }

    let report = tree.check();
    let found: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::ZoneDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    let expected = [
        ("zones/crowded.zone.ron", "`fog_volumes`", "more than the 64"),
        ("zones/flat.zone.ron", "fog_volumes[0].shape", ""),
        ("zones/glaring.zone.ron", "fog_volumes[0].color", "from 0 to 16"),
        ("zones/inside_out.zone.ron", "fog_volumes[0].edge", ""),
        ("zones/namesakes.zone.ron", "fog_volumes[1].name", "earlier"),
        ("zones/steep.zone.ron", "fog_volumes[0].falloff", "from 0 to 10"),
        ("zones/thick.zone.ron", "fog_volumes[0].density", "from 0 to 1"),
    ];
    assert_eq!(found.len(), expected.len(), "{report}");
    for (&(source, message), (want, field, says)) in found.iter().zip(expected) {
        assert_eq!(source, want);
        assert!(message.contains(field) && message.contains(says), "{source}: {message}");
    }
    assert!(report.failures().all(|finding| finding.rule == Rule::ZoneDocument), "{report}");
}

/// A version 2 zone (M6 T8a) with an ID two entries share, or an entry with both a `turn` and a `rotation`, is
/// refused by its field as the cook refuses it; one with its IDs its own and a rotation alone passes.
#[test]
fn a_zone_s_shared_id_or_double_orientation_is_refused_by_its_field() {
    let tree = Tree::new("zone_ids");
    let text = |light: &str, turn: &str| {
        format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0),
                instances: [(id: "3fa91c07", mesh: "f6dcae8b-5937-4299-ba5e-e2f026fc2762", at: (0.0, 0.0, 0.0),
                    {turn}rotation: Some((0.0, 45.0, 10.0)))],
                lights: [(id: "{light}", position: (0.0, 2.0, 0.0), color: (1.0, 1.0, 1.0), intensity: 1.0,
                    range: 4.0)],
            ))"#
        )
    };
    let importer = || ImportSettings::Zone(zone::ZoneSettings::default());
    for (name, light, turn) in
        [("fine", "8b2e5d40", ""), ("shared", "3fa91c07", ""), ("twice", "8b2e5d40", "turn: 30.0, ")]
    {
        tree.source(&format!("zones/{name}.zone.ron"), text(light, turn).as_bytes(), importer(), None);
    }

    let report = tree.check();
    let zones: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::ZoneDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    let expected = [
        ("zones/shared.zone.ron", "lights[0].id", "instances[0]"),
        ("zones/twice.zone.ron", "instances[0].rotation", "turn"),
    ];
    assert_eq!(zones.len(), expected.len(), "{report}");
    for (&(source, message), (want, field, says)) in zones.iter().zip(expected) {
        assert_eq!(source, want);
        assert!(message.contains(field) && message.contains(says), "{source}: {message}");
    }
}

/// A cue naming a voice group no mix of the tree has (M6 U3, fixed after its review) is refused by its field; one
/// naming a mix's group, or none, passes.
#[test]
fn a_cue_whose_group_no_mix_has_is_refused_by_its_field() {
    let tree = Tree::new("cue_groups");
    let importer = |path: &str| ImportSettings::for_source(Path::new(path)).unwrap();
    let mix = include_str!("../../../../content/audio/game.mix.ron");
    tree.source("audio/game.mix.ron", mix.as_bytes(), importer("game.mix.ron"), None);
    let cue = |group: &str| {
        format!(
            "(type: \"sapphire::assets::Cue\", version: 3, data: (play: Sound(\"5c0e0000-0000-4000-8000-0000000000a1\"), \
             bus: Sfx{group}))"
        )
    };
    tree.source(
        "audio/step.cue.ron",
        cue(", group: Some(\"footsteps\")").as_bytes(),
        importer("a.cue.ron"),
        None,
    );
    tree.source(
        "audio/stomp.cue.ron",
        cue(", group: Some(\"footstep\")").as_bytes(),
        importer("a.cue.ron"),
        None,
    );
    tree.source("audio/bell.cue.ron", cue("").as_bytes(), importer("a.cue.ron"), None);

    let report = tree.check();
    let groups: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::CueGroup)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    assert_eq!(groups.len(), 1, "{report}");
    assert_eq!(groups[0].0, "audio/stomp.cue.ron");
    assert!(groups[0].1.contains("`group`") && groups[0].1.contains("footsteps"), "{}", groups[0].1);
    assert!(report.failures().all(|finding| finding.rule == Rule::CueGroup), "{report}");
}

/// A static glTF: a grid of `side` × `side` quads under one material, `plate`, with no skin.
fn plate(side: u32) -> Vec<u8> {
    let mut writer = GltfWriter::default();
    let material = writer.add_material(json!({ "name": "plate" }));
    let mut geometry = Geometry::default();
    for y in 0..=side {
        for x in 0..=side {
            let at = [x as f32 / side as f32, y as f32 / side as f32];
            geometry.positions.push([at[0], at[1], 0.0]);
            geometry.normals.push([0.0, 0.0, 1.0]);
            geometry.uvs.push(at);
        }
    }
    let width = side + 1;
    for y in 0..side {
        for x in 0..side {
            let corner = y * width + x;
            geometry.indices.extend([
                corner,
                corner + 1,
                corner + width,
                corner + 1,
                corner + width + 1,
                corner + width,
            ]);
        }
    }
    let mesh = writer.add_mesh("plate", &[(&geometry, Some(material))]);
    let node = writer.add_node(json!({ "name": "plate", "mesh": mesh }));
    writer.add_root(node);
    writer.to_glb()
}

/// Writes a variant of `base` at `path` with `budget`, hiding `hidden` and attaching `attached` at `joint0`.
fn costume(
    tree: &Tree,
    path: &str,
    base: AssetId,
    hidden: &[&str],
    attached: &[AssetId],
    budget: Option<Budget>,
) {
    let document = sapphire_assets::variant::CharacterVariant {
        base,
        materials: Vec::new(),
        hidden: hidden.iter().map(|&slot| slot.to_owned()).collect(),
        attached: attached
            .iter()
            .map(|&mesh| sapphire_assets::variant::AttachedDocument {
                mesh,
                joint: "joint0".to_owned(),
                offset: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            })
            .collect(),
    };
    let importer = ImportSettings::for_source(Path::new(path)).unwrap();
    tree.source(path, sapphire_serialize::to_ron(&document).unwrap().as_bytes(), importer, budget);
}

/// A variant is judged as worn, against its base's role (M6 C9): a costume whose cape takes it over the
/// enemy row's triangles fails `triangles` by the variant's name, its base passing; hiding the slot the cape
/// covers brings it back under; a waiver in the variant's own sidecar waives it; and a slot its base hasn't
/// is `variant`, by its field.
#[test]
fn a_costume_over_its_base_s_row_fails_by_the_variant_s_name() {
    let tree = Tree::new("variant");
    // 2 × 60² = 7,200 triangles, 3,600 a slot, under the enemy row's 8,000; the cape is 2 × 40² = 3,200.
    let base = tree.source(
        "enemy/enemy.glb",
        &figure(60, 2, 3),
        ImportSettings::Gltf(MeshSettings::default()),
        role(Role::Enemy),
    );
    let cape = tree.source("enemy/cape.glb", &plate(40), ImportSettings::Gltf(MeshSettings::default()), None);
    let path = "enemy/costume.variant.ron";
    costume(&tree, path, base, &[], &[cape], None);

    let report = tree.check();
    let failures: Vec<_> =
        report.failures().map(|finding| (finding.source.as_str(), finding.rule, finding.cook)).collect();
    assert!(failures.contains(&(path, Rule::Triangles, Some(Cook::Desktop))), "{report}");
    assert!(failures.iter().all(|&(source, ..)| source == path), "the base passes: {report}");
    let worn = report.meshes.iter().find(|judged| judged.source == path).expect("judged");
    let desktop = &worn.cooks[0];
    assert_eq!((desktop.triangles, desktop.joints, desktop.slots), (10_400, 4, 3), "{report}");

    // Hiding the slot the cape covers: 3,600 and 3,200.
    costume(&tree, path, base, &["slot1"], &[cape], None);
    let report = tree.check();
    assert!(report.passes(), "{report}");
    let worn = report.meshes.iter().find(|judged| judged.source == path).expect("judged");
    assert_eq!((worn.cooks[0].triangles, worn.cooks[0].slots), (6_800, 2), "{report}");

    // The variant's own waiver.
    costume(&tree, path, base, &[], &[cape], waiving(Rule::Triangles, "a test of a long cape"));
    let report = tree.check();
    assert!(report.of(path, Rule::Triangles).count() > 0, "{report}");
    assert!(report.of(path, Rule::Triangles).all(|finding| finding.waived.is_some()), "{report}");
    assert!(report.passes(), "{report}");

    costume(&tree, path, base, &["sleeve"], &[], None);
    let report = tree.check();
    let refused: Vec<_> = report.of(path, Rule::Variant).collect();
    assert_eq!(refused.len(), 1, "{report}");
    assert!(refused[0].message.contains("`hidden[0]`") && refused[0].message.contains("sleeve"), "{report}");
    assert!(!report.passes());
}

/// A merge group's slot is judged by its members' maps, as its base is: the ambient row's mobile 512 fails a
/// base whose merged members have 1024 maps (a merge's tiles are one size), and fails a skin of it that changes
/// nothing.
#[test]
fn a_variant_of_a_merged_base_is_judged_by_its_members_maps() {
    let tree = Tree::new("variant_merged");
    let large = tree.texture("figure/large.png", 1024, MaxSize::NONE, None);
    let small = tree.texture("figure/small.png", 1024, MaxSize::NONE, None);
    let mut settings = MeshSettings::default();
    settings.materials.insert("slot0".to_owned(), tree.material("figure/slot0.material.ron", large));
    settings.materials.insert("slot1".to_owned(), tree.material("figure/slot1.material.ron", small));
    settings.merge = vec![merge::MergeGroup {
        name: "body".to_owned(),
        slots: vec!["slot0".to_owned(), "slot1".to_owned()],
        cooks: merge::Cooks::Every,
    }];
    let base = tree.source(
        "figure/figure.glb",
        &figure(8, 2, 3),
        ImportSettings::Gltf(settings),
        role(Role::Ambient),
    );
    let path = "figure/skin.variant.ron";
    costume(&tree, path, base, &[], &[], None);
    let report = tree.check();
    for source in ["figure/figure.glb", path] {
        let mut rules: Vec<_> =
            report.failures().filter(|f| f.source == source).map(|f| (f.rule, f.cook)).collect();
        rules.dedup();
        assert_eq!(rules, [(Rule::MapSize, Some(Cook::Mobile))], "{source}: {report}");
    }
    let worn = report.meshes.iter().find(|judged| judged.source == path).expect("judged");
    assert_eq!((worn.cooks[0].slots, worn.cooks[0].map), (1, 1024), "{report}");
}

/// A base's waiver covers its variant's figure where the variant doesn't raise it: a skin of a base waived for
/// its slots passes by the base's waiver, and a costume adding a slot needs its own.
#[test]
fn a_variant_takes_its_base_s_waiver_for_what_it_does_not_raise() {
    let tree = Tree::new("variant_waiver");
    // Three slots, over the ambient row's 2 and 1, waived as the look-dev character waives hers.
    let budget = Budget {
        role: Some(Role::Ambient),
        waive: vec![Waiver { rule: Rule::Slots, cook: None, why: "a test of three".to_owned() }],
    };
    let base =
        tree.source("a/a.glb", &figure(8, 3, 3), ImportSettings::Gltf(MeshSettings::default()), Some(budget));
    let skin = "a/skin.variant.ron";
    costume(&tree, skin, base, &[], &[], None);
    let report = tree.check();
    let waived: Vec<_> = report.of(skin, Rule::Slots).map(|finding| finding.waived.as_deref()).collect();
    assert_eq!(waived, [Some("the base's: a test of three"); 2], "{report}");
    assert!(report.passes(), "{report}");

    let cape = tree.source("a/cape.glb", &plate(2), ImportSettings::Gltf(MeshSettings::default()), None);
    costume(&tree, skin, base, &[], &[cape], None);
    let report = tree.check();
    assert!(report.of(skin, Rule::Slots).count() == 2, "{report}");
    assert!(report.of(skin, Rule::Slots).all(|finding| finding.waived.is_none()), "{report}");
    assert!(!report.passes(), "four slots, over the base's three");

    // Its own waiver for the cape, then the cape taken off: the base's waiver covers it again, and its own is stale.
    let own = waiving(Rule::Slots, "a test of a cape");
    costume(&tree, skin, base, &[], &[cape], own.clone());
    let report = tree.check();
    assert!(report.passes(), "{report}");
    costume(&tree, skin, base, &[], &[], own);
    let report = tree.check();
    let waived: Vec<_> = report.of(skin, Rule::Slots).map(|finding| finding.waived.as_deref()).collect();
    assert_eq!(waived, [Some("the base's: a test of three"); 2], "{report}");
    assert_eq!(report.of(skin, Rule::StaleWaiver).count(), 1, "{report}");
    assert!(!report.passes(), "a stale waiver fails");
}

/// Two variants attaching one cape measure it once a cook in a run without a cache (M6 C9): the base and the cape,
/// on each cook.
#[test]
fn variants_sharing_an_attachment_measure_it_once_a_cook() {
    let tree = Tree::new("variant_shared");
    let base = tree.source(
        "enemy/enemy.glb",
        &figure(8, 2, 3),
        ImportSettings::Gltf(MeshSettings::default()),
        role(Role::Enemy),
    );
    let cape = tree.source("enemy/cape.glb", &plate(2), ImportSettings::Gltf(MeshSettings::default()), None);
    costume(&tree, "enemy/one.variant.ron", base, &[], &[cape], None);
    costume(&tree, "enemy/two.variant.ron", base, &["slot1"], &[cape], None);
    let files = Sources::default();
    let resolved = cook::resolve_tree(tree.root(), &files).unwrap();
    let (report, work) = check_resolved(tree.root(), &resolved.assets, &files, None).unwrap();
    assert_eq!(report.meshes.len(), 3, "{report}");
    assert_eq!(work.meshes, Counted { anew: 4, kept: 0 });
}

/// A check of a subfolder judges no map it can't see, and says so (M6 Z3): a role mesh binding a material from
/// outside the tree checked, and one of its own naming a map from outside it, gets one warning naming both.
#[test]
fn a_check_of_a_subfolder_names_the_maps_it_skipped() {
    let tree = Tree::new("subfolder");
    let shared_map = tree.texture("shared/palette.png", 4, MaxSize::NONE, None);
    let shared = tree.material("shared/hero.material.ron", shared_map);
    let own = tree.material("hero/own.material.ron", shared_map);
    let mut settings = MeshSettings::default();
    settings.materials.insert("slot0".to_owned(), shared);
    settings.materials.insert("slot1".to_owned(), own);
    tree.source("hero/hero.glb", &figure(8, 2, 3), ImportSettings::Gltf(settings), role(Role::Hero));
    assert!(tree.check().findings.is_empty(), "the whole tree: {}", tree.check());

    let report = check(&tree.root().join("hero")).unwrap();
    assert_eq!(found(&report), [("hero.glb", Rule::UncheckedMap, None, false)], "{report}");
    let message = &report.findings[0].message;
    assert!(
        message.contains(&format!("material {shared}")) && message.contains(&format!("map {shared_map}")),
        "{message}"
    );
    assert!(message.contains("`map-size`") && report.passes(), "a warning: {message}");
}

/// An image a map document names outside its content tree (`..`) is warned of (M6 Z3): it cooks here, and a
/// checkout of the tree alone hasn't it.
#[test]
fn a_map_input_outside_the_tree_is_warned_of() {
    let tree = Tree::new("outside_input");
    let ids = tree.root().join("art/ids.png");
    fs::create_dir_all(ids.parent().unwrap()).unwrap();
    fs::write(&ids, samples::png(8, |_, _| [0, 0, 0, 255])).unwrap();
    let ilm = r#"(type: "sapphire::pipeline::IlmMap", version: 1, data: (material_id: Image(path: "../../art/ids.png")))"#;
    let settings = MapKind::Ilm.default_settings();
    tree.source(
        "content/body/body.ilm.ron",
        ilm.as_bytes(),
        ImportSettings::CharacterMap(settings, MaxSize::NONE),
        None,
    );

    let report = check(&tree.root().join("content")).unwrap();
    assert_eq!(found(&report), [("body/body.ilm.ron", Rule::InputOutsideTree, None, false)], "{report}");
    let message = &report.findings[0].message;
    assert!(
        message.contains("\"../../art/ids.png\"") && message.contains("outside the tree checked"),
        "{message}"
    );

    // An image inside the content tree, named from a subfolder checked alone: outside that subfolder, and the
    // message doesn't say it's outside the content tree; a check of the content root is quiet.
    let shared = tree.root().join("content/shared/ids.png");
    fs::create_dir_all(shared.parent().unwrap()).unwrap();
    fs::write(&shared, samples::png(8, |_, _| [0, 0, 0, 255])).unwrap();
    let inside = r#"(type: "sapphire::pipeline::IlmMap", version: 1, data: (material_id: Image(path: "../shared/ids.png")))"#;
    fs::write(tree.root().join("content/body/body.ilm.ron"), inside).unwrap();
    assert!(check(&tree.root().join("content")).unwrap().findings.is_empty());
    let report = check(&tree.root().join("content/body")).unwrap();
    assert_eq!(found(&report), [("body.ilm.ron", Rule::InputOutsideTree, None, false)], "{report}");
    let message = &report.findings[0].message;
    assert!(
        message.contains("outside the tree checked: if that is the content root")
            && message.contains("if not, check the content root")
            && !message.contains("outside the content tree"),
        "{message}"
    );
}

#[test]
fn fixing_unused_terrain_invalidates_the_cached_check() {
    use crate::index;

    let tree = Tree::new("unused_terrain");
    let products = TempDir::new("terrain_products");
    let cache = products.path().join("cache");
    let out = products.path().join("loose");
    let cells = sapphire_zone::terrain::CellRange { min: [0, 0], max: [1, 0] };
    let files = terrain::generate("hills", sapphire_zone::grid::Grid { cell_size: 16.0 }, cells).unwrap();
    terrain::write(tree.root(), &files).unwrap();
    let doc = files.iter().find(|f| f.path.ends_with(".terrain.ron")).unwrap();
    let tile = files.iter().find(|f| f.path.ends_with(".1.0.tile")).unwrap();
    let damaged = std::str::from_utf8(&doc.bytes)
        .unwrap()
        .replace(&tile.sidecar.0.to_string(), "00000000-0000-4000-8000-0000000000aa");
    let build = |cached: bool| {
        let cook = Cook::Desktop;
        let cache = cached.then_some(cache.as_path());
        let options = CookOptions { cook, cache, locked: true, editor: false };
        let report = cook_dir(tree.root(), &out, &options).unwrap();
        let audit = audit::write(tree.root(), &out, cook, cache, &report).unwrap();
        let idx = index::write(tree.root(), &out, cook, cache, &report, &audit.audit).unwrap();
        let index = index::AssetIndex::read(&idx.path).unwrap();
        let errors = index
            .source_findings
            .get(&doc.path)
            .into_iter()
            .flatten()
            .filter(|finding| finding.severity == "error" && finding.waived.is_none())
            .count();
        assert_eq!(errors, index.check.errors as usize, "{:?}", index.source_findings);
        (index.check.errors, index.check.passes, idx.checked.is_some())
    };
    fs::write(tree.root().join(&doc.path), damaged).unwrap();
    assert!(build(true).0 > 0);
    fs::write(tree.root().join(&doc.path), &doc.bytes).unwrap();
    assert_eq!(build(true), build(false));
    assert_eq!(build(true), (0, true, false));
}

#[test]
fn fixing_a_stroke_tile_no_zone_reads_invalidates_the_cached_check() {
    use crate::index;

    let tree = Tree::new("unused_strokes");
    let products = TempDir::new("strokes_products");
    let cache = products.path().join("cache");
    let out = products.path().join("loose");
    let gltf = plant_importer(&tree);
    let grove = include_str!("../../../../crates/sapphire_zone/testdata/grove.foliage.ron");
    let ids = [
        "2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21",
        "8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10",
        "4d2c6b8a-1e3f-4a5b-9c7d-0e1f2a3b4c5d",
    ];
    let grove = ids.into_iter().enumerate().fold(grove.to_owned(), |text, (n, from)| {
        let mesh = tree.source(&format!("plants/{n}.glb"), &plant(), gltf.clone(), None);
        text.replace(from, &mesh.to_string())
    });
    let settings = ImportSettings::FoliageTile(foliage::FoliageTileSettings::default());
    let tile = tree.source("wood/grove.0.0.foliagetile", b"not a tile", settings, None);
    let strokes = format!("        strokes: [(cell: (0, 0), tile: \"{tile}\")],\n        kinds: [");
    let text = grove.replace("        kinds: [", &strokes).replace("impostor: true", "impostor: false");
    let importer = ImportSettings::Foliage(foliage::FoliageDocumentSettings::default());
    tree.source("wood/grove.foliage.ron", text.as_bytes(), importer, None);
    let build = |cached: bool| {
        let cook = Cook::Desktop;
        let cache = cached.then_some(cache.as_path());
        let options = CookOptions { cook, cache, locked: true, editor: false };
        let report = cook_dir(tree.root(), &out, &options).unwrap();
        let audit = audit::write(tree.root(), &out, cook, cache, &report).unwrap();
        let idx = index::write(tree.root(), &out, cook, cache, &report, &audit.audit).unwrap();
        (index::AssetIndex::read(&idx.path).unwrap().check.errors, idx.checked.is_some())
    };
    assert_eq!(build(true), (1, true));
    let cell = sapphire_zone::grid::CellCoord { x: 0, z: 0 };
    let whole = sapphire_zone::foliage::edit::new_tile(sapphire_zone::grid::Grid { cell_size: 32.0 }, cell);
    fs::write(tree.root().join("wood/grove.0.0.foliagetile"), whole).unwrap();
    assert_eq!(build(true), (0, true));
    assert_eq!(build(true), (0, false));
}

/// A terrain (M6 W12a) is held by its field as a cook holds it: a zone whose cells don't fit its tiles, a document
/// naming a tile that isn't one of the tree's, and a tile whose header is malformed; the same terrain under a zone
/// of the right cells passes.
#[test]
fn a_terrain_is_refused_by_its_field() {
    let tree = Tree::new("terrain");
    let cells = sapphire_zone::terrain::CellRange { min: [0, 0], max: [1, 0] };
    let files = terrain::generate("hills", sapphire_zone::grid::Grid { cell_size: 16.0 }, cells).unwrap();
    terrain::write(&tree.root().join("ground"), &files).unwrap();
    let document = files.iter().find(|file| file.path.ends_with(".terrain.ron")).expect("generated");
    let zone = |cell_size: f32| {
        format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: {cell_size:?}), terrain: Some("{}")))"#,
            document.sidecar.0
        )
    };
    let importer = || ImportSettings::Zone(zone::ZoneSettings::default());
    tree.source("zones/good.zone.ron", zone(16.0).as_bytes(), importer(), None);
    tree.source("zones/wide.zone.ron", zone(32.0).as_bytes(), importer(), None);
    let text = std::str::from_utf8(&document.bytes).unwrap();
    let tile = |x: i32| {
        let path = format!(".{x}.0.tile");
        files.iter().find(|file| file.path.ends_with(&path)).expect("generated").sidecar.0.to_string()
    };
    let document_importer = || ImportSettings::Terrain(terrain::TerrainSettings::default());
    let stray = text.replace(&tile(1), "00000000-0000-4000-8000-0000000000aa");
    tree.source("ground/stray.terrain.ron", stray.as_bytes(), document_importer(), None);
    let broken = tree.source(
        "ground/broken.tile",
        b"not a tile at all",
        ImportSettings::TerrainTile(terrain::TerrainTileSettings::default()),
        None,
    );
    let headless = text.replace(&tile(1), &broken.to_string());
    tree.source("ground/headless.terrain.ron", headless.as_bytes(), document_importer(), None);

    let report = tree.check();
    let found: Vec<(&str, &str)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::TerrainDocument)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    assert_eq!(found.len(), 3, "{report}");
    assert_eq!(found[0].0, "ground/headless.terrain.ron");
    assert!(found[0].1.contains("`tiles[1].tile`") && found[0].1.contains("header"), "{}", found[0].1);
    // The tile by its path under the root, as every rule names a file, so the message is the same at any root.
    let root = tree.root().display().to_string();
    assert!(
        found[0].1.contains("`tiles[1].tile`: ground/broken.tile: ") && !found[0].1.contains(&root),
        "{}",
        found[0].1
    );
    assert_eq!(found[1].0, "ground/stray.terrain.ron");
    assert!(
        found[1].1.contains("`tiles[1].tile`") && found[1].1.contains("isn't a terrain tile"),
        "{}",
        found[1].1
    );
    assert_eq!(found[2].0, "zones/wide.zone.ron");
    assert!(found[2].1.contains("terrain.tiles (0, 0)") && found[2].1.contains("33"), "{}", found[2].1);
    assert!(report.failures().all(|finding| finding.rule == Rule::TerrainDocument), "{report}");
}

/// A wall stroke's vines on a collider's face are quiet; the collider moved since warns, by the stroke, of every
/// vine left in the air, and fails nothing (M6 G11).
#[test]
fn a_vine_left_off_its_face_is_warned_of() {
    let tree = Tree::new("vines");
    let wall = |x: f32| {
        format!(
            r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [
                (name: "wall", shape: Box(half_extents: (0.5, 2.0, 4.0)), position: ({x:?}, 2.0, 0.0), groups: [World]),
            ]))"#
        )
    };
    let vines = r#"(type: "sapphire::zone::FoliageDocument", version: 4, data: (
        kinds: [(name: "ivy", model: Cover("8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10"))],
        layers: [],
        rules: [],
        walls: [(name: "north", kind: "ivy", vines: [
            (position: (2.5, 3.0, -1.0), yaw: 192),
            (position: (2.5, 3.0, 1.0), yaw: 192),
        ])],
    ))"#;
    let foliage = tree.source(
        "g/ivy.foliage.ron",
        vines.as_bytes(),
        ImportSettings::Foliage(foliage::FoliageDocumentSettings::default()),
        None,
    );
    for (name, x) in [("kept", 3.0), ("moved", 4.0)] {
        let colliders = tree.source(
            &format!("g/{name}.colliders.ron"),
            wall(x).as_bytes(),
            ImportSettings::Colliders(crate::colliders::ColliderSettings::default()),
            None,
        );
        let zone = format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), colliders: Some("{colliders}"), foliage: Some("{foliage}")))"#
        );
        let importer = ImportSettings::Zone(zone::ZoneSettings::default());
        tree.source(&format!("g/{name}.zone.ron"), zone.as_bytes(), importer, None);
    }
    let report = tree.check();
    let found: Vec<&Finding> =
        report.findings.iter().filter(|finding| finding.rule == Rule::VineOffFace).collect();
    let [finding] = found.as_slice() else { panic!("the moved wall alone: {report}") };
    assert_eq!(finding.source, "g/ivy.foliage.ron");
    assert!(
        finding.message.contains("`walls[0]`: 2 of \"north\"'s 2 vines")
            && finding.message.contains("g/moved.zone.ron"),
        "{}",
        finding.message
    );
    assert!(!finding.fails(), "a warning");
}

/// `fbx-set-name` (M6 C13): a set named near one the FBX importer reads by name, or one of those names on the
/// other kind of set, is a warning naming the mesh, the set and the name to give it; the right names aren't.
/// `fbx-srgb-ids`: a mesh whose IDs sRGB could have made is a warning too.
#[test]
fn an_fbx_set_named_near_the_anime_datas_is_a_warning() {
    use crate::import::fbx::tests::{layer, layered_triangle};
    let tree = Tree::new("fbx_set_name");
    let colors = |name: &str| layer("LayerElementColor", 0, name, "Colors", &[1.0, 1.0, 1.0, 1.0].repeat(3));
    let uvs = |name: &str| layer("LayerElementUV", 0, name, "UV", &[0.0; 6]);
    let fbx = ImportSettings::Fbx(MeshSettings::default());
    let right = format!("{}{}", colors("sapphire_data"), uvs("_OUTLINE_NORMAL"));
    tree.source("right.fbx", &layered_triangle(&right), fbx.clone(), None);
    let near = format!(
        "{}{}",
        colors("Sapphire_Data"),
        layer("LayerElementColor", 1, "_OUTLINE_NORMAL", "Colors", &[1.0; 12])
    );
    tree.source("near.fbx", &layered_triangle(&near), fbx.clone(), None);
    tree.source("broken.fbx", b"not an FBX", fbx.clone(), None);
    let fours =
        layer("LayerElementColor", 0, "_MATERIAL_ID", "Colors", &[4.0 / 7.0, 0.0, 0.0, 1.0].repeat(3));
    tree.source("fours.fbx", &layered_triangle(&fours), fbx, None);
    let report = tree.check();
    let found: BTreeMap<&str, Vec<&str>> = report
        .findings
        .iter()
        .filter(|finding| finding.rule == Rule::FbxSetName)
        .fold(BTreeMap::new(), |mut found, finding| {
            found.entry(finding.source.as_str()).or_default().push(finding.message.as_str());
            found
        });
    assert_eq!(found.keys().copied().collect::<Vec<_>>(), ["broken.fbx", "near.fbx"], "{report}");
    let near = &found["near.fbx"];
    assert_eq!(near.len(), 2, "{near:?}");
    assert!(
        near.iter().any(|m| m.contains("color set `Sapphire_Data`") && m.contains("exactly `sapphire_data`")),
        "{near:?}"
    );
    assert!(near.iter().any(|m| m.contains("UV set named `_OUTLINE_NORMAL`, not a color set")), "{near:?}");
    assert!(found["broken.fbx"][0].contains("can't be read"), "{:?}", found["broken.fbx"]);
    assert!(report.findings.iter().filter(|f| f.rule == Rule::FbxSetName).all(|f| !f.fails()), "warnings");
    let srgb: Vec<(&str, bool)> = report
        .findings
        .iter()
        .filter(|finding| finding.rule == Rule::FbxSrgbIds)
        .map(|finding| (finding.source.as_str(), finding.fails()))
        .collect();
    assert_eq!(srgb, [("fours.fbx", false)], "{report}");
}

/// `lod-names` (M6 C14): a source with nodes at authored levels, by name or level group, whose sidecar doesn't ask
/// for authored LODs is a warning naming the levels and the sidecar's field; one that asks, or has none, isn't.
#[test]
fn levels_a_sidecar_doesnt_ask_for_are_a_warning() {
    let tree = Tree::new("lod_names");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/levels");
    let glb = fs::read(fixtures.join("levelled_limb.glb")).unwrap();
    let fbx = fs::read(fixtures.join("levelled_limb.fbx")).unwrap();
    let plain = MeshSettings::default();
    let authored =
        MeshSettings { lods: crate::optimize::LodSettings::authored(1), ..MeshSettings::default() };
    tree.source("named.glb", &glb, ImportSettings::Gltf(plain.clone()), None);
    tree.source("grouped.fbx", &fbx, ImportSettings::Fbx(plain.clone()), None);
    tree.source("asked.glb", &glb, ImportSettings::Gltf(authored), None);
    tree.source("single.glb", &crate::samples::mannequin_glb(), ImportSettings::Gltf(plain), None);
    let report = tree.check();
    let found: BTreeMap<&str, &str> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::LodNames)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    assert_eq!(found.keys().copied().collect::<Vec<_>>(), ["grouped.fbx", "named.glb"], "{report}");
    for message in found.values() {
        assert!(
            message.contains("levels [0, 1, 2]") && message.contains("`lods: (authored: true)`"),
            "{message}"
        );
    }
    assert!(report.findings.iter().filter(|f| f.rule == Rule::LodNames).all(|f| !f.fails()), "warnings");
}

/// `lod-names` on an FBX whose level group sits inside another (`fixtures/levels/nested_level_group.fbx`): its
/// sidecar doesn't ask, so the cook draws every level together, and the warning names both groups and why.
#[test]
fn a_level_group_inside_another_is_a_warning_naming_both() {
    let tree = Tree::new("lod_names_nested");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/levels");
    let nested = fs::read(fixtures.join("nested_level_group.fbx")).unwrap();
    tree.source("nested.fbx", &nested, ImportSettings::Fbx(MeshSettings::default()), None);
    let report = tree.check();
    let found: Vec<(&str, &str, bool)> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::LodNames)
        .map(|finding| (finding.source.as_str(), finding.message.as_str(), finding.fails()))
        .collect();
    let [(source, message, fails)] = found[..] else { panic!("one finding: {report}") };
    assert_eq!((source, fails), ("nested.fbx", false), "a warning: {report}");
    assert!(
        message.contains("its level groups don't read")
            && message.contains("level group Limb_LODGroup is inside level group Character_LODGroup"),
        "{message}"
    );
}

/// A lone far level (`Rock_LOD1` alone) draws alone, and isn't warned of; a node named near a level (`_lod1`) is
/// read as LOD0, and is, asked or not.
#[test]
fn a_lone_level_is_no_warning_and_a_near_miss_is() {
    use crate::gltf_writer::{Geometry, GltfWriter};

    let scene = |names: &[&str]| {
        let mut writer = GltfWriter::default();
        for (at, name) in (0..).zip(names) {
            let x = at as f32;
            let triangle = Geometry {
                positions: vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                ..Geometry::default()
            };
            let mesh = writer.add_mesh(name, &[(&triangle, None)]);
            let node = writer.add_node(serde_json::json!({ "name": name, "mesh": mesh }));
            writer.add_root(node);
        }
        writer.to_glb()
    };
    let tree = Tree::new("lod_names_lone");
    let plain = MeshSettings::default();
    let authored =
        MeshSettings { lods: crate::optimize::LodSettings::authored(1), ..MeshSettings::default() };
    tree.source("lone.glb", &scene(&["Rock_LOD1"]), ImportSettings::Gltf(plain.clone()), None);
    tree.source("lower.glb", &scene(&["Rock", "Rock_lod1"]), ImportSettings::Gltf(plain), None);
    tree.source(
        "asked.glb",
        &scene(&["Rock", "Rock_Lod1", "Rock_LOD1"]),
        ImportSettings::Gltf(authored),
        None,
    );
    let report = tree.check();
    let found: BTreeMap<&str, &str> = (report.findings.iter())
        .filter(|finding| finding.rule == Rule::LodNames)
        .map(|finding| (finding.source.as_str(), finding.message.as_str()))
        .collect();
    assert_eq!(found.keys().copied().collect::<Vec<_>>(), ["asked.glb", "lower.glb"], "{report}");
    assert!(!found["lower.glb"].contains("more like it"), "{report}");
    assert!(found["lower.glb"].contains("node `Rock_lod1` is read as LOD0"), "{report}");
    assert!(found["asked.glb"].contains("node `Rock_Lod1` is read as LOD0"), "{report}");
}

/// `gltf-instancing`: a glTF node with `EXT_mesh_gpu_instancing` draws its mesh once, so the instances the
/// importer drops are a warning naming the node and counting them. A file that requires the extension is refused.
#[test]
fn instances_a_gltf_draws_on_the_gpu_are_a_warning() {
    let scene = |instanced: bool, required: bool| {
        let triangle = Geometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..Geometry::default()
        };
        let mut writer = GltfWriter::default();
        let mesh = writer.add_mesh("Blade", &[(&triangle, None)]);
        for (name, count) in [("Meadow", 5), ("Verge", 2)] {
            let mut node = json!({ "name": name, "mesh": mesh });
            if instanced {
                let moves = writer.add_floats("VEC3", &vec![1.0; count * 3]);
                node["extensions"] =
                    json!({ "EXT_mesh_gpu_instancing": { "attributes": { "TRANSLATION": moves } } });
                writer.use_extension("EXT_mesh_gpu_instancing");
            }
            let node = writer.add_node(node);
            writer.add_root(node);
        }
        let mut document = writer.document(None);
        if required {
            document["extensionsRequired"] = json!(["EXT_mesh_gpu_instancing"]);
        }
        crate::gltf_writer::glb(&document, writer.bin())
    };
    let tree = Tree::new("gltf_instancing");
    let gltf = ImportSettings::Gltf(MeshSettings::default());
    tree.source("plain.glb", &scene(false, false), gltf.clone(), None);
    tree.source("instanced.glb", &scene(true, false), gltf, None);
    let report = tree.check();
    let found: Vec<(&str, &str, bool)> = (report.findings.iter())
        .filter(|finding| finding.rule.name() == "gltf-instancing")
        .map(|finding| (finding.source.as_str(), finding.message.as_str(), finding.fails()))
        .collect();
    let [(source, message, fails)] = found[..] else { panic!("one finding: {report}") };
    assert_eq!((source, fails), ("instanced.glb", false), "a warning: {report}");
    assert!(message.contains("7 instances") && message.contains("`Meadow`"), "{message}");

    let refused = gltf::import_slice(&scene(true, true), None).expect_err("required");
    let why = crate::refusal::chain(&refused);
    assert!(why.contains("EXT_mesh_gpu_instancing") && why.contains("extensionsRequired"), "{why}");
}

/// `fbx-transparency-texture`: a texture on an FBX material's transparency isn't read, so it's a warning naming
/// the material and the texture. One on its color alone isn't.
#[test]
fn a_texture_on_an_fbx_transparency_is_a_warning() {
    use crate::import::fbx::tests::material_triangle;
    let tree = Tree::new("fbx_transparency");
    let texture = "\tTexture: 300, \"Texture::Cutout\", \"\" {\n\t\tType: \"TextureVideoClip\"\n\
                   \t\tVersion: 202\n\t\tFileName: \"cutout.png\"\n\t\tRelativeFilename: \"cutout.png\"\n\t}\n";
    let fbx = ImportSettings::Fbx(MeshSettings::default());
    for (file, properties) in [
        ("color.fbx", &["DiffuseColor"][..]),
        ("maya.fbx", &["TransparentColor"][..]),
        ("blender.fbx", &["DiffuseColor", "TransparencyFactor"][..]),
    ] {
        let connections: String =
            properties.iter().map(|property| format!("\tC: \"OP\",300,200, \"{property}\"\n")).collect();
        tree.source(file, &material_triangle("", texture, &connections), fbx.clone(), None);
    }
    let report = tree.check();
    let found: Vec<(&str, &str, bool)> = (report.findings.iter())
        .filter(|finding| finding.rule.name() == "fbx-transparency-texture")
        .map(|finding| (finding.source.as_str(), finding.message.as_str(), finding.fails()))
        .collect();
    let sources: Vec<&str> = found.iter().map(|&(source, ..)| source).collect();
    assert_eq!(sources, ["blender.fbx", "maya.fbx"], "{report}");
    for (_, message, fails) in found {
        assert!(!fails && message.contains("material Cloth") && message.contains("`cutout`"), "{message}");
    }
}

/// `texture-wrap`: every material map repeats, so a texture its file clamps or mirrors draws differently where the
/// UVs leave 0 to 1, and only there: a warning naming the material, the texture and the axis.
#[test]
fn a_clamped_or_mirrored_texture_past_its_edge_is_a_warning() {
    const CLAMP: u32 = 33071;
    const MIRROR: u32 = 33648;
    const REPEAT: u32 = 10497;
    // A triangle whose U runs from 0 to `u` and V from 0 to 1.
    let glb = |wrap_s: u32, wrap_t: u32, u: f32| {
        let triangle = Geometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            uvs: vec![[0.0, 0.0], [u, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            ..Geometry::default()
        };
        let mut writer = GltfWriter::default();
        let source = writer.add_image("trim", "image/png", &samples::png(4, |_, _| [255; 4]));
        let sampler = writer.add_sampler(json!({ "wrapS": wrap_s, "wrapT": wrap_t }));
        let texture = writer.add_texture(json!({ "source": source, "sampler": sampler }));
        let material = writer.add_material(json!({
            "name": "Cloth",
            "pbrMetallicRoughness": { "baseColorTexture": { "index": texture } },
        }));
        let mesh = writer.add_mesh("Plate", &[(&triangle, Some(material))]);
        let node = writer.add_node(json!({ "name": "Plate", "mesh": mesh }));
        writer.add_root(node);
        writer.to_glb()
    };
    // The same in FBX, whose wrap modes are 0 to repeat and 1 to clamp.
    let fbx = |wrap_u: u32, u: f64| {
        let uvs = fbx::tests::layer("LayerElementUV", 0, "map1", "UV", &[0.0, 0.0, u, 0.0, 0.0, 1.0]);
        let objects = format!(
            "\tGeometry: 101, \"Geometry::Plate\", \"Mesh\" {{\n\
             \t\tVertices: *9 {{ a: 0,0,0,1,0,0,0,1,0 }}\n\
             \t\tPolygonVertexIndex: *3 {{ a: 0,1,-3 }}\n{uvs}\t}}\n\
             \tModel: 100, \"Model::Plate\", \"Mesh\" {{\n\t\tVersion: 232\n\t}}\n\
             \tMaterial: 200, \"Material::Cloth\", \"\" {{\n\t\tVersion: 102\n\t\tShadingModel: \"phong\"\n\t}}\n\
             \tTexture: 300, \"Texture::Trim\", \"\" {{\n\t\tType: \"TextureVideoClip\"\n\t\tVersion: 202\n\
             \t\tFileName: \"trim.png\"\n\t\tRelativeFilename: \"trim.png\"\n\
             \t\tProperties70:  {{\n\t\t\tP: \"WrapModeU\", \"enum\", \"\", \"\",{wrap_u}\n\t\t}}\n\t}}\n"
        );
        let connections = "\tC: \"OO\",100,0\n\tC: \"OO\",101,100\n\tC: \"OO\",200,100\n\
                           \tC: \"OP\",300,200, \"DiffuseColor\"\n";
        fbx::tests::ascii_fbx(fbx::tests::Y_UP, 100.0, &objects, connections)
    };
    // The sample's skin, whose UVs run from 0 to 1, clamped, and moved past the edge.
    let vrm = |past: bool| {
        let mut vrm = samples::vrm1();
        let texture = &mut vrm.document["textures"][samples::image::ALBEDO];
        texture["sampler"] = json!(0);
        if past {
            let body = &vrm.document["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"];
            let accessor = vrm.document["accessors"][body.as_u64().unwrap() as usize].clone();
            let view = vrm.document["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize].clone();
            let start =
                view["byteOffset"].as_u64().unwrap_or(0) + accessor["byteOffset"].as_u64().unwrap_or(0);
            vrm.bin[start as usize..][..4].copy_from_slice(&1.5_f32.to_le_bytes());
        }
        vrm.to_glb()
    };
    let tree = Tree::new("texture_wrap");
    let gltf = ImportSettings::Gltf(MeshSettings::default());
    tree.source("clamped.glb", &glb(CLAMP, CLAMP, 2.0), gltf.clone(), None);
    tree.source("mirrored.glb", &glb(MIRROR, REPEAT, 2.0), gltf.clone(), None);
    tree.source("inside.glb", &glb(CLAMP, MIRROR, 1.0), gltf.clone(), None);
    tree.source("other_axis.glb", &glb(REPEAT, CLAMP, 2.0), gltf, None);
    let meshes = ImportSettings::Fbx(MeshSettings::default());
    tree.source("clamped.fbx", &fbx(1, 2.0), meshes.clone(), None);
    tree.source("inside.fbx", &fbx(1, 1.0), meshes.clone(), None);
    tree.source("repeated.fbx", &fbx(0, 2.0), meshes, None);
    let vrms = ImportSettings::Vrm(VrmSettings { version: Some(VrmVersion::V1), ..VrmSettings::default() });
    tree.source("clamped.vrm", &vrm(true), vrms.clone(), None);
    tree.source("inside.vrm", &vrm(false), vrms, None);
    let report = tree.check();
    let found: Vec<(&str, &str, bool)> = (report.findings.iter())
        .filter(|finding| finding.rule.name() == "texture-wrap")
        .map(|finding| (finding.source.as_str(), finding.message.as_str(), finding.fails()))
        .collect();
    let sources: Vec<&str> = found.iter().map(|&(source, ..)| source).collect();
    assert_eq!(sources, ["clamped.fbx", "clamped.glb", "clamped.vrm", "mirrored.glb"], "{report}");
    for (source, message, fails) in found {
        let (material, texture, wrap) = match source {
            "mirrored.glb" => ("material Cloth", "`trim`", "mirrored in U"),
            "clamped.vrm" => ("material Skin", "`body_albedo`", "clamped in U"),
            _ => ("material Cloth", "`trim`", "clamped in U"),
        };
        assert!(
            !fails && [material, texture, wrap].iter().all(|part| message.contains(part)),
            "{source}: {message}"
        );
        assert!(!message.contains("in V"), "{source}: {message}");
    }
}

/// `unlit-emission`: a material with no emission of its own draws none, so an expression that sets one shows nothing
/// there. A warning naming both, for the file's expressions and the sidecar's, by the document bound to the slot
/// where there is one.
#[test]
fn an_expression_on_a_material_with_no_emission_is_a_warning() {
    let vrm = |target: [f32; 4], own: [f32; 3]| {
        let mut vrm = samples::vrm1();
        vrm.document["extensions"]["VRMC_vrm"]["expressions"]["custom"]["sparkle"]["materialColorBinds"] =
            json!([{ "material": samples::material::SKIN, "type": "emissionColor", "targetValue": target }]);
        vrm.document["materials"][samples::material::SKIN]["emissiveFactor"] = json!(own);
        vrm.to_glb()
    };
    let (white, black) = ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]);
    let tree = Tree::new("unlit_emission");
    let map = tree.texture("skin.png", 4, MaxSize::NONE, None);
    let unlit = tree.material("unlit.material.ron", map);
    let lit = {
        let mut document =
            AnimeCharacterMaterial { base_color_map: Some(map), ..AnimeCharacterMaterial::default() };
        document.regions[0].emission = [0.001; 3];
        let text = AnyMaterialDocument::AnimeCharacter(document).to_ron().unwrap();
        let importer = ImportSettings::for_source(Path::new("lit.material.ron")).unwrap();
        tree.source("lit.material.ron", text.as_bytes(), importer, None)
    };
    let bound = |document: Option<AssetId>| {
        let mut settings = VrmSettings { version: Some(VrmVersion::V1), ..VrmSettings::default() };
        settings.mesh.materials.extend(document.map(|id| ("Skin".to_owned(), id)));
        settings
    };
    let sidecar = {
        let blush = vrm::SidecarExpression {
            name: "embers".to_owned(),
            material_colors: vec![vrm::SidecarColorBind {
                material: "Skin".to_owned(),
                color: "emissionColor".to_owned(),
                value: white,
            }],
            ..vrm::SidecarExpression::default()
        };
        VrmSettings { expressions: vec![blush], ..bound(None) }
    };
    for (path, bytes, settings) in [
        ("file.vrm", vrm(white, [0.0; 3]), bound(None)),
        ("file_lit.vrm", vrm(white, [0.01; 3]), bound(None)),
        ("file_black.vrm", vrm(black, [0.0; 3]), bound(None)),
        ("bound.vrm", vrm(white, [0.01; 3]), bound(Some(unlit))),
        ("bound_lit.vrm", vrm(white, [0.0; 3]), bound(Some(lit))),
        ("sidecar.vrm", vrm(black, [0.0; 3]), sidecar),
    ] {
        tree.source(path, &bytes, ImportSettings::Vrm(settings), None);
    }
    let report = tree.check();
    let found: Vec<(&str, &str, bool)> = (report.findings.iter())
        .filter(|finding| finding.rule.name() == "unlit-emission")
        .map(|finding| (finding.source.as_str(), finding.message.as_str(), finding.fails()))
        .collect();
    let sources: Vec<&str> = found.iter().map(|&(source, ..)| source).collect();
    assert_eq!(sources, ["bound.vrm", "file.vrm", "sidecar.vrm"], "{report}");
    for (source, message, fails) in found {
        let expression = if source == "sidecar.vrm" { "\"embers\"" } else { "\"sparkle\"" };
        let whose = if source == "bound.vrm" { "the document" } else { "in the file" };
        assert!(
            !fails && [expression, "\"Skin\"", whose].iter().all(|part| message.contains(part)),
            "{source}: {message}"
        );
    }
}
