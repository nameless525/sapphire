use std::collections::BTreeMap;

use super::*;
use crate::test_util::TempDir;

/// The repository's `bench/`.
fn bench_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench")
}

/// Every file under `dir`, by its path from `dir`, with its bytes.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                files.insert(relative, fs::read(&path).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(dir, dir, &mut files);
    files
}

#[test]
fn generating_twice_writes_the_same_bytes() {
    let dir = TempDir::new("bench_twice");
    for preset in Preset::ALL {
        let (first, second) =
            (dir.path().join(format!("{preset}_a")), dir.path().join(format!("{preset}_b")));
        generate(&bench_dir(), preset, Cook::Desktop, &first).unwrap();
        generate(&bench_dir(), preset, Cook::Desktop, &second).unwrap();
        let (first, second) = (tree(&first), tree(&second));
        assert_eq!(first.keys().collect::<Vec<_>>(), second.keys().collect::<Vec<_>>(), "{preset}");
        for (path, bytes) in &first {
            assert!(second[path] == *bytes, "{preset}: {path} differs");
        }
        // Again over the first: nothing changes.
        let again =
            generate(&bench_dir(), preset, Cook::Desktop, &dir.path().join(format!("{preset}_a"))).unwrap();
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
        ("cast/ambient_a_00", "ca116e6c2b29652625bf6293d1355c8e7f1484f96bbbeaf03e82c6cda46c2859"),
        ("cast/ambient_b_00", "5278b74d328bd1372bbbf8eb057cc8bc2caa3ae1bbde85b5cc9b03a0eeec86ed"),
        ("cast/enemy_00", "ebbd68bc1694cba4cd88ed102a59daf2735ecb5926cec53629b857ac68c60b16"),
        ("cast/hero_00", "c7ac29eb798c5e3a44bf192a515c76c32d8985b7441f26d7e8a31a540b416d6d"),
        ("course", "f7118b494967a64162033f769992748acc340b12f12b2f44469bd3c85fb6b66d"),
        ("cover/bush", "111afde2f30a3fb1391cba6e4ae9cd190187b3afdefd3f0b24c92a5466bfd594"),
        ("cover/daisy", "156cbd46ec4ff464c26acc35b744fcc73e9884ad2ae88db18b50e6a67fbcdbbc"),
        ("cover/fern", "c3002d7306f91ec0afdbbedcb971197bbdf09701eb3b7497a48c9b78e7e363b5"),
        ("cover/meadow_grass", "434811ebbaf172386fc9185a00d291ae4d27ee763ef5b380f6a2b7acda5c1d95"),
        ("cover/rock", "b926d4be6a58915818dd5e533a95f17cc61d690d340938b5a46f6cb619dc9260"),
        ("cover/starflower", "071d578d556054f09d749db5dcb1e95c49a5d1c1bf33abe57d74338adf42ff19"),
        ("cover/tall_grass", "dd359147eb364665a1c13745dfffaa4df4d3b8f7fd0a11311650adecb594ba1b"),
        ("cover/vine", "464a407ad3cc0a43d002515b9592e83f2b94967363eca8706ab73b6609998c00"),
        ("district", "34ebc871b8ce26c375498bfbfc94269870b648285bfe6fed401daa234a691b44"),
        ("district/buildings", "0575b459c177bfd94b694449ec8bc21709637d67415af940d34389e2e01b42b6"),
        ("district/materials", "57aaa0fc00432b725fe541e79abfa9e0b89db350aad58b9d6045af8e407685b0"),
        ("district/prefabs", "fd7f488cd15839048f1ecd7c2dc0f05d588fed511ddaedc1270d2e4b4923476c"),
        ("district/textures", "3e8613b7430eec9bb2d03163a999abe8ff34be45744a6c7908f0b94d853005c0"),
        ("nature", "6b69e82a01554b7fc8721eb1825907c6216b16a9aa98bc2677a93d996d7d2c76"),
        ("nature/ambience", "0040b1268c3c56f5114752e01c6d40fd1d99a28ee259846e9989649ba5043924"),
        ("nature/floaters", "664ed32cac1972050d3a98be0d4d1a18ac8adfd061f510e698c958dfe4702230"),
        ("nature/grass", "18987e483e2b684e82caa7239a5bbae87d798a00bf88413ada493422485aff57"),
        ("nature/ground", "abf1cfabfeceb444690ba4051e3f15cf972e5e6e36dc080cd0efb549fe5fa5c2"),
        ("nature/materials", "6318e2cb47ac9035bd7863b0017237416f0714778fb1e621f6ee069bfa80280c"),
        ("nature/prefabs", "9e6009942f78312137a5ad37613578ea900f5415885aaddfc87501daac76b3be"),
        ("nature/terrain", "1e4789b5cc631aa1dd3c05bdb4c529cc12a3a50515f7f6c1fa194d02e31e8d06"),
        ("nature/textures", "41e66b0ba694bf5a7e9dbebe8d61a65cd055dd7b234b5d6d9edd533979e45c43"),
        ("nature/water", "094c015e88144f78bc8e2c9b9483f5217e53ce722ef51f4e8507342ce58152ac"),
        ("trees/blossom", "dc9b72fbe72cd8fcdfef753622671a59453c920f86595d5addae544212cb3512"),
        ("trees/broadleaf", "2061a22dc5480733d9827333810c44b9b8a9d70950f632c253476819e4eba4ed"),
        ("trees/conifer", "e88bd48175f37b648e57547413e376b9657b409db49f68779be86b1b9e87dd34"),
        ("trees/willow", "85bde460be3e7d2b59cbf3e8fc07cdb32b3b17a33f18ad819920951c06158a89"),
    ];
    let dir = TempDir::new("bench_pinned");
    generate(&bench_dir(), Preset::Ci, Cook::Desktop, dir.path()).unwrap();
    let mut folders: BTreeMap<String, blake3::Hasher> = BTreeMap::new();
    for (path, bytes) in tree(dir.path()) {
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

/// The nature zone's part (M6 W1), pinned whole at `ci` and `budget`: blake3 over each of its files' paths,
/// lengths and bytes, in path order, as the `ci` tree's folders are above. Its terrain, water, scatter and
/// tufts are integer hashes, the four operations, `floor`, `ceil` and `sqrt`, so these hold on every machine. A
/// package that fills one of its areas moves them on purpose (m6-plan, W1): pin them again then, and the
/// orchestrator re-baselines the units the change moves. W21's ground look (its surfaces, rock, tint and layer order)
/// moved them last, after N15's bloom scatter, W24's weather states, G4b's foliage documents (`FoliageDocument` 5),
/// W1b's `all` rail, W20's day and desaturation, Y9's `day` rail and the bench days' morning key, H5's floaters, V9's
/// ambient life and V10's lamps along the walk.
#[test]
fn the_nature_zone_generates_the_same_bytes_on_every_machine() {
    const PINNED: &[(Preset, &str)] = &[
        (
            Preset::Ci,
            "430725c834f23e5f92f54a155a9722706814452ebb9f5dfd2b49442302a9e571 \
             c38df64b74ab848c5b36c54851ff11e8ab0fe8886620e1edce844db1bd3a3f01",
        ),
        (
            Preset::Budget,
            "dcf6536282096c647993d5b1b893a03acbb5d79d410dbebaef62e9dbb1773144 \
             1323403e9e152298707a7ec51b64979fc188ebbd6b0224811185c85a9f50362c",
        ),
    ];
    let dir = TempDir::new("bench_nature");
    let mut found = Vec::new();
    for &(preset, _) in PINNED {
        let mut hasher = blake3::Hasher::new();
        for source in nature::generate(&bench_dir().join(nature::PART), preset, Cook::Desktop).unwrap() {
            hasher.update(source.path.as_bytes());
            hasher.update(&(source.bytes.len() as u64).to_le_bytes());
            hasher.update(&source.bytes);
        }
        let out = dir.path().join(preset.name());
        generate(&bench_dir(), preset, Cook::Desktop, &out).unwrap();
        let mut written = blake3::Hasher::new();
        for (path, bytes) in tree(&out).into_iter().filter(|(path, _)| path.starts_with("nature/")) {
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
    let dir = TempDir::new("bench_presets");
    let count = |preset: Preset, pattern: &str| {
        let out = dir.path().join(preset.name());
        generate(&bench_dir(), preset, Cook::Desktop, &out).unwrap();
        tree(&out).keys().filter(|path| path.ends_with(pattern)).count()
    };
    // The district's sets, and the nature zone's five grounds (M6 W1) at every preset.
    assert_eq!(count(Preset::Ci, ".ptex.ron"), 4 * 3 + 5 * 3);
    assert_eq!(count(Preset::Budget, ".ptex.ron"), 160 * 3 + 5 * 3);
    // The cast's models, the trees' four species at three ages, the ground cover's thirteen variants (M6 G6b, and
    // G10's two vines), and the nature zone's 32 × 20 terrain cells, its grass tuft and its floaters' four meshes
    // (M6 H5) at every preset.
    let nature = 32 * 20 + 1 + 4;
    assert_eq!((count(Preset::Ci, ".vrm"), count(Preset::Ci, ".glb")), (1, 3 + 12 + 13 + nature));
    assert_eq!((count(Preset::Budget, ".vrm"), count(Preset::Budget, ".glb")), (3, 3 + 6 + 12 + 13 + nature));

    // Every source but the control maps, the face's threshold masks, the district's day and the nature zone's
    // day and weather states has a sidecar, every sidecar's ID is its own, and the zone reaches every material.
    let inputs = [
        format!("district/{}", district::DAY),
        format!("nature/{}", nature::DAY),
        format!("nature/{}", nature::WEATHER),
        format!("nature/{}", nature::VOLUME_LOOK),
    ];
    let files = tree(&dir.path().join("budget"));
    let mut ids = BTreeSet::new();
    for (path, bytes) in &files {
        if let Some(source) = path.strip_suffix(".meta") {
            assert!(files.contains_key(source), "{path} has no source");
            let meta: AssetMeta = sapphire_serialize::from_ron(std::str::from_utf8(bytes).unwrap()).unwrap();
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
    let zone = std::str::from_utf8(&files["district/district.zone.ron"]).unwrap();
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
    assert_eq!(tree(&out), tree(&fresh));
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
    let (levels, whole) = (tree(&levels), tree(&whole));
    assert_eq!(levels.keys().collect::<Vec<_>>(), whole.keys().collect::<Vec<_>>());
    let differ: Vec<&String> =
        levels.iter().filter(|(path, bytes)| whole[*path] != **bytes).map(|(path, _)| path).collect();
    assert_eq!(differ, [MARKER, "district/district.zone.ron.meta"]);
    let sidecar = std::str::from_utf8(&whole["district/district.zone.ron.meta"]).unwrap();
    let meta: AssetMeta = sapphire_serialize::from_ron(sidecar).unwrap();
    let ImportSettings::Zone(settings) = meta.importer else { panic!("a zone's sidecar") };
    assert_eq!(settings.lods, crate::zone::ZoneSettings::default().lods);
    let marker = std::str::from_utf8(&whole[MARKER]).unwrap();
    assert!(marker.contains("--cell-levels off"), "{marker}");
    assert_eq!(marker_cook(marker), Cook::Desktop);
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
    let dir = TempDir::new("bench_simulation");
    let mut found = Vec::new();
    for &(preset, _) in PINNED {
        let out = dir.path().join(preset.name());
        generate(&bench_dir(), preset, Cook::Desktop, &out).unwrap();
        let files = tree(&out);
        let zone: sapphire_zone::document::ZoneDocument =
            sapphire_serialize::from_ron(std::str::from_utf8(&files["district/district.zone.ron"]).unwrap())
                .unwrap();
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
            hasher.update(&files[&format!("district/{file}")]);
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
