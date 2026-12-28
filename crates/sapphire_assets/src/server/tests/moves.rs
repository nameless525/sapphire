//! Assets that move between mounted packs, and the failed assets in other packs that depend on
//! them (review AS-2, AS-3).

use super::*;

const A: &str = "a";
const B: &str = "b";

/// What an uploader saw: each asset's ID and generation.
type Uploaded = Vec<(AssetId, u32)>;

/// An uploader that accepts everything and records what it saw.
fn recording(uploads: &mut Uploaded) -> impl FnMut(Upload<'_>) -> Result<(), UploadError> + '_ {
    |upload| {
        uploads.push((upload.id(), upload.generation()));
        Ok(())
    }
}

/// A pack of `assets`.
fn pack(assets: Vec<PackAsset>) -> Vec<u8> {
    write_pack(assets).unwrap()
}

/// A cooked texture, `id(n)`, every byte `fill`.
fn texture(n: u8, fill: u8) -> PackAsset {
    packed(id(n), AssetKind::Texture, &texture_bytes(4, 4, fill))
}

/// A server with packs `a` and `b` mounted, and the source it reads.
fn serve_two(a: Vec<PackAsset>, b: Vec<PackAsset>) -> (AssetServer, Arc<MemoryPackSource>) {
    let source = Arc::new(MemoryPackSource::new());
    source.insert(A, pack(a));
    source.insert(B, pack(b));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now(A).unwrap();
    server.mount_now(B).unwrap();
    (server, source)
}

/// Runs frames until nothing is read, decoded, waiting or queued.
fn settle(server: &mut AssetServer, mut upload: impl FnMut(Upload<'_>) -> Result<(), UploadError>) {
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
    panic!("the server never settled: {:?}", server.stats());
}

/// Texture 1, in pack `a`, ready behind the handle returned; pack `a` also holds texture 5 and
/// pack `b` texture 6, which stay there.
fn loaded_in_a() -> (AssetServer, Arc<MemoryPackSource>, Handle<TextureAsset>) {
    let (mut server, source) = serve_two(vec![texture(1, 7), texture(5, 5)], vec![texture(6, 6)]);
    let handle: Handle<TextureAsset> = server.load(id(1)).unwrap();
    server.finish(&handle, |_| Ok(())).unwrap();
    (server, source, handle)
}

/// [`loaded_in_a`], after a remount of pack `a` without texture 1.
fn removed_from_a() -> (AssetServer, Arc<MemoryPackSource>, Handle<TextureAsset>) {
    let (mut server, source, handle) = loaded_in_a();
    source.insert(A, pack(vec![texture(5, 5)]));
    assert_eq!(server.remount(A).unwrap(), RemountReport { changed: 0, removed: 1, reloading: 0 });
    assert_eq!(server.take_changes(), [AssetChange::Removed { id: id(1), kind: AssetKind::Texture }]);
    assert!(!server.contains(id(1)));
    (server, source, handle)
}

#[test]
fn an_asset_moving_between_packs_follows_when_the_pack_it_left_is_remounted_first() {
    let (mut server, source, handle) = removed_from_a();

    // The same bytes in the other pack: nothing to reload, and nothing is sent.
    source.insert(B, pack(vec![texture(1, 7), texture(6, 6)]));
    assert_eq!(server.remount(B).unwrap(), RemountReport { changed: 1, removed: 0, reloading: 0 });
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert!(uploads.is_empty(), "{uploads:?}");
    assert_eq!((server.state(&handle), server.generation(&handle)), (LoadState::Ready, 0));
    assert!(server.take_changes().is_empty());

    // Edits in its new pack reach it, as the next generation for the same handle.
    source.insert(B, pack(vec![texture(1, 9), texture(6, 6)]));
    assert_eq!(server.remount(B).unwrap(), RemountReport { changed: 1, removed: 0, reloading: 1 });
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 1)]);
    assert_eq!(server.generation(&handle), 1);

    // A new renderer reads it from its new pack.
    server.reupload_all();
    let mut read = Vec::new();
    server
        .finish(&handle, |upload| {
            read.push((upload.get::<TextureAsset>().unwrap().levels[0][0], upload.generation()));
            Ok(())
        })
        .unwrap();
    assert_eq!(read, [(9, 1)]);
}

#[test]
fn a_remount_that_would_hold_an_asset_its_source_pack_still_holds_is_refused() {
    let (mut server, source, handle) = loaded_in_a();
    source.insert(A, pack(vec![texture(5, 5)]));
    source.insert(B, pack(vec![texture(1, 9), texture(6, 6)]));

    // The pack it moves to first: refused, naming both packs, and nothing changes.
    let error = server.remount(B).unwrap_err();
    assert!(
        matches!(&error, MountError::Duplicate { id: duplicate, first, second }
            if *duplicate == id(1) && first == A && second == B),
        "{error}"
    );
    assert!(server.take_changes().is_empty());
    assert_eq!((server.state(&handle), server.generation(&handle)), (LoadState::Ready, 0));

    // Then the order `remount` documents: the pack it left, then the pack it moved to.
    server.remount(A).unwrap();
    assert_eq!(server.remount(B).unwrap().reloading, 1);
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 1)]);
}

#[test]
fn a_newly_mounted_pack_takes_over_the_assets_it_holds_that_lost_their_pack() {
    // Ready, with the version it had: a new renderer reads it from the new pack.
    let (mut server, source, handle) = removed_from_a();
    source.insert("c", pack(vec![texture(1, 7)]));
    server.mount_now("c").unwrap();
    server.reupload_all();
    let mut uploads = Vec::new();
    server.finish(&handle, recording(&mut uploads)).unwrap();
    assert_eq!(uploads, [(id(1), 0)]);

    // Failed, because a new renderer couldn't get it while no pack held it: it loads again.
    let (mut server, source, handle) = removed_from_a();
    server.reupload_all();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.state(&handle), LoadState::Failed(LoadError::Removed(id(1))));
    source.insert("c", pack(vec![texture(1, 7)]));
    server.mount_now("c").unwrap();
    assert_eq!(server.state(&handle), LoadState::Loading, "something still wants it");
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 0)]);
    assert_eq!(server.state(&handle), LoadState::Ready);

    // With other bytes, it reloads behind its handle.
    let (mut server, source, handle) = removed_from_a();
    source.insert("c", pack(vec![texture(1, 9)]));
    server.mount_now("c").unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 1)]);
    assert_eq!(server.generation(&handle), 1);
}

#[test]
fn an_asset_moved_with_other_bytes_that_nothing_uses_is_unloaded() {
    let (mut server, source) = serve_two(vec![texture(1, 7), texture(5, 5)], vec![texture(6, 6)]);
    let handle: Handle<TextureAsset> = server.load(id(1)).unwrap();
    let mut slot = None;
    server
        .finish(&handle, |upload| {
            slot = Some(upload.slot());
            Ok(())
        })
        .unwrap();
    drop(handle);
    source.insert(A, pack(vec![texture(5, 5)]));
    server.remount(A).unwrap();
    source.insert(B, pack(vec![texture(1, 9), texture(6, 6)]));
    assert_eq!(server.remount(B).unwrap().reloading, 0);
    assert_eq!(
        server.take_unloaded(),
        [Unloaded { id: id(1), kind: AssetKind::Texture, slot: slot.unwrap() }],
        "the cache's copy is stale"
    );
    // The next load reads the new one, as a first load in a new slot.
    let handle: Handle<TextureAsset> = server.load(id(1)).unwrap();
    let mut read = Vec::new();
    server
        .finish(&handle, |upload| {
            read.push((upload.get::<TextureAsset>().unwrap().levels[0][0], upload.generation()));
            Ok(())
        })
        .unwrap();
    assert_eq!(read, [(9, 0)]);
}

#[test]
fn a_moved_asset_stays_under_residency() {
    let (mut server, source, handle) = removed_from_a();
    source.insert(B, pack(vec![texture(1, 7), texture(6, 6)]));
    server.remount(B).unwrap();
    server.update();
    server.unload_unused();
    assert_eq!(server.stats().assets, 1, "it is in use");
    drop(handle);
    server.update();
    server.unload_unused();
    assert_eq!(server.stats().assets, 0);
    let unloaded: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    assert_eq!(unloaded, [id(1)]);
}

#[test]
fn an_asset_of_another_kind_under_the_same_id_takes_nothing_over() {
    let (mut server, source, handle) = removed_from_a();
    source.insert("c", pack(vec![packed(id(1), AssetKind::Material, &material_bytes(None))]));
    server.mount_now("c").unwrap();
    assert!(server.take_changes().is_empty(), "already reported as removed");
    assert_eq!((server.state(&handle), server.generation(&handle)), (LoadState::Ready, 0));
    // Still no pack holds the texture, so a new renderer can't get it.
    server.reupload_all();
    assert_eq!(server.state(&handle), LoadState::Failed(LoadError::Removed(id(1))));
}

/// A mesh in pack `a`, on a material in pack `a`, on texture 1 in pack `b`, which fail together:
/// the texture's upload is refused.
fn failed_across_packs() -> (AssetServer, Arc<MemoryPackSource>, Handle<Mesh>, Handle<Material>) {
    let (mut server, source) = serve_two(
        vec![
            packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1)))),
            packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL))),
        ],
        vec![texture(1, 7)],
    );
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert!(matches!(
        server.finish(&mesh, |_| Err("out of memory".into())),
        Err(LoadError::Dependency { .. })
    ));
    assert!(matches!(server.state(&material), LoadState::Failed(LoadError::Dependency { .. })));
    (server, source, mesh, material)
}

#[test]
fn failed_parents_in_other_packs_load_again_when_the_pack_of_what_they_need_is_fixed() {
    let (mut server, source, mesh, material) = failed_across_packs();
    source.insert(B, pack(vec![texture(1, 9)]));
    // The texture, its material and the mesh on that.
    assert_eq!(server.remount(B).unwrap(), RemountReport { changed: 1, removed: 0, reloading: 3 });
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 0), (id(MATERIAL), 0), (id(MESH), 0)]);
    assert_eq!((server.state(&mesh), server.state(&material)), (LoadState::Ready, LoadState::Ready));
}

#[test]
fn a_failed_parent_nothing_uses_waits_to_be_loaded_again() {
    let (mut server, source, mesh, material) = failed_across_packs();
    drop((mesh, material));
    // The mesh goes with its last user. The material, which it held, stays until the next update.
    server.update();
    assert_eq!(server.stats().assets, 2);
    source.insert(B, pack(vec![texture(1, 9)]));
    assert_eq!(server.remount(B).unwrap().reloading, 1, "the texture the material holds, not the material");
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.stats().assets, 1, "the failed material went");
    // A load asks for all of it again.
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.finish(&mesh, |_| Ok(())).unwrap();
}

#[test]
fn a_failed_parent_reached_through_one_a_remount_retried_loads_again() {
    // Two meshes on one material, on a texture: mesh 3 in pack `b`, with the texture, so the
    // remount itself retries it, which retries the material; mesh 4 in pack `a`, with the material.
    let (mut server, source) = serve_two(
        vec![
            packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1)))),
            packed(id(4), AssetKind::Mesh, &mesh_bytes(id(MATERIAL))),
        ],
        vec![texture(1, 7), packed(id(3), AssetKind::Mesh, &mesh_bytes(id(MATERIAL)))],
    );
    let meshes: [Handle<Mesh>; 2] = [id(3), id(4)].map(|n| server.load(n).unwrap());
    settle(&mut server, |_| Err("out of memory".into()));
    assert_eq!(server.stats().failed, 4);
    source.insert(B, pack(vec![texture(1, 9), packed(id(3), AssetKind::Mesh, &mesh_bytes(id(MATERIAL)))]));
    server.remount(B).unwrap();
    settle(&mut server, |_| Ok(()));
    for mesh in &meshes {
        assert_eq!(server.state(mesh), LoadState::Ready);
    }
}

#[test]
fn a_parent_that_failed_for_a_dependency_no_pack_held_loads_when_one_does() {
    let material_pack = || vec![packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1))))];
    let (mut server, source) = serve_two(material_pack(), vec![texture(6, 6)]);
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    let error = LoadError::Dependency { id: id(MATERIAL), dependency: id(1) };
    assert_eq!(server.state(&material), LoadState::Failed(error));

    // By a remount of another pack...
    source.insert(B, pack(vec![texture(1, 7), texture(6, 6)]));
    assert_eq!(server.remount(B).unwrap().reloading, 1);
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 0), (id(MATERIAL), 0)]);
    assert_eq!(server.state(&material), LoadState::Ready);

    // ...or a new pack.
    let source = Arc::new(MemoryPackSource::new());
    source.insert(A, pack(material_pack()));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now(A).unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert!(matches!(server.state(&material), LoadState::Failed(_)));
    source.insert(B, pack(vec![texture(1, 7)]));
    server.mount_now(B).unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.state(&material), LoadState::Ready);
}

#[test]
fn a_parent_that_failed_for_itself_or_for_another_pack_is_left_alone() {
    // Its own upload was refused: nothing in the other pack could have caused that.
    let material_pack = || vec![packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1))))];
    let (mut server, source) = serve_two(material_pack(), vec![texture(1, 7)]);
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    let refuse = |upload: Upload<'_>| match upload.kind() {
        AssetKind::Material => Err("out of memory".into()),
        _ => Ok(()),
    };
    assert!(matches!(server.finish(&material, refuse), Err(LoadError::Upload { .. })));
    source.insert(B, pack(vec![texture(1, 9)]));
    assert_eq!(server.remount(B).unwrap().reloading, 1, "the texture, in use and changed");
    settle(&mut server, |_| Ok(()));
    assert!(matches!(server.state(&material), LoadState::Failed(LoadError::Upload { .. })));
    // A load still tries it again.
    server.load::<Material>(id(MATERIAL)).unwrap();
    server.finish(&material, |_| Ok(())).unwrap();

    // Its dependency in a third pack is what failed, and stays failed.
    let (mut server, source) = serve_two(material_pack(), vec![texture(6, 6)]);
    source.insert("c", pack(vec![texture(1, 7)]));
    server.mount_now("c").unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert!(server.finish(&material, |_| Err("out of memory".into())).is_err());
    source.insert(B, pack(vec![texture(6, 9)]));
    assert_eq!(server.remount(B).unwrap().reloading, 0);
    assert!(matches!(server.state(&material), LoadState::Failed(LoadError::Dependency { .. })));
}

#[test]
fn a_loading_asset_isnt_failed_by_what_its_dependency_no_longer_needs() {
    let material = |n| packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(n))));
    let mesh = packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL)));
    let (mut server, source) = serve_two(vec![mesh], vec![texture(1, 7), material(1)]);
    // The texture was asked for first, as something else draws with it too.
    let old: Handle<TextureAsset> = server.load(id(1)).unwrap();
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();

    // The material goes on to another texture, and the one it had leaves the pack.
    source.insert(B, pack(vec![material(5), texture(5, 5)]));
    server.remount(B).unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.state(&old), LoadState::Failed(LoadError::Removed(id(1))));
    assert_eq!(server.state(&mesh), LoadState::Ready);
}

#[test]
fn a_failed_parent_loads_when_its_dependency_was_already_loading_again() {
    let mesh = |n| packed(id(n), AssetKind::Mesh, &mesh_bytes(id(MATERIAL)));
    let material = packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1))));
    let (mut server, source) = serve_two(vec![material, mesh(3)], vec![mesh(4)]);
    source.insert("c", pack(vec![texture(1, 7), texture(5, 5)]));
    server.mount_now("c").unwrap();
    let meshes: [Handle<Mesh>; 2] = [id(3), id(4)].map(|n| server.load(n).unwrap());
    // The texture leaves its pack while it loads.
    source.insert("c", pack(vec![texture(5, 5)]));
    server.remount("c").unwrap();
    assert_eq!(server.stats().failed, 4);

    // Mesh 4's pack tries the material again, and the texture's comes before that is read.
    source.insert(B, pack(vec![mesh(4), texture(6, 6)]));
    server.remount(B).unwrap();
    source.insert("c", pack(vec![texture(1, 7), texture(5, 5)]));
    server.remount("c").unwrap();
    settle(&mut server, |_| Ok(()));
    for mesh in &meshes {
        assert_eq!(server.state(mesh), LoadState::Ready);
    }
}

#[test]
fn a_mesh_retries_when_the_texture_its_new_material_lacked_arrives() {
    let material = |n, texture| packed(id(n), AssetKind::Material, &material_bytes(Some(id(texture))));
    let mesh = |n| packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(n)));
    let (mut server, source) =
        serve_two(vec![texture(1, 1), material(MATERIAL, 1), mesh(MATERIAL)], vec![texture(6, 6)]);
    let handle: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.finish(&handle, |_| Ok(())).unwrap();

    // Pack `a` changes some frames before `b`, which has the new texture: the new material fails, and
    // goes, as nothing uses it.
    source.insert(A, pack(vec![texture(1, 1), material(12, 5), mesh(12)]));
    server.remount(A).unwrap();
    settle(&mut server, |_| Ok(()));
    server.update();
    assert_eq!(server.generation(&handle), 0);
    assert!(!server.is_resident(id(12)));

    source.insert(B, pack(vec![texture(5, 5), texture(6, 6)]));
    server.remount(B).unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(5), 0), (id(12), 0), (id(MESH), 1)]);
}

#[test]
fn a_failed_material_whose_texture_was_replaced_loads_as_a_new_generation() {
    let material = packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1))));
    let (mut server, source) = serve_two(vec![material], vec![texture(1, 7)]);
    let handle: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    server.finish(&handle, |_| Ok(())).unwrap();

    // Sent again to a renderer that kept what it had, which refuses the material once.
    server.reupload_all();
    settle(&mut server, |upload| match upload.kind() {
        AssetKind::Material => Err("out of memory".into()),
        _ => Ok(()),
    });
    source.insert(B, pack(vec![texture(1, 9)]));
    server.remount(B).unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 1)]);

    // The renderer's copy binds the texture before, so the same bytes are a version it lacks.
    server.load::<Material>(id(MATERIAL)).unwrap();
    uploads.clear();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(MATERIAL), 1)]);
}

#[test]
fn a_material_that_couldnt_bind_a_new_texture_is_sent_again_as_a_new_generation() {
    let material = packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1))));
    let (mut server, source) = serve_two(vec![material], vec![texture(1, 7)]);
    let handle: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    server.finish(&handle, |_| Ok(())).unwrap();

    source.insert(B, pack(vec![texture(1, 9)]));
    server.remount(B).unwrap();
    settle(&mut server, |upload| match upload.kind() {
        AssetKind::Material => Err("out of memory".into()),
        _ => Ok(()),
    });
    assert_eq!(server.generation(&handle), 0);

    // The renderer has the material at generation 0, with the texture before.
    server.reupload_all();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 1), (id(MATERIAL), 1)]);
    // Only that once.
    server.reupload_all();
    uploads.clear();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(1), 1), (id(MATERIAL), 1)]);
}

#[test]
fn a_material_sent_again_as_its_new_texture_arrives_goes_on_to_its_new_version() {
    let material = |n| packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(n))));
    let (mut server, source) = serve_two(vec![texture(1, 1), material(1)], vec![texture(6, 6)]);
    let handle: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    server.finish(&handle, |_| Ok(())).unwrap();
    // Its new version binds a texture no pack holds yet, so it keeps the last.
    source.insert(A, pack(vec![texture(1, 1), material(5)]));
    server.remount(A).unwrap();
    settle(&mut server, |_| Ok(()));
    assert_eq!(server.get(&handle).unwrap().textures[0].texture(), Some(id(1)));

    // The texture comes while a new renderer waits for the version kept.
    server.reupload_all();
    source.insert(B, pack(vec![texture(5, 5), texture(6, 6)]));
    server.remount(B).unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(server.get(&handle).unwrap().textures[0].texture(), Some(id(5)));
    // Each once, and the material after the texture its new version binds. It no longer waits for the other one, which
    // may be read before either or after both.
    let place = |n| uploads.iter().position(|&(upload, _)| upload == id(n));
    assert!(place(5) < place(MATERIAL), "{uploads:?}");
    uploads.sort_unstable();
    assert_eq!(uploads, [(id(1), 0), (id(MATERIAL), 1), (id(5), 0)]);
    // The material let go of the old one.
    server.unload_unused();
    let unloaded: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    assert_eq!(unloaded, [id(1)]);
}

#[test]
fn a_material_a_new_renderer_couldnt_have_goes_on_to_its_new_version_as_its_texture_arrives() {
    let material = |n| packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(n))));
    let (mut server, source) = serve_two(vec![texture(1, 1), material(1)], vec![texture(6, 6)]);
    let handle: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    server.finish(&handle, |_| Ok(())).unwrap();
    // The texture it has leaves, and no pack holds the one its new version binds. A new renderer can't get either.
    source.insert(A, pack(vec![texture(7, 7), material(5)]));
    server.remount(A).unwrap();
    settle(&mut server, |_| Ok(()));
    server.reupload_all();
    let error = LoadError::Dependency { id: id(MATERIAL), dependency: id(1) };
    assert_eq!(server.state(&handle), LoadState::Failed(error));

    source.insert(B, pack(vec![texture(5, 5), texture(6, 6)]));
    server.remount(B).unwrap();
    let mut uploads = Vec::new();
    settle(&mut server, recording(&mut uploads));
    assert_eq!(uploads, [(id(5), 0), (id(MATERIAL), 1)]);
}

#[test]
fn a_mount_reads_what_failed_for_want_of_it_once() {
    // The texture was asked for first, so what depends on it comes to it before its own turn.
    let material = packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(1))));
    let (mut server, _) = serve_two(vec![texture(5, 5)], vec![texture(1, 1), material]);
    let texture: Handle<TextureAsset> = server.load(id(1)).unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    server.unmount(B).unwrap();
    settle(&mut server, |_| Ok(()));
    assert!(matches!(server.state(&material), LoadState::Failed(_)));

    server.mount_now(B).unwrap();
    assert_eq!(server.stats().reads_in_flight, 2);
    settle(&mut server, |_| Ok(()));
    assert_eq!((server.state(&texture), server.state(&material)), (LoadState::Ready, LoadState::Ready));
}
