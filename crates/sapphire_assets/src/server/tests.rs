use std::sync::{Arc, Mutex};

use sapphire_time::Stopwatch;

use super::*;
use crate::material::{AnimeCharacterMaterial, Material};
use crate::mesh::{
    MaterialSlot, Mesh, PositionFormat, SlotMaterial, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use crate::pack::{Codec, PACK_VERSION, PackAsset, write_pack, write_part};
use crate::texture::{Swizzle, Texture, TextureDesc, TextureFormat, TextureTail};
use crate::texture_level::TextureLevel;

mod admission;
mod lifetime;
mod moves;
mod reload;
mod unmount;
mod walk;

use lifetime::CountedSource;

fn id(n: u8) -> AssetId {
    AssetId::from_bytes([n; 16])
}

const TEXTURE: u8 = 1;
const MATERIAL: u8 = 2;
const MESH: u8 = 3;

/// A cooked RGBA8 texture, `width` × `height`, every byte `fill`.
fn texture_bytes(width: u32, height: u32, fill: u8) -> Vec<u8> {
    let texels = vec![fill; (width * height * 4) as usize];
    let desc = TextureDesc {
        format: TextureFormat::Rgba8UnormSrgb,
        width,
        height,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    };
    Texture { desc, levels: vec![&texels] }.to_ktx2().unwrap()
}

/// A cooked anime character material, with `texture` as its base color map.
fn material_bytes(texture: Option<AssetId>) -> Vec<u8> {
    let document = AnimeCharacterMaterial { base_color_map: texture, ..AnimeCharacterMaterial::default() };
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    Material::from_document(&document, &swizzles).unwrap().to_cooked().unwrap().into_vec()
}

/// A cooked triangle whose one slot is bound to material asset `material`.
fn mesh_bytes(material: AssetId) -> Vec<u8> {
    let vertex = |x: f32, y: f32| Vertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        outline_normal: [0.0, 0.0, 1.0],
        uv: [x, y],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let slot = MaterialSlot { name: "skin".into(), material: SlotMaterial::Asset(material) };
    let submeshes = vec![Submesh { first_index: 0, index_count: 3, material: 0 }];
    let mesh = Mesh::from_vertices(
        &[vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(0.0, 1.0)],
        vec![0, 1, 2],
        submeshes,
        vec![slot],
        PositionFormat::Unorm16,
    );
    mesh.to_cooked().unwrap().into_vec()
}

/// `bytes` encoded for a pack, with the references its kind reads as dependencies.
fn packed(id: AssetId, kind: AssetKind, bytes: &[u8]) -> PackAsset {
    let mut aligned = AlignedVec::<16>::new();
    aligned.extend_from_slice(bytes);
    let dependencies = kind.references(&aligned).unwrap();
    PackAsset::encode(id, kind, Codec::Lz4, bytes, dependencies, 3).unwrap()
}

/// A texture, a material using it and a mesh using the material.
fn character() -> Vec<PackAsset> {
    vec![
        packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 7)),
        packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(TEXTURE)))),
        packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL))),
    ]
}

/// A server with `assets` in a pack called `shared`, and the source it reads.
fn serve(assets: Vec<PackAsset>, budgets: AssetBudgets) -> (AssetServer, Arc<MemoryPackSource>) {
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", write_pack(assets).unwrap());
    let mut server = AssetServer::new(source.clone(), budgets);
    server.mount_now("shared").unwrap();
    (server, source)
}

fn unlimited() -> AssetBudgets {
    AssetBudgets::UNLIMITED
}

/// An uploader that accepts everything and records what it saw.
fn record(order: &mut Vec<(AssetKind, AssetId)>) -> impl FnMut(Upload<'_>) -> Result<(), UploadError> + '_ {
    |upload| {
        order.push((upload.kind(), upload.id()));
        Ok(())
    }
}

#[test]
fn dependencies_reach_the_gpu_before_the_assets_that_use_them() {
    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert_eq!(server.state(&mesh), LoadState::Loading);
    let mut order = Vec::new();
    server.finish(&mesh, record(&mut order)).unwrap();
    assert_eq!(
        order,
        [(AssetKind::Texture, id(TEXTURE)), (AssetKind::Material, id(MATERIAL)), (AssetKind::Mesh, id(MESH))]
    );

    // Loading again shares the asset, and its dependencies are ready with it.
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert_eq!(server.state(&material), LoadState::Ready);
    assert_eq!(server.stats().assets, 3);
    // Materials keep their bytes for CPU readers; meshes and textures are GPU data.
    let view = server.get(&material).expect("materials keep their bytes");
    assert_eq!(view.textures[0].texture(), Some(id(TEXTURE)));
    assert!(server.get(&mesh).is_none());

    assert_eq!(
        server.load::<Mesh>(id(MATERIAL)).unwrap_err(),
        LoadError::WrongKind { id: id(MATERIAL), expected: AssetKind::Mesh, found: AssetKind::Material }
    );
    assert_eq!(server.load::<Mesh>(id(99)).unwrap_err(), LoadError::NotFound(id(99)));
}

#[test]
fn cpu_preload_retains_checked_mesh_without_advancing_upload() {
    let (mut server, _) = serve(character(), unlimited());
    let handle = server.load::<Mesh>(id(MESH)).unwrap();
    assert!(matches!(
        server.finish_cpu(&handle, &|| Duration::ZERO),
        Err(LoadError::Stalled { id: asset }) if asset == id(MESH)
    ));
    let stopwatch = Stopwatch::start();
    let remaining = || Duration::from_secs(10).saturating_sub(stopwatch.elapsed());
    let asset = server.finish_cpu(&handle, &remaining).unwrap();
    let bytes = mesh_bytes(id(MATERIAL));
    assert_eq!(asset.cooked_bytes(), bytes.as_slice());
    assert_eq!(asset.content_hash(), *blake3::hash(&bytes).as_bytes());
    assert_eq!(server.state(&handle), LoadState::Loading);

    let retained = asset.clone();
    let mut order = Vec::new();
    server.finish(&handle, record(&mut order)).unwrap();
    assert_eq!(
        order,
        [(AssetKind::Texture, id(TEXTURE)), (AssetKind::Material, id(MATERIAL)), (AssetKind::Mesh, id(MESH))]
    );
    assert!(server.cpu_resident(&handle).is_none());
    assert!(matches!(
        server.finish_cpu(&handle, &remaining),
        Err(LoadError::CpuBytesReleased(asset)) if asset == id(MESH)
    ));
    drop(asset);
    assert_eq!(retained.cooked_bytes(), bytes.as_slice());
}

#[test]
fn uploads_are_plain_cooked_data() {
    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let mut seen = 0;
    server
        .finish(&mesh, |upload| {
            seen += 1;
            assert!((upload.bytes().as_ptr() as usize).is_multiple_of(16));
            match upload.kind() {
                AssetKind::Texture => {
                    let texture = upload.get::<TextureAsset>().expect("a texture");
                    assert_eq!((texture.desc.width, texture.levels[0][0]), (4, 7));
                    assert!(upload.get::<Mesh>().is_none());
                }
                AssetKind::Material => assert!(upload.get::<Material>().is_some()),
                AssetKind::Mesh => {
                    let mesh = upload.get::<Mesh>().expect("a mesh");
                    assert!(matches!(
                        mesh.materials[0].material,
                        crate::mesh::ArchivedSlotMaterial::Asset(_)
                    ));
                }
                AssetKind::Rig
                | AssetKind::Skeleton
                | AssetKind::Clip
                | AssetKind::Sound
                | AssetKind::Cue => {
                    unreachable!("animation's and sound's data never go to the uploader")
                }
                AssetKind::ProbeGrid => unreachable!("these assets include no probe grid"),
                AssetKind::Colliders => unreachable!("colliders never go to the uploader"),
                AssetKind::MoveSet => unreachable!("move sets never go to the uploader"),
                AssetKind::AnimGraph => unreachable!("animation graphs never go to the uploader"),
                AssetKind::Zone => unreachable!("zones never go to the uploader"),
                AssetKind::Strings => unreachable!("string tables never go to the uploader"),
                AssetKind::Ui => unreachable!("documents never go to the uploader"),
                AssetKind::Font | AssetKind::FontChains => unreachable!("fonts never go to the uploader"),
                AssetKind::NavMesh => unreachable!("navmeshes never go to the uploader"),
                AssetKind::Timeline => unreachable!("timelines never go to the uploader"),
                AssetKind::Encounter => unreachable!("encounters never go to the uploader"),
                AssetKind::Script => unreachable!("scripts never go to the uploader"),
                AssetKind::Dialogue => unreachable!("dialogues never go to the uploader"),
                AssetKind::Enemy => unreachable!("enemies never go to the uploader"),
                AssetKind::Playable => unreachable!("playable kinds never go to the uploader"),
                AssetKind::Motion => unreachable!("character motions never go to the uploader"),
                AssetKind::Ambient => unreachable!("ambient characters never go to the uploader"),
                AssetKind::Score
                | AssetKind::VoiceLines
                | AssetKind::Mix
                | AssetKind::Effects
                | AssetKind::EffectSheet
                | AssetKind::Foliage
                | AssetKind::Scatter
                | AssetKind::WaterMesh
                | AssetKind::Variant
                | AssetKind::TerrainTile
                | AssetKind::TerrainLayers
                | AssetKind::Ragdoll
                | AssetKind::Shelter
                | AssetKind::Ambience
                | AssetKind::Physique => {
                    unreachable!("music and voice never go to the uploader")
                }
                AssetKind::TextureLevel => unreachable!("these assets include no texture level"),
                AssetKind::ReflectionProbes => unreachable!("these assets include no reflection probes"),
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, 3);
}

/// The character with its texture at 16 × 16 RGBA8, cooked as an 8 × 8 tail and its level 0 (M5 M3), each
/// level's bytes `fill` and its place.
fn split_texture(fill: u8) -> Vec<PackAsset> {
    let whole = |level: u32| vec![fill + level as u8; ((16 >> level) * (16 >> level) * 4) as usize];
    let levels: Vec<Vec<u8>> = (0..5).map(whole).collect();
    let desc = TextureDesc {
        format: TextureFormat::Rgba8UnormSrgb,
        width: 8,
        height: 8,
        mip_level_count: 4,
        swizzle: Swizzle::IDENTITY,
    };
    let tail = TextureTail {
        texture: Texture { desc, levels: levels[1..].iter().map(Vec::as_slice).collect() },
        above: 1,
    };
    let level = TextureLevel {
        texture: id(TEXTURE),
        level: 0,
        format: TextureFormat::Rgba8UnormSrgb.vk_format(),
        width: 16,
        height: 16,
        data: levels[0].clone(),
    };
    vec![
        packed(id(TEXTURE), AssetKind::Texture, &tail.to_ktx2().unwrap()),
        packed(TextureLevel::id(id(TEXTURE), 0), AssetKind::TextureLevel, &level.to_cooked().unwrap()),
        packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(TEXTURE)))),
        packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL))),
    ]
}

/// What holds a texture holds its tail alone, so a material is ready once its textures' tails are; a level
/// loads only when asked, after its tail, and holds the tail while it's loaded (M5 M4). Given back unused, it
/// goes at once, and a load reads and uploads it again.
#[test]
fn a_split_textures_levels_load_only_when_asked() {
    let level = TextureLevel::id(id(TEXTURE), 0);
    let (mut server, _) = serve(split_texture(10), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let mut order = Vec::new();
    server.finish(&mesh, record(&mut order)).unwrap();
    assert_eq!(
        order,
        [(AssetKind::Texture, id(TEXTURE)), (AssetKind::Material, id(MATERIAL)), (AssetKind::Mesh, id(MESH)),]
    );
    assert!(!server.is_resident(level));

    let held: Handle<TextureLevel> = server.load(level).unwrap();
    let mut kept = None;
    server
        .finish(&held, |upload| {
            let view = upload.get::<TextureLevel>().expect("only the level uploads");
            assert_eq!(
                (view.texture(), view.level(), view.extent(), view.data()[0]),
                (id(TEXTURE), 0, (16, 16), 10)
            );
            kept = upload.keep::<TextureLevel>();
            Ok(())
        })
        .unwrap();
    let kept = kept.expect("kept as a level");
    assert_eq!(kept.view().data()[0], 10, "kept past the upload");
    assert!(server.get(&held).is_none(), "the server let go of its bytes as ever");

    // Held, it isn't given back; unused, it is, and its tail stays for the material. The server counts
    // its bytes as given back, not evicted (M5 B4).
    assert!(!server.unload(level));
    assert_eq!(server.stats().given_back, 0);
    drop(held);
    let level_bytes = server.stats().resident[AssetKind::TextureLevel.index()];
    assert!(level_bytes > 0);
    assert!(server.unload(level));
    assert_eq!((server.stats().given_back, server.stats().evicted_bytes), (level_bytes, 0));
    assert_eq!(server.take_unloaded().iter().map(|unloaded| unloaded.id).collect::<Vec<_>>(), [level]);
    assert!(server.is_resident(id(TEXTURE)));
    let again: Handle<TextureLevel> = server.load(level).unwrap();
    let mut order = Vec::new();
    server.finish(&again, record(&mut order)).unwrap();
    assert_eq!(order, [(AssetKind::TextureLevel, level)], "read and uploaded again");

    // A level holds its tail, and nothing keeps either once nothing holds them.
    drop((mesh, again));
    server.update();
    server.unload_unused();
    assert_eq!(server.stats().assets, 0, "no cycle keeps a level or its tail");
}

/// A split texture's tail and levels count against one texture pool (M5 M2), least recently used first
/// across them. With its level asked for on its own (M5 M4) and another texture beside it, a pool that holds
/// all three keeps them cached, and one a byte short lets go of whichever of the level and the other texture
/// was used longest ago, though the textures alone, or the level alone, would fit.
#[test]
fn a_texture_and_its_levels_share_the_texture_pool() {
    const OTHER: u8 = 9;
    let level_id = TextureLevel::id(id(TEXTURE), 0);
    // Loads the mesh, the level and the other texture, lets go of the level and the other texture a few
    // frames apart, the level first or not, then trims the pool to `pool`. Returns the textures' and the
    // level's bytes before the trim, whether the level and the other texture are left, and the pool's peak.
    let cached = |pool: u64, level_first: bool| {
        let mut assets = split_texture(10);
        assets.push(packed(id(OTHER), AssetKind::Texture, &texture_bytes(16, 16, 3)));
        let (mut server, _) = serve(assets, unlimited());
        let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
        let mut level = Some(server.load::<TextureLevel>(level_id).unwrap());
        let mut other = Some(server.load::<TextureAsset>(id(OTHER)).unwrap());
        server.finish(&mesh, |_| Ok(())).unwrap();
        server.finish(level.as_ref().unwrap(), |_| Ok(())).unwrap();
        server.finish(other.as_ref().unwrap(), |_| Ok(())).unwrap();
        for level_now in [level_first, !level_first] {
            if level_now {
                drop(level.take());
            } else {
                drop(other.take());
            }
            for _ in 0..3 {
                server.update();
            }
        }
        let resident = server.stats().resident;
        let bytes = (resident[AssetKind::Texture.index()], resident[AssetKind::TextureLevel.index()]);
        server.set_budgets(unlimited().with_resident(AssetKind::Texture, pool));
        server.update();
        let peak = server.stats().resident_peak[AssetKind::Texture.index()];
        (bytes, server.is_resident(level_id), server.is_resident(id(OTHER)), peak)
    };
    let ((textures, level), ..) = cached(u64::MAX, true);
    assert!(textures > 0 && level > 0, "{textures}, {level}");
    let total = textures + level;
    let (_, level_left, other_left, peak) = cached(total, true);
    assert_eq!(peak, total, "the pool's peak counts tails and levels together");
    assert_eq!((level_left, other_left), (true, true), "within the pool, all stay cached");
    let (_, level_left, other_left, _) = cached(total - 1, true);
    assert_eq!((level_left, other_left), (false, true), "over it, the level, used longest ago, goes");
    let (_, level_left, other_left, _) = cached(total - 1, false);
    assert_eq!((level_left, other_left), (true, false), "over it, the other texture, used longest ago, goes");
    assert_eq!(AssetBudgets::MOBILE.resident(AssetKind::TextureLevel), 600 << 20, "the textures' pool");
    assert_eq!(AssetBudgets::DESKTOP.resident(AssetKind::TextureLevel), 2560 << 20, "the textures' pool");
}

#[test]
fn a_parent_is_ready_only_once_its_children_are() {
    // One asset a frame.
    let budgets = AssetBudgets { upload_per_frame: 1, ..unlimited() };
    let (mut server, _) = serve(character(), budgets);
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    while server.stats().waiting < 3 {
        server.update();
        server.wait(Duration::from_millis(50));
    }
    let states =
        |server: &AssetServer| [server.state(&texture), server.state(&material), server.state(&mesh)];
    let (loading, ready) = (LoadState::Loading, LoadState::Ready);
    let mut frames = Vec::new();
    while server.state(&mesh) != ready {
        server.update();
        let mut order = Vec::new();
        assert_eq!(server.upload(record(&mut order)).assets, 1, "the budget passes one asset a frame");
        frames.push((order, states(&server)));
    }
    assert_eq!(
        frames,
        [
            (vec![(AssetKind::Texture, id(TEXTURE))], [ready.clone(), loading.clone(), loading.clone()]),
            (vec![(AssetKind::Material, id(MATERIAL))], [ready.clone(), ready.clone(), loading]),
            (vec![(AssetKind::Mesh, id(MESH))], [ready.clone(), ready.clone(), ready]),
        ]
    );
}

#[test]
fn the_upload_budget_holds_each_frame() {
    // RGBA8 textures of 1, 1, 3, 6 and 1 MiB, against 4 MiB a frame.
    let sides = [512, 512, 887, 1254, 512];
    let assets: Vec<PackAsset> = (0..)
        .zip(sides)
        .map(|(n, side)| {
            let bytes = texture_bytes(side, side, n);
            PackAsset::encode(id(n + 1), AssetKind::Texture, Codec::None, &bytes, vec![], 3).unwrap()
        })
        .collect();
    let total: u64 = assets.iter().map(|asset| asset.size).sum();
    let largest = assets.iter().map(|asset| asset.size).max().expect("five textures");
    let budget = 4 * MIB;
    let (mut server, _) = serve(assets, AssetBudgets { upload_per_frame: budget, ..unlimited() });
    let handles: Vec<Handle<TextureAsset>> = (1..=5).map(|n| server.load(id(n)).unwrap()).collect();
    let mut frames = Vec::new();
    while handles.iter().any(|handle| server.state(handle) != LoadState::Ready) {
        server.update();
        let report = server.upload(|_| Ok(()));
        if report.assets > 0 {
            assert!(report.bytes <= budget || report.assets == 1, "{report:?} over the budget");
            frames.push(report.bytes);
        } else {
            server.wait(Duration::from_millis(50));
        }
    }
    assert_eq!(frames.iter().sum::<u64>(), total);
    // The 6 MiB texture takes a frame of its own; the rest fit the budget a frame. Decodes
    // finish in any order, so that is the bound.
    assert!(frames.len() > (total - largest).div_ceil(budget) as usize, "{frames:?}");
    assert!(frames.iter().any(|&bytes| bytes > budget), "the 6 MiB texture goes alone: {frames:?}");
}

#[test]
fn strong_and_weak_handles() {
    let (mut server, _) = serve(character(), unlimited());
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    server.finish(&texture, |_| Ok(())).unwrap();
    let weak = texture.downgrade();
    assert_eq!(size_of::<WeakHandle<TextureAsset>>(), 8);
    assert_eq!(size_of::<Handle<TextureAsset>>(), size_of::<usize>());
    let copy = texture.clone();
    assert_eq!(copy, texture);
    assert_eq!(server.upgrade(weak), Some(texture.clone()));
    let untyped = texture.clone().into_untyped();
    assert_eq!((untyped.id(), untyped.kind()), (id(TEXTURE), AssetKind::Texture));
    assert!(untyped.clone().typed::<Mesh>().is_none());
    assert_eq!(untyped.typed::<TextureAsset>(), Some(texture.clone()));

    // Unused and unloaded, the weak handle resolves to nothing.
    drop((texture, copy));
    server.update();
    assert_eq!(server.stats().unused, 1);
    server.unload_unused();
    assert_eq!(server.upgrade(weak), None);
    assert_eq!(server.take_unloaded().iter().map(|unloaded| unloaded.id).collect::<Vec<_>>(), [id(TEXTURE)]);

    // Even after its slot is reused, by the same asset loaded again.
    let again: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    assert_ne!(again.downgrade(), weak, "a new generation");
    assert_eq!(server.upgrade(weak), None);
    assert!(server.upgrade(again.downgrade()).is_some());
}

/// `count` 64-texel RGBA8 textures, IDs 1 to `count`.
fn textures(count: u8) -> Vec<PackAsset> {
    (1..=count).map(|n| packed(id(n), AssetKind::Texture, &texture_bytes(8, 8, n))).collect()
}

#[test]
fn residency_unloads_the_least_recently_used_and_never_what_is_used_or_pinned() {
    let assets = textures(6);
    let size = assets[0].size;
    assert!(assets.iter().all(|asset| asset.size == size));
    let mut budgets = unlimited();
    budgets.resident[AssetKind::Texture.index()] = 3 * size;
    let (mut server, _) = serve(assets, budgets);
    let load = |server: &mut AssetServer, n: u8| -> Handle<TextureAsset> {
        let handle = server.load(id(n)).unwrap();
        server.finish(&handle, |_| Ok(())).unwrap();
        handle
    };
    let unloaded = |server: &mut AssetServer| -> Vec<AssetId> {
        server.take_unloaded().iter().map(|unloaded| unloaded.id).collect()
    };
    let [a, b, c] = [1, 2, 3].map(|n| load(&mut server, n));
    let weak_a = a.downgrade();
    drop(a);
    server.update();
    server.update();
    drop(b);
    server.update();
    // C stays resident without users while pinned.
    server.pin(&c);
    let weak_c = c.downgrade();
    drop(c);
    server.update();
    assert_eq!(server.stats().unused, 3);
    assert!(unloaded(&mut server).is_empty(), "within budget, unused assets stay cached");

    // A fourth goes over budget: the least recently used, A, goes.
    let d = load(&mut server, 4);
    assert_eq!(unloaded(&mut server), [id(1)]);
    assert_eq!(server.upgrade(weak_a), None);
    // Then B. C is pinned, D and E are in use.
    let e = load(&mut server, 5);
    assert_eq!(unloaded(&mut server), [id(2)]);
    // Nothing else may go, so the kind stays over budget.
    let f = load(&mut server, 6);
    assert!(unloaded(&mut server).is_empty());
    let stats = server.stats();
    assert_eq!(stats.resident[AssetKind::Texture.index()], 4 * size);
    assert_eq!(stats.pinned, 1);

    // Unpinned, C goes on the next update.
    let c = server.upgrade(weak_c).expect("still resident");
    server.unpin(&c);
    drop(c);
    server.update();
    assert_eq!(unloaded(&mut server), [id(3)]);
    assert_eq!(server.stats().resident[AssetKind::Texture.index()], 3 * size);
    assert_eq!(server.in_use(AssetKind::Texture), 3 * size, "the running sum, as the update counted");
    drop((d, e, f));
}

/// The pool's bytes in use are a running sum (M5 Z2): a load counts from its request, before any update,
/// an eviction takes it off, and each update checks the sum against a walk of every slot (debug builds).
#[test]
fn the_pools_bytes_in_use_count_from_the_load_to_the_unload() {
    let assets = textures(3);
    let size = assets[0].size;
    let mut budgets = unlimited();
    budgets.resident[AssetKind::Texture.index()] = 2 * size;
    let (mut server, _) = serve(assets, budgets);
    let a: Handle<TextureAsset> = server.load(id(1)).unwrap();
    assert_eq!(server.in_use(AssetKind::Texture), size, "from its load");
    let b: Handle<TextureAsset> = server.load(id(2)).unwrap();
    server.finish(&b, |_| Ok(())).unwrap();
    assert_eq!(server.in_use(AssetKind::TextureLevel), 2 * size, "levels share the textures' pool");
    server.finish(&a, |_| Ok(())).unwrap();
    drop(a);
    server.update();
    let c: Handle<TextureAsset> = server.load(id(3)).unwrap();
    server.finish(&c, |_| Ok(())).unwrap();
    assert_eq!(server.in_use(AssetKind::Texture), 2 * size, "A, unused, went for C");
    drop((b, c));
}

#[test]
fn unused_dependencies_go_with_their_parent() {
    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.finish(&mesh, |_| Ok(())).unwrap();
    drop(mesh);
    server.update();
    server.unload_unused();
    let mut gone: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    gone.sort();
    assert_eq!(gone, [id(TEXTURE), id(MATERIAL), id(MESH)]);
    assert_eq!(server.stats().assets, 0);
}

/// What an app lets go of whole goes at once with what only it held, and nothing still held goes with it
/// (M6 W19).
#[test]
fn an_asset_unloaded_with_its_dependencies_leaves_what_others_hold() {
    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.finish(&mesh, |_| Ok(())).unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert!(!server.unload_with_dependencies(id(MESH)), "held, it stays");
    drop(mesh);
    assert!(server.unload_with_dependencies(id(MESH)));
    let gone: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    assert_eq!(gone, [id(MESH)], "without an update between");
    assert!(server.is_resident(id(MATERIAL)) && server.is_resident(id(TEXTURE)), "still held");
    assert!(server.stats().given_back > 0);
    drop(material);
    assert!(server.unload_with_dependencies(id(MATERIAL)));
    let mut gone: Vec<AssetId> = server.take_unloaded().iter().map(|unloaded| unloaded.id).collect();
    gone.sort();
    assert_eq!(gone, [id(TEXTURE), id(MATERIAL)]);
    assert_eq!(server.stats().assets, 0);
    assert!(!server.unload_with_dependencies(id(MESH)), "gone already");
}

#[test]
fn budget_collection_rescans_dependencies_released_by_an_earlier_kind() {
    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.finish(&mesh, |_| Ok(())).unwrap();
    drop(mesh);
    server.set_budgets(AssetBudgets { resident: [0; AssetKind::ALL.len()], ..unlimited() });

    server.update();
    let gone: Vec<_> = server.take_unloaded().iter().map(|event| event.id).collect();
    assert_eq!(
        gone,
        [id(MESH), id(MATERIAL), id(TEXTURE)],
        "mesh releases material before its kind is scanned"
    );
    assert_eq!(server.stats().assets, 0);
}

#[test]
fn removing_texture_holders_does_not_over_evict_the_next_kind() {
    let mut assets = Vec::new();
    for n in [10, 20] {
        assets.push(packed(id(n), AssetKind::Texture, &texture_bytes(8, 8, n)));
        assets.extend(tree(n, n));
    }
    let texture_size = assets[0].size;
    let material_size = assets[1].size;
    let (mut server, _) = serve(assets, unlimited());
    for n in [12, 22] {
        let mesh: Handle<Mesh> = server.load(id(n)).unwrap();
        server.finish(&mesh, |_| Ok(())).unwrap();
        drop(mesh);
        server.update();
    }
    let mut budgets = unlimited();
    budgets.resident[AssetKind::Texture.index()] = texture_size;
    budgets.resident[AssetKind::Material.index()] = material_size;
    server.set_budgets(budgets);
    server.update();
    assert!(!server.is_resident(id(10)));
    for n in [20, 21, 22] {
        assert!(server.is_resident(id(n)), "the remaining tree fits both budgets: {n}");
    }
    let stats = server.stats();
    assert_eq!(stats.resident[AssetKind::Material.index()], material_size);
    assert_eq!(stats.resident[AssetKind::Texture.index()], texture_size);
}

/// Mesh `n + 2` draws with material `n + 1`, which binds texture `n`, each with an ID of its own.
fn tree(n: u8, texture: u8) -> Vec<PackAsset> {
    vec![
        packed(id(n + 1), AssetKind::Material, &material_bytes(Some(id(texture)))),
        packed(id(n + 2), AssetKind::Mesh, &mesh_bytes(id(n + 1))),
    ]
}

/// A cached mesh holds its material and that its texture, so the texture is in use and nothing the app
/// holds is: a kind over budget has to be able to get at it through them.
#[test]
fn a_cached_mesh_doesnt_keep_a_kind_over_budget() {
    let mut assets = Vec::new();
    for n in [10, 20, 30] {
        assets.push(packed(id(n), AssetKind::Texture, &texture_bytes(8, 8, n)));
        assets.extend(tree(n, n));
    }
    // A second mesh of the first texture.
    assets.extend(tree(40, 10));
    let holder_size = assets[1].size + assets[2].size;
    let size = assets[0].size;
    let mut budgets = unlimited();
    budgets.resident[AssetKind::Texture.index()] = size;
    let (mut server, _) = serve(assets, budgets);
    let load = |server: &mut AssetServer, n: u8| -> Handle<Mesh> {
        let mesh = server.load(id(n)).unwrap();
        server.finish(&mesh, |_| Ok(())).unwrap();
        mesh
    };
    let gone = |server: &mut AssetServer| -> Vec<AssetId> {
        let mut gone: Vec<AssetId> = server.take_unloaded().iter().map(|event| event.id).collect();
        gone.sort();
        gone
    };
    let sorted = |mut ids: Vec<AssetId>| {
        ids.sort();
        ids
    };

    // Used up, cached, within budget: it stays.
    drop(load(&mut server, 12));
    server.update();
    assert!(gone(&mut server).is_empty());
    // Over budget, with a mesh in use: the cached one goes with all it held.
    let second = load(&mut server, 22);
    server.update();
    assert_eq!(gone(&mut server), sorted(vec![id(10), id(11), id(12)]));
    let stats = server.stats();
    assert_eq!(stats.resident[AssetKind::Texture.index()], size);
    // The trim counts the texture pool's bytes it unloaded, and leaves it within budget.
    let texture = AssetKind::Texture.index();
    assert_eq!((stats.evicted_bytes, stats.over_budget[texture]), (size, 0), "{stats:?}");
    assert_eq!(stats.evicted_other_bytes, holder_size);

    // Over budget with all of it in use: nothing goes, and what's in use holds its own, counted as
    // what a budget that refused would have refused.
    let third = load(&mut server, 32);
    server.update();
    assert!(gone(&mut server).is_empty());
    let stats = server.stats();
    assert_eq!(stats.resident[texture], 2 * size);
    assert_eq!((stats.evicted_bytes, stats.over_budget[texture]), (size, size), "{stats:?}");
    assert_eq!(stats.over_budget.iter().sum::<u64>(), size, "the other pools are within theirs");
    drop(third);
    server.update();
    assert_eq!(gone(&mut server), sorted(vec![id(30), id(31), id(32)]));
    let stats = server.stats();
    assert_eq!((stats.evicted_bytes, stats.over_budget[texture]), (2 * size, 0), "{stats:?}");
    assert_eq!(stats.evicted_other_bytes, 2 * holder_size);

    // A cached mesh of a texture the app holds through another isn't worth anything to evict.
    let first = load(&mut server, 12);
    drop(load(&mut server, 42));
    server.update();
    assert!(gone(&mut server).is_empty(), "both textures are in use: mesh 42 frees nothing");
    assert_eq!(server.stats().resident[AssetKind::Texture.index()], 2 * size);
    drop((first, second));
}

#[test]
fn budget_collection_rescans_dependencies_released_by_failed_assets() {
    let assets = vec![
        packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 7)),
        packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(TEXTURE)))),
    ];
    let (mut server, _) = serve(assets, unlimited());
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    let refuse_material = |upload: Upload<'_>| match upload.kind() {
        AssetKind::Material => Err("the device is busy".into()),
        _ => Ok(()),
    };
    assert!(matches!(server.finish(&material, refuse_material), Err(LoadError::Upload { .. })));
    drop(material);
    server.set_budgets(AssetBudgets { resident: [0; AssetKind::ALL.len()], ..unlimited() });

    server.update();
    let gone: Vec<_> = server.take_unloaded().iter().map(|event| event.id).collect();
    assert_eq!(gone, [id(MATERIAL), id(TEXTURE)], "failed removal releases a formerly held texture");
    assert_eq!(server.stats().assets, 0);
}

#[test]
fn low_memory_releases_eviction_scratch_without_unloading_held_assets() {
    let (mut server, _) = serve(textures(2), unlimited());
    let held: Handle<TextureAsset> = server.load(id(1)).unwrap();
    let unused: Handle<TextureAsset> = server.load(id(2)).unwrap();
    server.finish(&held, |_| Ok(())).unwrap();
    server.finish(&unused, |_| Ok(())).unwrap();
    drop(unused);
    server.set_budgets(AssetBudgets { resident: [0; AssetKind::ALL.len()], ..unlimited() });
    server.update();
    assert!(server.eviction_scratch.capacity() > 0, "an ordinary eviction retains reusable storage");
    server.unload_unused();
    assert_eq!(server.eviction_scratch.capacity(), 0, "low memory releases that storage");
    assert_eq!(server.state(&held), LoadState::Ready);
    assert_eq!(server.stats().assets, 1);
    drop(held);
    server.unload_unused();
    assert_eq!(server.stats().assets, 0);
}

#[test]
fn failures_reach_every_asset_waiting_on_them() {
    // A corrupt texture block.
    let mut bytes = write_pack(character()).unwrap();
    let reader = crate::pack::PackReader::new(&bytes).unwrap();
    let block = reader.toc().blocks(reader.toc().find(id(TEXTURE)).unwrap())[0];
    bytes[block.offset as usize] ^= 1;
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", bytes);
    let mut server = AssetServer::new(source, unlimited());
    server.mount_now("shared").unwrap();
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    // Taken before the failure: loading a failed asset tries it again.
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    let mut order = Vec::new();
    let error = server.finish(&mesh, record(&mut order)).unwrap_err();
    assert_eq!(error, LoadError::Dependency { id: id(MESH), dependency: id(MATERIAL) });
    assert!(order.is_empty(), "nothing reaches the GPU");
    assert_eq!(
        server.state(&texture),
        LoadState::Failed(LoadError::Pack(PackError::BlockHash { id: id(TEXTURE), block: 0 }))
    );
    assert!(server.take_failed_reads() && !server.take_failed_reads(), "said once");
    drop((mesh, texture));
    // One update per level: each frees the dependencies of what the last one dropped.
    for _ in 0..3 {
        server.update();
    }
    assert_eq!(server.stats().assets, 0, "failed assets nothing uses are dropped");

    // An upload the app refuses fails the asset and those waiting on it.
    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    let error = server
        .finish(&mesh, |upload| match upload.kind() {
            AssetKind::Texture => Err("no BC support".into()),
            _ => Ok(()),
        })
        .unwrap_err();
    assert_eq!(error, LoadError::Dependency { id: id(MESH), dependency: id(MATERIAL) });
    assert_eq!(
        server.state(&texture),
        LoadState::Failed(LoadError::Upload { id: id(TEXTURE), message: "no BC support".into() })
    );
    assert_eq!(server.stats().failures, 3);
}

/// A source whose reads fail after the pack is mounted.
struct FailingReads {
    inner: Arc<MemoryPackSource>,
    fail: std::sync::atomic::AtomicBool,
}

impl PackSource for FailingReads {
    fn open(&self, name: &str) -> io::Result<(PackFile, u64)> {
        self.inner.open(name)
    }

    fn read(&self, file: PackFile, offset: u64, len: usize, priority: LoadPriority, done: ReadDone) {
        if self.fail.load(std::sync::atomic::Ordering::Relaxed) {
            done(Err(io::Error::other("the disk is gone")));
        } else {
            self.inner.read(file, offset, len, priority, done);
        }
    }
}

#[test]
fn read_errors_and_bad_references_fail_loads() {
    let inner = Arc::new(MemoryPackSource::new());
    inner.insert("shared", write_pack(character()).unwrap());
    let source = Arc::new(FailingReads { inner, fail: false.into() });
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    source.fail.store(true, std::sync::atomic::Ordering::Relaxed);
    let texture: Handle<TextureAsset> = server.load(id(TEXTURE)).unwrap();
    assert_eq!(
        server.finish(&texture, |_| Ok(())).unwrap_err(),
        LoadError::Io { id: id(TEXTURE), message: "the disk is gone".into() }
    );

    // A pack that lists other dependencies than the asset references.
    let mut material = packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(TEXTURE))));
    material.dependencies = vec![id(TEXTURE), id(9)];
    let assets = vec![
        packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 1)),
        packed(id(9), AssetKind::Texture, &texture_bytes(4, 4, 2)),
        material,
    ];
    let (mut server, _) = serve(assets, unlimited());
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert_eq!(server.finish(&material, |_| Ok(())).unwrap_err(), LoadError::References { id: id(MATERIAL) });

    // A dependency in no mounted pack.
    let (mut server, _) = serve(
        vec![packed(id(MATERIAL), AssetKind::Material, &material_bytes(Some(id(TEXTURE))))],
        unlimited(),
    );
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert_eq!(
        server.state(&material),
        LoadState::Failed(LoadError::Dependency { id: id(MATERIAL), dependency: id(TEXTURE) })
    );
}

#[test]
fn dependencies_must_be_of_a_lower_kind() {
    // Two textures claiming each other, and a material claiming a mesh: what a malformed pack
    // could list to build a cycle or an unbounded chain.
    let mut a = packed(id(7), AssetKind::Texture, &texture_bytes(4, 4, 1));
    let b = packed(id(8), AssetKind::Texture, &texture_bytes(4, 4, 2));
    a.dependencies = vec![id(8)];
    let mut material = packed(id(MATERIAL), AssetKind::Material, &material_bytes(None));
    material.dependencies = vec![id(MESH)];
    let mesh = packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(MATERIAL)));
    let (mut server, _) = serve(vec![a, b, material, mesh], unlimited());
    let a: Handle<TextureAsset> = server.load(id(7)).unwrap();
    let kind_error = |id, kind, dependency, dependency_kind| {
        LoadState::Failed(LoadError::DependencyKind { id, kind, dependency, dependency_kind })
    };
    assert_eq!(server.state(&a), kind_error(id(7), AssetKind::Texture, id(8), AssetKind::Texture));
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let material: Handle<Material> = server.load(id(MATERIAL)).unwrap();
    assert_eq!(
        server.state(&material),
        kind_error(id(MATERIAL), AssetKind::Material, id(MESH), AssetKind::Mesh)
    );
    assert!(server.finish(&mesh, |_| Ok(())).is_err());
    drop((a, mesh, material));
    for _ in 0..3 {
        server.update();
    }
    server.unload_unused();
    assert_eq!(server.stats().assets, 0, "no reference cycle keeps them alive");
}

#[test]
fn failed_assets_load_again_when_asked_again() {
    let inner = Arc::new(MemoryPackSource::new());
    inner.insert("shared", write_pack(character()).unwrap());
    let source = Arc::new(FailingReads { inner, fail: false.into() });
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    // The texture's read fails, which fails the material and the mesh.
    source.fail.store(true, std::sync::atomic::Ordering::Relaxed);
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert!(server.finish(&mesh, |_| Ok(())).is_err());
    // A refused upload fails too.
    source.fail.store(false, std::sync::atomic::Ordering::Relaxed);
    let again: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert_eq!(again, mesh, "the same asset, tried again with its dependencies");
    let refuse = |upload: Upload<'_>| match upload.kind() {
        AssetKind::Mesh => Err("the device is busy".into()),
        _ => Ok(()),
    };
    assert!(matches!(server.finish(&mesh, refuse), Err(LoadError::Upload { .. })));
    // Asked again, it loads: the material and texture are ready already, only the mesh is read.
    server.load::<Mesh>(id(MESH)).unwrap();
    let mut order = Vec::new();
    server.finish(&mesh, record(&mut order)).unwrap();
    assert_eq!(order, [(AssetKind::Mesh, id(MESH))]);
    assert_eq!(server.stats().loads, 3, "three assets, each loaded once");
}

#[test]
fn reuploads_follow_dependencies_and_read_again_what_was_dropped() {
    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.finish(&mesh, |_| Ok(())).unwrap();
    let loads = server.stats().loads;
    server.reupload_all();
    assert_eq!(server.state(&mesh), LoadState::Loading);
    // The texture and mesh dropped their bytes, so they are read again; the material kept its.
    assert_eq!(server.stats().reads_in_flight, 2);
    let mut order = Vec::new();
    server.finish(&mesh, record(&mut order)).unwrap();
    assert_eq!(
        order,
        [(AssetKind::Texture, id(TEXTURE)), (AssetKind::Material, id(MATERIAL)), (AssetKind::Mesh, id(MESH))]
    );
    assert_eq!(server.stats().loads, loads, "the same assets, not new loads");
}

#[test]
fn rigs_are_ready_without_the_gpu_and_keep_their_bytes() {
    use crate::rig::CharacterRig;
    let rig = CharacterRig { joint_count: 2, ..CharacterRig::default() }.to_cooked().unwrap();
    let mut assets = character();
    assets.push(packed(id(20), AssetKind::Rig, &rig));
    let (mut server, _) = serve(assets, unlimited());
    let handle: Handle<CharacterRig> = server.load(id(20)).unwrap();
    let mut order = Vec::new();
    server.finish(&handle, record(&mut order)).unwrap();
    assert!(order.is_empty(), "nothing went to the uploader");
    assert_eq!(server.get(&handle).expect("rigs keep their bytes").joint_count, 2);
    // A new renderer gets nothing of it, and it stays ready.
    server.reupload_all();
    assert_eq!(server.state(&handle), LoadState::Ready);
}

/// A string table loads as other CPU data does, and what comes back is its cooked bytes, since it isn't
/// read in place. Spoiled bytes fail its load, whatever else the pack holds (M3 V2).
#[test]
fn string_tables_are_ready_without_the_gpu_and_keep_their_bytes() {
    use sapphire_strings::StringTable;
    let table = StringTable { locale: "ja".to_owned(), ..StringTable::default() }.to_cooked().unwrap();
    let mut spoiled = table.clone();
    let last = spoiled.len() - 1;
    spoiled.truncate(last);
    assert!(AssetKind::Strings.references(&table).unwrap().is_empty());
    assert!(AssetKind::Strings.reach(&table).unwrap().is_empty(), "its fonts are only family names");
    assert!(matches!(AssetKind::Strings.references(&spoiled), Err(crate::AssetError::Strings(_))));

    let (mut server, _) = serve(vec![packed(id(20), AssetKind::Strings, &table)], unlimited());
    let handle: Handle<StringTable> = server.load(id(20)).unwrap();
    let mut order = Vec::new();
    server.finish(&handle, record(&mut order)).unwrap();
    assert!(order.is_empty(), "nothing went to the uploader");
    let bytes = server.get(&handle).expect("tables keep their bytes");
    assert_eq!(StringTable::read(bytes).unwrap().locale, "ja");
}

/// A mesh brings the skeleton its skin names, and a clip the skeleton it was cooked for: both stay
/// on the CPU, ready once decoded, with their bytes kept to read in place (M2 N1).
#[test]
fn skeletons_and_clips_load_with_what_names_them() {
    use crate::clip::{Clip, DEFAULT_RATE, PackedRotation, RotationTrack};
    use crate::mesh::{Influences, Skin, SkinBind, VertexInfluence};
    use crate::skeleton::{Joint, JointTransform, Skeleton};

    let (skeleton_id, clip_id, mesh_id) = (id(30), id(31), id(32));
    let joint = Joint { name: "root".into(), parent: None, rest: JointTransform::IDENTITY };
    let skeleton = Skeleton::new(&[joint]).to_cooked().unwrap();
    let clip = Clip {
        name: "held".into(),
        skeleton: Some(skeleton_id),
        joint_count: 1,
        rate: DEFAULT_RATE,
        rotations: vec![RotationTrack { joint: 0, count: 1, first: 0 }],
        rotation_ticks: vec![0],
        rotation_keys: vec![PackedRotation::encode([0.0, 0.0, 0.0, 1.0])],
        ..Clip::default()
    }
    .to_cooked()
    .unwrap();
    let mut mesh = Mesh::from_cooked(&{
        let mut aligned = AlignedVec::<16>::new();
        aligned.extend_from_slice(&mesh_bytes(id(MATERIAL)));
        aligned
    })
    .unwrap();
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let held = VertexInfluence { binds: [0; 4], weights: [255, 0, 0, 0] };
    mesh.skin = Some(Skin {
        skeleton: Some(skeleton_id),
        joint_count: 1,
        binds: vec![SkinBind { joint: 0, inverse_bind_matrix: identity }],
        influences: Influences::pack(&[held; 3], 1),
    });
    let mut assets = character();
    assets.push(packed(skeleton_id, AssetKind::Skeleton, &skeleton));
    assets.push(packed(clip_id, AssetKind::Clip, &clip));
    assets.push(packed(mesh_id, AssetKind::Mesh, &mesh.to_cooked().unwrap()));
    let (mut server, _) = serve(assets, unlimited());

    let mesh: Handle<Mesh> = server.load(mesh_id).unwrap();
    let mut order = Vec::new();
    server.finish(&mesh, record(&mut order)).unwrap();
    assert!(!order.iter().any(|&(kind, _)| kind == AssetKind::Skeleton), "{order:?}");
    let skeleton: Handle<Skeleton> = server.load(skeleton_id).unwrap();
    assert_eq!(server.state(&skeleton), LoadState::Ready, "it came with the mesh");
    assert_eq!(server.get(&skeleton).expect("its bytes stay").len(), 1);

    drop(skeleton);
    let clip: Handle<Clip> = server.load(clip_id).unwrap();
    let mut order = Vec::new();
    server.finish(&clip, record(&mut order)).unwrap();
    assert!(order.is_empty(), "nothing went to the uploader: {order:?}");
    let view = server.get(&clip).expect("its bytes stay");
    assert_eq!(view.skeleton.as_ref().copied(), Some(skeleton_id));
    // A new renderer gets nothing of them, and they stay ready.
    server.reupload_all();
    assert_eq!(server.state(&clip), LoadState::Ready);
}

/// A clip cooked at version 1 and packed before version 2 still loads, read as version 2 with no
/// contacts, events or report (M6 A1, cooker rule 2): the bytes v0.2.0 wrote, on
/// the three joints of the skeleton they name.
#[test]
fn a_version_1_clip_in_a_pack_loads_as_version_2() {
    use crate::clip::Clip;
    use crate::skeleton::{Joint, JointTransform, Skeleton};

    let (skeleton_id, clip_id) = (AssetId::from_bytes([1; 16]), id(41));
    let mut old = AlignedVec::<16>::new();
    old.extend_from_slice(include_bytes!("../../../sapphire_pose_formats/tests/fixtures/clip_v1.sclip"));
    assert!(Clip::read(&old).is_err(), "the reader in place takes only today's version");
    let joint = |name: &str, parent| Joint { name: name.into(), parent, rest: JointTransform::IDENTITY };
    let joints = [joint("root", None), joint("body", Some(0)), joint("head", Some(1))];
    let skeleton = packed(skeleton_id, AssetKind::Skeleton, &Skeleton::new(&joints).to_cooked().unwrap());
    let clip = PackAsset::encode(clip_id, AssetKind::Clip, Codec::Lz4, &old, vec![skeleton_id], 3).unwrap();
    let (mut server, _) = serve(vec![skeleton, clip], unlimited());
    let clip: Handle<Clip> = server.load(clip_id).unwrap();
    server.finish(&clip, record(&mut Vec::new())).unwrap();
    let view = server.get(&clip).expect("it loaded");
    assert_eq!(view.skeleton.as_ref().copied(), Some(skeleton_id));
    assert!(view.contacts.is_empty() && view.events.is_empty() && view.report.is_none());
    assert_eq!((view.rotations.len(), view.translations.len(), view.scales.len()), (2, 1, 1));
    assert_eq!((view.weights.len(), view.ticks.to_native()), (1, 30));
    assert!(view.root.is_some());
}

#[test]
fn only_meshes_and_clips_may_depend_on_a_skeleton_and_a_skeleton_on_nothing() {
    for kind in AssetKind::ALL {
        assert_eq!(
            kind.may_depend_on(AssetKind::Skeleton),
            matches!(kind, AssetKind::Mesh | AssetKind::Clip),
            "{kind}"
        );
        assert!(!AssetKind::Skeleton.may_depend_on(kind), "{kind}");
        assert_eq!(kind.may_depend_on(AssetKind::Clip), kind == AssetKind::AnimGraph, "{kind}");
    }
}

#[test]
fn handles_from_another_server_find_nothing() {
    let (mut a, _) = serve(character(), unlimited());
    let (mut b, _) = serve(textures(1), unlimited());
    // Each server's first slot: the same key, different assets of different kinds.
    let mesh: Handle<Mesh> = a.load(id(MESH)).unwrap();
    let texture: Handle<TextureAsset> = b.load(id(1)).unwrap();
    a.finish(&mesh, |_| Ok(())).unwrap();
    b.finish(&texture, |_| Ok(())).unwrap();
    assert_eq!(mesh.downgrade().key, texture.downgrade().key);
    assert_eq!(b.state(&mesh), LoadState::Failed(LoadError::NotFound(id(MESH))));
    assert!(b.get(&mesh).is_none());
    assert_eq!(b.upgrade(mesh.downgrade()), None, "a slot of another kind");
    b.pin(&mesh);
    assert_eq!(b.stats().pinned, 0);
}

#[test]
fn mounting_checks_packs() {
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", write_pack(character()).unwrap());
    source.insert("zone", write_pack(textures(1)).unwrap());
    let mut corrupt = write_pack(textures(2)).unwrap();
    corrupt[0] = b'X';
    source.insert("corrupt", corrupt);
    let mut older = write_pack(textures(3)).unwrap();
    older[4..8].copy_from_slice(&(PACK_VERSION - 1).to_le_bytes());
    source.insert("older", older);
    let mut server = AssetServer::new(source, unlimited());
    server.mount_now("shared").unwrap();
    assert!(server.contains(id(MESH)));
    assert!(matches!(server.mount_now("shared"), Err(MountError::AlreadyMounted(_))));
    assert!(matches!(server.mount_now("missing"), Err(MountError::Io { .. })));
    assert!(matches!(server.mount_now("corrupt"), Err(MountError::Pack { source: PackError::NotAPack, .. })));
    // A pack from before this format is refused by its name, not read as garbage.
    let refused = server.mount_now("older").unwrap_err();
    assert_eq!(refused.to_string(), "pack \"older\" could not be loaded");
    assert!(matches!(refused, MountError::Pack { source: PackError::UnsupportedVersion(_), .. }));
    // Texture 1 is in both.
    assert!(matches!(server.mount_now("zone"), Err(MountError::Duplicate { .. })));
    assert!(!server.contains(id(4)));
}

/// The cut's stamp the tests' parts carry.
const CUT: [u8; 8] = *b"cut stmp";

/// Writes `parts`, each a part's assets, as pack `name`'s parts in `source`.
fn insert_parts(source: &MemoryPackSource, name: &str, parts: Vec<Vec<PackAsset>>) {
    let count = parts.len() as u32;
    let cut = if count == 1 { [0; 8] } else { CUT };
    for (part, assets) in (0..).zip(parts) {
        source.insert(&crate::pack::part_name(name, part), write_part(assets, part, count, cut).unwrap());
    }
}

/// A pack in parts (M6 K2) mounts as one, by its name: an asset depends across parts, and a remount that
/// moves an asset between parts reloads only what changed, with the material that binds it sent again.
#[test]
fn a_pack_in_parts_mounts_loads_and_remounts_as_one() {
    let source = Arc::new(MemoryPackSource::new());
    let [texture, material, mesh]: [PackAsset; 3] = character().try_into().unwrap();
    insert_parts(&source, "shared", vec![vec![mesh.clone()], vec![material.clone()], vec![texture.clone()]]);
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_now("shared").unwrap();
    assert!(server.is_mounted("shared"));
    assert_eq!(server.stats().mounts, 1, "one pack, however many parts");
    assert_eq!(server.assets_of_kind("shared", AssetKind::Material), [id(MATERIAL)]);
    let handle: Handle<Mesh> = server.load(id(MESH)).unwrap();
    let mut order = Vec::new();
    server.finish(&handle, record(&mut order)).unwrap();
    assert_eq!(
        order,
        [(AssetKind::Texture, id(TEXTURE)), (AssetKind::Material, id(MATERIAL)), (AssetKind::Mesh, id(MESH))]
    );

    // Two parts now, the material moved to the first, unchanged, and the texture changed.
    let texture_again = packed(id(TEXTURE), AssetKind::Texture, &texture_bytes(4, 4, 9));
    insert_parts(&source, "shared", vec![vec![mesh, material], vec![texture_again]]);
    let report = server.remount("shared").unwrap();
    assert_eq!((report.changed, report.removed), (1, 0), "only the texture's bytes changed");
    // Until the reload lands, as the reload tests wait: a check before it would see no change at all.
    reload::settle(&mut server, |_| Ok(()));
    assert_eq!(server.state(&handle), LoadState::Ready);
    let changes: Vec<(AssetKind, AssetId, u32)> = server
        .take_changes()
        .into_iter()
        .map(|change| match change {
            AssetChange::Reloaded { id, kind, generation, .. } => (kind, id, generation),
            other => panic!("only reloads, nothing removed: {other:?}"),
        })
        .collect();
    // The texture's new version, then the material that binds it, sent again; the mesh is as it was.
    assert_eq!(changes, [(AssetKind::Texture, id(TEXTURE), 1), (AssetKind::Material, id(MATERIAL), 1)]);
    assert_eq!(server.unmount("shared").unwrap().held, 3);
}

/// Each part must be the part its name says, of as many as the first and cut as the first: a set mixed from
/// two cooks, even two cuts into as many parts, or a part asked for by its own name, is refused by the part's
/// name.
#[test]
fn a_pack_whose_parts_disagree_doesnt_mount() {
    let source = Arc::new(MemoryPackSource::new());
    let [texture, material, mesh]: [PackAsset; 3] = character().try_into().unwrap();
    insert_parts(&source, "shared", vec![vec![texture.clone()], vec![material.clone()], vec![mesh.clone()]]);
    source.insert("mixed", write_part(vec![texture.clone()], 0, 2, CUT).unwrap());
    source.insert("mixed.1", write_part(vec![material.clone()], 1, 3, CUT).unwrap());
    source.insert("cuts", write_part(vec![texture.clone()], 0, 2, CUT).unwrap());
    source.insert("cuts.1", write_part(vec![material.clone()], 1, 2, *b"other cu").unwrap());
    source.insert("lone", write_part(vec![texture.clone()], 0, 2, CUT).unwrap());
    source.insert("twice", write_part(vec![texture.clone()], 0, 2, CUT).unwrap());
    source.insert("twice.1", write_part(vec![texture, mesh], 1, 2, CUT).unwrap());
    let mut server = AssetServer::new(source, unlimited());
    let refused = server.mount_now("shared.1").unwrap_err();
    assert!(
        matches!(&refused, MountError::Pack { name, source: PackError::Part { part: 1, parts: 3, expected: 0, expected_parts: 3 } } if name == "shared.1"),
        "{refused:?}"
    );
    let refused = server.mount_now("mixed").unwrap_err();
    assert!(
        matches!(&refused, MountError::Pack { name, source: PackError::Part { part: 1, parts: 3, expected: 1, expected_parts: 2 } } if name == "mixed.1"),
        "{refused:?}"
    );
    let refused = server.mount_now("cuts").unwrap_err();
    assert!(
        matches!(&refused, MountError::Pack { name, source: PackError::OtherCut { part: 1 } } if name == "cuts.1"),
        "two cuts into as many parts: {refused:?}"
    );
    assert!(matches!(server.mount_now("lone"), Err(MountError::Io { name, .. }) if name == "lone.1"));
    assert!(
        matches!(server.mount_now("twice"), Err(MountError::Duplicate { id: found, .. }) if found == id(TEXTURE))
    );
    server.mount_now("shared").unwrap();
}

/// A shipping build's mount (M4 P1): only what the release names, with the length and header it names.
#[test]
fn a_release_holds_what_mounts() {
    use crate::manifest::{Manifest, ReleasedPack};
    use crate::pack::PackHeader;

    let released = |name: &str, bytes: &[u8]| ReleasedPack {
        name: name.to_owned(),
        size: bytes.len() as u64,
        header_hash: PackHeader::read(bytes).unwrap().hash(),
        group: None,
    };
    let shared = write_pack(character()).unwrap();
    let zone_pack =
        |side| write_pack(vec![packed(id(9), AssetKind::Texture, &texture_bytes(side, side, 1))]).unwrap();
    let zone = zone_pack(4);
    let release = Manifest {
        version: 1,
        expires: 0,
        min_app_build: 0,
        cook: "desktop".to_owned(),
        successor_keys: vec![],
        packs: vec![released("shared", &shared), released("zone", &zone)],
        files: vec![],
    };
    let source = Arc::new(MemoryPackSource::new());
    source.insert("shared", shared.clone());
    source.insert("other", write_pack(textures(2)).unwrap());
    // Another cook's zone: a pack of its own, with a length the release doesn't name.
    source.insert("zone", zone_pack(8));
    let mut server = AssetServer::new(source.clone(), unlimited());
    server.mount_only_released(&release);
    server.mount_now("shared").expect("the release's own pack");
    assert!(matches!(server.mount_now("other"), Err(MountError::NotReleased(name)) if name == "other"));
    let refused = server.mount_now("zone").unwrap_err();
    assert!(matches!(refused, MountError::NotAsReleased { .. }), "{refused}");

    // The same length and a header that checks out, but not the release's: refused by its hash.
    let header = PackHeader::read(&zone).unwrap();
    let mut same_length = zone.clone();
    let toc: Vec<u8> = zone[256..header.data_offset as usize].iter().map(|byte| byte ^ 1).collect();
    same_length[64..96].copy_from_slice(blake3::hash(&toc).as_bytes());
    let hash = blake3::hash(&same_length[..128]);
    same_length[128..160].copy_from_slice(hash.as_bytes());
    source.insert("zone", same_length);
    let refused = server.mount_now("zone").unwrap_err();
    assert!(
        matches!(refused, MountError::NotAsReleased { reason: "its header isn't the release's", .. }),
        "{refused}"
    );
    source.insert("zone", zone);
    server.mount("zone").unwrap();
    let old = server.receiver.recv_timeout(Duration::from_secs(3)).unwrap();
    let updated_zone = zone_pack(8);
    let mut recook = release.clone();
    recook.packs[1] = released("zone", &updated_zone);
    source.insert("zone", updated_zone);
    server.mount_only_released(&recook);
    server.complete(old);
    assert!(matches!(server.mount_state("zone"), MountState::Mounting));
    assert!(server.wait(Duration::from_secs(3)));
    let texture = server.load::<TextureAsset>(id(9)).unwrap();
    server
        .finish(&texture, |upload| {
            assert_eq!(upload.get::<TextureAsset>().unwrap().desc.width, 8);
            Ok(())
        })
        .unwrap();

    // A remount is held to it as a mount is.
    source.insert("shared", write_pack(textures(1)).unwrap());
    assert!(matches!(server.remount("shared"), Err(MountError::NotAsReleased { .. })));
    source.insert("shared", shared);
    assert_eq!(server.remount("shared").unwrap(), RemountReport::default());

    // A new cook's pack is refused until its own release is taken (the editor's `Content::take_cook`, M6 T5),
    // and then it's the old pack that's refused.
    let recooked = write_pack(textures(3)).unwrap();
    source.insert("shared", recooked.clone());
    assert!(matches!(server.remount("shared"), Err(MountError::NotAsReleased { .. })));
    let mut next = release.clone();
    next.packs[0] = released("shared", &recooked);
    server.mount_only_released(&next);
    assert!(server.remount("shared").unwrap().changed > 0, "the new cook's pack");
    source.insert("shared", write_pack(character()).unwrap());
    assert!(matches!(server.remount("shared"), Err(MountError::NotAsReleased { .. })));
}

struct SizedSource {
    inner: CountedSource,
    file_len: u64,
    reads: Mutex<Vec<(u64, usize)>>,
}

impl PackSource for SizedSource {
    fn open(&self, name: &str) -> io::Result<(PackFile, u64)> {
        self.inner.open(name).map(|(file, _)| (file, self.file_len))
    }

    fn read(&self, file: PackFile, offset: u64, len: usize, priority: LoadPriority, done: ReadDone) {
        self.reads.lock().unwrap().push((offset, len));
        self.inner.read(file, offset, len, priority, done);
    }

    fn close(&self, file: PackFile) {
        self.inner.close(file);
    }
}

#[test]
fn mounting_rejects_inconsistent_file_extents_before_reading_the_toc() {
    let bytes = write_pack(character()).unwrap();
    let expected = bytes.len() as u64;
    for file_len in [expected - 1, expected + 1] {
        let source = Arc::new(SizedSource {
            inner: CountedSource::default(),
            file_len,
            reads: Mutex::new(Vec::new()),
        });
        source.inner.inner.insert("bad_extent", bytes.clone());
        let mut server = AssetServer::new(source.clone(), unlimited());
        let error = server.mount_now("bad_extent").unwrap_err();
        let MountError::Pack { name, source: error } = error else {
            panic!("expected a pack extent error, got {error:?}");
        };
        assert_eq!(name, "bad_extent");
        assert_eq!(
            error,
            if file_len < expected {
                PackError::Truncated { expected, found: file_len }
            } else {
                PackError::Header("the file is longer than the pack it holds")
            }
        );
        assert_eq!(*source.reads.lock().unwrap(), [(0, crate::pack::HEADER_LEN)]);
        assert_eq!(source.inner.open_files(), 0);
        assert_eq!(*source.inner.opened.lock().unwrap(), 1);
        assert_eq!(*source.inner.bad_closes.lock().unwrap(), 0);
    }
}

#[test]
fn mounting_rejects_giant_exact_extent_before_reading_the_toc() {
    use crate::pack::{HEADER_LEN, PackHeader};

    let mut bytes = write_pack(character()).unwrap();
    bytes.truncate(HEADER_LEN);
    let count = u32::MAX;
    let toc_len = u64::from(count) * (80 + 48);
    let data_len = (u64::from(count) - 1) * 16 + 1;
    bytes[20..24].copy_from_slice(&count.to_le_bytes());
    bytes[24..28].copy_from_slice(&count.to_le_bytes());
    bytes[28..32].copy_from_slice(&0u32.to_le_bytes());
    bytes[32..40].copy_from_slice(&toc_len.to_le_bytes());
    bytes[40..48].copy_from_slice(&(HEADER_LEN as u64 + toc_len).to_le_bytes());
    bytes[48..56].copy_from_slice(&data_len.to_le_bytes());
    bytes[56..60].copy_from_slice(&0u32.to_le_bytes());
    let hash = blake3::hash(&bytes[..128]);
    bytes[128..160].copy_from_slice(hash.as_bytes());
    let file_len = PackHeader::read(&bytes).unwrap().file_len();
    let source = Arc::new(SizedSource { inner: CountedSource::default(), file_len, reads: Mutex::default() });
    // The source stores only the header. Even a regressed TOC request cannot allocate the claimed size.
    source.inner.inner.insert("huge", bytes);
    let mut server = AssetServer::new(source.clone(), unlimited());
    let error = server.mount_now("huge").unwrap_err();
    assert!(matches!(
        error,
        MountError::Pack {
            source: PackError::MetadataBudget { .. }
                | PackError::Header("pack metadata is too large for this platform"),
            ..
        }
    ));
    assert_eq!(*source.reads.lock().unwrap(), [(0, HEADER_LEN)]);
    assert_eq!(source.inner.open_files(), 0);
}

#[test]
fn metadata_budget_holds_queued_and_cancelled_mounts_until_completion_delivery() {
    use crate::pack::HEADER_LEN;

    let mut server = AssetServer::with_metadata_budget(
        MemoryPackSource::new(),
        unlimited(),
        PackMetadataBudget::new(HEADER_LEN as u64),
    );
    server.mount("missing").unwrap();
    server.unmount("missing").unwrap();
    assert!(matches!(
        server.mount("another"),
        Err(MountError::Pack { source: PackError::MetadataBudget { .. }, .. })
    ));
    assert!(server.wait(Duration::from_secs(2)));
    assert_eq!(server.stats().reads_in_flight, 0);
    server.mount("another").unwrap();
}

#[test]
fn completed_toc_holds_metadata_credit_until_delivery_and_remount_can_retry() {
    let source = Arc::new(CountedSource::default());
    source.inner.insert("shared", write_pack(textures(1)).unwrap());
    source.inner.insert(
        "extra",
        write_pack(vec![packed(id(9), AssetKind::Texture, &texture_bytes(4, 4, 7))]).unwrap(),
    );
    // Two headers fit, while one parsed single-block pack and another header do not.
    let budget = PackMetadataBudget::new(640);
    let mut server = AssetServer::with_metadata_budget(source.clone(), unlimited(), budget);
    server.mount_now("shared").unwrap();
    server.mount("extra").unwrap();
    // Synchronize with the worker without applying the completed table to the server.
    let completion = server.receiver.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(&completion, Completion::Mount { result: Ok(_), .. }));
    assert!(matches!(
        server.remount("shared"),
        Err(MountError::Pack { source: PackError::MetadataBudget { .. }, .. })
    ));
    assert_eq!(*source.opened.lock().unwrap(), 2, "refusal occurs before opening the remount file");
    assert!(server.contains(id(TEXTURE)));
    server.complete(completion);
    assert!(server.contains(id(9)));
    server.remount("shared").unwrap();
    assert!(server.contains(id(TEXTURE)));
    assert_eq!(source.open_files(), 2);
}

#[test]
fn metadata_credit_returns_after_toc_failure_and_receiver_drop() {
    let bytes = write_pack(textures(1)).unwrap();
    let mut bad = bytes.clone();
    bad[crate::pack::HEADER_LEN] ^= 1;
    let source = Arc::new(CountedSource::default());
    source.inner.insert("shared", bad);
    let budget = PackMetadataBudget::new(640);
    let mut server = AssetServer::with_metadata_budget(source.clone(), unlimited(), budget.clone());
    assert!(matches!(server.mount_now("shared"), Err(MountError::Pack { source: PackError::TocHash, .. })));
    assert_eq!(source.open_files(), 0);

    source.inner.insert("shared", bytes);
    server.mount("shared").unwrap();
    let completion = server.receiver.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(&completion, Completion::Mount { result: Ok(_), .. }));
    // Leave the real worker completion queued when the receiver is dropped.
    assert!(server.sender.send(completion).is_ok());
    drop(server);
    assert_eq!(source.open_files(), 0);
    let mut retry = AssetServer::with_metadata_budget(source.clone(), unlimited(), budget);
    retry.mount_now("shared").unwrap();
    assert!(retry.contains(id(TEXTURE)));
    assert_eq!(*source.bad_closes.lock().unwrap(), 0);
}

/// Exit test 2's count (M5): what a thread in play reads, decodes or checks counts, by kind, wherever it was asked
/// for. A source that reads in place reads on the caller's thread; a decode or a check forced onto it counts there.
/// Out of play, the same work counts nothing.
#[test]
fn a_load_forced_onto_the_frames_thread_counts_by_kind() {
    use sapphire_core::frame_loads::{self, FrameLoads, InPlay};

    let since = |start: FrameLoads| {
        let now = frame_loads::loads();
        (now.reads - start.reads, now.decodes - start.decodes, now.builds - start.builds)
    };
    let pack = write_pack(character()).unwrap();
    let decode_and_check = || {
        let bytes = crate::pack::PackReader::new(&pack).unwrap().read(id(MESH)).unwrap();
        AssetKind::Mesh.references(&bytes).unwrap();
    };
    let start = frame_loads::loads();
    let (mut server, _) = serve(character(), unlimited());
    let _mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    decode_and_check();
    assert_eq!(since(start), (0, 0, 0), "out of play");

    let (mut server, _) = serve(character(), unlimited());
    let start = frame_loads::loads();
    let in_play = InPlay::begin();
    // The mesh, its material and their texture, each read in place; their decodes run on the workers.
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    assert_eq!(since(start), (3, 0, 0), "the reads");
    decode_and_check();
    assert_eq!(since(start), (3, 1, 1), "a decode and a check");
    drop(in_play);
    server.finish(&mesh, |_| Ok(())).unwrap();
    assert_eq!(since(start), (3, 1, 1), "out of play again");
}

#[test]
fn a_late_copy_reads_only_the_uploaded_mesh_without_replacing_it() {
    let (mut server, source) = serve(character(), unlimited());
    let mesh = server.load::<Mesh>(id(MESH)).unwrap();
    server.finish(&mesh, |_| Ok(())).unwrap();
    let slot = AssetSlot(mesh.key());
    let generation = server.generation(&mesh);
    let copy = server.read_uploaded_mesh(mesh.id(), slot, generation).unwrap();
    let mut bytes = AlignedVec::<16>::new();
    bytes.extend_from_slice(&mesh_bytes(id(MATERIAL)));
    assert_eq!(
        copy.recv_timeout(Duration::from_secs(10)).unwrap().unwrap(),
        Mesh::from_cooked(&bytes).unwrap()
    );
    assert!(server.cpu_resident(&mesh).is_none());
    assert_eq!(server.state(&mesh), LoadState::Ready);
    assert_eq!(server.generation(&mesh), generation);
    assert_eq!(server.upload(|_| panic!("no reupload")).assets, 0);

    // The original is still drawn while a different mesh at the same ID loads.
    let mut changed = character();
    changed.pop();
    changed.push(packed(id(4), AssetKind::Material, &material_bytes(None)));
    changed.push(packed(id(MESH), AssetKind::Mesh, &mesh_bytes(id(4))));
    source.insert("shared", write_pack(changed).unwrap());
    server.remount("shared").unwrap();
    assert_eq!(server.state(&mesh), LoadState::Ready);
    assert!(matches!(server.read_uploaded_mesh(mesh.id(), slot, generation), Err(LoadError::Removed(_))));
}

/// Exit test 2 (M5 Z2): a mesh whose copy is kept comes to its uploader with the copy its decode made on a job,
/// what `to_mesh` of its bytes gives, and nothing built on the frame's thread; one not asked for comes without,
/// and so does one whose read was issued before it was asked for.
#[test]
fn a_kept_meshs_copy_is_made_with_its_decode() {
    use sapphire_core::frame_loads::{self, InPlay};

    let mut cooked = AlignedVec::<16>::new();
    cooked.extend_from_slice(&mesh_bytes(id(MATERIAL)));
    let expected = Mesh::read(&cooked).unwrap().to_mesh().unwrap();
    let copy_of = |keep: bool| {
        let (mut server, _) = serve(character(), unlimited());
        if keep {
            server.keep_mesh_copy(id(MESH));
        }
        let start = frame_loads::loads();
        let in_play = InPlay::begin();
        let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
        let mut copy = None;
        server
            .finish(&mesh, |upload| {
                if upload.id() == id(MESH) {
                    copy = upload.take_mesh_copy();
                    assert!(upload.take_mesh_copy().is_none(), "taken once");
                } else {
                    assert!(upload.take_mesh_copy().is_none(), "only a mesh asked for");
                }
                Ok(())
            })
            .unwrap();
        drop(in_play);
        assert_eq!(frame_loads::loads().builds, start.builds, "nothing built on this thread");
        copy
    };
    assert_eq!(copy_of(true), Some(expected));
    assert_eq!(copy_of(false), None);

    let (mut server, _) = serve(character(), unlimited());
    let mesh: Handle<Mesh> = server.load(id(MESH)).unwrap();
    server.keep_mesh_copy(id(MESH));
    let mut copy = None;
    server
        .finish(&mesh, |upload| {
            copy = copy.take().or(upload.take_mesh_copy());
            Ok(())
        })
        .unwrap();
    assert_eq!(copy, None, "its read was issued before");
}

/// M6 Z3 (m6-plan §3, "Voice languages": per line): a voice table is ready with the cues that loaded, one in no
/// pack and one whose sound fails left out, so its reader can leave those lines out alone; a cue whose sound fails
/// fails, as every other kind does with a dependency that fails.
#[test]
fn a_voice_table_stands_without_a_cue_that_wont_load() {
    use crate::cue::{Cue, CueNode};
    use crate::sound::Sound;
    use crate::voice::{VoiceLine, VoiceLines};

    let (table, whole, broken, gone, take, bad_take) = (id(10), id(11), id(12), id(13), id(14), id(15));
    let cue = |sound| Cue { play: CueNode::one_of(vec![sound]), ..Cue::default() }.to_cooked().unwrap();
    let lines = VoiceLines {
        locale: "ja".to_owned(),
        lines: [("a", whole), ("b", broken), ("c", gone)]
            .map(|(key, cue)| VoiceLine { key: key.to_owned(), cue })
            .to_vec(),
    };
    let sound =
        Sound::from_vorbis(include_bytes!("../../../../content/vo/en/perfect-dodge.ogg").to_vec()).unwrap();
    let mut bad = sound.to_cooked().unwrap().into_vec();
    bad.truncate(bad.len() / 2);
    let assets = vec![
        packed(table, AssetKind::VoiceLines, &lines.to_cooked().unwrap()),
        packed(whole, AssetKind::Cue, &cue(take)),
        packed(broken, AssetKind::Cue, &cue(bad_take)),
        packed(take, AssetKind::Sound, &sound.to_cooked().unwrap()),
        PackAsset::encode(bad_take, AssetKind::Sound, Codec::Lz4, &bad, Vec::new(), 3).unwrap(),
    ];
    let (mut server, _) = serve(assets, unlimited());
    let handle: Handle<VoiceLines> = server.load(table).unwrap();
    server.finish(&handle, |_| Ok(())).expect("the table stands without two of its cues");
    assert_eq!(
        server.get(&handle).map(|table| table.lines.len()),
        Some(3),
        "its lines are the reader's to sort"
    );
    let cue_of = |server: &mut AssetServer, id| {
        let handle: Handle<Cue> = server.load(id).unwrap();
        server.finish(&handle, |_| Ok(()))
    };
    assert!(cue_of(&mut server, whole).is_ok());
    assert!(
        matches!(cue_of(&mut server, broken), Err(LoadError::Dependency { .. })),
        "a cue falls with its sound"
    );
    assert!(matches!(server.load::<Cue>(gone), Err(LoadError::NotFound(_))));
}

#[test]
fn named_assets_keep_their_id_order_and_dependencies_across_parts() {
    let named = |n| {
        let mut asset = packed(id(n), AssetKind::Material, &material_bytes(Some(id(n + 10))));
        asset.name = Some(format!("material-{n}"));
        asset
    };
    for parts in
        [vec![vec![named(9), named(5), named(7)]], vec![vec![named(9), named(5)], vec![], vec![named(7)]]]
    {
        let source = MemoryPackSource::new();
        insert_parts(&source, "shared", parts);
        let mut server = AssetServer::new(source, unlimited());
        server.mount_now("shared").unwrap();
        let assets: Vec<_> = server.named(AssetKind::Material).collect();
        assert_eq!(assets.len(), 3);
        for (asset, n) in assets.iter().zip([5, 7, 9]) {
            assert_eq!(asset.id, id(n));
            assert_eq!(asset.name, format!("material-{n}"));
            assert_eq!(asset.dependencies, [id(n + 10)]);
        }
    }
}

#[test]
fn eviction_counts_the_whole_texture_for_one_byte_of_excess() {
    let (mut server, _) = serve(textures(1), unlimited());
    let texture = server.load::<TextureAsset>(id(1)).unwrap();
    server.finish(&texture, |_| Ok(())).unwrap();
    drop(texture);
    let size = server.in_use(AssetKind::Texture);
    let mut budgets = unlimited();
    budgets.resident[AssetKind::Texture.index()] = size - 1;
    server.set_budgets(budgets);
    server.update();
    assert_eq!(server.stats().evicted_bytes, size);
}

#[test]
fn a_mixed_cut_stops_at_the_secondary_header() {
    let first = write_part(textures(1), 0, 2, CUT).unwrap();
    let second = write_part(textures(1), 1, 2, *b"othercut").unwrap();
    assert_eq!(first.len(), second.len());
    let source = Arc::new(SizedSource {
        inner: CountedSource::default(),
        file_len: first.len() as u64,
        reads: Mutex::default(),
    });
    source.inner.inner.insert("cuts", first);
    source.inner.inner.insert("cuts.1", second);
    let mut server = AssetServer::new(source.clone(), unlimited());
    assert!(matches!(
        server.mount_now("cuts"),
        Err(MountError::Pack { source: PackError::OtherCut { .. }, .. })
    ));
    let reads = source.reads.lock().unwrap();
    assert_eq!(reads.len(), 3);
    assert_eq!(reads[2], (0, crate::pack::HEADER_LEN));
}
