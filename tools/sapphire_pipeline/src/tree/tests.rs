use std::path::{Path, PathBuf};

use glam::Vec3;

use super::*;
use crate::bench::trees::{self, PART};
use crate::bench::{Preset, Source, asset_id};
use crate::check::{self, Role};
use crate::cook::Cook;
use crate::import;
use crate::meta::{self, AssetMeta, ImportSettings};
use crate::test_util::TempDir;

/// The repository's `bench/trees/`.
fn trees_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/trees")
}

fn species() -> Vec<TreeSpecies> {
    trees::species(&trees_dir()).unwrap()
}

/// Writes `sources` under `root` as `bench::generate` writes them, each with its sidecar.
fn write(root: &Path, sources: &[Source]) {
    for source in sources {
        let path = root.join(&source.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if let Some((importer, cook)) = &source.sidecar {
            let meta = AssetMeta {
                id: asset_id(PART, &source.path),
                importer: importer.clone(),
                cook: *cook,
                budget: source.budget.clone(),
            };
            std::fs::write(meta::sidecar_path(&path), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        }
        std::fs::write(&path, &source.bytes).unwrap();
    }
}

/// Each source's path and bytes, in order.
fn bytes(sources: &[Source]) -> Vec<(&str, &[u8])> {
    sources.iter().map(|source| (source.path.as_str(), source.bytes.as_slice())).collect()
}

/// The four default species (m6-plan §7, item 8), three ages each, youngest first and growing.
#[test]
fn the_four_species_grow_at_three_ages() {
    let species = species();
    let names: Vec<&str> = species.iter().map(|species| species.name.as_str()).collect();
    assert_eq!(names, ["broadleaf", "blossom", "conifer", "willow"]);
    for species in &species {
        let ages: Vec<&str> = species.ages.iter().map(|age| age.name.as_str()).collect();
        assert_eq!(ages, ["young", "mature", "old"], "{}", species.name);
        assert!(species.ages.windows(2).all(|pair| pair[0].height < pair[1].height), "{}", species.name);
    }
}

/// The trees are the same bytes however often they're made and wherever the checkout is: nothing of the
/// path they're read from reaches them. Across machines, the benchmark's pinned digests hold them
/// (`bench::tests::the_ci_preset_generates_the_same_bytes_on_every_machine`).
#[test]
fn trees_are_the_same_bytes_twice_and_from_two_checkouts() {
    let scratch = TempDir::new("trees_two_roots");
    let mut made = Vec::new();
    for root in ["a", "elsewhere/deeper/b"] {
        let dir = scratch.path().join(root);
        std::fs::create_dir_all(dir.join("species")).unwrap();
        std::fs::copy(trees_dir().join("trees.ron"), dir.join("trees.ron")).unwrap();
        for species in species() {
            let name = format!("{}{SPEC_EXTENSION}", species.name);
            std::fs::copy(trees_dir().join("species").join(&name), dir.join("species").join(&name)).unwrap();
        }
        made.push(trees::generate(&dir, Preset::Ci, Cook::Desktop).unwrap());
    }
    let again = trees::generate(&trees_dir(), Preset::Ci, Cook::Desktop).unwrap();
    assert_eq!(bytes(&made[0]), bytes(&made[1]));
    assert_eq!(bytes(&made[0]), bytes(&again));
    assert_eq!(made[0].len(), 4 * (3 + 3), "an atlas, two materials and three ages a species");
}

/// Every species at every age meets the tree row on both cooks, as `sapphire_pipeline check` judges a tree
/// of its sources (cooked to memory, its foliage baked), with the budget's 1024 atlases: no waiver.
#[test]
fn every_species_at_every_age_passes_the_check_at_the_tree_row() {
    let scratch = TempDir::new("trees_check");
    let mut sources = Vec::new();
    for species in species() {
        trees::species_sources(&species, 1024, &mut sources).unwrap();
    }
    write(scratch.path(), &sources);
    let report = check::check(scratch.path()).unwrap();
    assert!(report.passes(), "{report}");
    assert!(report.findings.is_empty(), "{report}");
    let judged: Vec<(&str, Role)> =
        report.meshes.iter().map(|mesh| (mesh.source.as_str(), mesh.role)).collect();
    assert_eq!(judged.len(), 12, "{report}");
    assert!(judged.iter().all(|(_, role)| *role == Role::Tree), "{report}");
    for mesh in &report.meshes {
        let [desktop, mobile] = [&mesh.cooks[0], &mesh.cooks[1]];
        assert_eq!((desktop.slots, desktop.joints, desktop.map), (2, 0, 1024), "{}", mesh.source);
        assert_eq!(mobile.map, 512, "{}: the atlas capped on the phones", mesh.source);
        assert_eq!(desktop.triangles, mobile.triangles, "{}: both cooks keep LOD0", mesh.source);
        eprintln!("{} {} triangles", mesh.source, desktop.triangles);
    }
}

/// Each tree stands on its root at its age's height (cards reaching a little past it), its wood's
/// triangles wound outward, and has the two slots its sidecar binds.
#[test]
fn trees_stand_on_their_roots_at_their_heights_with_their_wood_wound_outward() {
    for species in species() {
        for (index, age) in species.ages.iter().enumerate() {
            let skeleton = grow::grow(&species, index);
            let bytes = mesh::tree_glb(&species, index, &skeleton).unwrap();
            let mesh = import::gltf::import_slice(&bytes, None).unwrap();
            let what = format!("{} {}", species.name, age.name);
            let names: Vec<&str> = mesh.materials.iter().map(|slot| slot.name.as_str()).collect();
            assert_eq!(names, [BARK_SLOT, LEAVES_SLOT], "{what}");
            let lowest = mesh.vertices.iter().map(|v| v.position[1]).fold(f32::INFINITY, f32::min);
            let top = mesh.vertices.iter().map(|v| v.position[1]).fold(f32::NEG_INFINITY, f32::max);
            // A willow's strands hang below its crown, but never to the ground.
            assert!((-0.01..=0.01).contains(&lowest), "{what}: its lowest point is {lowest} m");
            assert!(
                (0.85 * age.height..=1.2 * age.height).contains(&top),
                "{what}: {top} m tall for {} m",
                age.height
            );
            let wood = &mesh.lods[0].submeshes[0];
            let range = wood.first_index as usize..(wood.first_index + wood.index_count) as usize;
            assert!(wood.index_count > 0, "{what}: no wood");
            for triangle in mesh.indices[range].as_chunks::<3>().0 {
                let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(mesh.vertices[triangle[i] as usize].position));
                let face = (b - a).cross(c - a);
                let normals: Vec3 =
                    triangle.iter().map(|&i| Vec3::from(mesh.vertices[i as usize].normal)).sum();
                assert!(face.dot(normals) >= -1e-7, "{what}: {triangle:?} is wound against its normals");
            }
        }
    }
}

/// Cards sit on twig tips: every card's middle is within a card of one. A card is a fan about its first
/// corner (M6 G2c), so its corners are those from its fan's centre to the last its triangles name.
#[test]
fn cards_sit_on_twig_tips() {
    for species in species() {
        for (index, age) in species.ages.iter().enumerate() {
            let skeleton = grow::grow(&species, index);
            let tips: Vec<Vec3> =
                skeleton.tips().iter().map(|&tip| skeleton.nodes[tip as usize].position).collect();
            let cards = mesh::cards(&species, index, &skeleton, &atlas::outlines(&species));
            let mut fans = std::collections::BTreeMap::<u32, u32>::new();
            for &[centre, _, last] in cards.indices.as_chunks::<3>().0 {
                let end = fans.entry(centre).or_insert(last);
                *end = (*end).max(last);
            }
            assert_eq!(fans.len(), tips.len() * species.leaves.cards as usize);
            assert_eq!(
                fans.last_key_value().map(|(_, &last)| last as usize + 1),
                Some(cards.positions.len())
            );
            for (&first, &last) in &fans {
                let corners = &cards.positions[first as usize..=last as usize];
                let middle = corners.iter().map(|&p| Vec3::from(p)).sum::<Vec3>() / corners.len() as f32;
                let near = tips.iter().map(|tip| tip.distance(middle)).fold(f32::INFINITY, f32::min);
                assert!(near <= age.card * 1.2, "{} {}: a card {near} m from a tip", species.name, age.name);
            }
        }
    }
}

/// Space colonization grows a tree, not a stick: an old tree has many more tips than a young one, its
/// wood is thickest at the root and thins to the tip's radius, and every node is its parent's child.
#[test]
fn the_skeleton_branches_and_thins_by_the_pipe_model() {
    for species in species() {
        let tips: Vec<usize> =
            (0..species.ages.len()).map(|age| grow::grow(&species, age).tips().len()).collect();
        assert!(tips[0] >= 20 && tips[2] > tips[0] * 2, "{}: {tips:?} tips", species.name);
        let skeleton = grow::grow(&species, 1);
        let root = skeleton.nodes[0].radius;
        for (index, node) in skeleton.nodes.iter().enumerate() {
            assert!(node.radius <= root + 1e-6, "{}: node {index} thicker than the root", species.name);
            assert!(node.parent.is_none_or(|parent| (parent as usize) < index));
        }
        for tip in skeleton.tips() {
            assert_eq!(skeleton.nodes[tip as usize].radius, species.wood.tip, "{}", species.name);
        }
    }
}

#[test]
fn coincident_nodes_share_the_widest_ring_and_a_collapsed_tree_is_refused() {
    use grow::{Node, Skeleton};

    let species = &species()[0];
    let mut skeleton = Skeleton {
        nodes: vec![
            Node { position: Vec3::ZERO, parent: None, radius: 0.2 },
            Node { position: Vec3::ZERO, parent: Some(0), radius: 0.1 },
            Node { position: Vec3::Y, parent: Some(1), radius: 0.08 },
        ],
        height: 1.0,
        center: Vec3::Y,
    };
    let wood = mesh::wood(species, &skeleton);
    assert!((Vec3::from(wood.positions[0]).length() - 0.2).abs() < 1e-6);
    assert!(wood.positions.iter().chain(&wood.normals).flatten().all(|v| v.is_finite()));
    let bytes = mesh::tree_glb(species, 0, &skeleton).unwrap();
    import::gltf::import_slice(&bytes, None).unwrap();
    skeleton.nodes[2].position = Vec3::ZERO;
    let error = mesh::tree_glb(species, 0, &skeleton).unwrap_err();
    assert!(error.to_string().contains(BARK_SLOT), "{error}");
}

#[test]
fn a_strand_atlas_needs_room_for_the_clear_border_and_its_leaves() {
    let willow = species().into_iter().find(|s| s.leaves.brush == Brush::Strand).unwrap();
    for side in [2, 8, 16] {
        let error = atlas::atlas_png(&willow, side).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
    let image = image::load_from_memory(&atlas::atlas_png(&willow, 128).unwrap()).unwrap().to_rgba8();
    assert!(image.pixels().any(|pixel| pixel[3] > 128));
}

/// The atlas's cells are clear at their borders, so no sample or mip reaches a neighbour's leaves, and
/// painted inside: neither a speck nor a filled square.
#[test]
fn atlas_cells_are_clear_at_their_borders_and_covered_inside() {
    for species in species() {
        let image = image::load_from_memory(&atlas::atlas_png(&species, 256).unwrap()).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (256, 256));
        let (columns, rows) = atlas::cells(species.leaves.brush);
        let (width, height) = (256 / columns, 256 / rows);
        for cell in 0..columns * rows {
            let (left, top) = ((cell % columns) * width, (cell / columns) * height);
            let alpha = |x: u32, y: u32| image.get_pixel(left + x, top + y)[3];
            for x in 0..width {
                assert_eq!((alpha(x, 0), alpha(x, height - 1)), (0, 0), "{} cell {cell}", species.name);
            }
            for y in 0..height {
                assert_eq!((alpha(0, y), alpha(width - 1, y)), (0, 0), "{} cell {cell}", species.name);
            }
            let covered = (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .filter(|&(x, y)| alpha(x, y) > 128)
                .count() as f32
                / (width * height) as f32;
            assert!((0.15..0.8).contains(&covered), "{} cell {cell}: {covered} covered", species.name);
        }
    }
}

/// A spec out of range is refused, saying which field.
#[test]
fn a_spec_out_of_range_is_refused_by_its_field() {
    let mut spec = species().remove(0);
    spec.growth.kill = spec.growth.influence + 1.0;
    assert!(spec.validate().unwrap_err().contains("growth.kill"));
    let mut spec = species().remove(0);
    spec.leaves.fill = "green".to_owned();
    assert!(spec.validate().unwrap_err().contains("leaves.fill"));
    let mut spec = species().remove(0);
    spec.ages[2].name = "young".to_owned();
    assert!(spec.validate().unwrap_err().contains("ages[2].name"));
    let text = std::fs::read_to_string(trees_dir().join("species/broadleaf.tree.ron")).unwrap();
    let unknown = text.replace("seed: 1101,", "seed: 1101, height: 3.0,");
    assert!(sapphire_serialize::from_ron::<TreeSpecies>(&unknown).is_err(), "unknown fields are refused");
}

/// M6 G4b: a species' palettes and the first's one white tint fill a material's tints and no more, though each is
/// within a palette's own count.
#[test]
fn a_species_holds_no_more_tints_than_a_material() {
    let palettes = |counts: [usize; 2]| {
        ["red", "gold"].iter().zip(counts).map(|(name, count)| SpeciesPalette {
            name: (*name).to_owned(),
            tints: vec!["#c08040".to_owned(); count],
        })
    };
    let mut spec = species().remove(0);
    spec.palettes = palettes([MAX_PALETTE_TINTS, MAX_TINTS - MAX_PALETTE_TINTS - 1]).collect();
    spec.validate().expect("as many as a material holds");
    spec.palettes = palettes([MAX_PALETTE_TINTS; 2]).collect();
    let error = spec.validate().unwrap_err();
    assert!(error.contains("palettes: 17 tints") && error.contains("the 16 a material holds"), "{error}");
}

/// Every age's sidecar bakes its leaves' normals from its clumps, binds both slots, and keeps one level.
#[test]
fn every_model_bakes_its_clumps_and_binds_its_materials() {
    let mut sources = Vec::new();
    for species in species() {
        trees::species_sources(&species, 256, &mut sources).unwrap();
    }
    let models: Vec<&Source> = sources.iter().filter(|source| source.path.ends_with(".glb")).collect();
    assert_eq!(models.len(), 12);
    for model in models {
        let Some((ImportSettings::Gltf(settings), true)) = &model.sidecar else { panic!("{}", model.path) };
        let foliage = settings.foliage.as_ref().expect("a foliage bake");
        assert!(matches!(foliage.normals, NormalTransfer::Clumps { .. }), "{}", model.path);
        assert_eq!(foliage.slots, [LEAVES_SLOT]);
        let bound: Vec<&str> = settings.materials.keys().map(String::as_str).collect();
        assert_eq!(bound, [BARK_SLOT, LEAVES_SLOT], "{}", model.path);
        let budget = model.budget.as_ref().expect("a role");
        assert_eq!(budget.role, Some(Role::Tree));
    }
}

/// A card is cut to its cell's outline (M6 G2c): a convex polygon of at most eight corners, wound as the
/// card, holding the centre of every texel with any alpha in the atlas at every side the generator writes,
/// and no larger than the cell (a willow's strands fill theirs, and keep their quads). The share of the cell
/// it keeps, which is the share of the card's pixels it still draws, is counted for each species.
#[test]
fn cards_cut_to_their_outlines_hold_every_covered_texel_in_less_than_their_cell() {
    use glam::Vec2;
    for species in species() {
        let (columns, rows) = atlas::cells(species.leaves.brush);
        let outlines = atlas::outlines(&species);
        assert_eq!(outlines.len(), (columns * rows) as usize);
        let mut kept = Vec::new();
        for outline in &outlines {
            assert!((3..=8).contains(&outline.len()), "{}: {outline:?}", species.name);
            let corner = |i: usize| outline[i % outline.len()];
            for i in 0..outline.len() {
                let turn = (corner(i + 1) - corner(i)).perp_dot(corner(i + 2) - corner(i + 1));
                assert!(turn <= 1e-6, "{}: convex, wound as a card: {outline:?}", species.name);
            }
            // Wound down the left side first: clockwise in (across, down), so the signed area is negative.
            let share = -(0..outline.len()).map(|i| corner(i).perp_dot(corner(i + 1))).sum::<f32>() / 2.0;
            assert!(share > 0.05 && share <= 1.0, "{}: {share}", species.name);
            kept.push(share);
        }
        for side in [64, 256, 1024, 2048] {
            let image =
                image::load_from_memory(&atlas::atlas_png(&species, side).unwrap()).unwrap().to_rgba8();
            let (width, height) = (side / columns, side / rows);
            for (cell, outline) in (0..).zip(&outlines) {
                let (left, top) = ((cell % columns) * width, (cell / columns) * height);
                for y in 0..height {
                    for x in 0..width {
                        if image.get_pixel(left + x, top + y)[3] == 0 {
                            continue;
                        }
                        let p = Vec2::new((x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32);
                        let inside = (0..outline.len()).all(|i| {
                            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                            (b - a).perp_dot(p - a) <= 1e-6
                        });
                        let name = &species.name;
                        assert!(
                            inside,
                            "{name} at {side}: cell {cell}'s texel ({x}, {y}) outside {outline:?}"
                        );
                    }
                }
            }
        }
        let mean = kept.iter().sum::<f32>() / kept.len() as f32;
        eprintln!("{}: cards keep {mean:.3} of their cells ({kept:.3?})", species.name);
    }
}
