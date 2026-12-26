use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use super::fixture::{self, LEVELS, SLOTS, TARGET};
use super::*;
use crate::bake;
use crate::cook::{self, Cook, CookError, CookOptions};
use crate::import::{fbx, gltf};
use crate::meta::{self, AssetMeta, ImportSettings, MeshSettings};
use crate::optimize::{self, LodSettings};
use crate::test_util::TempDir;
use sapphire_assets::AssetId;
use sapphire_assets::mesh::PositionFormat;
use sapphire_math::det;
use sapphire_serialize::{from_ron, to_ron};

/// The committed fixtures are the generator's, byte for byte: its geometry's sines are `det`'s, the same on
/// every OS. `SAPPHIRE_UPDATE_LEVEL_FIXTURES=1` writes them again.
#[test]
fn the_committed_fixtures_are_the_generators() {
    let generated = [
        ("levelled_limb.glb", fixture::write_gltf()),
        ("levelled_limb.fbx", fixture::write_fbx().into_bytes()),
        ("nested_level_group.fbx", fixture::write_nested_fbx().into_bytes()),
    ];
    for (name, bytes) in generated {
        let path = fixture::folder().join(name);
        if std::env::var_os("SAPPHIRE_UPDATE_LEVEL_FIXTURES").is_some() {
            fs::create_dir_all(fixture::folder()).unwrap();
            fs::write(&path, &bytes).unwrap();
        }
        assert!(fs::read(&path).unwrap() == bytes, "{name} isn't the generator's: see `fixture`'s docs");
    }
}

fn glb() -> Vec<u8> {
    fs::read(fixture::folder().join("levelled_limb.glb")).unwrap()
}

fn fbx_bytes() -> Vec<u8> {
    fs::read(fixture::folder().join("levelled_limb.fbx")).unwrap()
}

fn authored() -> MeshSettings {
    MeshSettings {
        lods: LodSettings::authored(1),
        position_format: PositionFormat::Float32,
        ..MeshSettings::default()
    }
}

/// The fixture, LOD0 and its levels each imported alone by its format's importer.
fn gltf_levels() -> (ImportedMesh, Vec<ImportedMesh>) {
    let bytes = glb();
    let import = |level| gltf::import_level(&bytes, None, level).unwrap();
    (import(0), vec![import(1), import(2)])
}

/// A level's triangles as their corners' positions, each triangle turned to start at its least corner so the
/// optimizer's reordering of triangles and their vertices reads the same.
fn triangle_set(mesh: &ImportedMesh, lod: usize) -> BTreeSet<[[u32; 3]; 3]> {
    (mesh.lods[lod].submeshes.iter())
        .flat_map(|s| {
            mesh.indices[s.first_index as usize..(s.first_index + s.index_count) as usize].chunks(3)
        })
        .map(|triangle| {
            let corners: [[u32; 3]; 3] =
                std::array::from_fn(|k| mesh.vertices[triangle[k] as usize].position.map(f32::to_bits));
            let least = (0..3).min_by_key(|&k| corners[k]).unwrap();
            std::array::from_fn(|k| corners[(least + k) % 3])
        })
        .collect()
}

/// Level `level`'s triangles as the fixture authored them, as [`triangle_set`] reads a mesh's.
fn authored_triangles(level: usize) -> BTreeSet<[[u32; 3]; 3]> {
    (fixture::halves(level).iter())
        .flat_map(|half| {
            half.indices.chunks(3).map(|triangle| {
                let corners: [[u32; 3]; 3] =
                    std::array::from_fn(|k| half.positions[triangle[k] as usize].map(f32::to_bits));
                let least = (0..3).min_by_key(|&k| corners[k]).unwrap();
                std::array::from_fn(|k| corners[(least + k) % 3])
            })
        })
        .collect()
}

/// Each vertex a level's triangles use, by position: `bulge`'s offset there.
fn level_bulge(mesh: &ImportedMesh, lod: usize) -> BTreeSet<([u32; 3], [u32; 3])> {
    let used: BTreeSet<u32> = (mesh.lods[lod].submeshes.iter())
        .flat_map(|s| {
            mesh.indices[s.first_index as usize..(s.first_index + s.index_count) as usize].iter().copied()
        })
        .collect();
    let target = mesh.morph_targets.iter().find(|target| target.name == TARGET).unwrap();
    (target.deltas.iter())
        .filter(|delta| used.contains(&delta.vertex))
        .map(|delta| {
            (
                mesh.vertices[delta.vertex as usize].position.map(f32::to_bits),
                delta.position.map(f32::to_bits),
            )
        })
        .collect()
}

fn authored_bulge(level: usize) -> BTreeSet<([u32; 3], [u32; 3])> {
    (fixture::halves(level).iter())
        .flat_map(|half| half.positions.iter().zip(&half.bulge).map(|(p, b)| (*p, *b)).collect::<Vec<_>>())
        .filter(|(_, offset)| *offset != [0.0; 3])
        .map(|(p, b)| (p.map(f32::to_bits), b.map(f32::to_bits)))
        .collect()
}

/// `source` as a cook makes it up to packing: imported, baked and optimized for `cook`.
fn optimized(source: &str, bytes: &[u8], settings: &MeshSettings, cook: Cook) -> ImportedMesh {
    let path = fixture::folder().join(source);
    let importer = match source.rsplit_once('.').unwrap().1 {
        "fbx" => ImportSettings::Fbx(settings.clone()),
        _ => ImportSettings::Gltf(settings.clone()),
    };
    let mut mesh =
        cook::imported_mesh(&path, bytes, &importer, cook, &crate::sources::Sources::default()).unwrap();
    bake::outline_normals(&mut mesh, &settings.outline);
    optimize::optimize(&mut mesh, &settings.lods, settings.outline.weld_tolerance(), cook);
    mesh
}

#[test]
fn level_names_and_groups_place_the_fixtures_nodes() {
    assert_eq!(gltf::mesh_levels(&glb()).unwrap(), [0, 1, 2]);
    assert_eq!(fbx::mesh_levels(&fbx_bytes()).unwrap(), [0, 1, 2], "the FBX's levels are its group's");
    assert_eq!(level_count(&[0, 1, 2]), Ok(2));
    assert_eq!(level_count(&[0]), Err(LevelError::NoLevels));
    assert_eq!(level_count(&[0, 1, 3]), Err(LevelError::Gap { missing: 2, found: vec![1, 3] }));
    assert_eq!(level_count(&[0, 2]), Err(LevelError::Gap { missing: 1, found: vec![2] }));
}

/// The row's "done when": each level's triangles, vertices and morph offsets as authored (not re-simplified),
/// with errors measured from LOD0 and the mobile cook starting a level down.
#[test]
fn the_fixture_cooks_its_levels_verbatim() {
    let settings = authored();
    for (source, bytes) in [("levelled_limb.glb", glb()), ("levelled_limb.fbx", fbx_bytes())] {
        let desktop = optimized(source, &bytes, &settings, Cook::Desktop);
        assert_eq!(desktop.lods.len(), LEVELS.len(), "{source}");
        for (level, &(segments, rings)) in LEVELS.iter().enumerate() {
            assert_eq!(triangle_set(&desktop, level), authored_triangles(level), "{source} level {level}");
            assert_eq!(
                (desktop.lods[level].submeshes.iter()).map(|s| s.index_count / 3).sum::<u32>(),
                2 * segments * rings,
                "{source} level {level}: every authored triangle, no more"
            );
            assert_eq!(level_bulge(&desktop, level), authored_bulge(level), "{source} level {level}'s bulge");
            let used: BTreeSet<u32> = (desktop.lods[level].submeshes.iter())
                .flat_map(|s| {
                    &desktop.indices[s.first_index as usize..(s.first_index + s.index_count) as usize]
                })
                .copied()
                .collect();
            let authored: usize = fixture::halves(level).iter().map(|half| half.positions.len()).sum();
            assert_eq!(used.len(), authored, "{source} level {level}: its own vertices, each kept");
            let slots: Vec<&str> = (desktop.lods[level].submeshes.iter())
                .map(|s| desktop.materials[s.material as usize].name.as_str())
                .collect();
            assert_eq!(slots, SLOTS, "{source} level {level}");
        }
        let errors: Vec<f32> = desktop.lods.iter().map(|lod| lod.error).collect();
        assert_eq!(errors[0], 0.0);
        // Each level's farthest point from the one before is where its sides cut the tube's circle the most, at a
        // side's middle: the radius less its inradius, 0.1 (1 - cos 22.5°) for level 1's 8 sides and
        // 0.1 (1 - cos 45°) for level 2's 4. The errors chain the steps.
        let sagitta = |sides: f32| 0.1 * (1.0 - det::cos(std::f32::consts::PI / sides));
        assert!((errors[1] - sagitta(8.0)).abs() < 1e-4, "{source}: {errors:?}");
        assert!((errors[2] - sagitta(8.0) - sagitta(4.0)).abs() < 1e-4, "{source}: {errors:?}");

        let mobile = optimized(source, &bytes, &settings, Cook::Mobile);
        assert_eq!(mobile.lods.len(), LEVELS.len() - 1, "{source}: the mobile cook drops LOD0");
        for level in 0..mobile.lods.len() {
            assert_eq!(
                triangle_set(&mobile, level),
                authored_triangles(level + 1),
                "{source} mobile {level}"
            );
            assert_eq!(mobile.lods[level].error, errors[level + 1], "{source} mobile {level}");
        }
    }
}

#[test]
fn authored_error_uses_the_rest_surface_without_baking_it_into_the_vertices() {
    let (base, levels) = gltf_levels();
    let bytes = fbx_bytes();
    for (mut base, mut far) in [
        (base, levels[0].clone()),
        (fbx::import_level(&bytes, 0).unwrap(), fbx::import_level(&bytes, 1).unwrap()),
    ] {
        let measure =
            |a: &ImportedMesh, b: &ImportedMesh| join(a.clone(), vec![b.clone()]).unwrap().lods[1].error;
        let baseline = measure(&base, &far);
        for mesh in [&mut base, &mut far] {
            mesh.skin.as_mut().unwrap().joints[0].rest.scale = [5.0; 3];
        }
        let joined = join(base.clone(), vec![far.clone()]).unwrap();
        assert!((joined.lods[1].error - baseline * 5.0).abs() < 1e-5);
        assert_eq!(&joined.vertices[base.vertices.len()..], far.vertices);

        // Cancel the scale in the inverse binds. The tip's translation already undoes its local offset.
        for mesh in [&mut base, &mut far] {
            for bind in &mut mesh.skin.as_mut().unwrap().binds {
                for column in &mut bind.inverse_bind_matrix[..3] {
                    for component in &mut column[..3] {
                        *component /= 5.0;
                    }
                }
            }
        }
        assert!((measure(&base, &far) - baseline).abs() < 1e-5);
    }
}

#[test]
fn rest_morphs_are_applied_before_nonuniform_skin_scale() {
    let (mut base, _) = gltf_levels();
    base.skin.as_mut().unwrap().joints[0].rest.scale = [2.0, 1.0, 3.0];
    let before = rest_positions(&base, 0).unwrap();
    let morph = &mut base.morph_targets[0];
    morph.default_weight = 0.5;
    let delta = morph.deltas[0];
    let index = delta.vertex as usize;
    let after = rest_positions(&base, 0).unwrap();
    let expected = Vec3::from(delta.position) * 0.5 * Vec3::new(2.0, 1.0, 3.0);
    assert!((after[index] - before[index] - expected).length() < 1e-6);
}

/// The glTF's levels, by name, and the FBX's, by group, cook to the same levels and switch distances.
#[test]
fn the_fbx_and_gltf_fixtures_cook_the_same_levels() {
    let settings = authored();
    let gltf =
        cook::cook_mesh(&fixture::folder().join("levelled_limb.glb"), &settings, Cook::Desktop).unwrap();
    let fbx =
        cook::cook_mesh(&fixture::folder().join("levelled_limb.fbx"), &settings, Cook::Desktop).unwrap();
    let triangles = |mesh: &sapphire_assets::mesh::Mesh| -> Vec<u32> {
        mesh.lods.iter().map(|lod| lod.submeshes.iter().map(|s| s.index_count / 3).sum()).collect()
    };
    assert_eq!(triangles(&gltf), [256, 64, 16]);
    assert_eq!(triangles(&gltf), triangles(&fbx));
    for (a, b) in gltf.lods.iter().zip(&fbx.lods) {
        assert!((a.error - b.error).abs() < 1e-6, "{} against {}", a.error, b.error);
    }
    let joints = |mesh: &sapphire_assets::mesh::Mesh| mesh.skin.as_ref().map(|skin| skin.binds.len());
    assert_eq!(joints(&gltf), Some(2), "one palette for every level");
    assert_eq!(joints(&gltf), joints(&fbx));
}

/// Without the sidecar's word, nothing changes: the simplifier's chain over everything the file holds.
#[test]
fn a_mesh_whose_sidecar_doesnt_ask_simplifies_as_before() {
    let path = fixture::folder().join("levelled_limb.glb");
    let plain = cook::cook_mesh(&path, &MeshSettings::default(), Cook::Desktop).unwrap();
    let lod0: u32 = plain.lods[0].submeshes.iter().map(|s| s.index_count / 3).sum();
    assert_eq!(lod0, 256 + 64 + 16, "every level's nodes import into LOD0, as `lod-names` warns");
}

/// A cook of the fixture in a tree, through its audit (which rebuilds the chain from the source and refuses a
/// mesh whose cooked levels aren't it), on both cooks.
#[test]
fn a_tree_cooks_and_audits_the_authored_fixture() {
    let dir = TempDir::new("authored_levels_tree");
    let source = dir.path().join("content");
    fs::create_dir_all(&source).unwrap();
    // In folders of their own: the two would cook to one output path.
    for (index, name) in ["levelled_limb.glb", "levelled_limb.fbx"].into_iter().enumerate() {
        let path = source.join(format!("{index}")).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(fixture::folder().join(name), &path).unwrap();
        let importer = match index {
            0 => ImportSettings::Gltf(authored()),
            _ => ImportSettings::Fbx(authored()),
        };
        let id = meta::IdSource::seeded(index as u64).next_id().unwrap();
        fs::write(meta::sidecar_path(&path), to_ron(&AssetMeta::new(id, importer)).unwrap()).unwrap();
    }
    for cook in [Cook::Desktop, Cook::Mobile] {
        let out = dir.path().join(cook.name());
        let options = CookOptions { cook, cache: None, locked: false, editor: false };
        let report = cook::cook_dir(&source, &out, &options).unwrap();
        crate::audit::write(&source, &out, cook, None, &report).unwrap();
    }
}

#[test]
fn an_authored_source_with_clips_or_foliage_is_refused() {
    let path = fixture::folder().join("levelled_limb.glb");
    let clips = MeshSettings { clips: Some(Default::default()), ..authored() };
    let error = cook::cook_mesh(&path, &clips, Cook::Desktop).unwrap_err();
    assert!(matches!(error, CookError::AuthoredLevelsUnsupported { .. }), "{error}");
    assert!(error.to_string().contains("their own file"), "{error}");
}

#[test]
fn a_sidecar_asks_for_authored_levels_in_lods() {
    let read = |lods: &str| -> Result<LodSettings, String> {
        let text = format!(
            r#"(type: "sapphire::assets::AssetMeta", version: 1, data: (id: "6a3f0a3c-8f6f-4f39-9a51-3c7a3f8d2a10", importer: Gltf((lods: {lods}))))"#
        );
        from_ron::<AssetMeta>(&text)
            .map(|meta| meta.importer.mesh().unwrap().lods.clone())
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        read("(authored: true)"),
        Ok(LodSettings::authored(1)),
        "the mobile cook drops one, as by default"
    );
    assert_eq!(read("(authored: true, mobile_skip: 0)"), Ok(LodSettings::authored(0)));
    assert_eq!(read("(authored: true, levels: [])"), Ok(LodSettings::authored(1)));
    for wrong in [
        "(authored: true, levels: [(triangle_ratio: 0.5, max_error: 0.01)])",
        "(authored: true, lock_border: true)",
    ] {
        assert!(read(wrong).unwrap_err().contains("source's own"), "{wrong}");
    }
    let written = to_ron(&AssetMeta::new(
        meta::IdSource::seeded(0).next_id().unwrap(),
        ImportSettings::Gltf(MeshSettings { lods: LodSettings::authored(1), ..MeshSettings::default() }),
    ))
    .unwrap();
    assert!(written.contains("authored: true"), "{written}");
    let plain = to_ron(&AssetMeta::new(
        meta::IdSource::seeded(0).next_id().unwrap(),
        ImportSettings::Gltf(MeshSettings::default()),
    ))
    .unwrap();
    assert!(!plain.contains("authored"), "a sidecar that doesn't ask writes as it did: {plain}");
}

/// Each way a level can stray from LOD0 is an error naming the level, what differs and the fix.
#[test]
fn a_level_that_isnt_lod0s_is_refused_naming_what_differs() {
    let (lod0, levels) = gltf_levels();
    assert_eq!(check(&lod0, &levels[0], 1), Ok(()));
    let message = |level: ImportedMesh| {
        let error = join(lod0.clone(), vec![level]).unwrap_err();
        (error.clone(), error.to_string())
    };

    let mut renamed = levels[0].clone();
    renamed.morph_targets[0].name = "swell".into();
    let (error, text) = message(renamed);
    assert_eq!(
        error,
        LevelError::Morphs { level: 1, missing: vec!["bulge".into()], extra: vec!["swell".into()] }
    );
    assert!(text.contains("level 1's morph targets") && text.contains("same shape keys"), "{text}");

    let mut signed = levels[0].clone();
    signed.morph_targets[0].default_weight = -0.0;
    signed.skin.as_mut().unwrap().binds[1].inverse_bind_matrix[3][0] = -0.0;
    assert_eq!(check(&lod0, &signed, 1), Ok(()));

    let mut resting = levels[0].clone();
    resting.morph_targets[0].default_weight = 0.5;
    assert!(matches!(message(resting).0, LevelError::MorphRest { level: 1, .. }));

    let mut slot = levels[0].clone();
    slot.materials[1].name = "Leather".into();
    let (error, text) = message(slot);
    assert!(matches!(error, LevelError::Slot { level: 1, ref slot, .. } if slot == "Leather"), "{error:?}");
    assert!(text.contains("LOD0's: Skin, Cloth"), "{text}");

    let mut dropped = levels[0].clone();
    dropped.skin = None;
    let (error, text) = message(dropped);
    assert_eq!(error, LevelError::Skinned { level: 1, level_skinned: false });
    assert!(text.contains("level 1 is not skinned, and LOD0 is skinned"), "{text}");

    let mut posed = levels[0].clone();
    posed.skin.as_mut().unwrap().binds[1].inverse_bind_matrix[3][1] = -0.6;
    let (error, text) = message(posed);
    assert_eq!(error, LevelError::BindPose { level: 1, joint: "Tip".into() });
    assert!(text.contains("in the pose LOD0 was bound in"), "{text}");

    let mut reparented = levels[0].clone();
    reparented.skin.as_mut().unwrap().joints[1].parent = None;
    let (error, text) = message(reparented);
    assert!(
        matches!(error, LevelError::Joint { level: 1, ref joint, what: JointDifference::Parent { .. } } if joint == "Tip")
    );
    assert!(text.contains("has parent none (a root), where LOD0's has `Root`"), "{text}");

    let mut stranger = levels[0].clone();
    stranger.skin.as_mut().unwrap().joints[1].name = "Hand".into();
    assert!(matches!(message(stranger).0, LevelError::Joint { what: JointDifference::NotInLod0, .. }));

    // A level may leave a slot out (a part dropped far away), and its error measures the part's absence.
    let whole = join(lod0.clone(), levels.clone()).unwrap();
    let joined = join(lod0.clone(), vec![levels[0].clone(), skin_alone(&levels[1])]).unwrap();
    assert_eq!(joined.lods[2].submeshes.len(), 1);
    assert!(joined.lods[2].error > 0.4 && whole.lods[2].error < 0.1, "{:?}", joined.lods[2].error);

    // But a slot a level left out stays out: the renderer draws a level's slots from the levels before it.
    let error = join(lod0.clone(), vec![skin_alone(&levels[0]), levels[1].clone()]).unwrap_err();
    assert_eq!(error, LevelError::SlotReturns { level: 2, slot: "Cloth".into(), before: 1 });
    assert!(error.to_string().contains("stays out at every later level"), "{error}");
}

/// `level` with its `Cloth` half's triangles taken out, as a level that drops a part: its first submesh, `Skin`'s.
fn skin_alone(level: &ImportedMesh) -> ImportedMesh {
    let mut alone = level.clone();
    alone.lods[0].submeshes.truncate(1);
    let skin = &alone.lods[0].submeshes[0];
    assert_eq!((skin.first_index, alone.materials[skin.material as usize].name.as_str()), (0, "Skin"));
    alone.indices.truncate(skin.index_count as usize);
    alone
}

#[test]
fn an_unused_first_vertex_of_a_far_level_stays_out_of_lod_zero() {
    let (base, mut levels) = gltf_levels();
    let far = &mut levels[0];
    let mut unused = far.vertices[0];
    unused.position = [19.0; 3];
    far.vertices.insert(0, unused);
    far.authored_outline.insert(0, false);
    let skin = far.skin.as_mut().unwrap();
    skin.weights.insert(0, skin.weights[0]);
    for index in &mut far.indices {
        *index += 1;
    }
    for target in &mut far.morph_targets {
        for delta in &mut target.deltas {
            delta.vertex += 1;
        }
    }
    let mut joined = join(base.clone(), levels).unwrap();
    let recovered = lod0(&joined);
    assert_eq!(recovered, base);
    let geometry = |mesh: &ImportedMesh| mesh.authored_geometry(PositionFormat::Unorm16, None, None, None);
    assert_eq!(geometry(&recovered), geometry(&base));
    bake::outline_normals(&mut joined, &authored().outline);
    let mut standalone = base;
    bake::outline_normals(&mut standalone, &authored().outline);
    assert_eq!(lod0(&joined), standalone);
}

#[test]
fn authored_levels_refuse_ambiguous_joints_and_remap_reordered_palettes() {
    let (mut base, mut levels) = gltf_levels();
    let mut far = levels.remove(0);
    let expected = join(base.clone(), vec![far.clone()]).unwrap();
    let skin = far.skin.as_mut().unwrap();
    skin.binds.swap(0, 1);
    for weights in &mut skin.weights {
        for (bind, weight) in weights.binds.iter_mut().zip(weights.weights) {
            if weight > 0.0 {
                *bind = 1 - *bind;
            }
        }
    }
    assert_eq!(join(base.clone(), vec![far.clone()]).unwrap(), expected);
    base.skin.as_mut().unwrap().joints[0].name = "Tip".into();
    assert_eq!(
        check(&base, &far, 1).unwrap_err(),
        LevelError::AmbiguousJoint { level: 0, joint: "Tip".into() }
    );
    far.skin.as_mut().unwrap().joints[0].name = "Tip".into();
    assert_eq!(
        join(base, vec![far]).unwrap_err(),
        LevelError::AmbiguousJoint { level: 1, joint: "Tip".into() }
    );
}

/// A level that would never draw is refused, and a dropped part's error leaves the later levels room: each level's
/// error is the one before's and its own step at least, so none ties another.
#[test]
fn every_level_switches_at_its_own_distance() {
    let (lod0, levels) = gltf_levels();
    // LOD0 joined as its own level measures 0 from it, and would draw in its place at every distance.
    let error = join(lod0.clone(), vec![lod0.clone()]).unwrap_err();
    assert_eq!(error, LevelError::SameShape { level: 1, before: 0 });
    assert!(error.to_string().contains("draw in level 0's place at every distance"), "{error}");
    let error = join(lod0.clone(), vec![levels[0].clone(), levels[0].clone()]).unwrap_err();
    assert_eq!(error, LevelError::SameShape { level: 2, before: 1 });

    // `Cloth` dropped at levels 1 and 2: the part's absence (half the tube, 0.5 m) dominates both levels'
    // distance from LOD0, and the chain still sets level 2 a step (its sides, 0.1 (1 - cos 45°)) beyond level 1.
    let joined = join(lod0, levels.iter().map(skin_alone).collect()).unwrap();
    let errors: Vec<f32> = joined.lods.iter().map(|lod| lod.error).collect();
    assert!(errors[1] > 0.5 - 1e-3, "{errors:?}");
    assert!(errors[2] - errors[1] > 0.029, "{errors:?}");
}

/// A level whose exporter dropped a data set LOD0's slot carries is refused, naming the set: the outline would
/// change where it switches.
#[test]
fn a_level_without_lod0s_data_sets_is_refused() {
    let (mut lod0, levels) = gltf_levels();
    for vertex in &mut lod0.vertices {
        vertex.color = [255, 128, 255];
    }
    let error = join(lod0.clone(), levels.clone()).unwrap_err();
    assert_eq!(error, LevelError::DataSet { level: 1, slot: "Skin".into(), set: DATA_COLOUR });
    assert!(error.to_string().contains("export data colours"), "{error}");
    let painted: Vec<ImportedMesh> = (levels.iter().cloned())
        .map(|mut level| {
            level.vertices.iter_mut().for_each(|vertex| vertex.color = [255, 128, 255]);
            level
        })
        .collect();
    join(lod0.clone(), painted.clone()).expect("every level painted");

    lod0.authored_outline = vec![true; lod0.vertices.len()];
    let error = join(lod0.clone(), painted).unwrap_err();
    assert_eq!(error, LevelError::DataSet { level: 1, slot: "Skin".into(), set: OUTLINE_NORMALS });
}

/// A level group inside another has no one level (its place among the outer group's children, or its own
/// children's places?), so the FBX is refused by both groups' names: by the levels' reading, and by a cook that
/// asks for authored levels.
#[test]
fn a_level_group_inside_another_is_refused_by_name() {
    let path = fixture::folder().join("nested_level_group.fbx");
    let bytes = fs::read(&path).unwrap();
    let error = fbx::mesh_levels(&bytes).unwrap_err();
    assert!(
        matches!(&error, fbx::FbxImportError::NestedLevelGroup { group, outer }
            if group == "Limb_LODGroup" && outer == "Character_LODGroup"),
        "{error:?}"
    );
    let error = cook::cook_mesh(&path, &authored(), Cook::Desktop).unwrap_err();
    let text = std::iter::successors(Some(&error as &dyn std::error::Error), |error| error.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ");
    assert!(
        text.contains("level group Limb_LODGroup is inside level group Character_LODGroup")
            && text.contains("take it out of Character_LODGroup"),
        "{text}"
    );
    // The same limb, its group at the scene's root, reads.
    assert_eq!(fbx::mesh_levels(&fbx_bytes()).unwrap(), [0, 1, 2]);
}

/// Without a LOD0 node, a source asking for authored levels is told where LOD0 goes.
#[test]
fn authored_levels_need_a_lod0() {
    let error = level_count(&[1, 2]).unwrap_err();
    assert_eq!(error, LevelError::NoLod0 { found: vec![1, 2] });
    assert!(error.to_string().contains("name it `_LOD0`"), "{error}");
    assert_eq!(level_count(&[0, 1, 2]), Ok(2));
}

#[test]
fn collapsed_faces_still_cover_their_segment_or_point() {
    let segment = [Vec3::ZERO, Vec3::X];
    let split = [Vec3::ZERO, Vec3::X * 0.5, Vec3::X];
    for face in [[0, 0, 1], [1, 0, 0], [0, 1, 0]] {
        assert_eq!(deviation(&segment, &[face], &split, &[[0, 1, 2]]), 0.0);
    }
    assert_eq!(closest_point(Vec3::Y, Vec3::X, Vec3::X, Vec3::X), Vec3::X);
}

#[test]
fn deviation_is_the_farthest_vertex_from_the_other_surface() {
    let (lod0, _) = gltf_levels();
    let positions: Vec<Vec3> = lod0.vertices.iter().map(|v| Vec3::from(v.position)).collect();
    let triangles = lod0.indices.as_chunks::<3>().0.to_vec();
    assert_eq!(deviation(&positions, &triangles, &positions, &triangles), 0.0);
    let moved: Vec<Vec3> = positions.iter().map(|p| *p + Vec3::new(0.0, 0.0, 0.25)).collect();
    let found = deviation(&positions, &triangles, &moved, &triangles);
    assert!(found > 0.2 && found <= 0.25 + 1e-6, "{found}");
    let square = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)];
    let above = square.map(|p| p + Vec3::Z * 0.5);
    assert_eq!(deviation(&square, &[[0, 1, 2], [2, 1, 3]], &above, &[[0, 1, 2], [2, 1, 3]]), 0.5);
}

/// A cook of `files` (name, bytes, importer, ID) in one folder on `cook`, through its audit: the folder it cooked to
/// and what it made; or its error, with every cause.
fn cook_folder(
    dir: &TempDir,
    files: &[(&str, Vec<u8>, ImportSettings, AssetId)],
    cook: Cook,
) -> Result<(PathBuf, cook::CookReport), String> {
    let source = dir.path().join("content");
    fs::create_dir_all(source.join("limb")).unwrap();
    for (file, bytes, importer, id) in files {
        let path = source.join("limb").join(file);
        fs::write(&path, bytes).unwrap();
        fs::write(meta::sidecar_path(&path), to_ron(&AssetMeta::new(*id, importer.clone())).unwrap())
            .unwrap();
    }
    let out = dir.path().join(cook.name());
    let options = CookOptions { cook, cache: None, locked: false, editor: false };
    let causes = |error: &dyn std::error::Error| {
        std::iter::successors(Some(error), |error| error.source())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(": ")
    };
    let report = cook::cook_dir(&source, &out, &options).map_err(|error| causes(&error))?;
    crate::audit::write(&source, &out, cook, None, &report).map_err(|error| causes(&error))?;
    Ok((out, report))
}

/// What a cook made, by file name.
fn outputs(report: &cook::CookReport) -> Vec<String> {
    let mut names: Vec<String> = (report.assets.iter())
        .map(|asset| asset.output.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The handoff's recipe for a levelled character (docs/m6-handoff.md, "With levels you modelled"), walked: its
/// clips in a file of their own (`limb_clips.glb`) whose sidecar makes it an animation source (`GltfClips`, with
/// the `clips` settings, and `humanoid` where there is one, the model's sidecar can't hold), the levelled model's
/// sidecar naming that file's ID as its `skeleton`. It cooks, on both cooks and through the audit: the clips
/// file's skeleton and clip, and the model's levels on that skeleton, as authored. An animation source never cooks
/// a mesh, so whether the export took the rig alone, LOD0 with it, or every level, each cook writes the same files
/// to the byte.
#[test]
fn a_levelled_characters_clips_cook_from_a_file_of_their_own() {
    let clips_id = meta::IdSource::seeded(7).next_id().unwrap();
    let limb_id = meta::IdSource::seeded(8).next_id().unwrap();
    let model = ImportSettings::Gltf(MeshSettings { skeleton: Some(clips_id), ..authored() });
    let animations = ImportSettings::GltfClips(crate::clip::ClipSettings::default());
    let skeleton_id = meta::sub_asset_id(clips_id, cook::SKELETON);
    // Each cook's skeleton, clip and mesh bytes from the rig alone, which every other export must write too.
    let mut alone: [Option<[Vec<u8>; 3]>; 2] = [None, None];
    for along in [0, 1, LEVELS.len()] {
        for (at, cook) in [Cook::Desktop, Cook::Mobile].into_iter().enumerate() {
            let dir = TempDir::new(&format!("split_clips_{along}_{}", cook.name()));
            let files = [
                ("limb.glb", glb(), model.clone(), limb_id),
                ("limb_clips.glb", fixture::write_clips_gltf(along), animations.clone(), clips_id),
            ];
            let (_, report) = cook_folder(&dir, &files, cook).unwrap();
            let what = format!("{along} levels along, {}", cook.name());
            assert_eq!(
                outputs(&report),
                ["limb.smesh", &format!("limb_clips.{}.sclip", fixture::CLIP), "limb_clips.sskel"],
                "{what}: no mesh from the clips file"
            );
            let read = |id: AssetId| {
                let asset = report.assets.iter().find(|asset| asset.id == id).expect("cooked");
                crate::test_util::read_aligned(&asset.output)
            };
            let skeleton_bytes = read(skeleton_id);
            let skeleton = sapphire_assets::skeleton::Skeleton::read(&skeleton_bytes).unwrap();
            let mesh_bytes = read(limb_id);
            let mesh = sapphire_assets::mesh::Mesh::read(&mesh_bytes).unwrap();
            let levels = if cook == Cook::Mobile { LEVELS.len() - 1 } else { LEVELS.len() };
            assert_eq!(mesh.lods.len(), levels, "{what}: the model's levels, as authored");
            assert_eq!(mesh.skin.as_ref().unwrap().skeleton.as_ref().copied(), Some(skeleton_id), "{what}");
            let clip_id =
                report.assets.iter().find(|asset| asset.name == fixture::CLIP).expect("the clip").id;
            let clip_bytes = read(clip_id);
            let clip = sapphire_assets::clip::Clip::read(&clip_bytes).unwrap();
            assert_eq!(clip.skeleton.as_ref().copied(), Some(skeleton_id), "{what}");
            clip.check_skeleton(skeleton).unwrap();
            let written = [skeleton_bytes.to_vec(), clip_bytes.to_vec(), mesh_bytes.to_vec()];
            let first = alone[at].get_or_insert_with(|| written.clone());
            for (name, (a, b)) in ["skeleton", "clip", "mesh"].into_iter().zip(first.iter().zip(&written)) {
                assert!(a == b, "{what}: the {name} isn't the bytes the rig alone cooks");
            }
        }
    }
}

/// The clips file read as a model instead (`Gltf` with `clips`), which the recipe doesn't ask for: with the rig
/// alone it's refused, having no triangles; with LOD0 along, LOD0 cooks a second time, as a mesh of the clips
/// file's own.
#[test]
fn a_clips_file_read_as_a_model_is_refused_or_cooks_a_second_mesh() {
    let clips_id = meta::IdSource::seeded(7).next_id().unwrap();
    let limb_id = meta::IdSource::seeded(8).next_id().unwrap();
    let model = ImportSettings::Gltf(MeshSettings { skeleton: Some(clips_id), ..authored() });
    let as_a_model =
        ImportSettings::Gltf(MeshSettings { clips: Some(Default::default()), ..MeshSettings::default() });
    let files = |along| {
        [
            ("limb.glb", glb(), model.clone(), limb_id),
            ("limb_clips.glb", fixture::write_clips_gltf(along), as_a_model.clone(), clips_id),
        ]
    };
    let dir = TempDir::new("split_clips_as_a_model_alone");
    let error = cook_folder(&dir, &files(0), Cook::Desktop).unwrap_err();
    assert!(error.contains("limb_clips.glb") && error.contains("the scene contains no triangles"), "{error}");
    let dir = TempDir::new("split_clips_as_a_model_with_lod0");
    let (_, report) = cook_folder(&dir, &files(1), Cook::Desktop).unwrap();
    assert!(outputs(&report).contains(&"limb_clips.smesh".to_owned()), "{:?}", outputs(&report));
}
