//! A zone's props through a whole cook (M7 D3b): their kinds read from their own documents, what recooks on a save, and
//! what the zone's geometry refuses. What the document and the cooked bytes refuse are `sapphire_zone`'s tests.

use std::collections::BTreeSet;

use sapphire_zone::terrain::CellRange;
use sapphire_zone::{Grid, PropShape};

use super::clip_tests::{Tree, by_id};
use super::zone_tests::{BLOCK, LAMP, STONE, WOOD, ZONE, assembly_text, chain, placements, read_zone};
use super::zone_tests::{tree, write_zone, zone_text};
use super::*;
use crate::terrain;

const KEG: AssetId = AssetId::from_bytes([0x71; 16]);
const BALL: AssetId = AssetId::from_bytes([0x72; 16]);
const COLLIDERS: AssetId = AssetId::from_bytes([0x73; 16]);

/// A box `size` metres a side about its origin, cooked as a mesh of its own.
fn draw(tree: &Tree, name: &str, id: AssetId, size: f32) {
    let place = format!(r##"(piece: "#box", scale: {size:?}, slot: Some("stone"))"##);
    let path =
        tree.write(&format!("prefabs/{name}.assembly.ron"), assembly_text(&["stone"], &place).as_bytes());
    let mut settings = MeshSettings::default();
    settings.materials.insert("stone".to_owned(), STONE);
    tree.sidecar(&path, id, ImportSettings::Assembly(settings));
}

fn kind(mesh: AssetId, shape: &str, more: &str) -> String {
    format!(
        r##"(type: "sapphire::zone::PropKind", version: 1, data: (mesh: "{mesh}", shape: {shape}, mass: 20.0{more}))"##
    )
}

const KEG_SHAPE: &str = "Box(half_extents: (0.5, 0.5, 0.5))";

/// Everything a prop may name: a keg a metre a side and a ball of 0.4 m.
fn prop_tree(name: &str) -> Tree {
    let tree = tree(name);
    draw(&tree, "keg", KEG, 1.0);
    draw(&tree, "ball", BALL, 0.4);
    tree.write("props/keg.prop.ron", kind(KEG, KEG_SHAPE, r#", surface: Some("wood")"#).as_bytes());
    tree.write("props/ball.prop.ron", kind(BALL, "Sphere(radius: 0.2)", ", light: true").as_bytes());
    tree
}

/// A floor whose top is at 0, and a block of 2 m about (`x`, 0, 5), under any groups.
fn write_colliders(tree: &Tree, x: f32, groups: &str) {
    let text = format!(
        r##"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [
            (name: "ground", shape: Box(half_extents: (32.0, 0.5, 32.0)), position: (0.0, -0.5, 0.0)),
            (name: "block", shape: Box(half_extents: (1.0, 1.0, 1.0)), position: ({x:?}, 0.0, 5.0){groups}),
        ]))"##
    );
    let path = tree.write("zone.colliders.ron", text.as_bytes());
    tree.sidecar(&path, COLLIDERS, ImportSettings::Colliders(Default::default()));
}

fn keg(name: &str, at: &str) -> String {
    format!(r#"(name: "{name}", kind: "props/keg.prop.ron", position: {at})"#)
}

fn ball(name: &str, at: &str) -> String {
    keg(name, at).replace("keg.prop", "ball.prop")
}

fn on_the_floor(props: &[String]) -> String {
    format!(r##"colliders: Some("{COLLIDERS}"), {} props: [{}],"##, placements(), props.join(", "))
}

/// The refusal of a cook of `data`, which must blame prop `index` by `said`.
fn refusal(tree: &Tree, data: &str, said: &[&str]) {
    let zone = tree.content().join("town.zone.ron");
    tree.write_at(&zone, zone_text(data).as_bytes());
    let text = chain(&tree.try_cook(false).expect_err(said[0]));
    for said in said {
        assert!(text.contains(said), "`{text}` must say {said}");
    }
}

/// Which of the zone's own outputs a cook wrote.
fn cooked(report: &CookReport) -> Vec<AssetId> {
    let wrote = report.assets.iter().filter(|asset| asset.status == CookStatus::Cooked);
    wrote.map(|asset| asset.id).collect()
}

/// Each prop cooks flat from its kind, what the solver needs in one half and its mesh and surface in the other. A
/// saved kind cooks the zone again and nothing else, and every zone that names it.
#[test]
fn props_cook_flat_and_recook_with_their_kind() {
    let tree = prop_tree("zone-props");
    write_colliders(&tree, 5.0, "");
    let props = [keg("a", "(0.0, 0.5, 0.0)"), ball("b", "(0.0, 1.2, 0.0)"), keg("c", "(2.0, 0.5, 0.0)")];
    write_zone(&tree, &on_the_floor(&props));
    let second = AssetId::from_bytes([0x74; 16]);
    let other = tree.write("yard.zone.ron", zone_text(&on_the_floor(&props[..1])).as_bytes());
    tree.sidecar(&other, second, ImportSettings::Zone(zone::ZoneSettings::default()));
    let bytes = read_zone(&tree.cook());
    let read = Zone::read(&bytes).unwrap();
    let (props, looks) = (&read.simulation.props, &read.presentation.props);
    assert_eq!((props.len(), looks.len()), (3, 3));
    for (prop, look) in props.iter().zip(looks.iter()) {
        let (shape, mesh, light, surface) = match prop.name.as_str() {
            "b" => (PropShape::Sphere { radius: 0.2 }, BALL, true, None),
            _ => (PropShape::Box { half_extents: [0.5; 3] }, KEG, false, Some("wood")),
        };
        assert_eq!((prop.shape(), prop.light, prop.mass.to_native()), (shape, light, 20.0), "{}", prop.name);
        assert_eq!((look.mesh, look.surface.as_deref()), (mesh, surface), "{}", prop.name);
    }

    assert_eq!(cooked(&tree.cook()), [], "nothing changed");
    tree.write("props/ball.prop.ron", kind(BALL, "Sphere(radius: 0.21)", "").as_bytes());
    assert_eq!(cooked(&tree.cook()), [ZONE], "only a zone that names it");
    tree.write("props/keg.prop.ron", kind(KEG, KEG_SHAPE, ", friction: 0.7").as_bytes());
    let report = tree.cook();
    assert_eq!(cooked(&report).into_iter().collect::<BTreeSet<_>>(), BTreeSet::from([ZONE, second]));
    let bytes = read_zone(&report);
    let read = Zone::read(&bytes).unwrap();
    let keg = read.simulation.props.iter().find(|prop| prop.name == "a").unwrap();
    assert_eq!(keg.friction.to_native(), 0.7);
}

/// A zone with none keeps its key's dependencies, so nothing here cooks it again.
#[test]
fn a_zone_without_props_doesnt_cook_for_one() {
    let tree = prop_tree("zone-props-none");
    write_colliders(&tree, 5.0, "");
    write_zone(&tree, &on_the_floor(&[]));
    tree.cook();
    write_colliders(&tree, 6.0, "");
    tree.write("props/keg.prop.ron", b"not a kind");
    assert!(!cooked(&tree.cook()).contains(&ZONE));
}

#[test]
fn a_prop_that_starts_inside_something_or_over_nothing_is_refused() {
    let tree = prop_tree("zone-props-place");
    write_colliders(&tree, 5.0, "");
    let zone = write_zone(&tree, &on_the_floor(&[]));
    // Against the block's side, on its top, on another prop, stood on an edge, and half a centimetre into another.
    let good = [
        keg("a", "(3.5, 0.5, 5.0)"),
        keg("b", "(5.0, 1.5, 5.0)"),
        ball("c", "(5.0, 2.2, 5.0)"),
        keg("d", "(-3.0, 0.72, 0.0), rotation: Some((45.0, 0.0, 0.0))"),
        keg("e", "(2.505, 0.5, 5.0)"),
    ];
    tree.write_at(&zone, zone_text(&on_the_floor(&good)).as_bytes());
    tree.cook();

    let refused = |prop: String, said: &[&str]| {
        refusal(&tree, &on_the_floor(&[good[0].clone(), prop]), said);
    };
    refused(
        keg("sunk", "(0.0, 0.4, 0.0)"),
        &["`props[1].position`", "prop `sunk`", "inside collider `ground`"],
    );
    refused(
        keg("walled", "(5.0, 0.5, 6.0)"),
        &["`props[1].position`", "prop `walled`", "inside collider `block`"],
    );
    refused(keg("two", "(3.4, 0.6, 5.0)"), &["`props[1].position`", "prop `two`", "inside prop `a`"]);
    refused(keg("near", "(2.515, 0.5, 5.0)"), &["prop `near`", "inside prop `a`"]);
    refused(
        keg("high", "(0.0, 1.6, 0.0)"),
        &["`props[1].position`", "prop `high`", "nothing within 1 m under it"],
    );
    refused(keg("out", "(40.0, 0.5, 0.0)"), &["prop `out`", "nothing within 1 m under it"]);
    // Two that hold each other up over nothing are each over nothing but for the upper.
    let pair = [keg("lower", "(40.0, 0.5, 0.0)"), keg("upper", "(40.0, 1.5, 0.0)")];
    refusal(&tree, &on_the_floor(&pair), &["prop `lower`", "nothing within 1 m under it"]);

    // The scenery moves and the prop doesn't: the zone cooks again for it, and refuses. What isn't solid to a body
    // isn't in the way.
    tree.write_at(&zone, zone_text(&on_the_floor(&good[..1])).as_bytes());
    tree.cook();
    write_colliders(&tree, 4.0, ", groups: [CameraBlocker]");
    tree.cook();
    write_colliders(&tree, 4.0, "");
    let text = chain(&tree.try_cook(false).expect_err("a block moved onto it"));
    assert!(text.contains("prop `a`") && text.contains("inside collider `block`"), "`{text}`");
}

#[test]
fn a_kind_that_doesnt_read_or_fit_its_mesh_is_refused_by_the_prop_that_names_it() {
    let tree = prop_tree("zone-props-kind");
    write_colliders(&tree, 5.0, "");
    let props = on_the_floor(&[ball("a", "(0.0, 0.2, 0.0)"), keg("b", "(2.0, 0.5, 0.0)")]);
    write_zone(&tree, &props);
    tree.cook();
    let refused = |text: &str, said: &[&str]| {
        tree.write("props/keg.prop.ron", text.as_bytes());
        refusal(&tree, &props, said);
    };
    refused("nonsense", &["`props[1].kind`", "keg.prop.ron", "doesn't read as a prop kind"]);
    refused(&kind(KEG, "Sphere(radius: 190.0)", ""), &["`props[1].kind`", "`shape`", "190"]);
    refused(&kind(WOOD, KEG_SHAPE, ""), &["`props[1].kind`", "static mesh"]);
    refused(&kind(LAMP, KEG_SHAPE, ""), &["`props[1].kind`", "static mesh"]);
    // It isn't a mesh of its own: its sidecar cooks none.
    refused(&kind(BLOCK, "Box(half_extents: (1.0, 1.0, 1.0))", ""), &["`props[1].kind`", "static mesh"]);
    let tall = kind(KEG, "Box(half_extents: (0.5, 0.6, 0.5))", "");
    refused(&tall, &["`props[1].kind`", "keg.prop.ron", "600.0 mm", "500.0 mm", "−Y"]);

    fs::remove_file(tree.content().join("props/keg.prop.ron")).unwrap();
    refusal(&tree, &props, &["`props[1].kind`", "keg.prop.ron", "can't be read"]);

    // The mesh grows and the shape doesn't: the zone cooks again for it, and refuses.
    tree.write("props/keg.prop.ron", kind(KEG, KEG_SHAPE, "").as_bytes());
    tree.cook();
    draw(&tree, "keg", KEG, 1.2);
    let text = chain(&tree.try_cook(false).expect_err("a mesh grown alone"));
    assert!(text.contains("`props[1].kind`") && text.contains("600.0 mm"), "`{text}`");
}

/// Frozen water bears a prop, as it bears a body, and water that isn't doesn't.
#[test]
fn a_prop_stands_on_ice() {
    let tree = prop_tree("zone-props-ice");
    let on = |surface: &str, y: f32| {
        let outline = "[(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)]";
        format!(
            r#"water: [(name: "pond", shape: Lake(outline: {outline}, height: 1.0){surface})], props: [{}],"#,
            keg("a", &format!("(3.0, {y:?}, 3.0)"))
        )
    };
    write_zone(&tree, &on(", surface: Frozen", 1.5));
    tree.cook();
    refusal(&tree, &on(", surface: Frozen", 1.3), &["prop `a`", "inside the ice of `pond`"]);
    refusal(&tree, &on("", 1.5), &["prop `a`", "nothing within 1 m under it"]);
}

/// Terrain is ground to a prop at the height its field has there, and one buried in it has nothing under it.
#[test]
fn a_prop_stands_on_terrain() {
    let tree = prop_tree("zone-props-terrain");
    let cells = CellRange { min: [0, 0], max: [1, 1] };
    let files = terrain::generate("hills", Grid { cell_size: 16.0 }, cells).unwrap();
    terrain::write(&tree.content().join("ground"), &files).unwrap();
    let document = files.iter().find(|file| file.path.ends_with(".terrain.ron")).unwrap().sidecar.0;
    let on = |props: &str| format!(r#"terrain: Some("{document}"), props: [{props}],"#);
    write_zone(&tree, &on(""));
    let bytes = read_zone(&tree.cook());
    let field = Zone::read(&bytes).unwrap().simulation.terrain.as_ref().unwrap();
    let (x, z) = (19.3, 7.6);
    let ground = field.height_at(x, z).expect("no hole there");
    // A ball at rest on a slope is a little over it, and what's asked of it is only to be near.
    let at = |over: f32| on(&ball("a", &format!("({x:?}, {:?}, {z:?})", ground + over)));
    let zone = tree.content().join("town.zone.ron");
    for over in [0.25, 1.0] {
        tree.write_at(&zone, zone_text(&at(over)).as_bytes());
        assert_eq!(by_id(&tree.cook(), ZONE).status, CookStatus::Cooked);
    }
    refusal(&tree, &at(0.1), &["prop `a`", "inside the terrain"]);
    refusal(&tree, &at(-0.1), &["prop `a`", "inside the terrain"]);
    refusal(&tree, &at(-2.0), &["prop `a`", "nothing within 1 m under it"]);
    refusal(&tree, &at(2.0), &["prop `a`", "nothing within 1 m under it"]);
}
