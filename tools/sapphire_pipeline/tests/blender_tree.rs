//! The Blender add-on's foliage panel (M6 G9): `tools/blender/test_tree.py` grows the benchmark's young
//! broadleaf with the pipeline, imports it into Blender, sets the add-on's Foliage panel to the species'
//! settings and exports it through the add-on into `fixtures/tree/`, committed, the panel's settings written
//! into the sidecar by `sapphire_pipeline set-foliage`. Blender isn't on CI, so this is what CI holds of the
//! round trip: the sidecar's foliage is the text the generator's own sidecar holds, its other import settings
//! are the generator's, and the export's cooked triangles are the generator's. A change to the
//! species, the generator, the script or the add-on's export regenerates the file (the script's docs say how)
//! and is held here.
//!
//! What Blender moves: positions and triangles arrive bit for bit and in order, but its importer keeps the
//! file's normals as custom normals, which it stores per corner at a lower precision (within 0.04°), and its
//! exporter writes a vertex once per distinct normal and numbers each primitive's vertices its own way. Two
//! leaf corners come back with normals of their own, so the export has two vertices more than the
//! generator's model (2,348 cooked against 2,346), each a copy of one at the same place, and its vertices in
//! another order. The bake reads positions and pieces, not normals, so what is held is the cooked
//! triangles as a multiset: each triangle its three corners in its winding, turned so its least corner comes
//! first, each corner its quantized position with the foliage bytes baked there, and the export's multiset
//! equal to the generator's, count for count. That holds every triangle's bake and facing wherever the
//! export renumbered or split its vertices; the bark's UVs, which Blender moves by up to 3e-8 on 1,044
//! corners, and the normals aren't part of it.
//!
//! The panel sets the volume normals, not a tree's levels and canopy proxy (M6 G3), which `set-foliage`
//! leaves as the sidecar has them, so the generator's side is held without them. The export is cooked with
//! the species' levels and proxy too, as a sidecar edited by hand gives them: its levels are the generator's
//! triangle for triangle, and its proxy is but for the hull of the clump holding the two split corners, whose
//! spread counts them twice.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

use sapphire_assets::mesh::{Mesh, Positions, Submesh, VertexFoliage};
use sapphire_pipeline::bake::foliage::{FoliageSettings, MAX_CLUMPS};
use sapphire_pipeline::bench::asset_id;
use sapphire_pipeline::bench::trees::{PART, model_path, species_sources};
use sapphire_pipeline::cook::{self, Cook};
use sapphire_pipeline::meta::{self, AssetMeta, ImportSettings, MeshSettings};
use sapphire_pipeline::tree::{self, TreeSpecies};

const SPECIES: &str = "broadleaf";
const AGE: &str = "young";

fn manifest_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn export() -> PathBuf {
    manifest_dir().join(format!("fixtures/tree/{SPECIES}_{AGE}.glb"))
}

fn species() -> (TreeSpecies, usize) {
    let spec = manifest_dir().join(format!("../../bench/trees/species/{SPECIES}{}", tree::SPEC_EXTENSION));
    let species = tree::read(&spec).unwrap();
    let age = species.ages.iter().position(|age| age.name == AGE).unwrap();
    (species, age)
}

/// What the add-on's panel sets of a tree's `foliage`: all of it but its levels and canopy proxy (M6 G3).
fn panel(foliage: FoliageSettings) -> FoliageSettings {
    FoliageSettings { levels: Vec::new(), proxy: false, ..foliage }
}

/// The generator's own model of the tree and its sidecar, as `gen-bench` writes them, the sidecar's foliage
/// what the panel sets of it.
fn generated() -> (Vec<u8>, AssetMeta) {
    let (species, age) = species();
    let mut sources = Vec::new();
    species_sources(&species, 64, &mut sources).unwrap();
    let path = model_path(&species, age);
    let model = sources.into_iter().find(|source| source.path == path).unwrap();
    let (importer, cook) = model.sidecar.unwrap();
    let mut meta = AssetMeta { id: asset_id(PART, &path), importer, cook, budget: model.budget };
    let ImportSettings::Gltf(settings) = &mut meta.importer else { panic!("a tree's sidecar is a glTF's") };
    settings.foliage = settings.foliage.take().map(panel);
    (model.bytes, meta)
}

fn mesh_settings(meta: &AssetMeta) -> &MeshSettings {
    let ImportSettings::Gltf(settings) = &meta.importer else { panic!("a tree's sidecar is a glTF's") };
    settings
}

/// The lines of a sidecar's text from its `foliage` field to that field's end.
fn foliage_text(text: &str) -> &str {
    let start = text.find("            foliage: ").expect("a sidecar with foliage");
    let length = text[start..].find("\n            )),\n").expect("the foliage field's end");
    &text[start..start + length]
}

#[test]
fn the_sidecars_foliage_is_the_generators_byte_for_byte() {
    let (species, age) = species();
    let (_, generated) = generated();
    let sidecar = fs::read_to_string(meta::sidecar_path(&export())).unwrap();
    let exported = meta::read(&meta::sidecar_path(&export())).unwrap();
    assert_eq!(
        mesh_settings(&exported).foliage,
        Some(panel(species.foliage(age))),
        "set-foliage wrote the panel's"
    );
    let written = sapphire_serialize::to_ron(&generated).unwrap();
    assert_eq!(foliage_text(&sidecar), foliage_text(&written), "the same text as the generator's sidecar");
    // Its other settings are the generator's, but for the materials it binds in the benchmark's tree.
    let generated = mesh_settings(&generated).clone();
    assert_eq!(mesh_settings(&exported), &MeshSettings { materials: Default::default(), ..generated });
}

/// Each cooked vertex's quantized position with its baked foliage.
fn baked(mesh: &Mesh) -> Vec<([u16; 3], VertexFoliage)> {
    let Positions::Quantized(positions) = &mesh.streams.positions else {
        panic!("a tree's positions are quantized")
    };
    assert_eq!(positions.len(), mesh.streams.foliage.len(), "a foliage vertex a vertex");
    positions.iter().map(|position| position.get()).zip(mesh.streams.foliage.iter().copied()).collect()
}

/// A cooked corner: its quantized position and the foliage bytes baked at it.
type Corner = ([u16; 3], [u8; 8]);

/// LOD0's triangles as a multiset: each its corners in its winding, its least first (so a flipped triangle
/// is another key), with how many times it is drawn.
fn triangles(mesh: &Mesh) -> BTreeMap<[Corner; 3], usize> {
    drawn(mesh, &mesh.lods[0].submeshes)
}

/// The triangles `submeshes` draw of `mesh`, as a multiset as [`triangles`] keeps it.
fn drawn(mesh: &Mesh, submeshes: &[Submesh]) -> BTreeMap<[Corner; 3], usize> {
    let corners = baked(mesh);
    let mut found = BTreeMap::new();
    for submesh in submeshes {
        let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
        for triangle in mesh.indices[range].as_chunks::<3>().0 {
            let mut triangle = triangle.map(|index| {
                let (position, foliage) = corners[index as usize];
                (position, bytemuck::cast::<VertexFoliage, [u8; 8]>(foliage))
            });
            let least = (0..3).min_by_key(|&corner| triangle[corner]).unwrap();
            triangle.rotate_left(least);
            *found.entry(triangle).or_insert(0) += 1;
        }
    }
    found
}

#[test]
fn the_exports_cooked_triangles_are_the_generators() {
    let (bytes, meta) = generated();
    let settings = mesh_settings(&meta::read(&meta::sidecar_path(&export())).unwrap()).clone();
    assert_eq!(settings.foliage, mesh_settings(&meta).foliage);
    let dir = env::temp_dir().join(format!("sapphire_blender_tree_{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join(format!("{SPECIES}_{AGE}.glb"));
    fs::write(&source, bytes).unwrap();
    let generator = cook::cook_mesh(&source, &settings, Cook::Desktop);
    let _ = fs::remove_dir_all(&dir);
    let generator = generator.unwrap();
    let addon = cook::cook_mesh(&export(), &settings, Cook::Desktop).unwrap();

    assert_eq!(addon.streams.bounds, generator.streams.bounds, "the positions arrive bit for bit");
    let vertices = (baked(&generator).len(), baked(&addon).len());
    assert_eq!(vertices, (2346, 2348), "two leaf corners split by their normals");
    let (generator, addon) = (triangles(&generator), triangles(&addon));
    assert_eq!(generator.values().sum::<usize>(), 2973, "the broadleaf's triangles, bark and leaves");
    assert!(addon == generator, "the export's cooked triangles, with their bake, are the generator's");

    // With the species' levels and canopy proxy, which the panel doesn't set (a sidecar edited by hand, or
    // G2c's panel): the export cooks the generator's levels triangle for triangle, and its proxy but one hull.
    let (species, age) = species();
    let full = MeshSettings { foliage: Some(species.foliage(age)), ..settings };
    let full_foliage = full.foliage.as_ref().unwrap();
    assert!(full_foliage.proxy && !full_foliage.levels.is_empty(), "the species asks for levels and a proxy");
    fs::create_dir_all(&dir).unwrap();
    let (bytes, _) = generated();
    fs::write(&source, bytes).unwrap();
    let generator = cook::cook_mesh(&source, &full, Cook::Desktop);
    let _ = fs::remove_dir_all(&dir);
    let generator = generator.unwrap();
    let addon = cook::cook_mesh(&export(), &full, Cook::Desktop).unwrap();
    assert_eq!(addon.lods.len(), generator.lods.len(), "the same levels");
    assert_eq!(generator.lods.len(), full_foliage.levels.len() + 1, "LOD0 and the species' levels");
    for (level, (addon_lod, generator_lod)) in addon.lods.iter().zip(&generator.lods).enumerate() {
        assert_eq!(addon_lod.error, generator_lod.error, "level {level}'s error");
        assert!(
            drawn(&addon, &addon_lod.submeshes) == drawn(&generator, &generator_lod.submeshes),
            "level {level}'s cooked triangles, with their bake, are the generator's"
        );
    }
    // The proxy is a hull a clump at its cards' spread, which the bake takes over the clump's vertices: the
    // clump holding the export's two split leaf corners counts them twice, so its hull moves a little. Every
    // other clump's hull is the generator's, triangle for triangle.
    let (addon_proxy, generator_proxy) = (addon.proxy.unwrap(), generator.proxy.unwrap());
    assert_eq!(addon_proxy, generator_proxy, "the same proxy submesh: a hull of 80 triangles a clump");
    let hull = |mesh: &Mesh, clump: u32| {
        let first_index = generator_proxy.first_index + clump * HULL_INDICES;
        drawn(mesh, &[Submesh { first_index, index_count: HULL_INDICES, ..generator_proxy }])
    };
    let clumps = generator_proxy.index_count / HULL_INDICES;
    let moved: Vec<u32> =
        (0..clumps).filter(|&clump| hull(&addon, clump) != hull(&generator, clump)).collect();
    assert_eq!(
        (clumps, moved.len()),
        (6, 1),
        "one clump's hull of six moves: the one with the split corners"
    );
    let range = generator_proxy.first_index as usize
        ..(generator_proxy.first_index + generator_proxy.index_count) as usize;
    let (positions, scale) = (quantized(&addon), quantum(&addon));
    let (generator_positions, generator_scale) = (quantized(&generator), quantum(&generator));
    let mut farthest = 0.0f32;
    for (&a, &g) in addon.indices[range.clone()].iter().zip(&generator.indices[range]) {
        let (a, g) = (positions[a as usize], generator_positions[g as usize]);
        for axis in 0..3 {
            let a = addon.streams.bounds.min[axis] + f32::from(a[axis]) * scale[axis];
            let g = generator.streams.bounds.min[axis] + f32::from(g[axis]) * generator_scale[axis];
            farthest = farthest.max((a - g).abs());
        }
    }
    // 1.6 cm when written.
    assert!(farthest < 0.02, "the moved hull's corners within 2 cm of the generator's: {farthest} m");
}

/// The proxy's indices a clump: a geodesic hull of 80 triangles.
const HULL_INDICES: u32 = 80 * 3;

/// Each cooked vertex's quantized position.
fn quantized(mesh: &Mesh) -> Vec<[u16; 3]> {
    baked(mesh).into_iter().map(|(position, _)| position).collect()
}

/// The metres a quantized step is along each axis.
fn quantum(mesh: &Mesh) -> [f32; 3] {
    let bounds = &mesh.streams.bounds;
    std::array::from_fn(|axis| (bounds.max[axis] - bounds.min[axis]) / f32::from(u16::MAX))
}

#[test]
fn the_panels_clump_limit_is_the_bakes() {
    let settings = fs::read_to_string(manifest_dir().join("../blender/sapphire/settings.py")).unwrap();
    let limit = settings.lines().find_map(|line| line.strip_prefix("MAX_CLUMPS = ")).unwrap();
    assert_eq!(limit.trim().parse::<u32>().unwrap(), MAX_CLUMPS);
}
