use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use super::*;
use crate::test_util::TempDir;

/// The repository's `bench/`.
fn bench_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench")
}

/// Share a complete desktop tree only among concurrent readers. The last reader drops its
/// scratch directory. Tests that regenerate, compare runs or modify a tree own theirs.
fn read_only_tree(preset: Preset) -> Arc<TempDir> {
    static TREES: [Mutex<Weak<TempDir>>; Preset::ALL.len()] =
        [const { Mutex::new(Weak::new()) }; Preset::ALL.len()];
    let mut held = TREES[preset as usize].lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(dir) = held.upgrade() {
        return dir;
    }
    let dir = Arc::new(TempDir::new(&format!("bench_{preset}")));
    generate(&bench_dir(), preset, Cook::Desktop, dir.path()).unwrap();
    *held = Arc::downgrade(&dir);
    dir
}

/// Every file under `dir` in portable name order. Keep its native path for reading on demand.
fn tree(dir: &Path) -> BTreeMap<String, PathBuf> {
    fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<String, PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                let relative = path.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
                assert!(files.insert(relative, path).is_none(), "duplicate generated path");
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(dir, dir, &mut files);
    files
}

/// Require identical names, then compare every byte, holding only one file pair at a time.
fn differences(first: &Path, second: &Path) -> Vec<String> {
    let (a, b) = (tree(first), tree(second));
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>(), "{first:?} and {second:?}");
    let mut differ = Vec::new();
    for (name, path) in a {
        if fs::read(path).unwrap() != fs::read(&b[&name]).unwrap() {
            differ.push(name);
        }
    }
    differ
}

#[test]
fn generating_twice_writes_the_same_bytes() {
    for preset in Preset::ALL {
        let dir = TempDir::new("bench_twice");
        let (first, second) =
            (dir.path().join(format!("{preset}_a")), dir.path().join(format!("{preset}_b")));
        generate(&bench_dir(), preset, Cook::Desktop, &first).unwrap();
        generate(&bench_dir(), preset, Cook::Desktop, &second).unwrap();
        let differ = differences(&first, &second);
        assert!(differ.is_empty(), "{preset}: {differ:?} differ");
        // Again over the first: nothing changes.
        let again = generate(&bench_dir(), preset, Cook::Desktop, &first).unwrap();
        assert!(again.created.is_empty() && again.replaced.is_empty(), "{preset}: {again:?}");
    }
}

/// The `ci` preset's generated tree, pinned folder by folder: blake3 over each file's path, length
/// and bytes, in path order. Everything the generator does is integer hashes, the four operations,
/// `sqrt`, `floor` and `sapphire_math::det` (the figures' rings, rotations and colours, the trees'
/// growth, tubes, cards and painted atlases, and the ground cover's fronds, blades, stalks and cut stones,
/// included), so these are the same on every OS and architecture: CI's x86-64 runs fail here if one disagrees, and
/// say which folder. A change to `bench/` or a generator moves them on purpose: update them then.
#[test]
fn the_ci_preset_generates_the_same_bytes_on_every_machine() {
    const PINNED: &[(&str, &str)] = &[
        (".", "cf2cdaca935a3bdde3fe9ab9de1e40c800aa7ada5c7371e8f23155de27b1dd72"),
        ("cast/ambient_a_00", "207b0ca04b97fca22dea03682a4d8ad7fe6898e499017eb4c8e91612963f2e66"),
        ("cast/ambient_b_00", "9cca31c37eafa563be9baa4010952a2d1be97ce45ad89a2e8f1a8c9c5e744d2e"),
        ("cast/enemy_00", "ebbd68bc1694cba4cd88ed102a59daf2735ecb5926cec53629b857ac68c60b16"),
        // The hero's VRM carries the skirt's doubleSided flag.
        ("cast/hero_00", "b5befe9338d77f7381f8ddc3acf5a57f3af92b8ff01d14eef00aef15d1e64efa"),
        ("course", "05a6e0fdede64f4eba7c6365ef1182daa98d234bec4296d573c97c9fa27c35a7"),
        ("cover/bush", "be5476eac91f4580fe8d766685160b5f5411a3b87a02182e6a23f5c23e91d629"),
        ("cover/daisy", "42ba6a2e0e922ca7f5a12b3ecacfd57e8b2dec424b1a764f1a8cab76d2ed8724"),
        ("cover/fern", "7ad725465fbc6f6b35f07af8f0ecdd23dc0c8da18ec62166eab00cc09dc08af4"),
        ("cover/meadow_grass", "18a7139698ff6683c3409e992c3705fb6d02d8e088945b7a3ecb9bb081f70772"),
        ("cover/outcrop", "9c4246266ad6e1547223e6c821ab8bbef885dc1b4c730c2100da88dd0d7634ad"),
        ("cover/rock", "472dbb7fa13d94e871af415495425a55f5e5aa36ade25bb714c1edd6191b3b28"),
        ("cover/starflower", "be4ecd392c57afba158531d0c8054b9e885bd243a5a529a8ecd0a359adea4550"),
        ("cover/tall_grass", "1f0b91a2b3516d1dd2b5285e388bcc8a1be7f37dadd2a81c7b45dcba9b6acd17"),
        ("cover/vine", "7ff32853695f208c5862396dd744c261bf9bb33d97e6309b1514fbea0c9efa2a"),
        ("district", "e194250ade4594fd96092babb7a687968339b67bf54deb1b1e60042f14642059"),
        ("district/buildings", "0575b459c177bfd94b694449ec8bc21709637d67415af940d34389e2e01b42b6"),
        ("district/materials", "57aaa0fc00432b725fe541e79abfa9e0b89db350aad58b9d6045af8e407685b0"),
        ("district/prefabs", "fd7f488cd15839048f1ecd7c2dc0f05d588fed511ddaedc1270d2e4b4923476c"),
        ("district/textures", "3e8613b7430eec9bb2d03163a999abe8ff34be45744a6c7908f0b94d853005c0"),
        ("nature", "551a0d18e300bdb30b7cefd1af2bd122b8ac1ba1f90b46f1263e7cea42867608"),
        ("nature/ambience", "0040b1268c3c56f5114752e01c6d40fd1d99a28ee259846e9989649ba5043924"),
        ("nature/floaters", "664ed32cac1972050d3a98be0d4d1a18ac8adfd061f510e698c958dfe4702230"),
        ("nature/ground", "e250a8d22f0c8ea506aacfb4ddc30f8e2038e1efd42c80bbaa8d5a3830abf144"),
        ("nature/materials", "32b4069a4e2f2878b5da3fb63fe8263047637347f3811d763920e4400691d08e"),
        ("nature/prefabs", "ea5ad796868dbe252e6850f474d62073718fc4551472f1dcb2a19c6be8c9880e"),
        ("nature/ring", "22f1f5779e72db772f836306ee909aa1a5a3606bbaac56cfbf64baa79ecbe2cf"),
        ("nature/terrain", "54fa8a10c9f58f2baf014bec66f11c0b12861e06bfb10fe0f8407b880d50c31c"),
        ("nature/textures", "88081cbbb1d8557fa3e8c27f75b8e1a0fb192c2df1737a2e3a9433624915900f"),
        ("nature/water", "6b31b5ee3d750680db9a905024e18d1e01abd7037e50381b759e9bdc56694acb"),
        ("trees/blossom", "bbb2385f6b8e1409d0fe479b01a473e2a5b739147f652f0484e8f0d83da9bacc"),
        ("trees/broadleaf", "f9c3eb01e6c8092c895dd4229b60782822726303f967db213f74a88f44e6e4b9"),
        ("trees/conifer", "c8759cc52dc43015ea04e65ad94ea8fed885c0bc52dfa088d097a3ff301cd4b7"),
        ("trees/willow", "ed9ae508e9b0405e741bb2a155299099d3e41f659e9e96071403166716f1478d"),
    ];
    let dir = read_only_tree(Preset::Ci);
    let mut folders: BTreeMap<String, blake3::Hasher> = BTreeMap::new();
    for (path, file) in tree(dir.path()) {
        let bytes = fs::read(file).unwrap();
        let folder = path.rsplit_once('/').map_or(".", |(folder, _)| folder).to_owned();
        let hasher = folders.entry(folder).or_default();
        hasher.update(path.as_bytes());
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    let found: Vec<(String, String)> = folders
        .into_iter()
        .map(|(folder, hasher)| (folder, hasher.finalize().to_hex().to_string()))
        .collect();
    let pinned: Vec<(String, String)> =
        PINNED.iter().map(|&(folder, hash)| (folder.to_owned(), hash.to_owned())).collect();
    assert!(found == pinned, "the ci preset's folders hash otherwise; found:\n{found:#?}");
}

/// The nature zone's part (M6 W1), pinned whole at `ci` and `budget`: blake3 over each of its files' paths, lengths and
/// bytes, in path order, as the `ci` tree's folders are above. Its terrain, water, scatter and cover are integer
/// hashes, the four operations, `floor`, `ceil` and `sqrt`, so these hold on every machine. A package that fills one of
/// its areas moves them on purpose (m6-plan, W1): pin them again then, and the orchestrator re-baselines the units the
/// change moves. Its document is a version 3 zone, which moved its hashes and nothing in it (M7 D3b). Both presets now
/// use linear leaf and petal tints and omit 40 collapsed triangles per island.
/// Earlier changes include W16d's `ridge` rail, after Z3's closed hollow under the falls' reach (the cliff's step
/// at the lip, and its two outcrops moved down the river with it), after W25's `overlook_turn` rail (the zone
/// document's splines alone), after W22b's scale cues (the ruins, the fences and the worn path), the rocks' keep-offs
/// and the far rocks flagged as far dressing, after H8a's water presets and info textures, after V10c's lamp posts and
/// light, after W22's land and horizon (the land's shaping, the rocks and outcrops, the far ring and the markers gone),
/// after N16's mist, then G11's meadow (its cover, the clearing's short grass, its grass rules and groves, and W1's
/// tufts gone), after W21's ground look (its surfaces, rock, tint and layer order), N15's bloom scatter, W24's weather
/// states, G4b's foliage documents (`FoliageDocument` 5), W1b's `all` rail, W20's day and desaturation, Y9's `day` rail
/// and the bench days' morning key, H5's floaters, V9's ambient life and V10's lamps along the walk.
#[test]
fn the_nature_zone_generates_the_same_bytes_on_every_machine() {
    const PINNED: &[(Preset, &str)] = &[
        (
            Preset::Ci,
            "85833678040f50cb11de9cbbc401bc6c1a4156906a3c1cfac309ffaff75c32ac \
             7f742d84b3282061b3fc033cb42048280dde9fde97d4decfefce3c4db6f3d44f",
        ),
        (
            Preset::Budget,
            "957d11b7be004938874e07f1db64ee716e7130f0ff022b78dfd6841040a7e583 \
             272332dce7d1673408287762c7827b026c7d7617f0c0933c191b0a61e76207dc",
        ),
    ];
    let mut found = Vec::new();
    for &(preset, _) in PINNED {
        let mut hasher = blake3::Hasher::new();
        for source in nature::generate(&bench_dir().join(nature::PART), preset, Cook::Desktop).unwrap() {
            hasher.update(source.path.as_bytes());
            hasher.update(&(source.bytes.len() as u64).to_le_bytes());
            hasher.update(&source.bytes);
        }
        let dir = read_only_tree(preset);
        let mut written = blake3::Hasher::new();
        for (path, file) in tree(dir.path()).into_iter().filter(|(path, _)| path.starts_with("nature/")) {
            let bytes = fs::read(file).unwrap();
            written.update(path.as_bytes());
            written.update(&(bytes.len() as u64).to_le_bytes());
            written.update(&bytes);
        }
        found.push((preset, format!("{} {}", hasher.finalize().to_hex(), written.finalize().to_hex())));
    }
    let pinned: Vec<(Preset, String)> =
        PINNED.iter().map(|&(preset, hash)| (preset, hash.to_owned())).collect();
    assert!(found == pinned, "the nature zone hashes otherwise; found:\n{found:#?}");
}

#[test]
fn a_preset_scales_the_district_and_the_cast() {
    // The district's sets plus five grounds and a path in the nature zone, and the cast plus the common meshes
    // (four trees at three ages, seventeen cover variants, 32 × 20 terrain cells,
    // four floaters and the far ring's pieces).
    let common = 12 + 17 + 32 * 20 + 4 + nature::ring::pieces().len();
    let inventory = |preset: Preset, sets: usize, vrms: usize, models: usize| {
        let dir = read_only_tree(preset);
        let files = tree(dir.path());
        let count = |pattern: &str| files.keys().filter(|path| path.ends_with(pattern)).count();
        assert_eq!(count(".ptex.ron"), (sets + 6) * 3, "{preset}");
        assert_eq!((count(".vrm"), count(".glb")), (vrms, models + common), "{preset}");
        (dir, files)
    };
    inventory(Preset::Ci, 4, 1, 3);
    // Keep the directory alive while reading the sidecars by path.
    let (_dir, files) = inventory(Preset::Budget, 160, 3, 3 + 6);

    // Every source but the control maps, the face's threshold masks, the district's day and the nature zone's
    // day and weather states has a sidecar, every sidecar's ID is its own, and the zone reaches every material.
    let inputs = [
        format!("district/{}", district::DAY),
        format!("nature/{}", nature::DAY),
        format!("nature/{}", nature::WEATHER),
        format!("nature/{}", nature::VOLUME_LOOK),
    ];
    let mut ids = BTreeSet::new();
    for (path, file) in &files {
        if let Some(source) = path.strip_suffix(".meta") {
            assert!(files.contains_key(source), "{path} has no source");
            let meta: AssetMeta = sapphire_serialize::from_ron(&fs::read_to_string(file).unwrap()).unwrap();
            assert!(ids.insert(meta.id), "{path}'s ID is another's");
            assert_eq!(
                meta.id,
                asset_id(&path[..path.find('/').unwrap()], &source[source.find('/').unwrap() + 1..])
            );
        } else if path != MARKER
            && !path.ends_with("_control.png")
            && !path.contains("_threshold_")
            && !inputs.contains(path)
        {
            assert!(files.contains_key(&format!("{path}.meta")), "{path} has no sidecar");
        }
    }
    let zone = fs::read_to_string(&files["district/district.zone.ron"]).unwrap();
    for set in 0..160 {
        let id = asset_id("district", &format!("materials/set_{set:03}.material.ron"));
        assert!(zone.contains(&id.to_string()), "the zone doesn't reach set {set}");
    }
}

#[test]
fn what_an_earlier_run_wrote_goes() {
    let dir = TempDir::new("bench_stale");
    let out = dir.path().join("out");
    generate(&bench_dir(), Preset::Budget, Cook::Desktop, &out).unwrap();
    generate(&bench_dir(), Preset::Ci, Cook::Desktop, &out).unwrap();
    assert!(!out.join("district/textures/set_004.color.ptex.ron").exists());
    assert!(!out.join("cast/hero_01").exists(), "an emptied folder goes too");
    let fresh = dir.path().join("fresh");
    generate(&bench_dir(), Preset::Ci, Cook::Desktop, &fresh).unwrap();
    let differ = differences(&out, &fresh);
    assert!(differ.is_empty(), "regenerated files differ: {differ:?}");
}

#[test]
fn a_tree_it_didnt_write_is_left_alone() {
    let dir = TempDir::new("bench_foreign");
    fs::write(dir.path().join("keep.txt"), "mine").unwrap();
    assert!(matches!(
        generate(&bench_dir(), Preset::Ci, Cook::Desktop, dir.path()),
        Err(BenchError::NotGenerated(_))
    ));
    assert_eq!(fs::read_to_string(dir.path().join("keep.txt")).unwrap(), "mine");
}

#[test]
fn presets_parse_by_name() {
    assert_eq!("ci".parse::<Preset>().unwrap(), Preset::Ci);
    assert_eq!("budget".parse::<Preset>().unwrap(), Preset::Budget);
    assert_eq!("double".parse::<Preset>().unwrap(), Preset::Double);
    assert!(matches!("huge".parse::<Preset>(), Err(BenchError::Preset(_))));
}

/// Each cook's tree is its own (M5 B6): its marker says its cook, and a tree is never generated over as the
/// other cook's, either way round, so a desktop tree can't become the phones' nor the phones' the desktop's.
/// The desktop's marker reads as it always has.
#[test]
fn a_tree_is_never_generated_over_as_the_other_cooks() {
    let dir = TempDir::new("bench_cooks");
    for (cook, other) in [(Cook::Desktop, Cook::Mobile), (Cook::Mobile, Cook::Desktop)] {
        let out = dir.path().join(cook.name());
        generate(&bench_dir(), Preset::Ci, cook, &out).unwrap();
        let marker = fs::read_to_string(out.join(MARKER)).unwrap();
        assert_eq!(marker, marker_text(Preset::Ci, cook));
        assert_eq!(marker_cook(&marker), cook);
        let refused = generate(&bench_dir(), Preset::Ci, other, &out);
        assert!(matches!(refused, Err(BenchError::OtherCook { .. })), "{cook}'s tree generated as {other}'s");
        assert_eq!(fs::read_to_string(out.join(MARKER)).unwrap(), marker, "the refused tree is untouched");
    }
    assert_eq!(
        marker_text(Preset::Budget, Cook::Desktop),
        "Generated by `sapphire_pipeline gen-bench --preset budget`: never commit it.\n"
    );
}

/// The tree D6 is measured against (M5 Z2): `--cell-levels off` writes every file the same but the zone's
/// sidecar, which asks for one level, and its marker says so.
#[test]
fn a_tree_without_cell_levels_differs_only_in_the_zones_sidecar() {
    let dir = TempDir::new("bench_cell_levels");
    let (levels, whole) = (dir.path().join("levels"), dir.path().join("whole"));
    generate(&bench_dir(), Preset::Ci, Cook::Desktop, &levels).unwrap();
    generate_with(&bench_dir(), Preset::Ci, Cook::Desktop, CellLevels::Off, &whole).unwrap();
    let differ = differences(&levels, &whole);
    assert_eq!(differ, [MARKER, "district/district.zone.ron.meta"]);
    let sidecar = fs::read_to_string(whole.join("district/district.zone.ron.meta")).unwrap();
    let meta: AssetMeta = sapphire_serialize::from_ron(&sidecar).unwrap();
    let ImportSettings::Zone(settings) = meta.importer else { panic!("a zone's sidecar") };
    assert_eq!(settings.lods, crate::zone::ZoneSettings::default().lods);
    let marker = fs::read_to_string(whole.join(MARKER)).unwrap();
    assert!(marker.contains("--cell-levels off"), "{marker}");
    assert_eq!(marker_cook(&marker), Cook::Desktop);
    assert_eq!("off".parse::<CellLevels>().unwrap(), CellLevels::Off);
    assert!("none".parse::<CellLevels>().is_err());
}

/// The district's simulation half (M6 B4): what a replay in it reads, the zone's spawners, triggers,
/// checkpoints, colliders, encounters, navigation and exits and the two files they name, pinned at M5's
/// value for `ci` and `budget`, so its look (the probes, the reflections, the day) can change without moving
/// its digest. The hashes were taken from the generator and `bench/district/` at 1870dcf3e, the commit before
/// B4's, with this test as it is. It hashes the document's fields, not the cooked zone's
/// `simulation_digest`, which needs a cook: a change to one of those fields' types moves it with the
/// simulation unchanged, and then it is pinned again with the cooked digest compared by hand.
#[test]
fn the_districts_simulation_half_is_m5s() {
    const PINNED: &[(Preset, &str)] = &[
        (Preset::Ci, "2fa0870f09a0d7c61e42c01ad8d3314cbee28088c10afad970e53636efc3d4bf"),
        (Preset::Budget, "cd63c60e8446c5b988cb27a5c08eb11fb7c1e790ff1fc9aef61859a8f484a12b"),
    ];
    let mut found = Vec::new();
    for &(preset, _) in PINNED {
        let dir = read_only_tree(preset);
        let district_dir = dir.path().join("district");
        let text = fs::read_to_string(district_dir.join("district.zone.ron")).unwrap();
        let zone: sapphire_zone::document::ZoneDocument = sapphire_serialize::from_ron(&text).unwrap();
        let half = (
            &zone.spawners,
            &zone.triggers,
            &zone.checkpoints,
            zone.colliders,
            &zone.encounters,
            &zone.navigation,
            &zone.exits,
        );
        let mut hasher = blake3::Hasher::new();
        hasher.update(&sapphire_serialize::postcard::to_allocvec(&half).unwrap());
        for file in [district::ENCOUNTER, district::COLLIDERS] {
            hasher.update(&fs::read(district_dir.join(file)).unwrap());
        }
        found.push((preset, hasher.finalize().to_hex().to_string()));
    }
    let pinned: Vec<(Preset, String)> =
        PINNED.iter().map(|&(preset, hash)| (preset, hash.to_owned())).collect();
    assert!(found == pinned, "the district's simulation half hashes otherwise; found:\n{found:#?}");
}

/// The district's fight at night stands in the district under this day at 23:00 (`--time-of-day 23`, the hour
/// held), so `bench/probes.ron`'s `character-cleanups-district` (M6 P3) prices the ramp's night row alone only
/// while that key is full night: at a factor below 1 the ramp reads both rows in either arm.
#[test]
fn the_districts_night_key_is_full_night() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/district").join(district::DAY);
    let day = sapphire_tod::TodTimeline::from_ron(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(day.evaluate(23.0).day_night, 1.0);
}

#[test]
fn the_first_bad_part_is_reported_before_publishing() {
    let dir = TempDir::new("bench_bad_part");
    let district = dir.path().join("district");
    fs::create_dir(&district).unwrap();
    let document = district.join("district.ron");
    fs::write(&document, "(").unwrap();
    // All later parts that read documents also fail, with missing files.
    let out = dir.path().join("out");
    let result = generate(dir.path(), Preset::Ci, Cook::Desktop, &out);
    assert!(matches!(result, Err(BenchError::Document { path, .. }) if path == document));
    assert!(!out.exists());
}
