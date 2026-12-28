//! Hot reload: remounting changed packs and swapping new versions in behind handles.

use std::collections::HashMap;

use super::*;
use crate::mesh::ArchivedSlotMaterial;
use crate::pack::PackReader;
use crate::rig::CharacterRig;

/// What an uploader saw: each asset's kind, ID and generation.
type Uploaded = Vec<(AssetKind, AssetId, u32)>;

/// An uploader that accepts everything and records what it saw.
fn recording(uploads: &mut Uploaded) -> impl FnMut(Upload<'_>) -> Result<(), UploadError> + '_ {
    |upload| {
        uploads.push((upload.kind(), upload.id(), upload.generation()));
        Ok(())
    }
}

/// The character pack with its texture filled with `fill` and `material` as its material.
fn character_pack(fill: u8, material: &[u8]) -> Vec<u8> {
    write_pack(vec![
        packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, fill)),
        packed(id(MATERIAL), AssetKind::Material, material),
        packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL))),
    ])
    .unwrap()
}

/// The character's material, unchanged.
fn same_material() -> Vec<u8> {
    material_bytes(Some(id(TEXTURE)))
}

/// The character's material with another base color.
fn tinted_material() -> Vec<u8> {
    let document = AnimeCharacterMaterial {
        base_color: [0.5, 0.25, 0.125, 1.0],
        base_color_map: Some(id(TEXTURE)),
        ..AnimeCharacterMaterial::default()
    };
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    Material::from_document(&document, &swizzles).unwrap().to_cooked().unwrap().into_vec()
}

/// The character's mesh, loaded and on the GPU, with the slot each asset was uploaded for.
fn loaded_character(server: &mut AssetServer) -> (Handle<Mesh>, HashMap<AssetId, AssetSlot>) {
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let mut slots = HashMap::new();
    server
        .finish(&mesh, |upload| {
            slots.insert(upload.id(), upload.slot());
            Ok(())
        })
        .unwrap();
    (mesh, slots)
}

/// Runs frames until nothing is read, decoded, waiting or queued: what follows a remount.
pub(super) fn settle(
    server: &mut AssetServer,
    mut upload: impl FnMut(Upload<'_>) -> Result<(), UploadError>,
) {
    for _ in 0..1000 {
        server.update();
        let report = server.upload(&mut upload);
        let stats = server.stats();
        let busy = stats.reads_in_flight + stats.loading + stats.waiting + stats.reloading + report.pending;
        if report.assets == 0 && busy == 0 {
            return;
        }
        if report.assets == 0 {
            server.wait(Duration::from_millis(50));
        }
    }
    panic!("hot reload never settled: {:?}", server.stats());
}

#[test]
fn a_changed_asset_reloads_behind_its_handle_and_its_dependents_follow() {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, slots) = loaded_character(&mut server);
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    let old_material = server.get(&material).unwrap().params().to_vec();

    source.insert("shared", character_pack(9, &same_material()));
    let report = server.remount("shared").unwrap();
    assert_eq!(report, RemountReport { changed: 1, removed: 0, reloading: 1 });
    // The version it has stays ready, and readable, while the new one loads.
    assert_eq!(server.state(&texture), LoadState::Ready);
    assert_eq!(server.stats().reloading, 1);

    let mut uploads = Vec::new();
    settle(&mut server, |upload| {
        assert_eq!(slots[&upload.id()], upload.slot(), "the same slot, so the app replaces its copy");
        if let Some(texture) = upload.get::<TextureAsset>() {
            assert_eq!(texture.levels[0][0], 9, "the new version");
        }
        uploads.push((upload.kind(), upload.id(), upload.generation()));
        Ok(())
    });
    // The texture's new version, then the material that binds it, sent again from its kept bytes.
    // The mesh names its material by the renderer's handle, which an in-place update keeps.
    assert_eq!(uploads, [(AssetKind::Texture, id(TEXTURE), 1), (AssetKind::Material, id(MATERIAL), 1)]);
    assert_eq!(
        [server.generation(&texture), server.generation(&material), server.generation(&mesh)],
        [1, 1, 0]
    );
    assert_eq!(server.get(&material).unwrap().params(), old_material, "a rebinding keeps the bytes");
    assert_eq!(
        server.take_changes(),
        [
            AssetChange::Reloaded {
                id: id(TEXTURE),
                kind: AssetKind::Texture,
                slot: slots[&id(TEXTURE)],
                generation: 1
            },
            AssetChange::Reloaded {
                id: id(MATERIAL),
                kind: AssetKind::Material,
                slot: slots[&id(MATERIAL)],
                generation: 1
            },
        ]
    );
    let stats = server.stats();
    assert_eq!((stats.reloads, stats.reload_failures, stats.reloading, stats.assets), (2, 0, 0, 3));
    assert_eq!(server.state(&mesh), LoadState::Ready);
    assert!(server.take_changes().is_empty());
}

/// An asset's cooked hash is the mounted pack's, loaded or not: a remount that changes its bytes changes it, and
/// leaves an unchanged one's as it was (M6 U12b, what a pushed audio pack's reload compares).
#[test]
fn a_cooked_hash_follows_the_pack_a_remount_mounts() {
    let (mut server, source) = serve(character(), unlimited());
    let before = [TEXTURE, MATERIAL, MESH].map(|asset| server.cooked_hash(id(asset)).unwrap());
    source.insert("shared", character_pack(9, &same_material()));
    server.remount("shared").unwrap();
    let after = [TEXTURE, MATERIAL, MESH].map(|asset| server.cooked_hash(id(asset)).unwrap());
    assert_ne!(after[0], before[0], "the texture's new bytes");
    assert_eq!(after[1..], before[1..]);
    assert_eq!(server.cooked_hash(id(99)), None, "no pack holds it");
}

/// A split texture's tail and levels each reload behind their handles, in the slots they were uploaded
/// for, the tail before its level (M5 M3).
#[test]
fn a_split_texture_reloads_its_tail_then_its_levels() {
    let (mut server, source) = serve(split_texture(10), unlimited());
    let (_mesh, mut slots) = loaded_character(&mut server);
    let level = TextureLevel::id(id(TEXTURE), 0);
    let _level: Handle<TextureLevel> = server.load(level).unwrap();
    settle(&mut server, |upload| {
        slots.insert(upload.id(), upload.slot());
        Ok(())
    });
    assert!(slots.contains_key(&level), "the level was asked for and uploaded");

    source.insert("shared", write_pack(split_texture(40)).unwrap());
    let report = server.remount("shared").unwrap();
    assert_eq!((report.changed, report.removed), (2, 0), "the tail and its level");
    let mut uploads = Vec::new();
    settle(&mut server, |upload| {
        assert_eq!(slots[&upload.id()], upload.slot(), "the same slot, so the app replaces its copy");
        if let Some(level) = upload.get::<TextureLevel>() {
            assert_eq!(level.data()[0], 40, "the new version");
        }
        uploads.push((upload.kind(), upload.id(), upload.generation()));
        Ok(())
    });
    let at = |upload| uploads.iter().position(|seen| *seen == upload);
    let tail = at((AssetKind::Texture, id(TEXTURE), 1)).expect("the tail reloads");
    let level = at((AssetKind::TextureLevel, level, 1)).expect("its level reloads");
    assert!(tail < level, "{uploads:?}");
}

#[test]
fn a_new_version_loads_its_new_dependencies_first_and_releases_the_old_ones() {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    // The material samples texture 4 instead.
    source.insert(
        "shared",
        write_pack(vec![
            packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 7)),
            packed(id(4), AssetKind::Texture, &texture_bytes(4, 4, 5)),
            packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(4)))),
            packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL))),
        ])
        .unwrap(),
    );
    assert_eq!(server.remount("shared").unwrap(), RemountReport { changed: 2, removed: 0, reloading: 1 });
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(AssetKind::Texture, id(4), 0), (AssetKind::Material, id(MATERIAL), 1)]);
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert_eq!(server.get(&material).unwrap().textures[0].texture(), Some(id(4)));
    // The texture only the old version used lost its last user.
    server.update();
    server.unload_unused();
    let unloaded: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    assert_eq!(unloaded, [id(TEXTURE)]);
    drop((mesh, material));
}

#[test]
fn a_reload_waits_for_its_dependencies_new_versions() {
    let (mut server, source) = serve(character(), unlimited());
    let (_mesh, _) = loaded_character(&mut server);
    // Both the texture and the material that binds it change.
    source.insert("shared", character_pack(9, &tinted_material()));
    assert_eq!(server.remount("shared").unwrap().reloading, 2);
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    // The material's new version binds the texture's: it goes once, after it.
    assert_eq!(uploads, [(AssetKind::Texture, id(TEXTURE), 1), (AssetKind::Material, id(MATERIAL), 1)]);
}

#[test]
fn a_new_version_that_fails_keeps_the_old_one_and_is_reported() {
    // A corrupt block in the texture's new version.
    let (mut server, source) = serve(character(), unlimited());
    let (_mesh, _) = loaded_character(&mut server);
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    let mut bytes = character_pack(9, &same_material());
    let reader = PackReader::new(&bytes).unwrap();
    let block = reader.toc().blocks(reader.toc().find(id(TEXTURE)).unwrap())[0];
    bytes[block.offset as usize] ^= 1;
    source.insert("shared", bytes);
    assert_eq!(server.remount("shared").unwrap().reloading, 1);
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert!(uploads.is_empty(), "nothing reaches the GPU, the material isn't sent again");
    assert_eq!((server.state(&texture), server.generation(&texture)), (LoadState::Ready, 0));
    let error = LoadError::Pack(PackError::BlockHash { id: id(TEXTURE), block: 0 });
    assert_eq!(
        server.take_changes(),
        [AssetChange::ReloadFailed { id: id(TEXTURE), kind: AssetKind::Texture, error }]
    );

    // A material that isn't one any more.
    let (mut server, source) = serve(character(), unlimited());
    let (_mesh, _) = loaded_character(&mut server);
    let mut assets = character();
    assets[1] =
        PackAsset::encode(id(MATERIAL), AssetKind::Material, Codec::Lz4, &[7; 64], vec![], 3).unwrap();
    source.insert("shared", write_pack(assets).unwrap());
    server.remount("shared").unwrap();
    settle(&mut server, |_| Ok(()));
    let changes = server.take_changes();
    assert!(
        matches!(&changes[..], [AssetChange::ReloadFailed { error: LoadError::Invalid { .. }, .. }]),
        "{changes:?}"
    );
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert_eq!(server.get(&material).unwrap().textures[0].texture(), Some(id(TEXTURE)), "the old version");

    // An upload the app refuses: the texture keeps its version, and nothing binds the new one.
    let (mut server, source) = serve(character(), unlimited());
    let (_mesh, _) = loaded_character(&mut server);
    source.insert("shared", character_pack(9, &same_material()));
    server.remount("shared").unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, |upload| {
        uploads.push(upload.kind());
        Err("out of memory".into())
    });
    assert_eq!(uploads, [AssetKind::Texture]);
    let stats = server.stats();
    assert_eq!((stats.reloads, stats.reload_failures, stats.failures, stats.ready), (0, 1, 0, 3));
}

#[test]
fn residency_includes_a_replacement_until_it_is_cancelled_or_committed() {
    let (mut server, source) = serve(character(), unlimited());
    let (_mesh, _) = loaded_character(&mut server);
    let kind = AssetKind::Texture.index();
    let before = server.stats().resident[kind];
    let new_bytes = texture_bytes(8, 8, 9);
    let mut assets = character();
    assets[0] = packed(id(TEXTURE), AssetKind::Texture, &new_bytes);
    source.insert("shared", write_pack(assets).unwrap());
    server.remount("shared").unwrap();
    assert_eq!(server.stats().resident[kind], before + new_bytes.len() as u64);
    // Undo the edit before its replacement completes; cancelled work no longer reserves bytes.
    source.insert("shared", write_pack(character()).unwrap());
    server.remount("shared").unwrap();
    assert_eq!(server.stats().resident[kind], before);
    let mut assets = character();
    assets[0] = packed(id(TEXTURE), AssetKind::Texture, &new_bytes);
    source.insert("shared", write_pack(assets).unwrap());
    server.remount("shared").unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.stats().resident[kind], new_bytes.len() as u64);
}

#[test]
fn retained_assets_report_removal_only_when_they_leave() {
    let (mut server, source) = serve(character(), unlimited());
    let (_mesh, _) = loaded_character(&mut server);
    let mut remaining = character();
    remaining.pop();
    source.insert("shared", write_pack(remaining.clone()).unwrap());
    server.remount("shared").unwrap();
    assert_eq!(server.take_changes(), [AssetChange::Removed { id: id(MESH), kind: AssetKind::Mesh }]);
    remaining[0] = packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 9));
    source.insert("shared", write_pack(remaining).unwrap());
    server.remount("shared").unwrap();
    assert!(server.take_changes().iter().all(|change| !matches!(change, AssetChange::Removed { .. })));
}

#[test]
fn assets_removed_from_their_pack_keep_their_version_until_they_are_back() {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    // The pack loses the mesh.
    source.insert("shared", write_pack(character().into_iter().take(2).collect()).unwrap());
    assert_eq!(server.remount("shared").unwrap(), RemountReport { changed: 0, removed: 1, reloading: 0 });
    assert_eq!(server.take_changes(), [AssetChange::Removed { id: id(MESH), kind: AssetKind::Mesh }]);
    assert_eq!(server.state(&mesh), LoadState::Ready);
    assert!(!server.contains(id(MESH)));
    // A new renderer can't get it: its bytes went with the GPU upload. The material kept its own.
    server.reupload_all();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    server.finish(&material, |_| Ok(())).unwrap();
    assert_eq!(server.state(&mesh), LoadState::Failed(LoadError::Removed(id(MESH))));

    // Back in its pack, a mesh still in use loads again.
    source.insert("shared", write_pack(character()).unwrap());
    assert_eq!(server.remount("shared").unwrap(), RemountReport { changed: 1, removed: 0, reloading: 1 });
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(AssetKind::Mesh, id(MESH), 0)]);
    assert_eq!(server.state(&mesh), LoadState::Ready);
}

#[test]
fn changed_assets_nothing_uses_are_unloaded_and_loading_ones_start_again() {
    let (mut server, source) = serve(textures(2), unlimited());
    let cached: Handle<TextureAsset> = server.load(id(1)).unwrap();
    server.finish(&cached, |_| Ok(())).unwrap();
    drop(cached);
    server.update();
    // Asked for and not yet on the GPU: read, perhaps decoded.
    let loading: Handle<TextureAsset> = server.load(id(2)).unwrap();
    source.insert(
        "shared",
        write_pack(
            (1..=2).map(|n| packed(id(n), AssetKind::Texture, &texture_bytes(8, 8, 40 + n))).collect(),
        )
        .unwrap(),
    );
    assert_eq!(server.remount("shared").unwrap(), RemountReport { changed: 2, removed: 0, reloading: 1 });
    let unloaded: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    assert_eq!(unloaded, [id(1)], "the cache's copy is stale: the next load reads the new one");
    server
        .finish(&loading, |upload| {
            let texture = upload.get::<TextureAsset>().unwrap();
            assert_eq!(
                (texture.levels[0][0], upload.generation()),
                (42, 0),
                "the new bytes, as a first load"
            );
            Ok(())
        })
        .unwrap();
    assert!(server.take_changes().is_empty(), "nothing loaded was replaced");
}

#[test]
fn rigs_reload_without_the_gpu() {
    let rig = |joints| CharacterRig { joint_count: joints, ..CharacterRig::default() }.to_cooked().unwrap();
    let (mut server, source) = serve(vec![packed(id(20), AssetKind::Rig, &rig(2))], unlimited());
    let handle: Handle<CharacterRig> = server.load(id(20)).unwrap();
    server.finish(&handle, |_| Ok(())).unwrap();
    source.insert("shared", write_pack(vec![packed(id(20), AssetKind::Rig, &rig(3))]).unwrap());
    server.remount("shared").unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert!(uploads.is_empty());
    assert_eq!((server.get(&handle).unwrap().joint_count.to_native(), server.generation(&handle)), (3, 1));
    assert!(matches!(&server.take_changes()[..], [AssetChange::Reloaded { generation: 1, .. }]));
}

#[test]
fn a_new_renderer_gets_the_new_version_of_an_asset_reloading() {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    source.insert("shared", character_pack(9, &same_material()));
    server.remount("shared").unwrap();
    // Device loss before the new texture reached the GPU: the new renderer gets it, and the
    // material that binds it comes as a new generation, for an app keeping its old renderer.
    server.reupload_all();
    let mut uploads = Vec::new();
    server
        .finish(&mesh, |upload| {
            if let Some(texture) = upload.get::<TextureAsset>() {
                assert_eq!(texture.levels[0][0], 9);
            }
            uploads.push((upload.kind(), upload.id(), upload.generation()));
            Ok(())
        })
        .unwrap();
    assert_eq!(
        uploads,
        [
            (AssetKind::Texture, id(TEXTURE), 1),
            (AssetKind::Material, id(MATERIAL), 1),
            (AssetKind::Mesh, id(MESH), 0)
        ]
    );
    assert_eq!(server.take_changes().len(), 2);
    settle(&mut server, |_| panic!("nothing more to upload"));
}

/// A new renderer's uploader: it starts empty, and a mesh's slots resolve through what it holds
/// by then, or the upload is refused, as the sandbox's refuses one
/// (`Renderer::upload_slot_materials`).
#[derive(Default)]
struct NewRenderer {
    held: Uploaded,
    /// An asset it refuses.
    refuses: Option<AssetId>,
}

impl NewRenderer {
    fn upload(&mut self, upload: Upload<'_>) -> Result<(), UploadError> {
        if self.refuses == Some(upload.id()) {
            return Err("out of memory".into());
        }
        if let Some(mesh) = upload.get::<Mesh>() {
            for slot in mesh.materials.iter() {
                if let ArchivedSlotMaterial::Asset(material) = &slot.material
                    && !self.held.iter().any(|(_, id, _)| id == material)
                {
                    return Err(format!("slot {} names material {material}, not uploaded", slot.name).into());
                }
            }
        }
        self.held.push((upload.kind(), upload.id(), upload.generation()));
        Ok(())
    }
}

const NEW_MATERIAL: u8 = 4;

/// The character's pack, with its mesh's new version on a new material.
fn pack_with_mesh_on_new_material() -> Vec<u8> {
    write_pack(vec![
        packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 7)),
        packed(id(MATERIAL), AssetKind::Material, &same_material()),
        packed(id(NEW_MATERIAL), AssetKind::Material, &material_bytes(None)),
        packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(NEW_MATERIAL))),
    ])
    .unwrap()
}

/// The character's mesh after a reload of it failed: its new version names a new material, which
/// the renderer refused. It stays ready with the version it had.
fn mesh_whose_reload_failed() -> (AssetServer, Arc<MemoryPackSource>, Handle<Mesh>) {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    source.insert("shared", pack_with_mesh_on_new_material());
    assert_eq!(server.remount("shared").unwrap().reloading, 1);
    settle(&mut server, |upload| {
        assert_ne!(upload.id(), id(MESH), "its new version waits on the material");
        Err("out of memory".into())
    });
    assert!(matches!(
        &server.take_changes()[..],
        [AssetChange::ReloadFailed { kind: AssetKind::Mesh, error: LoadError::Dependency { .. }, .. }]
    ));
    assert_eq!((server.state(&mesh), server.generation(&mesh)), (LoadState::Ready, 0));
    // The refused material went with its last user.
    assert_eq!(
        server.take_unloaded().iter().map(|unloaded| unloaded.id).collect::<Vec<_>>(),
        [id(NEW_MATERIAL)]
    );
    (server, source, mesh)
}

#[test]
fn a_new_renderer_after_a_failed_reload_gets_the_new_version_as_a_new_generation() {
    let (mut server, _source, mesh) = mesh_whose_reload_failed();
    // The pack no longer holds the version the mesh has, and its new material loads this time.
    server.reupload_all();
    let mut renderer = NewRenderer::default();
    server.finish(&mesh, |upload| renderer.upload(upload)).unwrap();
    let sent = |wanted: AssetId| renderer.held.iter().position(|&(_, id, _)| id == wanted);
    assert!(
        sent(id(NEW_MATERIAL)).unwrap() < sent(id(MESH)).unwrap(),
        "the material it names first: {:?}",
        renderer.held
    );
    assert_eq!(
        renderer.held[sent(id(MESH)).unwrap()],
        (AssetKind::Mesh, id(MESH), 1),
        "an app that keeps its old renderer replaces the version it has"
    );
    assert_eq!(server.generation(&mesh), 1);
    assert!(server.take_changes().iter().any(|change| matches!(
        change,
        AssetChange::Reloaded { id: reloaded, kind: AssetKind::Mesh, generation: 1, .. } if *reloaded == id(MESH)
    )));

    // Its old dependencies went with its old version. `reupload_all` asked for them too, so their
    // reads may still land, but nothing else is on its way.
    settle(&mut server, |upload| {
        assert!(
            [id(TEXTURE), id(MATERIAL)].contains(&upload.id()),
            "nothing more to upload: {:?}",
            upload.id()
        );
        Ok(())
    });
    server.update();
    server.unload_unused();
    let mut unloaded: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    unloaded.sort();
    assert_eq!(unloaded, [id(TEXTURE), id(MATERIAL)]);
    assert_eq!(server.stats().assets, 2, "the mesh and its new material");
}

#[test]
fn a_new_version_refused_again_fails_with_the_reason_and_is_a_new_generation_when_it_loads() {
    let (mut server, _source, mesh) = mesh_whose_reload_failed();
    server.reupload_all();
    let mut renderer = NewRenderer { refuses: Some(id(NEW_MATERIAL)), ..NewRenderer::default() };
    let error = LoadError::Dependency { id: id(MESH), dependency: id(NEW_MATERIAL) };
    assert_eq!(server.finish(&mesh, |upload| renderer.upload(upload)), Err(error.clone()));
    assert_eq!(server.state(&mesh), LoadState::Failed(error));
    assert!(
        !renderer.held.iter().any(|&(_, held, _)| held == id(MESH)),
        "never sent without its material: {:?}",
        renderer.held
    );
    assert_eq!(server.generation(&mesh), 0);

    // Tried again, it is still other bytes than the version an old renderer holds.
    server.load::<Mesh>(id(MESH)).unwrap();
    let mut renderer = NewRenderer::default();
    server.finish(&mesh, |upload| renderer.upload(upload)).unwrap();
    // The other assets `reupload_all` asked for are read on workers, so one may land after it.
    assert!(renderer.held.contains(&(AssetKind::Mesh, id(MESH), 1)), "{:?}", renderer.held);
    assert_eq!(server.generation(&mesh), 1);
}

#[test]
fn a_new_version_that_cant_be_read_after_a_failed_reload_fails_with_the_reason() {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    source.insert("shared", corrupt(character_pack(9, &same_material()), id(TEXTURE)));
    server.remount("shared").unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.stats().reload_failures, 1);
    server.reupload_all();
    let mut renderer = NewRenderer::default();
    assert!(server.finish(&mesh, |upload| renderer.upload(upload)).is_err());
    let error = LoadError::Pack(PackError::BlockHash { id: id(TEXTURE), block: 0 });
    assert_eq!(server.state(&texture), LoadState::Failed(error));
}

#[test]
fn a_texture_refused_once_reaches_a_new_renderer_as_a_new_generation_and_its_material_rebinds() {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    let new_version = texture_bytes(8, 8, 9);
    let pack = |extra: Option<PackAsset>| {
        let mut assets = vec![
            packed(id(TEXTURE), AssetKind::Texture, &new_version),
            packed(id(MATERIAL), AssetKind::Material, &same_material()),
            packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL))),
        ];
        assets.extend(extra);
        write_pack(assets).unwrap()
    };
    source.insert("shared", pack(None));
    server.remount("shared").unwrap();
    settle(&mut server, |_| Err("out of memory".into()));
    assert_eq!(server.generation(&texture), 0);

    server.reupload_all();
    let mut uploads = Vec::new();
    server
        .finish(&mesh, |upload| {
            if let Some(texture) = upload.get::<TextureAsset>() {
                assert_eq!(texture.levels[0][0], 9);
            }
            uploads.push((upload.kind(), upload.id(), upload.generation()));
            Ok(())
        })
        .unwrap();
    assert_eq!(
        uploads,
        [
            (AssetKind::Texture, id(TEXTURE), 1),
            (AssetKind::Material, id(MATERIAL), 1),
            (AssetKind::Mesh, id(MESH), 0)
        ]
    );
    assert_eq!(server.generation(&texture), 1);
    // The slot knows the version it holds now: its size counts, and another change in the pack
    // doesn't load it again.
    assert_eq!(server.stats().resident[AssetKind::Texture.index()], new_version.len() as u64);
    source.insert("shared", pack(Some(packed(id(9), AssetKind::Texture, &texture_bytes(4, 4, 1)))));
    assert_eq!(server.remount("shared").unwrap(), RemountReport { changed: 1, removed: 0, reloading: 0 });
}

#[test]
fn a_kept_version_goes_to_a_new_renderer_as_it_is_after_a_failed_reload() {
    // A material keeps its bytes, so the version it has can still be sent.
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    let old = server.get(&material).unwrap().params().to_vec();
    source.insert("shared", character_pack(7, &tinted_material()));
    server.remount("shared").unwrap();
    settle(&mut server, |_| Err("out of memory".into()));
    assert_eq!(server.stats().reload_failures, 1);
    server.reupload_all();
    let mut uploads = Vec::new();
    server.finish(&mesh, recording(&mut uploads)).unwrap();
    assert_eq!(
        uploads,
        [
            (AssetKind::Texture, id(TEXTURE), 0),
            (AssetKind::Material, id(MATERIAL), 0),
            (AssetKind::Mesh, id(MESH), 0)
        ]
    );
    assert_eq!(server.get(&material).unwrap().params(), old, "the old version, as generation 0");
}

#[test]
fn remounting_checks_the_pack_and_keeps_the_mounted_one_on_failure() {
    let (mut server, source) = serve(character(), unlimited());
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    server.finish(&texture, |_| Ok(())).unwrap();
    assert!(matches!(server.remount("zone"), Err(MountError::NotMounted(_))));
    // The same pack again changes nothing.
    source.insert("shared", write_pack(character()).unwrap());
    assert_eq!(server.remount("shared").unwrap(), RemountReport::default());

    // A corrupt pack isn't mounted; the mounted one still loads.
    let mut corrupt = character_pack(9, &same_material());
    corrupt[0] = b'X';
    source.insert("shared", corrupt);
    assert!(matches!(server.remount("shared"), Err(MountError::Pack { source: PackError::NotAPack, .. })));
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.finish(&mesh, |_| Ok(())).unwrap();

    // Nor one that holds another mounted pack's asset.
    source.insert(
        "zone",
        write_pack(vec![packed(id(9), AssetKind::Texture, &texture_bytes(4, 4, 1))]).unwrap(),
    );
    server.mount_now("zone").unwrap();
    let mut assets = character();
    assets.push(packed(id(9), AssetKind::Texture, &texture_bytes(4, 4, 2)));
    source.insert("shared", write_pack(assets).unwrap());
    assert!(matches!(server.remount("shared"), Err(MountError::Duplicate { .. })));
    assert!(server.take_changes().is_empty());
    assert_eq!(server.generation(&texture), 0);
}

/// `bytes`, a pack, with the first block of asset `id` corrupted.
fn corrupt(mut bytes: Vec<u8>, id: AssetId) -> Vec<u8> {
    let reader = PackReader::new(&bytes).unwrap();
    let block = reader.toc().blocks(reader.toc().find(id).unwrap())[0];
    bytes[block.offset as usize] ^= 1;
    bytes
}

/// Decodes everything in flight without uploading anything.
fn decode_all(server: &mut AssetServer) {
    while server.stats().reads_in_flight > 0 {
        server.update();
        server.wait(Duration::from_millis(50));
    }
}

#[test]
fn a_repaired_pack_with_the_same_table_retries_what_its_corrupt_blocks_failed() {
    // The table of contents hashes what the blocks should hold, so a pack copied badly and its repair
    // have the same one.
    let whole = write_pack(character()).unwrap();
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", corrupt(whole.clone(), id(TEXTURE)));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert!(server.finish(&mesh, |_| Ok(())).is_err());

    source.insert("shared", whole);
    let report = server.remount("shared").unwrap();
    assert_eq!((report.changed, report.removed), (0, 0));
    assert!(report.reloading > 0);
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.state(&mesh), LoadState::Ready);

    // The same for a new version of an asset that's ready.
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    let edited = character_pack(9, &same_material());
    source.insert("shared", corrupt(edited.clone(), id(TEXTURE)));
    server.remount("shared").unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.generation(&texture), 0);
    source.insert("shared", edited);
    assert_eq!(server.remount("shared").unwrap().reloading, 1);
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.generation(&texture), 1);

    // Nothing has failed since, so the same pack again changes nothing.
    assert_eq!(server.remount("shared").unwrap(), RemountReport::default());
}

#[test]
fn a_new_dependency_that_fails_fails_every_new_version_waiting_on_it() {
    // Two materials, edited in one cook to sample a new texture whose block is corrupt.
    let other = id(5);
    let (mut server, source) = serve(
        vec![
            packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 7)),
            packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(TEXTURE)))),
            packed(other, AssetKind::Material, &material_bytes(Some(id(TEXTURE)))),
        ],
        unlimited(),
    );
    let materials: [Handle<Material>; 2] = [id(MATERIAL), other].map(|n| server.load(n).unwrap());
    for material in &materials {
        server.finish(material, |_| Ok(())).unwrap();
    }
    let pack = write_pack(vec![
        packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 7)),
        packed(id(4), AssetKind::Texture, &texture_bytes(4, 4, 9)),
        packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(4)))),
        packed(other, AssetKind::Material, &material_bytes(Some(id(4)))),
    ])
    .unwrap();
    source.insert("shared", corrupt(pack, id(4)));
    assert_eq!(server.remount("shared").unwrap().reloading, 2);
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert!(uploads.is_empty());
    for material in &materials {
        assert_eq!(server.get(material).unwrap().textures[0].texture(), Some(id(TEXTURE)), "the old version");
    }
    let failed = server.take_changes();
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(
        failed
            .iter()
            .all(|change| matches!(change, AssetChange::ReloadFailed { kind: AssetKind::Material, .. }))
    );
}

#[test]
fn a_failed_asset_retried_by_a_remount_finds_its_dependencies_in_the_new_pack() {
    // The character fails to load (a corrupt texture) in a pack that holds more assets, sorted
    // first; the next pack fixes the texture and holds fewer, so every entry moves.
    let extra = |n: u8| AssetId::from_bytes([0, n, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut assets = character();
    assets.extend((1..=5).map(|n| packed(extra(n), AssetKind::Texture, &texture_bytes(4, 4, n))));
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", corrupt(write_pack(assets).unwrap(), id(TEXTURE)));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert!(server.finish(&mesh, |_| Ok(())).is_err());
    source.insert("shared", write_pack(character()).unwrap());
    assert_eq!(server.remount("shared").unwrap().removed, 5);
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(server.state(&mesh), LoadState::Ready);
    assert_eq!(uploads.len(), 3, "{uploads:?}");
}

#[test]
fn a_new_version_waiting_on_one_that_is_dropped_goes_on() {
    let (mut server, source) = serve(character(), unlimited());
    let (_mesh, _) = loaded_character(&mut server);
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    // The texture and the material change; the material's new version waits for the
    // texture's, which is decoded but not yet on the GPU...
    source.insert("shared", character_pack(9, &tinted_material()));
    server.remount("shared").unwrap();
    decode_all(&mut server);
    // ...when the texture's edit is undone. The material's goes on with the texture it has.
    source.insert("shared", character_pack(7, &tinted_material()));
    assert_eq!(server.remount("shared").unwrap().reloading, 1);
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(AssetKind::Material, id(MATERIAL), 1)]);
    let tinted = tinted_material();
    assert_eq!(server.get(&material).unwrap().params(), Material::read(&aligned(&tinted)).unwrap().params());
}

#[test]
fn an_asset_sent_again_to_a_new_renderer_that_changes_is_a_new_generation() {
    let (mut server, source) = serve(character(), unlimited());
    let (mesh, _) = loaded_character(&mut server);
    // A new renderer, then the texture changes before it has everything again.
    server.reupload_all();
    source.insert("shared", character_pack(9, &same_material()));
    server.remount("shared").unwrap();
    let mut uploads = Vec::new();
    server.finish(&mesh, recording(&mut uploads)).unwrap();
    assert_eq!(
        uploads,
        [
            (AssetKind::Texture, id(TEXTURE), 1),
            (AssetKind::Material, id(MATERIAL), 1),
            (AssetKind::Mesh, id(MESH), 0)
        ],
        "an app keeping its old renderer replaces the texture and rebinds the material"
    );
}

/// `bytes` copied to 16-byte alignment, as cooked materials are read.
fn aligned(bytes: &[u8]) -> AlignedVec {
    let mut aligned = AlignedVec::new();
    aligned.extend_from_slice(bytes);
    aligned
}

#[test]
fn a_probe_grid_uploads_and_reloads_in_place() {
    use crate::probes::{ProbeGrid, one_brick};
    let grid_pack = |keys: usize| {
        let bytes = one_brick(keys).to_cooked().unwrap().into_vec();
        write_pack(vec![packed(id(30), AssetKind::ProbeGrid, &bytes)]).unwrap()
    };
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", grid_pack(2));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    let grid: Handle<ProbeGrid> = server.load(id(30)).unwrap();
    let mut seen = Vec::new();
    server
        .finish(&grid, |upload| {
            let read = upload.get::<ProbeGrid>().expect("a probe grid, read in place");
            seen.push((upload.slot(), upload.generation(), read.key_hours().count()));
            Ok(())
        })
        .unwrap();
    assert_eq!(seen.len(), 1);
    // Its bytes stay once uploaded (M5 M6): the renderer holds one grid, and a zone coming next keeps its own
    // aside until it's arrived in.
    assert_eq!(server.get(&grid).map(|grid| grid.key_hours().count()), Some(2));

    // A new bake: the same slot at the next generation, so the app replaces its copy.
    source.insert("shared", grid_pack(3));
    assert_eq!(server.remount("shared").unwrap().changed, 1);
    let mut reloaded = Vec::new();
    settle(&mut server, |upload| {
        let read = upload.get::<ProbeGrid>().expect("a probe grid");
        reloaded.push((upload.slot(), upload.generation(), read.key_hours().count()));
        Ok(())
    });
    assert_eq!(reloaded, [(seen[0].0, 1, 3)]);
    assert_eq!(server.generation(&grid), 1);
}

#[test]
fn a_zone_material_retries_when_its_new_texture_moves_to_shared() {
    let texture = |n| packed(id(n), AssetKind::Texture, &texture_bytes(4, 4, n));
    let material = |n| packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(n))));
    for undo in [false, true] {
        let (mut server, source) = serve(vec![texture(5)], unlimited());
        source.insert("zone", write_pack(vec![texture(TEXTURE), material(TEXTURE), texture(4)]).unwrap());
        server.mount_now("zone").unwrap();
        let handle = server.load::<Material>(id(MATERIAL)).unwrap();
        server.finish(&handle, |_| Ok(())).unwrap();
        assert!(!server.is_resident(id(4)));

        source.insert("shared", write_pack(vec![texture(5), texture(4)]).unwrap());
        assert!(matches!(server.remount("shared"), Err(MountError::Duplicate { .. })));
        source.insert("zone", write_pack(vec![texture(TEXTURE), material(4)]).unwrap());
        server.remount("zone").unwrap();
        assert_eq!(server.get(&handle).unwrap().textures[0].texture(), Some(id(TEXTURE)));
        assert!(matches!(server.take_changes().as_slice(), [AssetChange::ReloadFailed { .. }]));
        if undo {
            source.insert("zone", write_pack(vec![texture(TEXTURE), material(TEXTURE)]).unwrap());
            server.remount("zone").unwrap();
        }
        server.remount("shared").unwrap();
        let mut uploads = Vec::new();
        settle(&mut server, recording(&mut uploads));
        if undo {
            assert!(uploads.is_empty());
            assert_eq!(server.generation(&handle), 0);
        } else {
            assert_eq!(uploads, [(AssetKind::Texture, id(4), 0), (AssetKind::Material, id(MATERIAL), 1)]);
            assert_eq!(server.get(&handle).unwrap().textures[0].texture(), Some(id(4)));
            assert_eq!(server.generation(&handle), 1);
        }
    }
}

#[test]
fn a_pin_keeps_a_failed_material_eligible_for_recovery() {
    let (mut server, _) = serve(character(), unlimited());
    let material = server.load::<Material>(id(MATERIAL)).unwrap();
    server.finish(&material, |_| Ok(())).unwrap();
    server.pin(&material);
    server.pin(&material);
    server.unpin(&material);
    let weak = material.downgrade();
    drop(material);
    server.unmount("shared").unwrap();
    server.reupload_all();
    server.mount_now("shared").unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(AssetKind::Texture, id(TEXTURE), 0), (AssetKind::Material, id(MATERIAL), 0)]);
    let material = server.upgrade(weak).unwrap();
    assert_eq!(server.state(&material), LoadState::Ready);
    server.unpin(&material);
}

#[test]
fn dropping_a_material_edit_still_binds_its_changed_texture_once() {
    for undo in [false, true] {
        let (mut server, source) = serve(character(), AssetBudgets { upload_per_frame: 1, ..unlimited() });
        let material = server.load::<Material>(id(MATERIAL)).unwrap();
        server.finish(&material, |_| Ok(())).unwrap();
        let old = server.get(&material).unwrap().params().to_vec();
        source.insert("shared", character_pack(9, &tinted_material()));
        server.remount("shared").unwrap();
        decode_all(&mut server);
        let mut uploads = Vec::new();
        server.upload(recording(&mut uploads));
        assert_eq!(uploads, [(AssetKind::Texture, id(TEXTURE), 1)]);
        if undo {
            source.insert("shared", character_pack(9, &same_material()));
            server.remount("shared").unwrap();
        } else {
            let refused = server.upload(|_| Err("failed material".into()));
            assert_eq!(refused.assets, 1);
        }
        uploads.clear();
        settle(&mut server, recording(&mut uploads));
        assert_eq!(uploads, [(AssetKind::Material, id(MATERIAL), 1)]);
        assert_eq!(server.get(&material).unwrap().params(), old);
        assert_eq!(server.generation(&material), 1);

        // Refusing a rebind itself does not schedule an endless retry.
        source.insert("shared", character_pack(8, &same_material()));
        server.remount("shared").unwrap();
        decode_all(&mut server);
        server.upload(|_| Ok(()));
        let refused = server.upload(|_| Err("failed rebind".into()));
        assert_eq!((refused.assets, refused.pending), (1, 0));
    }
}

#[test]
fn a_terrain_table_waits_for_its_material_again_on_a_new_renderer() {
    use crate::material::TerrainMaterial;
    use sapphire_zone::terrain::{CookedTerrainLayer, LayerTextures, TerrainLayers};

    let textures = |format: TextureFormat, bytes| LayerTextures {
        format: format.vk_format(),
        width: 1,
        height: 1,
        levels: 1,
        swizzle: *b"rgba",
        layers: vec![bytes],
    };
    let table = |material| {
        TerrainLayers {
            layers: vec![CookedTerrainLayer {
                name: "grass".into(),
                albedo: id(3),
                normal: id(4),
                tiling: 1.0,
                low_color: [1.0; 3],
                mean: [1.0; 3],
            }],
            low: vec![0],
            material,
            albedo: textures(TextureFormat::Rgba8UnormSrgb, vec![127, 127, 255, 255]),
            normal: textures(TextureFormat::Rg8Unorm, vec![127, 127]),
        }
        .to_cooked()
        .unwrap()
    };
    let material = Material::from_document(&TerrainMaterial::default(), &[]).unwrap().to_cooked().unwrap();
    let (mut server, _) = serve(
        vec![
            packed(id(1), AssetKind::TerrainLayers, &table(Some(id(2)))),
            packed(id(2), AssetKind::Material, &material),
            packed(id(5), AssetKind::TerrainLayers, &table(None)),
        ],
        unlimited(),
    );
    let ground = server.load::<TerrainLayers>(id(1)).unwrap();
    let bare = server.load::<TerrainLayers>(id(5)).unwrap();
    server.finish(&ground, |_| Ok(())).unwrap();
    server.finish(&bare, |_| Ok(())).unwrap();
    server.reupload_all();
    assert_eq!(server.state(&ground), LoadState::Loading);
    assert!(server.get(&ground).is_some(), "still holds its decoded table");
    assert_eq!(server.state(&bare), LoadState::Ready);
    assert!(matches!(
        server.finish(&ground, |_| Err("material refused".into())),
        Err(LoadError::Dependency { dependency, .. }) if dependency == id(2)
    ));
    assert_eq!(server.state(&bare), LoadState::Ready);
    let retried = server.load::<TerrainLayers>(id(1)).unwrap();
    let mut uploads = Vec::new();
    server.finish(&retried, recording(&mut uploads)).unwrap();
    assert_eq!(uploads, [(AssetKind::Material, id(2), 0)]);
    assert_eq!(server.state(&ground), LoadState::Ready);
}

#[test]
fn a_superseded_upload_does_not_lend_its_place_to_its_successor() {
    let (mut server, source) = serve(textures(2), AssetBudgets { upload_per_frame: 1, ..unlimited() });
    let _first = server.load::<TextureAsset>(id(1)).unwrap();
    decode_all(&mut server);
    let _second = server.load::<TextureAsset>(id(2)).unwrap();
    decode_all(&mut server);
    let mut assets = textures(2);
    assets[0] = packed(id(1), AssetKind::Texture, &texture_bytes(8, 8, 9));
    source.insert("shared", write_pack(assets).unwrap());
    server.remount("shared").unwrap();
    decode_all(&mut server);
    let mut uploads = Vec::new();
    assert_eq!(server.upload(recording(&mut uploads)).pending, 1);
    assert_eq!(server.upload(recording(&mut uploads)).pending, 0);
    assert_eq!(uploads, [(AssetKind::Texture, id(2), 0), (AssetKind::Texture, id(1), 0)]);
}

#[test]
fn giving_back_a_material_also_releases_its_pending_texture() {
    for hold in [false, true] {
        let (mut server, source) = serve(character(), AssetBudgets { upload_per_frame: 1, ..unlimited() });
        let material = server.load::<Material>(id(MATERIAL)).unwrap();
        server.finish(&material, |_| Ok(())).unwrap();
        let mut assets = character();
        assets[1] = packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(4))));
        assets.push(packed(id(4), AssetKind::Texture, &texture_bytes(4, 4, 9)));
        source.insert("shared", write_pack(assets).unwrap());
        server.remount("shared").unwrap();
        decode_all(&mut server);
        assert_eq!(server.upload(|_| Ok(())).pending, 1);
        let _extra = hold.then(|| server.load::<TextureAsset>(id(4)).unwrap());
        drop(material);
        assert!(server.unload_with_dependencies(id(MATERIAL)));
        assert!(!server.is_resident(id(TEXTURE)));
        assert_eq!(server.is_resident(id(4)), hold);
        assert_eq!(server.upload(|_| unreachable!()).pending, 0);
    }
}

#[test]
fn a_cached_replacement_is_not_an_external_user_of_its_shared_texture() {
    for pinned in [false, true] {
        let (mut server, source) = serve(character(), unlimited());
        let material = server.load::<Material>(id(MATERIAL)).unwrap();
        server.finish(&material, |_| Ok(())).unwrap();
        source.insert("shared", character_pack(7, &tinted_material()));
        server.remount("shared").unwrap();
        decode_all(&mut server);
        if pinned {
            server.pin(&material);
        }
        drop(material);
        let mut budgets = unlimited();
        let size = server.in_use(AssetKind::Texture);
        let holder = server.in_use(AssetKind::Material);
        budgets.resident[AssetKind::Texture.index()] = size - 1;
        server.set_budgets(budgets);
        server.update();
        assert_eq!(server.is_resident(id(TEXTURE)), pinned);
        let stats = server.stats();
        assert_eq!(stats.evicted_bytes, if pinned { 0 } else { size });
        assert_eq!(stats.evicted_other_bytes, if pinned { 0 } else { holder });
    }
}

#[test]
fn a_changed_cache_chain_is_released_before_either_reload_starts() {
    for texture_first in [false, true] {
        let (mut server, source) = serve(character(), unlimited());
        if texture_first {
            let texture = server.load::<TextureAsset>(id(TEXTURE)).unwrap();
            server.finish(&texture, |_| Ok(())).unwrap();
        }
        let material = server.load::<Material>(id(MATERIAL)).unwrap();
        server.finish(&material, |_| Ok(())).unwrap();
        drop(material);
        source.insert("shared", character_pack(9, &tinted_material()));
        assert_eq!(server.remount("shared").unwrap().reloading, 0);
        assert_eq!(server.stats().reads_in_flight, 0);
        assert_eq!(server.stats().assets, 0);
    }
}

#[test]
fn a_schema_upgrade_charges_retained_bytes_and_keeps_pack_identity() {
    use crate::motion::Motion;
    let old = include_bytes!("../../../tests/fixtures/motion_v1.smotion");
    let motion = PackAsset::encode(id(1), AssetKind::Motion, Codec::Lz4, old, vec![], 3).unwrap();
    let (mut server, source) = serve(vec![motion], unlimited());
    let handle = server.load::<Motion>(id(1)).unwrap();
    server.finish(&handle, |_| unreachable!()).unwrap();
    let retained = server.cpu_resident(&handle).unwrap();
    let bytes = retained.cooked_bytes();
    assert_ne!(bytes.len(), old.len());
    assert_eq!(server.in_use(AssetKind::Motion), bytes.len() as u64);
    assert_eq!(retained.content_hash(), *blake3::hash(bytes).as_bytes());
    assert_eq!(server.cooked_hash(id(1)), Some(*blake3::hash(old).as_bytes()));
    assert_eq!(server.remount("shared").unwrap(), RemountReport::default());

    // Recooking at the new schema changes the source identity even though
    // the retained bytes of both versions are identical.
    source.insert("shared", write_pack(vec![packed(id(1), AssetKind::Motion, bytes)]).unwrap());
    assert_eq!(server.remount("shared").unwrap().reloading, 1);
    settle(&mut server, |_| unreachable!());
    assert_eq!(server.in_use(AssetKind::Motion), bytes.len() as u64);
    assert_eq!(server.generation(&handle), 1);
    assert_eq!(server.cooked_hash(id(1)), Some(retained.content_hash()));
}

#[test]
fn a_pack_still_corrupt_is_tried_once_a_remount_and_only_for_what_is_wanted() {
    let whole = write_pack(character()).unwrap();
    let bad = corrupt(whole.clone(), id(TEXTURE));
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", bad.clone());
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert!(server.finish(&mesh, |_| Ok(())).is_err());
    server.take_changes();

    // A copy as bad as the last: one attempt, then nothing until the next remount.
    let mut loads = server.stats().loads;
    let mut attempt = None;
    for _ in 0..5 {
        source.insert("shared", bad.clone());
        assert!(server.remount("shared").unwrap().reloading > 0);
        settle(&mut server, |_| panic!("nothing decodes"));
        assert!(matches!(server.state(&mesh), LoadState::Failed(_)), "{:?}", server.state(&mesh));
        let now = server.stats().loads;
        let took = now - loads;
        assert_eq!(*attempt.get_or_insert(took), took, "the same work each time");
        for _ in 0..10 {
            server.update();
        }
        assert_eq!((server.stats().loads, server.stats().reads_in_flight), (now, 0));
        loads = now;
    }

    // What nothing holds isn't tried, and loads from the good file when it's next wanted.
    source.insert("shared", bad);
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    assert!(server.finish(&texture, |_| Ok(())).is_err());
    drop(texture);
    source.insert("shared", whole);
    assert_eq!(server.remount("shared").unwrap(), RemountReport::default());
    assert_eq!(server.stats().reads_in_flight, 0);
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    server.finish(&texture, |_| Ok(())).unwrap();
}

#[test]
fn a_repaired_pack_retries_what_failed_on_it_in_other_packs() {
    let mut assets = character();
    let zone: Vec<_> = assets.split_off(1);
    let shared = write_pack(assets).unwrap();
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", corrupt(shared.clone(), id(TEXTURE)));
    source.insert("zone", write_pack(zone).unwrap());
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    server.mount_now("zone").unwrap();
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert!(server.finish(&mesh, |_| Ok(())).is_err());
    source.insert("shared", shared);
    server.remount("shared").unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(server.state(&mesh), LoadState::Ready);
    assert_eq!(uploads.len(), 3, "each once: {uploads:?}");
}

#[test]
fn a_remount_never_reads_a_held_back_asset_its_new_pack_left_out() {
    let texture = |n| packed(id(n), AssetKind::Texture, &texture_bytes(4, 4, n));
    let material = |n| packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(n))));
    let (mut server, source) = serve(
        vec![texture(TEXTURE), material(4), texture(4), texture(5)],
        AssetBudgets { admission: 1, ..unlimited() },
    );
    // Texture 1 holds the only admission, and texture 5 is the first read behind it.
    let reading = server.load::<TextureAsset>(id(TEXTURE)).unwrap();
    let handle = server.load::<Material>(id(MATERIAL)).unwrap();
    let held = server.load_with::<TextureAsset>(id(5), LoadPriority::Critical).unwrap();
    assert_eq!(server.stats().held_back, 3);

    // Both leave the pack, so the material's changed load finds the admission free.
    source.insert("shared", write_pack(vec![material(6), texture(6)]).unwrap());
    server.remount("shared").unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.state(&reading), LoadState::Failed(LoadError::Removed(id(TEXTURE))));
    assert_eq!(server.state(&held), LoadState::Failed(LoadError::Removed(id(5))));
    assert_eq!(server.get(&handle).unwrap().textures[0].texture(), Some(id(6)));
}

/// As above, the read held back a new version's of an asset asked for before the material, so the remount comes to it
/// after the material whichever way it goes through them.
#[test]
fn a_remount_never_reads_a_held_back_reload_its_new_pack_left_out() {
    let texture = |n, fill| packed(id(n), AssetKind::Texture, &texture_bytes(4, 4, fill));
    let material = |n| packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(n))));
    let first = |fill| vec![texture(7, fill), material(4), texture(4, 4), texture(TEXTURE, 1)];
    let (mut server, source) = serve(first(7), AssetBudgets { admission: 1, ..unlimited() });
    let ready: Handle<TextureAsset> = server.load(id(7)).unwrap();
    let handle: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    settle(&mut server, |_| Ok(()));
    // Texture 1 holds the only admission, and texture 7's new version waits behind it.
    let reading: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    source.insert("shared", write_pack(first(8)).unwrap());
    server.remount("shared").unwrap();
    assert_eq!((server.stats().held_back, server.stats().reloading), (1, 1));

    // Both leave the pack, and the material's new texture is read in between.
    source.insert("shared", write_pack(vec![material(6), texture(6, 6)]).unwrap());
    server.remount("shared").unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.state(&ready), LoadState::Ready);
    assert_eq!(server.state(&reading), LoadState::Failed(LoadError::Removed(id(TEXTURE))));
    assert_eq!(server.get(&handle).unwrap().textures[0].texture(), Some(id(6)));
}
