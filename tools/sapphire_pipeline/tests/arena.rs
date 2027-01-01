//! The arena's colliders against the town they stand in (M2 O5).
//!
//! `content/arena/square.colliders.ron` is written by hand, and the town is an assembly anyone may
//! edit, so nothing but this test connects them. It assembles each placement of the town near the
//! square through the assembly's own code, so it reads the triangles the cook does, and holds the
//! colliders to them both ways:
//!
//! - **Nothing drawn at a character's height is outside every collider,** so moving or adding a
//!   building, a stall or a post leaves no way to walk through it.
//! - **Every face of every collider has something drawn at it,** so moving a building leaves no
//!   invisible wall where it was.
//!
//! The stage plants its trees, so they aren't in the assembly: their colliders are the stage's to
//! check (`crates/sapphire_stage/src/arena.rs`).

use std::fs;
use std::path::{Path, PathBuf};

use glam::Vec3;
use sapphire_colliders::{ColliderDocument, ColliderSet};
use sapphire_pipeline::assembly::{self, Assembly, Detail, Scale};
use sapphire_pipeline::import::gltf;
use sapphire_pipeline::meta::{self, ImportSettings, SourceTree};
use sapphire_pipeline::sources::Sources;

mod support;

use support::{Triangle, Volume, clip_plane, in_band, volumes};

/// How far a collider's face may stand from what's drawn there, or what's drawn from a collider: a
/// little under half a character's radius, past which an invisible wall starts to show.
const TOLERANCE: f32 = 0.12;

/// What a character's capsule reaches from just over the ground: anything drawn here stops a body.
/// Its bottom is over the pavilion's 4 cm stone base, which a body walks onto.
const CHARACTER_BAND: [f32; 2] = [0.1, 1.6];

/// Placements whose origin is outside this, in x and z, aren't near the square.
const NEAR: [[f32; 2]; 2] = [[-26.0, 26.0], [-26.0, 24.0]];

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content")
}

fn town_dir() -> PathBuf {
    content().join("lookdev/town")
}

fn town() -> Assembly {
    let bytes = fs::read(town_dir().join("town.assembly.ron")).expect("the town's document");
    assembly::read(&bytes).expect("it reads")
}

fn colliders() -> ColliderSet {
    let text = fs::read_to_string(content().join("arena/square.colliders.ron")).expect("the document");
    ColliderDocument::from_ron(&text).expect("it reads").cook().expect("it cooks")
}

/// One placement of the town, as the cook would build it alone.
struct Placed {
    /// What messages call it.
    label: String,
    triangles: Vec<Triangle>,
}

/// Every placement near the square, but the paving and lawn, which nothing stands in.
fn placements() -> Vec<Placed> {
    let town = town();
    let dir = town_dir();
    let near = |at: [f32; 3]| {
        (NEAR[0][0]..=NEAR[0][1]).contains(&at[0]) && (NEAR[1][0]..=NEAR[1][1]).contains(&at[2])
    };
    town.place
        .iter()
        .enumerate()
        .filter(|(_, placement)| near(placement.at) && !matches!(placement.name(), "#quad" | "#ground"))
        .map(|(index, placement)| {
            let mut alone = town.clone();
            alone.place = vec![placement.clone()];
            alone.allow_coplanar.clear();
            let mesh = assembly::assemble(&alone, Detail::Full, &mut |file: &str| {
                let path = dir.join(file);
                let bytes = fs::read(&path).expect("the piece");
                Ok(gltf::import_slice(&bytes, gltf::Beside::of(&path, &Sources::default()))
                    .expect("it imports"))
            })
            .expect("it assembles");
            let (triangles, _) = mesh.indices.as_chunks::<3>();
            let triangles = triangles
                .iter()
                .map(|corners| corners.map(|corner| Vec3::from(mesh.vertices[corner as usize].position)))
                .collect();
            let label = format!("place[{index}] {} at {:?}", placement.name(), placement.at);
            Placed { label, triangles }
        })
        .collect()
}

/// **Nothing to walk through:** every point drawn at a character's height, of any placement near the
/// square, lies in some collider, within the tolerance. A moon gate's foot lies in its blocker.
#[test]
fn what_the_town_draws_at_a_characters_height_is_in_a_collider() {
    let set = colliders();
    let volumes: Vec<Volume> = volumes(&set).into_iter().filter(|volume| volume.name != "ground").collect();
    let placements = placements();
    assert!(placements.len() >= 30, "the square's placements: {}", placements.len());
    let mut failures = Vec::new();
    for placed in &placements {
        let mut worst: Option<(f32, Vec3)> = None;
        let mut points = 0_u32;
        for triangle in &placed.triangles {
            for point in in_band(*triangle, CHARACTER_BAND) {
                points += 1;
                let outside = volumes.iter().map(|v| v.outside(point)).fold(f32::INFINITY, f32::min);
                if outside > TOLERANCE && worst.is_none_or(|(most, _)| outside > most) {
                    worst = Some((outside, point));
                }
            }
        }
        assert!(points > 0, "{} draws nothing at a character's height", placed.label);
        if let Some((outside, point)) = worst {
            failures.push(format!("{}: {point} is drawn {outside:.3} m from every collider", placed.label));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// **No invisible walls:** every face of every collider in the world group has something drawn
/// within the tolerance of it, inside the box or just past it. The ground is the paving's, which
/// the next test holds, and the trees are the stage's.
#[test]
fn every_face_of_every_collider_has_something_drawn_at_it() {
    let set = colliders();
    let placements = placements();
    let mut failures = Vec::new();
    let held =
        |volume: &&Volume| volume.world && volume.name != "ground" && !volume.name.starts_with("tree_");
    let volumes = volumes(&set);
    assert!(volumes.iter().filter(held).count() >= 30);
    for volume in volumes.iter().filter(held) {
        let reach = volume.half + Vec3::splat(TOLERANCE);
        let (mut least, mut most) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for triangle in placements.iter().flat_map(|placed| &placed.triangles) {
            let mut polygon: Vec<Vec3> = triangle.iter().map(|&point| volume.local(point)).collect();
            for axis in 0..3 {
                polygon = clip_plane(&polygon, |p| p[axis] + reach[axis]);
                polygon = clip_plane(&polygon, |p| reach[axis] - p[axis]);
            }
            for point in polygon {
                least = least.min(point);
                most = most.max(point);
            }
        }
        for (axis, letter) in ["x", "y", "z"].iter().enumerate() {
            // The ground under a box isn't in these placements: the bottom of what stands on it is.
            let gap_low = least[axis] + volume.half[axis];
            let gap_high = volume.half[axis] - most[axis];
            if gap_low > TOLERANCE {
                failures.push(format!(
                    "{}: its -{letter} face stands {gap_low:.3} m from anything drawn",
                    volume.name
                ));
            }
            if gap_high > TOLERANCE {
                failures.push(format!(
                    "{}: its +{letter} face stands {gap_high:.3} m from anything drawn",
                    volume.name
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The cloth stall is whole for who walks and in parts for what falls. Each part lies in the whole, so
/// nothing stands out of what a walker goes round, and over the counter there's room for a body.
#[test]
fn a_body_can_lean_over_the_cloth_stalls_counter() {
    let set = colliders();
    let volumes = volumes(&set);
    let named = |name: &str| volumes.iter().find(|volume| volume.name == name).expect("a collider");
    let [whole, camera] = [named("block_stall_cloth"), named("camera_stall_cloth")];
    assert_eq!((whole.center, whole.rotation, whole.half), (camera.center, camera.rotation, camera.half));
    let parts: Vec<_> = volumes.iter().filter(|volume| volume.name.starts_with("stall_cloth_")).collect();
    assert_eq!(parts.len(), 5);
    for part in &parts {
        assert!(part.world, "{}", part.name);
        for corner in 0..8 {
            let side = |bit: u32| if corner >> bit & 1 == 0 { -1.0 } else { 1.0 };
            let corner = part.center + part.rotation * (Vec3::new(side(0), side(1), side(2)) * part.half);
            let outside = whole.outside(corner);
            assert!(outside < 0.001, "{}: {corner} is {outside} m out of the stall", part.name);
        }
    }
    let counter = named("stall_cloth_counter");
    let over = counter.center + Vec3::Y * (counter.half.y + 0.5);
    let room = parts.iter().map(|part| part.outside(over)).fold(f32::INFINITY, f32::min);
    assert!(room > 0.4, "{room} m round {over}");
}

/// The ground collider's top is the paving's level, and it reaches past the paving.
#[test]
fn the_ground_is_the_pavings_level() {
    let town = town();
    let paving = town.place.first().expect("the paving comes first");
    assert_eq!(paving.name(), "#quad");
    assert_eq!(paving.at[1], 0.0, "the paving's level");
    let Scale::Axes(scale) = paving.scale else { panic!("the paving is scaled by axis") };
    let set = colliders();
    let volumes = volumes(&set);
    let ground = volumes.iter().find(|volume| volume.name == "ground").expect("a collider");
    assert_eq!(ground.center.y + ground.half.y, paving.at[1]);
    for axis in [0, 2] {
        let edge = paving.at[axis].abs() + scale[axis] * 0.5;
        assert!(ground.half[axis] > edge, "axis {axis}: {} against {edge}", ground.half[axis]);
    }
}

/// A locked cook, as CI runs, needs the document's sidecar: this is what `--locked` reads of it. The
/// spawn points beside it are compiled in, so no importer reads them and they need none.
#[test]
fn a_locked_cook_finds_the_documents_sidecar() {
    let tree = SourceTree::scan(&content().join("arena")).expect("the directory");
    let resolved = meta::resolve(&tree, true).expect("every source has its sidecar");
    let names: Vec<&str> = resolved
        .assets
        .iter()
        .filter_map(|asset| asset.path.file_name().and_then(|name| name.to_str()))
        .collect();
    assert_eq!(names, ["square.colliders.ron"], "the spawn points aren't a source");
    assert!(matches!(resolved.assets[0].meta.importer, ImportSettings::Colliders(_)));
    assert!(resolved.created.is_empty());
    let bytes = fs::read(&resolved.assets[0].path).expect("the document");
    let cooked = sapphire_pipeline::colliders::cook(&bytes).expect("it cooks");
    assert!(!cooked.is_empty());
}
