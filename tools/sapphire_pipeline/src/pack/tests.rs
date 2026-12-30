use std::sync::Arc;

use sapphire_assets::material::{AlphaMode, AnimeCharacterMaterial, Material, MaterialFlags};
use sapphire_assets::mesh::Mesh;
use sapphire_assets::pack::PackReader;
use sapphire_assets::physique::Physique;
use sapphire_assets::{AssetBudgets, AssetServer, Handle, MemoryPackSource};

use super::*;
use crate::cook::{Cook, CookOptions, cook_dir};
use crate::material::MaterialSettings;
use crate::meta::{AssetMeta, ImportSettings, MeshSettings, sidecar_path};
use crate::samples;
use crate::test_util::{TempDir, read_aligned};
use crate::texture::{ColorSettings, TextureClass, TextureSettings};

mod parts;

const ALBEDO: &str = "5b7e1c2d-3a4f-4b6c-8d9e-0f1a2b3c4d5e";
const HAIR: &str = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";
const MANNEQUIN: &str = "1f2e3d4c-5b6a-4978-8695-a4b3c2d1e0f9";

fn id(text: &str) -> AssetId {
    text.parse().unwrap()
}

/// A content tree, its cooks' loose outputs, packs and cache, in one scratch directory.
struct Scratch {
    dir: TempDir,
}

impl Scratch {
    /// The mannequin with its hair slot bound to a material whose base color is a texture.
    fn new(name: &str) -> Self {
        let scratch = Self { dir: TempDir::new(name) };
        scratch.write_albedo(1);
        let material =
            AnimeCharacterMaterial { base_color_map: Some(id(ALBEDO)), ..AnimeCharacterMaterial::default() };
        let path = scratch.source().join("hair.material.ron");
        fs::write(&path, sapphire_serialize::to_ron(&material).unwrap()).unwrap();
        write_sidecar(&path, HAIR, ImportSettings::Material(MaterialSettings::default()));
        let path = scratch.source().join("mannequin.glb");
        fs::write(&path, samples::mannequin_glb()).unwrap();
        let mut settings = MeshSettings::default();
        settings.materials.insert("Hair".into(), id(HAIR));
        write_sidecar(&path, MANNEQUIN, ImportSettings::Gltf(settings));
        scratch
    }

    fn source(&self) -> PathBuf {
        self.dir.path().join("content")
    }

    fn packs(&self, cook: Cook) -> PathBuf {
        self.dir.path().join("packs").join(cook.name())
    }

    fn cache(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    /// A 16 × 16 PNG albedo, its texels from `seed`.
    fn write_albedo(&self, seed: u8) {
        let path = self.source().join("albedo.png");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let image = ::image::RgbaImage::from_fn(16, 16, |x, y| {
            ::image::Rgba([(x * 16) as u8 ^ seed, (y * 16) as u8, seed, 255])
        });
        image.save_with_format(&path, ::image::ImageFormat::Png).unwrap();
        write_sidecar(
            &path,
            ALBEDO,
            ImportSettings::Texture(TextureSettings::from(TextureClass::Color(ColorSettings::default()))),
        );
    }

    fn cook(&self, cook: Cook) -> CookReport {
        let cache = self.cache();
        let options = CookOptions { cook, cache: Some(&cache), locked: false, editor: false };
        cook_dir(&self.source(), &self.dir.path().join("loose").join(cook.name()), &options).unwrap()
    }

    /// Cooks and packs, with the cache or without.
    fn pack(&self, cook: Cook, cached: bool) -> (CookReport, PackReport) {
        let report = self.cook(cook);
        let cache = self.cache();
        let packed = pack_cooked(&report, &self.packs(cook), cached.then_some(cache.as_path())).unwrap();
        (report, packed)
    }

    fn shared(&self, cook: Cook) -> Vec<u8> {
        fs::read(self.packs(cook).join("shared.spack")).unwrap()
    }
}

fn write_sidecar(source: &Path, id: &str, importer: ImportSettings) {
    let meta = AssetMeta::new(id.parse().unwrap(), importer);
    fs::write(sidecar_path(source), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
}

fn status(report: &PackReport) -> (PackStatus, usize) {
    let [pack] = &report.packs[..] else { panic!("one pack: {report:?}") };
    (pack.status, pack.encoded)
}

#[test]
fn layout_includes_a_playable_kinds_presentation_references() {
    let dir = TempDir::new("pack_playable");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/sapphire_moves/test_content/slice.playable.ron");
    let bytes = crate::playable::cook(&fs::read(&source).unwrap()).unwrap();
    let output = dir.path().join("slice.splayable");
    fs::write(&output, &bytes).unwrap();
    let output_hash = blake3::hash(&bytes);
    let mut report = CookReport::default();
    let id = id(MANNEQUIN);
    let aligned = read_aligned(&output);
    let expected = AssetKind::Playable.reach(&aligned).unwrap();
    assert!(!expected.is_empty());
    assert!(AssetKind::Playable.references(&aligned).unwrap().is_empty());
    report.assets.push(CookedAsset {
        source,
        output,
        output_hash,
        id,
        key: CacheKey::parsed(&output_hash, crate::playable::IMPORTER),
        status: cook::CookStatus::Cooked,
        name: "slice".to_owned(),
        texture: None,
        ships_with: Vec::new(),
        warning: None,
        note: None,
    });
    assert_eq!(layout(&report, None).unwrap().reach[&id], expected);
}

#[test]
fn packs_hold_every_cooked_asset_as_cooked() {
    let scratch = Scratch::new("pack_contents");
    let (report, packed) = scratch.pack(Cook::Desktop, true);
    let [pack] = &packed.packs[..] else { panic!("one pack") };
    assert_eq!((pack.name.as_str(), pack.assets, pack.status), (SHARED, 3, PackStatus::Packed));
    let bytes = scratch.shared(Cook::Desktop);
    assert_eq!(pack.bytes, bytes.len() as u64);
    let reader = PackReader::new(&bytes).unwrap();
    let toc = reader.toc();
    for asset in &report.assets {
        let entry = toc.find(asset.id).expect("packed");
        assert_eq!(reader.read(asset.id).unwrap().as_slice(), fs::read(&asset.output).unwrap(), "as cooked");
        let (kind, codec, dependencies) = match asset.id {
            id if id == self::id(MANNEQUIN) => (AssetKind::Mesh, Codec::Zstd, vec![self::id(HAIR)]),
            id if id == self::id(HAIR) => (AssetKind::Material, Codec::Lz4, vec![self::id(ALBEDO)]),
            _ => (AssetKind::Texture, Codec::Zstd, vec![]),
        };
        assert_eq!(
            (entry.kind, entry.codec, toc.dependencies(entry)),
            (kind, codec, dependencies.as_slice())
        );
    }
    // Compression pays: the pack is smaller than its cooked files.
    let loose: u64 = report.assets.iter().map(|asset| fs::metadata(&asset.output).unwrap().len()).sum();
    assert!(pack.bytes < loose, "{} bytes packed from {loose}", pack.bytes);

    // The runtime loads the mannequin by ID, its material and texture first.
    let source = Arc::new(MemoryPackSource::new());
    source.insert(SHARED, bytes);
    let mut server = AssetServer::new(source, AssetBudgets::DESKTOP);
    server.mount_now(SHARED).unwrap();
    let mesh: Handle<Mesh> = server.load(id(MANNEQUIN)).unwrap();
    let mut order = Vec::new();
    server
        .finish(&mesh, |upload| {
            order.push(upload.kind());
            if let Some(mesh) = upload.get::<Mesh>() {
                assert_eq!(mesh.materials.len(), 5);
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(order, [AssetKind::Texture, AssetKind::Material, AssetKind::Mesh]);
    let material: Handle<Material> = server.load(id(HAIR)).unwrap();
    let cooked =
        Material::from_cooked(&read_aligned(&scratch.dir.path().join("loose/desktop/hair.smat"))).unwrap();
    assert_eq!(server.get(&material).unwrap().params(), cooked.params.as_slice());
}

/// Nothing at run time reads a body profile yet (M7 I2), so no pack carries one, with zones or without.
#[test]
fn no_pack_holds_a_body_profile() {
    for scratch in [Scratch::new("pack-body"), two_zones("pack-body-zones")] {
        let mut report = scratch.cook(Cook::Desktop);
        let (with, without) = (scratch.packs(Cook::Desktop), scratch.packs(Cook::Mobile));
        pack_cooked(&report, &without, None).unwrap();

        let mut body = report.assets[0].clone();
        body.id = Physique::id(body.id);
        body.output = body.output.with_extension("sphysique");
        fs::write(&body.output, Physique::none(body.id).to_cooked().unwrap()).unwrap();
        let bodys = body.id;
        report.assets.push(body);
        pack_cooked(&report, &with, None).unwrap();
        for file in fs::read_dir(&without).unwrap().map(|entry| entry.unwrap().path()) {
            let bytes = fs::read(with.join(file.file_name().unwrap())).unwrap();
            assert_eq!(bytes, fs::read(&file).unwrap(), "{}", file.display());
            assert!(!ids_in(&bytes).contains(&bodys));
        }
    }
}

#[test]
fn packing_is_deterministic_and_cached() {
    let scratch = Scratch::new("pack_cache");
    let (_, first) = scratch.pack(Cook::Desktop, true);
    assert_eq!(status(&first), (PackStatus::Packed, 3));
    let bytes = scratch.shared(Cook::Desktop);
    let path = scratch.packs(Cook::Desktop).join("shared.spack");
    let written = fs::metadata(&path).unwrap().modified().unwrap();

    // Nothing changed: the pack's recorded hash matches, so no encoding is read and nothing written.
    assert_eq!(status(&scratch.pack(Cook::Desktop, true).1), (PackStatus::UpToDate, 0));
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), written);

    // A deleted or hand-edited pack is rebuilt from cached encodings, byte for byte.
    fs::remove_file(&path).unwrap();
    assert_eq!(status(&scratch.pack(Cook::Desktop, true).1), (PackStatus::Packed, 0));
    assert!(scratch.shared(Cook::Desktop) == bytes);
    fs::write(&path, b"edited by hand").unwrap();
    assert_eq!(status(&scratch.pack(Cook::Desktop, true).1), (PackStatus::Packed, 0));
    assert!(scratch.shared(Cook::Desktop) == bytes);
    let written = fs::metadata(&path).unwrap().modified().unwrap();

    // Without a cache every asset is encoded again, to the same bytes, and the file isn't
    // rewritten.
    assert_eq!(status(&scratch.pack(Cook::Desktop, false).1), (PackStatus::Packed, 3));
    assert!(scratch.shared(Cook::Desktop) == bytes);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), written);

    // A changed texture re-encodes it alone: the material recooks (its key covers the texture's),
    // but to the same bytes, so its encoding is reused, and the mesh is unchanged.
    scratch.write_albedo(9);
    assert_eq!(status(&scratch.pack(Cook::Desktop, true).1), (PackStatus::Packed, 1));
    assert!(scratch.shared(Cook::Desktop) != bytes);

    // The mobile cook packs its own outputs. Its material cooks to the desktop's bytes (a color
    // texture has no swizzle in either cook), so that encoding is shared.
    let (_, mobile) = scratch.pack(Cook::Mobile, true);
    assert_eq!(status(&mobile), (PackStatus::Packed, 2));
    assert!(scratch.shared(Cook::Mobile) != scratch.shared(Cook::Desktop));
}

/// Packs `assets` as pack `name`, which fits one part.
fn pack_one(
    name: &str,
    assets: &[&CookedAsset],
    ids: &HashMap<AssetId, &CookedAsset>,
    out: &Path,
    cache: Option<&Cache>,
    workers: usize,
) -> Result<PackedPack, PackError> {
    // What its meshes reach, which they draw through, as `pack_cooked` reads it before packing.
    let drawn = (assets.iter())
        .filter_map(|asset| kind(&asset.output).filter(|of| of.has_pipeline_keys()).map(|of| (asset, of)));
    let read = drawn
        .map(|(asset, of)| Ok((asset.id, reach_of(asset, of, cache)?)))
        .collect::<Result<_, PackError>>()?;
    let keys = pipeline_keys(assets.iter().copied(), &read, ids, cache)?;
    let mut batch = Batch::new(PART_CAP, false);
    let mut parts = pack_group(name, assets, ids, &keys, out, cache, workers, &mut batch)?;
    batch.publish(cache)?;
    assert_eq!(parts.len(), 1, "a small pack is one part");
    Ok(parts.remove(0))
}

#[test]
fn parallel_packing_keeps_bytes_and_shared_encoding_counts() {
    let scratch = Scratch::new("pack_parallel");
    let mut report = scratch.cook(Cook::Desktop);
    let mut duplicate = report.assets.iter().find(|asset| asset.id == id(ALBEDO)).unwrap().clone();
    duplicate.id = AssetId::from_bytes([7; 16]);
    report.assets.push(duplicate);
    let assets: Vec<_> = report.assets.iter().collect();
    let ids = report.assets.iter().map(|asset| (asset.id, asset)).collect();
    let mut expected = None;
    for workers in [1, 2, 4] {
        let out = scratch.dir.path().join(format!("workers-{workers}"));
        let cache = Cache::new(scratch.dir.path().join(format!("cache-{workers}")));
        let packed = pack_one(SHARED, &assets, &ids, &out, Some(&cache), workers).unwrap();
        assert_eq!((packed.assets, packed.encoded), (4, 3), "one encoding for identical content");
        let bytes = fs::read(&packed.path).unwrap();
        if let Some(expected) = &expected {
            assert_eq!(&bytes, expected, "worker count changes no pack byte");
        } else {
            expected = Some(bytes.clone());
        }
        fs::remove_file(&packed.path).unwrap();
        assert_eq!(pack_one(SHARED, &assets, &ids, &out, Some(&cache), workers).unwrap().encoded, 0);
        assert_eq!(fs::read(&packed.path).unwrap(), bytes);

        // A damaged shared encoding is regenerated exactly once, not once per duplicate asset.
        let texture = report.assets.iter().find(|asset| asset.id == id(ALBEDO)).unwrap();
        let key = CacheKey::packed(&texture.output_hash, AssetKind::Texture, PACKER, Codec::Zstd, ZSTD_LEVEL);
        fs::write(cache.entry_path(&key), b"damaged entry").unwrap();
        fs::remove_file(&packed.path).unwrap();
        assert_eq!(pack_one(SHARED, &assets, &ids, &out, Some(&cache), workers).unwrap().encoded, 1);
        assert_eq!(fs::read(&packed.path).unwrap(), bytes);

        let uncached = out.join("uncached");
        assert_eq!(pack_one(SHARED, &assets, &ids, &uncached, None, workers).unwrap().encoded, 4);
        assert_eq!(fs::read(uncached.join(format::file_name(SHARED))).unwrap(), bytes);
    }
}

#[test]
fn parallel_encoding_reports_the_first_error_in_asset_order() {
    let scratch = Scratch::new("pack_parallel_errors");
    let mut report = scratch.cook(Cook::Desktop);
    // Exclude meshes: their pipeline-key preparation reads them before encoding workers.
    report.assets.retain(|asset| kind(&asset.output) != Some(AssetKind::Mesh));
    report.assets.sort_by_key(|asset| asset.id);
    for (index, asset) in report.assets.iter_mut().enumerate() {
        // Valid report hashes make freshness pass; invalid format bytes fail only inside
        // encode. The later asset is larger and is scheduled first on parallel workers.
        let bytes = vec![0; 64 * (index + 1)];
        fs::write(&asset.output, &bytes).unwrap();
        asset.output_hash = blake3::hash(&bytes);
    }
    let assets: Vec<_> = report.assets.iter().collect();
    let ids = report.assets.iter().map(|asset| (asset.id, asset)).collect();
    let first = &report.assets[0];
    for workers in [1, 2, 4] {
        let out = scratch.dir.path().join(format!("workers-{workers}"));
        let error = pack_one(SHARED, &assets, &ids, &out, None, workers).unwrap_err();
        assert!(matches!(error, PackError::Invalid { path, .. } if path == first.output));
        assert!(!out.join(format::file_name(SHARED)).exists(), "an unsuccessful pack is never published");
    }
}

fn worker_input(asset: &CookedAsset, codec: Codec) -> Packing<'_> {
    let kind = kind(&asset.output).unwrap();
    Packing {
        asset,
        kind,
        codec,
        key: CacheKey::packed(&asset.output_hash, kind, PACKER, codec, ZSTD_LEVEL),
        pipeline_keys: Vec::new(),
    }
}

#[test]
fn only_a_dominant_zstd_job_takes_the_worker_budget_before_the_rest() {
    let scratch = Scratch::new("pack_worker_budget");
    let report = scratch.cook(Cook::Desktop);
    let packing: Vec<_> = report.assets.iter().map(|asset| worker_input(asset, Codec::Zstd)).collect();
    // Of 6 MiB, the middle job exceeds 1.5 workers' shares with four workers, but not two.
    for (item, mib) in packing.iter().zip([1u64, 4, 1]) {
        fs::File::create(&item.asset.output).unwrap().set_len(mib << 20).unwrap();
    }
    for (workers, budgets) in [(1, [1, 1, 1]), (2, [1, 1, 1]), (4, [1, 4, 1])] {
        let started = AtomicUsize::new(0);
        let results = encode_jobs_with(&packing, &[0, 1, 2], workers, |job, budget| {
            assert_eq!(budget, budgets[job]);
            if started.fetch_add(1, Ordering::Relaxed) == 0 && workers == 4 {
                assert_eq!(job, 1);
            }
            Err(PackError::Changed { path: packing[job].asset.output.clone() })
        });
        assert_eq!(started.into_inner(), 3);
        for (item, result) in packing.iter().zip(results) {
            assert!(matches!(result.unwrap(), Err(PackError::Changed { path }) if path == item.asset.output));
        }
    }
}

#[test]
fn worker_results_keep_asset_order_when_a_later_failure_finishes_first() {
    let scratch = Scratch::new("pack_worker_order");
    let report = scratch.cook(Cook::Desktop);
    let mut assets: Vec<_> = report.assets.iter().take(2).collect();
    assets.sort_by_key(|asset| asset.id);
    let packing: Vec<_> = assets.iter().map(|&asset| worker_input(asset, Codec::None)).collect();
    let (sent, received) = std::sync::mpsc::channel();
    let received = std::sync::Mutex::new(received);
    let completion = std::sync::Mutex::new(Vec::new());
    let results = encode_jobs_with(&packing, &[0, 1], 2, |job, _| {
        if job == 0 {
            received.lock().unwrap().recv_timeout(std::time::Duration::from_secs(1)).unwrap();
            completion.lock().unwrap().push(job);
        } else {
            completion.lock().unwrap().push(job);
            sent.send(()).unwrap();
        }
        Err(PackError::Changed { path: packing[job].asset.output.clone() })
    });
    assert_eq!(*completion.lock().unwrap(), [1, 0], "forced worker completion order");
    for (index, result) in results.into_iter().enumerate() {
        assert!(matches!(result.unwrap(), Err(PackError::Changed { path }) if path == assets[index].output));
    }
}

#[cfg(unix)]
#[test]
fn an_aliased_pack_directory_is_rejected_before_pruning_inputs() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("pack_alias");
    let mut report = scratch.cook(Cook::Desktop);
    let loose = report.assets[0].output.parent().unwrap();
    let alias = scratch.dir.path().join("alias");
    symlink(fs::canonicalize(loose).unwrap(), &alias).unwrap();
    let before = fs::read(&report.assets[0].output).unwrap();
    assert!(matches!(pack_cooked(&report, &alias, None), Err(PackError::Overlap { .. })));
    assert_eq!(fs::read(&report.assets[0].output).unwrap(), before);

    // Next to a safe input, a link can point into the pack directory. In the pack directory,
    // a link can point out. Both must be refused, by target and by directory entry respectively.
    let safe = fs::canonicalize(scratch.source().join("albedo.png")).unwrap();
    let outside = scratch.source().join("inside.smesh");
    let inside = loose.join("outside.smesh");
    symlink(fs::canonicalize(&report.assets[0].output).unwrap(), &outside).unwrap();
    symlink(&safe, &inside).unwrap();
    report.assets.truncate(2);
    report.assets[0].output = safe;
    for link in [outside, inside] {
        report.assets[1].output = link.clone();
        let error = pack_cooked(&report, &alias, None).unwrap_err();
        assert!(matches!(error, PackError::Overlap { output, .. } if output == link));
        assert!(link.is_symlink());
    }
}

#[test]
fn files_no_pack_claims_are_removed() {
    let scratch = Scratch::new("pack_prune");
    let packs = scratch.packs(Cook::Desktop);
    fs::create_dir_all(packs.join("samples")).unwrap();
    for stale in ["old.spack", "old.spack.tmp", "samples/mannequin.smesh", "readme.txt"] {
        fs::write(packs.join(stale), b"stale").unwrap();
    }
    let (_, report) = scratch.pack(Cook::Desktop, true);
    assert_eq!(
        report.removed,
        [packs.join("old.spack"), packs.join("old.spack.tmp"), packs.join("samples/mannequin.smesh")]
    );
    assert!(!packs.join("samples").exists(), "emptied directories go");
    assert!(packs.join("readme.txt").exists(), "files of other kinds stay");
}

/// An encoding holds its kind, which a pack's table writes as a number, so one cached for bytes of one kind
/// is never another kind's: as when the same bytes come back as a kind whose number has moved, a kind being
/// renumbered at landing (`AssetKind::index` has no gaps), and its table would say the old kind.
#[test]
fn an_encoding_cached_for_one_kind_is_never_another_kinds() {
    let scratch = Scratch::new("pack_kind");
    let (mut report, _) = scratch.pack(Cook::Desktop, true);
    let material = report.assets.iter().find(|asset| asset.id == id(HAIR)).unwrap();
    let mut timeline = material.clone();
    timeline.id = AssetId::from_bytes([7; 16]);
    timeline.output = material.output.with_extension(AssetKind::Timeline.extension());
    fs::copy(&material.output, &timeline.output).unwrap();
    report.assets.push(timeline);
    let cache = scratch.cache();
    let error = pack_cooked(&report, &scratch.packs(Cook::Desktop), Some(&cache)).unwrap_err();
    assert!(
        matches!(&error, PackError::Invalid { path, .. } if path.extension().unwrap() == "stimeline"),
        "a material's bytes aren't a timeline, and the material's encoding doesn't say they are: {error:?}"
    );
}

#[test]
fn every_dependency_must_be_packed() {
    let scratch = Scratch::new("pack_missing");
    let mut report = scratch.cook(Cook::Desktop);
    report.assets.retain(|asset| asset.id != id(ALBEDO));
    let error = pack_cooked(&report, &scratch.packs(Cook::Desktop), None).unwrap_err();
    assert!(
        matches!(error, PackError::MissingDependency { id: missing, .. } if missing == id(ALBEDO)),
        "{error:?}"
    );
}

#[test]
fn packs_never_share_a_directory_with_cooked_files_or_trust_changed_ones() {
    let scratch = Scratch::new("pack_overlap");
    let mut report = scratch.cook(Cook::Desktop);
    let loose = scratch.dir.path().join("loose");
    let error = pack_cooked(&report, &loose, None).unwrap_err();
    assert!(matches!(error, PackError::Overlap { .. }), "{error:?}");
    assert!(report.assets.iter().all(|asset| asset.output.exists()), "nothing was pruned");

    // A cooked file edited after its cook is refused rather than packed.
    let texture = report.assets.iter().find(|asset| asset.id == id(ALBEDO)).unwrap();
    let mut bytes = fs::read(&texture.output).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&texture.output, bytes).unwrap();
    let error = pack_cooked(&report, &scratch.packs(Cook::Desktop), None).unwrap_err();
    assert!(matches!(error, PackError::Changed { .. }), "{error:?}");

    // A public report may name a directory without a file name.
    let directory = PathBuf::from(".");
    report.assets[0].output = directory.clone();
    let error = pack_cooked(&report, &scratch.packs(Cook::Desktop), None).unwrap_err();
    assert!(matches!(error, PackError::UnknownKind { path } if path == directory));
}

/// A cooked file edited or gone since its cook is refused the same way however warm the cache: no pack
/// describes a report whose files aren't what it says, and what a run says doesn't hang on what an
/// earlier one left behind.
#[test]
fn a_cooked_file_changed_or_gone_is_refused_on_every_path() {
    #[derive(Clone, Copy, Debug)]
    enum Route {
        /// No cache: every asset encodes.
        Cold,
        /// The pack's recorded hash matches its file.
        WholePack,
        /// The pack is gone, its encodings are cached.
        Encodings,
    }
    for route in [Route::Cold, Route::WholePack, Route::Encodings] {
        for gone in [false, true] {
            let scratch = Scratch::new(&format!("pack_fresh_{route:?}_{gone}"));
            let (report, _) = scratch.pack(Cook::Desktop, true);
            let packs = scratch.packs(Cook::Desktop);
            let cache = scratch.cache();
            let texture = report.assets.iter().find(|asset| asset.id == id(ALBEDO)).unwrap();
            let again = || {
                let cache = matches!(route, Route::WholePack | Route::Encodings).then_some(cache.as_path());
                pack_cooked(&report, &packs, cache)
            };
            if matches!(route, Route::Encodings) {
                fs::remove_file(packs.join("shared.spack")).unwrap();
            }
            // An unchanged tree takes the path this row means to test.
            let expected = match route {
                Route::Cold => (PackStatus::Packed, 3),
                Route::WholePack => (PackStatus::UpToDate, 0),
                Route::Encodings => (PackStatus::Packed, 0),
            };
            assert_eq!(status(&again().unwrap()), expected, "{route:?}");
            if matches!(route, Route::Encodings) {
                fs::remove_file(packs.join("shared.spack")).unwrap();
            }

            if gone {
                fs::remove_file(&texture.output).unwrap();
            } else {
                let mut bytes = fs::read(&texture.output).unwrap();
                *bytes.last_mut().unwrap() ^= 1;
                fs::write(&texture.output, bytes).unwrap();
            }
            // Preflight can refuse the pack before any worker reads the file.
            for error in [cooked_bytes(texture).unwrap_err(), again().unwrap_err()] {
                let named = match &error {
                    PackError::Changed { path } => !gone && *path == texture.output,
                    PackError::Read { path, source } => {
                        gone && *path == texture.output && source.kind() == io::ErrorKind::NotFound
                    }
                    _ => false,
                };
                assert!(named, "{route:?}, gone {gone}: {error:?}");
            }
        }
    }
}

#[test]
fn sub_assets_are_packed_and_load_by_their_own_ids() {
    use sapphire_assets::rig::CharacterRig;

    // A VRM cooks to its mesh and, as a sub-asset, its rig (M1 A6).
    let dir = TempDir::new("pack_vrm");
    let source = dir.path().join("content/characters/sample.vrm");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, crate::import::vrm::samples::vrm1().to_glb()).unwrap();
    let options = CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false };
    let report = cook_dir(&dir.path().join("content"), &dir.path().join("loose"), &options).unwrap();
    let packs = dir.path().join("packs");
    pack_cooked(&report, &packs, None).unwrap();
    let bytes = fs::read(packs.join("shared.spack")).unwrap();
    let mesh_id = crate::meta::read(&sidecar_path(&source)).unwrap().id;
    let rig_id = crate::meta::sub_asset_id(mesh_id, "rig");
    {
        let reader = PackReader::new(&bytes).unwrap();
        let entry = |id| *reader.toc().find(id).expect("packed");
        assert_eq!((entry(mesh_id).kind, entry(mesh_id).codec), (AssetKind::Mesh, Codec::Zstd));
        assert_eq!((entry(rig_id).kind, entry(rig_id).codec), (AssetKind::Rig, Codec::Lz4));
    }

    // The runtime loads the rig by its derived ID; it never goes to the uploader.
    let source = Arc::new(MemoryPackSource::new());
    source.insert(SHARED, bytes);
    let mut server = AssetServer::new(source, AssetBudgets::DESKTOP);
    server.mount_now(SHARED).unwrap();
    let rig: Handle<CharacterRig> = server.load(rig_id).unwrap();
    server.finish(&rig, |_| Err("rigs need no upload".into())).unwrap();
    let mesh: Handle<Mesh> = server.load(mesh_id).unwrap();
    let mut joints = 0;
    server
        .finish(&mesh, |upload| {
            if let Some(mesh) = upload.get::<Mesh>() {
                joints = mesh.skin.as_ref().map_or(0, |skin| skin.joint_count.to_native() as usize);
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(server.get(&rig).unwrap().joint_count.to_native() as usize, joints);
}

/// The albedo at 512 × 256, which cooks to a tail and two levels (M5 M3); with `swapped`, its first two
/// texels change places, which changes level 0 and no other: every level averages them together.
fn write_large_albedo(scratch: &Scratch, swapped: bool) {
    let path = scratch.source().join("albedo.png");
    let mut image = ::image::RgbaImage::from_fn(512, 256, |x, y| {
        ::image::Rgba([(x / 2) as u8, y as u8, (x ^ y) as u8, 255])
    });
    let (red, blue) = (::image::Rgba([255, 0, 0, 255]), ::image::Rgba([0, 0, 255, 255]));
    let (first, second) = if swapped { (blue, red) } else { (red, blue) };
    image.put_pixel(0, 0, first);
    image.put_pixel(1, 0, second);
    image.save_with_format(&path, ::image::ImageFormat::Png).unwrap();
}

/// Each block's hash of each asset in `pack`, by ID.
fn blocks_in(pack: &[u8]) -> HashMap<AssetId, Vec<[u8; 32]>> {
    let reader = PackReader::new(pack).unwrap();
    let toc = reader.toc();
    toc.entries()
        .iter()
        .map(|entry| (entry.id, toc.blocks(entry).iter().map(|block| block.hash).collect()))
        .collect()
}

/// A texture's levels are packed with it, load when asked for (M5 M4), and are patched apart from it.
#[test]
fn a_textures_levels_go_with_it_and_patch_alone() {
    let scratch = Scratch::new("pack_texture_levels");
    write_large_albedo(&scratch, false);
    let (report, _) = scratch.pack(Cook::Desktop, true);
    let levels = [TextureLevel::id(id(ALBEDO), 0), TextureLevel::id(id(ALBEDO), 1)];
    assert_eq!(report.assets.len(), 5, "the mesh, its material, the tail and two levels");
    let bytes = scratch.shared(Cook::Desktop);
    {
        let reader = PackReader::new(&bytes).unwrap();
        let toc = reader.toc();
        for level in levels {
            let entry = toc.find(level).expect("packed with its texture");
            assert_eq!((entry.kind, entry.codec), (AssetKind::TextureLevel, Codec::Zstd));
            assert_eq!(toc.dependencies(entry), [id(ALBEDO)], "a level depends on its tail");
        }
    }

    // The mesh loads its material and the tail alone; the levels load when asked for.
    let source = Arc::new(MemoryPackSource::new());
    source.insert(SHARED, bytes.clone());
    let mut server = AssetServer::new(source, AssetBudgets::DESKTOP);
    server.mount_now(SHARED).unwrap();
    let mesh: Handle<Mesh> = server.load(id(MANNEQUIN)).unwrap();
    let mut order = Vec::new();
    server
        .finish(&mesh, |upload| {
            order.push(upload.kind());
            Ok(())
        })
        .unwrap();
    use AssetKind::{Material as M, Mesh as Me, Texture as T, TextureLevel as L};
    assert_eq!(order, [T, M, Me]);
    assert!(levels.iter().all(|&level| !server.is_resident(level)));
    let asked: Vec<Handle<TextureLevel>> = levels.iter().map(|&level| server.load(level).unwrap()).collect();
    let mut order = Vec::new();
    for level in &asked {
        server
            .finish(level, |upload| {
                order.push(upload.kind());
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(order, [L, L]);

    // A change to level 0 alone moves level 0's blocks and no other asset's.
    let before = blocks_in(&bytes);
    write_large_albedo(&scratch, true);
    scratch.pack(Cook::Desktop, true);
    let after = blocks_in(&scratch.shared(Cook::Desktop));
    let changed: Vec<AssetId> = before.keys().copied().filter(|id| before[id] != after[id]).collect();
    assert_eq!(changed, [levels[0]]);
}

/// A prop's mesh, for a zone's instances, in `wood`.
fn write_prop(scratch: &Scratch, name: &str, prop: AssetId, material: AssetId) {
    let path = scratch.source().join(format!("{name}.assembly.ron"));
    let text = r##"(type: "sapphire::pipeline::Assembly", version: 1, data: (
        kits: {}, slots: [(name: "wood")], surfaces: [], place: [(piece: "#box", slot: Some("wood"))],
    ))"##;
    fs::write(&path, text).unwrap();
    let mut settings = MeshSettings::default();
    settings.materials.insert("wood".into(), material);
    fs::write(
        sidecar_path(&path),
        sapphire_serialize::to_ron(&AssetMeta::new(prop, ImportSettings::Assembly(settings))).unwrap(),
    )
    .unwrap();
}

/// Writes a zone named `name` of `instances`, its colliders of its own.
fn write_zone(scratch: &Scratch, name: &str, zone: AssetId, instances: &[AssetId], colliders: AssetId) {
    let path = scratch.source().join(format!("{name}.colliders.ron"));
    let text = r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [
        (name: "ground", shape: Box(half_extents: (9.0, 0.5, 9.0)), position: (0.0, -0.5, 0.0)),
    ]))"#;
    fs::write(&path, text).unwrap();
    fs::write(
        sidecar_path(&path),
        sapphire_serialize::to_ron(&AssetMeta::new(colliders, ImportSettings::Colliders(Default::default())))
            .unwrap(),
    )
    .unwrap();
    let instances: Vec<String> =
        instances.iter().map(|mesh| format!(r#"(mesh: "{mesh}", at: (1.0, 0.0, 1.0))"#)).collect();
    let text = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (
            grid: (cell_size: 32.0), instances: [{}], colliders: Some("{colliders}"),
            spawners: [(name: "start", position: (0.0, 0.0, 0.0), spawns: "player")],
        ))"#,
        instances.join(", ")
    );
    let path = scratch.source().join(format!("{name}.zone.ron"));
    fs::write(&path, text).unwrap();
    fs::write(
        sidecar_path(&path),
        sapphire_serialize::to_ron(&AssetMeta::new(zone, ImportSettings::Zone(Default::default()))).unwrap(),
    )
    .unwrap();
}

fn ids_in(pack: &[u8]) -> HashSet<AssetId> {
    PackReader::new(pack).unwrap().toc().entries().iter().map(|entry| entry.id).collect()
}

const WOOD: &str = "d0000000-0000-4000-8000-000000000001";
const OWN_PROP: &str = "d0000000-0000-4000-8000-000000000002";
const COMMON_PROP: &str = "d0000000-0000-4000-8000-000000000003";
const TOWN: &str = "d0000000-0000-4000-8000-000000000005";
const VILLAGE: &str = "d0000000-0000-4000-8000-000000000006";
const TOWN_COLLIDERS: &str = "d0000000-0000-4000-8000-000000000007";
const VILLAGE_COLLIDERS: &str = "d0000000-0000-4000-8000-000000000008";

/// Two zones: `town` has a prop of its own and shares one with `village`, and a material only those
/// props name, which shared assets must not lose.
fn two_zones(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    let path = scratch.source().join("wood.material.ron");
    fs::write(&path, sapphire_serialize::to_ron(&AnimeCharacterMaterial::default()).unwrap()).unwrap();
    write_sidecar(&path, WOOD, ImportSettings::Material(MaterialSettings::default()));
    write_prop(&scratch, "own_prop", id(OWN_PROP), id(WOOD));
    write_prop(&scratch, "common_prop", id(COMMON_PROP), id(WOOD));
    write_zone(&scratch, "town", id(TOWN), &[id(OWN_PROP), id(COMMON_PROP)], id(TOWN_COLLIDERS));
    write_zone(&scratch, "village", id(VILLAGE), &[id(COMMON_PROP)], id(VILLAGE_COLLIDERS));
    scratch
}

fn pack_named(scratch: &Scratch, name: &str) -> Vec<u8> {
    fs::read(scratch.packs(Cook::Desktop).join(format::file_name(name))).unwrap()
}

#[test]
fn what_one_zone_alone_reaches_goes_in_its_pack_and_the_rest_stays_shared() {
    let scratch = two_zones("pack-zones");
    let (_, report) = scratch.pack(Cook::Desktop, true);
    let names: Vec<&str> = report.packs.iter().map(|pack| pack.name.as_str()).collect();
    assert_eq!(names, ["shared", "zone_town", "zone_village"]);

    let town = ids_in(&pack_named(&scratch, "zone_town"));
    assert!(town.contains(&id(TOWN)), "the zone goes in its own pack");
    assert!(town.contains(&id(TOWN_COLLIDERS)), "what it loads");
    assert!(town.contains(&id(OWN_PROP)), "what only it names");
    assert_eq!(town.len(), 3, "and nothing else: {town:?}");
    let village = ids_in(&pack_named(&scratch, "zone_village"));
    assert_eq!(village, HashSet::from([id(VILLAGE), id(VILLAGE_COLLIDERS)]));

    let shared = ids_in(&pack_named(&scratch, SHARED));
    assert!(shared.contains(&id(COMMON_PROP)), "two zones name it");
    assert!(shared.contains(&id(WOOD)), "a shared prop reaches it, though the town's own does too");
    assert!(shared.contains(&id(MANNEQUIN)), "no zone names it");
    assert!(shared.contains(&id(HAIR)), "the mannequin reaches it");
    assert!(shared.contains(&id(ALBEDO)), "so does the hair");
}

/// A locale's table stays in its own pack with zones in the tree, and nothing it holds moves theirs.
#[test]
fn zones_leave_string_tables_in_their_own_pack() {
    const EN_TABLE: &str = "d0000000-0000-4000-8000-000000000011";
    const EN_STRINGS: &str = "d0000000-0000-4000-8000-000000000012";
    let scratch = two_zones("pack-zones-strings");
    let (_, before) = scratch.pack(Cook::Desktop, true);
    let town = pack_named(&scratch, "zone_town");
    assert!(before.packs.iter().all(|pack| pack.name != LOC), "no tables, no pack");

    let document = scratch.source().join("en.locale.ron");
    fs::write(&document, r#"(type: "sapphire::strings::LocaleDocument", version: 1, data: ())"#).unwrap();
    write_sidecar(&document, EN_TABLE, ImportSettings::Locale(Default::default()));
    let strings = scratch.source().join("en.ftl");
    fs::write(&strings, "town-name = The town\n").unwrap();
    let settings = crate::loc::FluentSettings { locale: "en".to_owned() };
    write_sidecar(&strings, EN_STRINGS, ImportSettings::Fluent(settings));

    let (_, report) = scratch.pack(Cook::Desktop, true);
    let names: Vec<&str> = report.packs.iter().map(|pack| pack.name.as_str()).collect();
    assert_eq!(names, [LOC, "shared", "zone_town", "zone_village"]);
    assert_eq!(ids_in(&pack_named(&scratch, LOC)), HashSet::from([id(EN_TABLE)]));
    assert!(!ids_in(&pack_named(&scratch, SHARED)).contains(&id(EN_TABLE)));
    assert_eq!(pack_named(&scratch, "zone_town"), town, "byte for byte");
}

#[test]
fn font_notices_underline_the_display_columns_of_each_family() {
    let dir = TempDir::new("pack-font-width");
    let names = ["Cafe", "Café", "Cafe\u{301}", "字体"];
    let licenses = names.into_iter().map(|name| (name.to_owned(), "license".to_owned())).collect();
    let path = write_notices(dir.path(), &licenses, &mut Vec::new()).unwrap().unwrap();
    let text = fs::read_to_string(path).unwrap();
    for name in names {
        assert!(text.contains(&format!("\n{name}\n====\n")), "{text}");
    }
}

/// A font goes in the packs its sidecar names with zones in the tree, a zone's as well, and moves nothing
/// but the pack that holds it.
#[test]
fn zones_leave_fonts_in_the_packs_their_sidecars_name() {
    const FONT: &str = "d0000000-0000-4000-8000-000000000021";
    const CHAINS: &str = "d0000000-0000-4000-8000-000000000022";
    let scratch = two_zones("pack-zones-fonts");
    let (_, before) = scratch.pack(Cook::Desktop, true);
    assert_eq!(before.notices, None, "no fonts, no notices");
    let (shared, village) = (pack_named(&scratch, SHARED), pack_named(&scratch, "zone_village"));
    let town = ids_in(&pack_named(&scratch, "zone_town"));

    let oxanium = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/third_party/oxanium");
    let font = scratch.source().join("Oxanium.ttf");
    fs::copy(oxanium.join("Oxanium[wght].ttf"), &font).unwrap();
    fs::copy(oxanium.join("OFL.txt"), scratch.source().join("OFL.txt")).unwrap();
    fs::write(
        scratch.source().join("latin.charset.ron"),
        r#"(type: "sapphire::pipeline::CharacterSet", version: 1, data: (ranges: [(0x20, 0x7e)]))"#,
    )
    .unwrap();
    let subset = |pack: &str| crate::font::FontSubset {
        display: None,
        pack: pack.to_owned(),
        characters: "latin.charset.ron".to_owned(),
    };
    let settings = crate::font::FontSettings {
        license: "OFL.txt".to_owned(),
        baseline_shift: 0.0,
        subsets: vec![subset(FONTS), subset("zone_town")],
    };
    write_sidecar(&font, FONT, ImportSettings::Font(settings));
    let chains = scratch.source().join("ui.fontchains.ron");
    let document = format!(
        r#"(type: "sapphire::assets::FontChains", version: 2, data: (chains: [
            (name: "body", fonts: ["{FONT}"]),
        ]))"#
    );
    fs::write(&chains, document).unwrap();
    write_sidecar(&chains, CHAINS, ImportSettings::FontChains(Default::default()));

    let (_, report) = scratch.pack(Cook::Desktop, true);
    let names: Vec<&str> = report.packs.iter().map(|pack| pack.name.as_str()).collect();
    assert_eq!(names, [FONTS, "shared", "zone_town", "zone_village"]);
    assert_eq!(ids_in(&pack_named(&scratch, FONTS)), HashSet::from([id(FONT), id(CHAINS)]));
    let cut: Vec<_> = ids_in(&pack_named(&scratch, "zone_town")).difference(&town).copied().collect();
    assert_eq!(cut.len(), 1, "one cut joins the zone's pack: {cut:?}");
    assert!(!town.contains(&id(FONT)));
    assert_eq!(pack_named(&scratch, SHARED), shared, "byte for byte");
    assert_eq!(pack_named(&scratch, "zone_village"), village, "byte for byte");
    let notices = report.notices.expect("fonts have notices");
    assert!(fs::read_to_string(notices).unwrap().contains("Oxanium"));
}

/// The trap W1 left: a constant in the stage, and the one zone that also reaches the asset takes it away
/// from every app that doesn't mount that zone.
#[test]
fn what_code_names_cant_leave_for_one_zones_pack() {
    let scratch = two_zones("pack-code-names");
    let (report, _) = scratch.pack(Cook::Desktop, true);
    let name = |text| CodeName { id: id(text), path: "crates/stage/src/lookdev.rs".into(), line: 7 };

    // Shared, by one route or another, and the zone itself: an app opens it by name, with its pack.
    let fine = [name(COMMON_PROP), name(WOOD), name(MANNEQUIN), name(ALBEDO), name(TOWN), name(VILLAGE)];
    check_code_names(&report, None, &fine).unwrap();
    check_code_names(&report, None, &[]).unwrap();

    let error = check_code_names(&report, None, &[name(OWN_PROP)]).unwrap_err().to_string();
    assert!(error.contains("zone_town"), "{error}");
    assert!(error.contains("own_prop"), "{error}");
    assert!(error.contains("lookdev.rs:7"), "{error}");
    // What a zone loads with it counts as well.
    assert!(check_code_names(&report, None, &[name(TOWN_COLLIDERS)]).is_err());
}

/// What the app's packs are must not move when a zone comes along that reaches nothing of theirs but
/// shared things: W1's promise to every pack before it.
#[test]
fn a_zone_of_its_own_assets_leaves_the_shared_pack_as_it_was() {
    let scratch = Scratch::new("pack-zone-leaves-shared");
    scratch.pack(Cook::Desktop, true);
    let before = scratch.shared(Cook::Desktop);
    write_prop(&scratch, "own_prop", id(OWN_PROP), id(HAIR));
    write_zone(&scratch, "town", id(TOWN), &[id(OWN_PROP)], id(TOWN_COLLIDERS));
    let (_, report) = scratch.pack(Cook::Desktop, true);
    assert_eq!(scratch.shared(Cook::Desktop), before, "byte for byte");
    let shared = report.packs.iter().find(|pack| pack.name == SHARED).unwrap();
    assert_eq!(shared.status, PackStatus::UpToDate, "and untouched");
}

/// A zone loads with what the simulation reads, and its pack can be there or not for the rest.
#[test]
fn loading_a_zone_loads_what_the_simulation_reads_and_not_its_meshes() {
    let scratch = two_zones("pack-zone-load");
    scratch.pack(Cook::Desktop, true);
    let source = Arc::new(MemoryPackSource::new());
    source.insert(SHARED, pack_named(&scratch, SHARED));
    source.insert("zone_town", pack_named(&scratch, "zone_town"));
    let mut server = AssetServer::new(source, AssetBudgets::DESKTOP);
    server.mount_now(SHARED).unwrap();
    server.mount_now("zone_town").unwrap();
    let zone: Handle<sapphire_zone::Zone> = server.load(id(TOWN)).unwrap();
    let mut uploaded = Vec::new();
    server
        .finish(&zone, |upload| {
            uploaded.push(upload.kind());
            Ok(())
        })
        .unwrap();
    assert!(uploaded.is_empty(), "no GPU data came with it: {uploaded:?}");
    let colliders: Handle<sapphire_colliders::ColliderSet> = server.load(id(TOWN_COLLIDERS)).unwrap();
    assert!(server.get(&colliders).is_some(), "ready with the zone");
    let read = server.get(&zone).expect("ready");
    assert_eq!(read.references(), [id(TOWN_COLLIDERS)]);
    assert_eq!(read.presentation_references().len(), 2);
}

#[test]
fn a_mesh_a_zone_names_that_no_pack_holds_is_an_error() {
    let scratch = two_zones("pack-zone-missing");
    let report = scratch.cook(Cook::Desktop);
    let without: Vec<CookedAsset> =
        report.assets.iter().filter(|asset| asset.id != id(OWN_PROP)).cloned().collect();
    let cut = CookReport { assets: without, ..report };
    let error = pack_cooked(&cut, &scratch.packs(Cook::Desktop), Some(&scratch.cache())).unwrap_err();
    assert!(
        matches!(&error, PackError::MissingDependency { id: missing, .. } if *missing == id(OWN_PROP)),
        "{error}"
    );
}

#[test]
fn two_zones_of_one_name_are_refused_rather_than_merged() {
    let scratch = two_zones("pack-zone-names");
    fs::create_dir_all(scratch.source().join("elsewhere")).unwrap();
    let path = scratch.source().join("elsewhere/TOWN.zone.ron");
    let text = fs::read(scratch.source().join("village.zone.ron")).unwrap();
    fs::write(&path, text).unwrap();
    write_sidecar(&path, "d0000000-0000-4000-8000-000000000009", ImportSettings::Zone(Default::default()));
    let report = scratch.cook(Cook::Desktop);
    let error = pack_cooked(&report, &scratch.packs(Cook::Desktop), Some(&scratch.cache())).unwrap_err();
    assert!(matches!(error, PackError::ZoneNameClash { .. }), "{error}");
}

/// What an asset reaches is read once per its bytes, so a warm pack of a tree with zones takes it from
/// the cache.
#[test]
fn a_warm_pack_reads_what_zones_reach_from_the_cache() {
    let scratch = two_zones("pack-zone-warm");
    let (report, _) = scratch.pack(Cook::Desktop, true);
    let again = pack_cooked(&report, &scratch.packs(Cook::Desktop), Some(&scratch.cache())).unwrap();
    assert!(again.packs.iter().all(|pack| pack.status == PackStatus::UpToDate));
    let key = CacheKey::reach(&by_output(&report, "town.szone").output_hash, REACH);
    let bytes = Cache::new(scratch.cache()).get(&key).unwrap().expect("recorded");
    let reach: Vec<AssetId> = postcard::from_bytes(&bytes).unwrap();
    assert!(reach.contains(&id(OWN_PROP)));
}

/// A warm pack reads what its assets reach and what its meshes draw through from one entry each (M6 C11c), not
/// one an asset: with every asset's own entry gone it packs nothing again and makes none of them, and a table
/// that won't read is made again from the assets, to the same packs. A material saved moves its mesh's keys
/// through a table of its own (as `a_new_material_moves_its_meshs_keys_though_the_meshs_bytes_stay` shows alone).
#[test]
fn a_warm_pack_reads_one_entry_for_what_its_assets_reach_and_draw_through() {
    let scratch = two_zones("pack-tables");
    let (report, _) = scratch.pack(Cook::Desktop, true);
    let packs = || {
        fs::read_dir(scratch.packs(Cook::Desktop))
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (path.clone(), fs::read(path).unwrap())
            })
            .collect::<BTreeMap<_, _>>()
    };
    let before = packs();
    let cache = Cache::new(scratch.cache());
    let mannequin = by_output(&report, "mannequin.smesh");
    let hair = by_output(&report, "hair.smat").output_hash;
    let keys = CacheKey::pipeline_keys(&mannequin.output_hash, &[*hair.as_bytes()], PIPELINE_KEYS);
    let reach = report.assets.iter().map(|asset| CacheKey::reach(&asset.output_hash, REACH));
    let own: BTreeSet<PathBuf> =
        reach.chain([keys]).map(|key| cache.entry_path(&key)).filter(|path| path.exists()).collect();
    assert!(own.len() > 4, "each reaching asset's and the mesh's own: {own:?}");
    for path in &own {
        fs::remove_file(path).unwrap();
    }
    let again = pack_cooked(&report, &scratch.packs(Cook::Desktop), Some(&scratch.cache())).unwrap();
    assert!(again.packs.iter().all(|pack| pack.status == PackStatus::UpToDate));
    assert!(own.iter().all(|path| !path.exists()), "read from the tables alone");

    // Every entry damaged: the tables are made again from each asset, whose own entries come back.
    for dir in fs::read_dir(scratch.cache()).unwrap() {
        let dir = dir.unwrap().path();
        if dir.is_dir() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let bytes = fs::read(&path).unwrap();
                fs::write(&path, &bytes[..bytes.len().min(48)]).unwrap();
            }
        }
    }
    pack_cooked(&report, &scratch.packs(Cook::Desktop), Some(&scratch.cache())).unwrap();
    assert_eq!(packs(), before, "the same packs");
    assert!(own.iter().all(|path| path.exists()), "made from each asset's own");
}

/// What the mannequin's pack says each of its slots draws through.
fn mannequin_keys(scratch: &Scratch, cook: Cook) -> Vec<PipelineKey> {
    let bytes = scratch.shared(cook);
    let reader = PackReader::new(&bytes).unwrap();
    let toc = reader.toc();
    toc.pipeline_keys_of(toc.find(id(MANNEQUIN)).unwrap()).to_vec()
}

#[test]
fn a_meshs_slots_are_listed_by_what_each_draws_through() {
    let scratch = Scratch::new("pack_pipeline_keys");
    scratch.pack(Cook::Desktop, true);
    let bytes = scratch.shared(Cook::Desktop);
    let reader = PackReader::new(&bytes).unwrap();
    let mesh = reader.read(id(MANNEQUIN)).unwrap();
    let mesh = Mesh::read(&mesh).unwrap();
    let keys = mannequin_keys(&scratch, Cook::Desktop);
    assert_eq!(keys.len(), mesh.materials.len(), "one per slot");
    let hair = mesh.materials.iter().position(|slot| slot.name.as_str() == "Hair").expect("a hair slot");
    let material = reader.read(id(HAIR)).unwrap();
    let material = Material::read(&material).unwrap();
    assert_eq!(
        keys[hair],
        PipelineKey {
            family: material.family,
            flags: material.flags(),
            format: mesh.draw_format(),
            reflection: material.reads_reflection(),
        },
        "a bound slot, from its material asset",
    );
    for (slot, key) in mesh.materials.iter().zip(&keys) {
        if let sapphire_assets::mesh::ArchivedSlotMaterial::Embedded(material) = &slot.material {
            assert_eq!(
                (key.family, key.flags, key.reflection),
                (material.family, material.flags(), material.reads_reflection()),
                "an embedded one"
            );
        }
    }
}

#[test]
fn a_new_material_moves_its_meshs_keys_though_the_meshs_bytes_stay() {
    let scratch = Scratch::new("pack_pipeline_keys_material");
    let (before, _) = scratch.pack(Cook::Desktop, true);
    let keys = mannequin_keys(&scratch, Cook::Desktop);
    let mesh_hash = |report: &CookReport| {
        report.assets.iter().find(|asset| asset.id == id(MANNEQUIN)).unwrap().output_hash
    };

    let material = AnimeCharacterMaterial {
        base_color_map: Some(id(ALBEDO)),
        alpha: AlphaMode::Mask { cutoff: 0.5 },
        ..AnimeCharacterMaterial::default()
    };
    fs::write(scratch.source().join("hair.material.ron"), sapphire_serialize::to_ron(&material).unwrap())
        .unwrap();
    let (after, packed) = scratch.pack(Cook::Desktop, true);
    assert_eq!(mesh_hash(&before), mesh_hash(&after), "the mesh binds the material by its ID");
    assert_eq!(packed.packs[0].status, PackStatus::Packed);
    let moved = mannequin_keys(&scratch, Cook::Desktop);
    assert_ne!(moved, keys);
    assert!(moved.iter().any(|key| key.flags.contains(MaterialFlags::ALPHA_TEST)), "{moved:?}");

    // And a cache that has seen both answers for each, as an uncached pack does.
    scratch.pack(Cook::Desktop, false);
    assert_eq!(mannequin_keys(&scratch, Cook::Desktop), moved);
}

#[test]
fn a_meshs_keys_cross_packs_when_its_material_is_shared() {
    // The town's own prop binds a material a shared prop keeps in the shared pack: the zone's table still
    // says what it draws through, and moves when that material does, with nothing in the zone's pack moving.
    let scratch = two_zones("pack_pipeline_keys_across");
    scratch.pack(Cook::Desktop, true);
    let keys = |scratch: &Scratch| {
        let bytes = pack_named(scratch, "zone_town");
        let reader = PackReader::new(&bytes).unwrap();
        let toc = reader.toc();
        toc.pipeline_keys_of(toc.find(id(OWN_PROP)).unwrap()).to_vec()
    };
    let before = keys(&scratch);
    assert!(!before.is_empty());
    assert!(before.iter().all(|key| !key.flags.contains(MaterialFlags::ALPHA_TEST)), "{before:?}");

    let wood = AnimeCharacterMaterial {
        alpha: AlphaMode::Mask { cutoff: 0.5 },
        ..AnimeCharacterMaterial::default()
    };
    fs::write(scratch.source().join("wood.material.ron"), sapphire_serialize::to_ron(&wood).unwrap())
        .unwrap();
    let (_, packed) = scratch.pack(Cook::Desktop, true);
    let town = packed.packs.iter().find(|pack| pack.name == "zone_town").unwrap();
    assert_eq!(town.status, PackStatus::Packed, "it isn't up to date: the material it binds moved");
    assert!(keys(&scratch).iter().any(|key| key.flags.contains(MaterialFlags::ALPHA_TEST)));
}

fn by_output<'a>(report: &'a CookReport, name: &str) -> &'a CookedAsset {
    report.assets.iter().find(|asset| asset.output.ends_with(name)).unwrap()
}

#[test]
fn the_packers_name_tracks_its_encoders() {
    let packages: Vec<(&str, &str)> = include_str!("../../../../Cargo.lock")
        .split("[[package]]")
        .filter_map(|package| {
            let field = |key: &str| {
                let start = package.find(&format!("\n{key} = \""))? + key.len() + 5;
                package[start..].split('"').next()
            };
            Some((field("name")?, field("version")?))
        })
        .collect();
    let version = |name: &str| -> Vec<&str> {
        packages.iter().filter(|(package, _)| *package == name).map(|&(_, version)| version).collect()
    };
    let ([zstd_sys], [lz4_flex]) = (&version("zstd-sys")[..], &version("lz4_flex")[..]) else {
        panic!("one zstd-sys and one lz4_flex in Cargo.lock");
    };
    let zstd = zstd_sys.split("+zstd.").nth(1).expect("zstd-sys versions carry the library's");
    assert_eq!(
        PACKER.name,
        format!("spack (zstd {zstd}, lz4_flex {lz4_flex})"),
        "a new encoder may compress differently: rename the packer with it"
    );
}

/// CI's cooks-agree check (`.github/scripts/cooks_agree.py`) lets a texture, a texture level, an effect sheet
/// and a terrain's layer table differ between architectures by their kind's number, and names every kind in
/// its report: its numbers must be the enum's, or a renumbering would let another kind differ unseen.
#[test]
fn the_cooks_agree_check_numbers_kinds_as_the_enum_does() {
    let script = include_str!("../../../../.github/scripts/cooks_agree.py");
    let line = script
        .lines()
        .find(|line| line.starts_with("TEXTURE, TEXTURE_LEVEL, EFFECT_SHEET, TERRAIN_LAYERS = "))
        .expect("the encoded kinds' line");
    let numbers: Vec<u8> =
        line.split(" = ").nth(1).unwrap().split(", ").map(|n| n.parse().unwrap()).collect();
    let encoded =
        [AssetKind::Texture, AssetKind::TextureLevel, AssetKind::EffectSheet, AssetKind::TerrainLayers];
    assert_eq!(numbers, encoded.map(|kind| kind as u8));

    let start = script.find("KINDS = {").expect("the kinds' table") + "KINDS = {".len();
    let table = &script[start..start + script[start..].find('}').unwrap()];
    let mut named: Vec<u8> = table
        .split(',')
        .filter_map(|entry| entry.split_once(':'))
        .map(|(number, _)| number.trim().parse().unwrap())
        .collect();
    named.sort_unstable();
    let mut all: Vec<u8> = AssetKind::ALL.iter().map(|&kind| kind as u8).collect();
    all.sort_unstable();
    assert_eq!(named, all, "KINDS names each kind once");
}
