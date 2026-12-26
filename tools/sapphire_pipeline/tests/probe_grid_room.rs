//! Every probe grid a cook made has the room its lookups need inside its box (M6 E3a): every lookup of a
//! surface inside a grid's authored bounds, at the shader's normal and view biases, lands a cell at least
//! inside the faces of the bricks it cooked ([`reach`]), so it never fades into the hemisphere at the
//! grid's edge.
//!
//! It reads the cooks on disk: the shipped content's (`target/content/loose/<cook>/`, from `cargo xtask
//! content`) and the benchmark's `ci` preset's (`target/bench/ci/loose/<cook>/`, from `cargo xtask
//! bench-content` with each `--cook`), each where its index is, with each grid's document and the meshes, materials
//! and maps it names, as the cook read them. So it is ignored until a cook has run: `cargo test -p
//! sapphire_pipeline --test probe_grid_room -- --ignored` after one. A cook from before the box grew fails
//! it, so cook again first. It names the grids it expects: the content's three must be in each cook, and
//! the benchmark's two in each of its cooks that exists.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use glam::Vec3;
use sapphire_assets::AssetId;
use sapphire_assets::probes::{BRICK_CELLS, ProbeGrid};
use sapphire_pipeline::cache::{CacheKey, Stage};
use sapphire_pipeline::cook::Cook;
use sapphire_pipeline::index::{self, AssetIndex};
use sapphire_pipeline::meta::{self, ImportSettings};
use sapphire_pipeline::probes::bake::margin::reach;
use sapphire_pipeline::probes::{self, PlacedMesh, ProbeInput};
use sapphire_pipeline::sources::Sources;

fn workspace(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

/// What the cook knew of an indexed asset: its source, its sidecar's importer, whether it's a mesh and
/// its cooked file.
struct Known {
    source: PathBuf,
    settings: ImportSettings,
    mesh: bool,
    cooked: PathBuf,
}

/// The grids each tree must cook, by source.
const CONTENT_GRIDS: [&str; 3] = [
    "samples/environment/courtyard.probes.ron",
    "zones/lantern_ward/lantern_ward.probes.ron",
    "zones/proving_hub/proving_hub.probes.ron",
];
const BENCH_GRIDS: [&str; 2] = ["district/district.probes.ron", "nature/nature.probes.ron"];

/// A cooked grid's room inside its box.
struct Room {
    /// How far each face of its cooked box stands past where its lookups need it ([`reach`]), at least 0
    /// when it has the room: −x, −y, −z, +x, +y, +z.
    faces: [f32; 6],
    spacing: f32,
    /// What it holds, for the log.
    probes: usize,
    bricks: usize,
}

/// Each grid's room in the cook at `loose` (sources under `sources`), by source; `None` without the
/// cook's index.
fn rooms(sources: &Path, loose: &Path, cook: Cook) -> Option<BTreeMap<String, Room>> {
    let index = AssetIndex::read(&loose.join(index::FILE_NAME)).ok()?;
    let known: BTreeMap<AssetId, Known> = index
        .assets
        .iter()
        .filter_map(|(&id, asset)| {
            let source = sources.join(&asset.source);
            let settings = meta::read(&meta::sidecar_path(&source)).ok()?.importer;
            let cooked = loose.join(&asset.output);
            Some((id, Known { source, settings, mesh: asset.kind == "mesh", cooked }))
        })
        .collect();
    // The bake reads a mesh's cooked file, never its key.
    let key = CacheKey::parsed(&blake3::hash(b""), Stage { name: "probe grid room", version: 1 });
    let files = Sources::default();
    let slots = probes::MeshSlots::default();
    let input = |id: AssetId| {
        known.get(&id).map(|known| ProbeInput {
            source: &known.source,
            files: &files,
            slots: &slots,
            output_hash: None,
            settings: &known.settings,
            mesh: known.mesh,
            cooked: Some((known.cooked.as_path(), key)),
        })
    };
    let mut rooms = BTreeMap::new();
    for asset in index.assets.values().filter(|asset| asset.source.ends_with(probes::SOURCE_SUFFIX)) {
        let document = probes::read(&fs::read(sources.join(&asset.source)).expect("the grid's document"))
            .expect("it reads");
        let placed: Vec<PlacedMesh> = document.meshes.iter().map(PlacedMesh::from).collect();
        let scene = probes::scene(&placed, &input).expect("the grid's meshes as they cooked");
        let settings = probes::settings(&document, cook);
        let bytes = fs::read(loose.join(&asset.output)).expect("the cooked grid");
        let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::new();
        aligned.extend_from_slice(&bytes);
        let grid = ProbeGrid::read(&aligned).expect("a grid of this version");
        let spacing = grid.spacing.to_native();
        let origin = Vec3::from(grid.origin());
        let end =
            origin + Vec3::from(grid.bricks().map(|bricks| bricks as f32)) * spacing * BRICK_CELLS as f32;
        let (low, high) = reach(&scene, settings.min, settings.max, spacing).expect("geometry in its bounds");
        let (below, above) = (low - origin, end - high);
        let faces = [below.x, below.y, below.z, above.x, above.y, above.z];
        let room = Room { faces, spacing, probes: grid.probe_count(), bricks: grid.brick_count() };
        rooms.insert(asset.source.clone(), room);
    }
    Some(rooms)
}

#[test]
#[ignore = "reads the cooks on disk: run `cargo xtask content` (and the bench's `ci` cook) first"]
fn every_cooked_grid_has_a_cell_of_room_inside_its_box() {
    // The content must be cooked; the benchmark only where its cook exists.
    let trees = [
        ("content", "target/content/loose", &CONTENT_GRIDS[..], true),
        ("target/bench/ci/sources", "target/bench/ci/loose", &BENCH_GRIDS[..], false),
    ];
    let mut failures = Vec::new();
    for (sources, loose, expected, required) in trees {
        for cook in [Cook::Desktop, Cook::Mobile] {
            let loose = workspace(loose).join(cook.name());
            let Some(rooms) = rooms(&workspace(sources), &loose, cook) else {
                assert!(!required, "no cook's index at {}: run `cargo xtask content`", loose.display());
                eprintln!("skipped {}: no cook's index there", loose.display());
                continue;
            };
            for source in expected.iter().filter(|source| !rooms.contains_key(**source)) {
                failures.push(format!("{} {source}: not in the cook", cook.name()));
            }
            for (source, Room { faces, spacing, probes, bricks }) in rooms {
                let line =
                    format!("{} {source}: {faces:?} past what its lookups need, at {spacing} m", cook.name());
                eprintln!("{line}; {probes} probes in {bricks} bricks");
                // A face grown by whole cells lands where the lookups need it to a few ulps.
                if faces.iter().any(|&room| room < -1e-3 * spacing) {
                    failures.push(line);
                }
            }
        }
    }
    assert!(failures.is_empty(), "a grid missing, or short of room:\n{}", failures.join("\n"));
}
