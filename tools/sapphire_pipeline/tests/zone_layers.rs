//! A zone in layers (M6 T8b), on the Lantern Ward: the ward split by this test into three layers, each holding a
//! contiguous run of each of its placements, instances and lights, so list order gives back the file's.
//!
//! - **It reads as the one file:** what the cook plans from, its layers appended, is the shipped document.
//! - **Two branches dressing different layers merge with no conflict and plan,** through the merge driver's own
//!   function, file by file as git hands it them; two branches editing entries on adjacent lines of one layer too,
//!   which goes by path where a merge by lines would clash.
//! - **It cooks to the same bytes as the one file,** every cooked file and every pack, through a whole cook of the
//!   content tree twice (ignored: it needs `cargo xtask content`'s cache to run in minutes rather than an hour).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use sapphire_colliders::ColliderDocument;
use sapphire_document::Kind;
use sapphire_document::merge::{How, merge};
use sapphire_pipeline::cook::{Cook, CookOptions, cook_dir};
use sapphire_pipeline::meta::{self, SourceAsset, SourceTree};
use sapphire_pipeline::pack::pack_cooked;
use sapphire_pipeline::sources::Sources;
use sapphire_pipeline::zone::{self, WholeZone, ZonePlan};
use sapphire_zone::ZoneDocument;

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_layers_{name}_{}_{unique}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repository(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("tools/<crate>").join(relative)
}

/// Where the ward is, from a content tree's root.
const WARD: &str = "zones/lantern_ward/lantern_ward.zone.ron";

/// The layers the split names, from the zone's directory, in order.
const LAYERS: [&str; 3] =
    ["dressing/hub.zonelayer.ron", "dressing/rooms.zonelayer.ron", "temple.zonelayer.ron"];

/// The lists a layer holds, in a zone's order.
const LISTS: [&str; 3] = ["placements", "instances", "lights"];

/// The ward's text split: the zone naming [`LAYERS`] in place of its three lists, and each layer's text, the `k`th
/// holding the `k`th third of each list. Every entry of the three is one line (`(id: ...`), and a comment between
/// them goes with the run it heads.
fn split(text: &str) -> (String, [String; 3]) {
    let lines: Vec<&str> = text.lines().collect();
    let opens = |list: &str| format!("        {list}: [");
    let start = lines.iter().position(|line| *line == opens("placements")).expect("placements");
    let end = lines.iter().position(|line| line.starts_with("        probes:")).expect("probes after lights");
    let mut runs: BTreeMap<&str, Vec<Vec<&str>>> = BTreeMap::new();
    let mut list = "";
    for line in &lines[start..end] {
        if let Some(open) = LISTS.into_iter().find(|list| *line == opens(list)) {
            list = open;
            runs.insert(list, Vec::new());
        } else if line.trim() == "]," {
        } else {
            // An entry or the comment heading the next ones: a comment starts a run of its own.
            let run = runs.get_mut(list).expect("inside a list");
            if line.trim_start().starts_with("//")
                || run.last().is_none_or(|last| last.iter().any(|l| l.contains("(id:")))
            {
                run.push(Vec::new());
            }
            run.last_mut().expect("a run").push(line);
        }
    }
    assert_eq!(runs.keys().copied().collect::<Vec<_>>(), ["instances", "lights", "placements"]);
    let layers: [String; 3] = std::array::from_fn(|layer| {
        let mut text =
            String::from("(\n    type: \"sapphire::zone::ZoneLayer\",\n    version: 1,\n    data: (\n");
        for list in LISTS {
            // Thirds by entries: runs are whole, so each layer gets the runs whose first entry falls in its third.
            let all: Vec<&str> = runs[list].iter().flatten().copied().collect();
            let entries = all.iter().filter(|line| line.contains("(id:")).count();
            let mut seen = 0;
            text.push_str(&format!("        {list}: [\n"));
            for line in all {
                let third = (seen * 3 / entries.max(1)).min(2);
                if third == layer {
                    text.push_str(line);
                    text.push('\n');
                }
                seen += usize::from(line.contains("(id:"));
            }
            text.push_str("        ],\n");
        }
        text.push_str("    ),\n)\n");
        text
    });
    let named: Vec<String> = LAYERS.iter().map(|layer| format!("{layer:?}")).collect();
    let mut zone: Vec<String> = lines[..start].iter().map(|line| (*line).to_owned()).collect();
    zone.push(format!("        layers: [{}],", named.join(", ")));
    zone.extend(lines[end..].iter().map(|line| (*line).to_owned()));
    (zone.join("\n") + "\n", layers)
}

/// Writes the split ward under `root`, a content tree's, and gives the zone's path.
fn write_split(root: &Path, zone: &str, layers: &[String; 3]) -> PathBuf {
    let path = root.join(WARD);
    let dir = path.parent().expect("a directory");
    fs::create_dir_all(dir.join("dressing")).expect("made");
    fs::write(&path, zone).expect("written");
    for (layer, text) in LAYERS.iter().zip(layers) {
        fs::write(dir.join(layer), text).expect("written");
    }
    path
}

/// The ward as the cook reads it, from `root`.
fn read_whole(root: &Path) -> WholeZone {
    let path = root.join(WARD);
    let bytes = fs::read(&path).expect("the zone");
    let whole = zone::read_whole(&path, &bytes, root, None).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(whole.layers().count(), whole.document().layers.len());
    whole
}

/// The shipped ward.
fn shipped() -> ZoneDocument {
    ZoneDocument::from_ron(&fs::read_to_string(repository("content").join(WARD)).expect("the ward"))
        .expect("it reads")
}

/// The ward's three lists' lengths, and its layers' lists' lengths, each a third or so.
#[test]
fn the_lantern_ward_in_three_layers_reads_as_the_one_file() {
    let dir = TestDir::new("ward");
    let root = dir.0.join("content");
    let text = fs::read_to_string(repository("content").join(WARD)).expect("the ward");
    let (zone, layers) = split(&text);
    write_split(&root, &zone, &layers);
    let whole = read_whole(&root).document().clone();
    assert_eq!(whole.layers, LAYERS);
    let ward = shipped();
    assert!(ward.placements.len() > 30 && ward.instances.len() > 30 && ward.lights.len() > 20);
    // Each layer holds some of each list, and none holds them all.
    for text in &layers {
        let layer = sapphire_zone::ZoneLayer::from_ron(text).expect("a layer");
        assert!(!layer.placements.is_empty() && !layer.instances.is_empty() && !layer.lights.is_empty());
        assert!(layer.placements.len() < ward.placements.len());
    }
    assert_eq!(ZoneDocument { layers: Vec::new(), ..whole }, ward);
}

/// An edit of the ward's text in a layer: `from` replaced by `to`, once.
fn edited(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replacen(from, to, 1)
}

/// Two branches dress different layers of the split ward, one adding, moving and deleting entries in the hub's
/// layer, the other moving and deleting in the temple's; both move a different light of the rooms' layer. Each file
/// merges through the driver with no conflict, and the merged ward reads, holds both branches' edits and plans.
#[test]
fn two_branches_dressing_different_layers_merge_with_no_conflict_and_plan() {
    let dir = TestDir::new("merge");
    let root = dir.0.join("content");
    let (zone, base) = split(&fs::read_to_string(repository("content").join(WARD)).expect("the ward"));
    let line = |layer: &str, id: &str| -> String {
        layer.lines().find(|line| line.contains(&format!("(id: \"{id}\""))).expect(id).to_owned() + "\n"
    };
    let [hub, rooms, temple] = base.clone();
    // Two lights on adjacent lines, which a merge by lines would call one clash.
    let lines: Vec<&str> = rooms.lines().collect();
    let at = lines.iter().position(|line| line.contains("(id: \"light-")).expect("a light of the rooms");
    let (first_light, last_light) = (lines[at].to_owned() + "\n", lines[at + 1].to_owned() + "\n");
    assert!(last_light.contains("(id: \"light-"), "two lights of the rooms on adjacent lines");
    let unlit = |line: &str| line.replacen("at_night: true", "at_night: false", 1);
    // Ours: a lane's placement in the hub moved and a copy of it added, a bench taken out; a light of the rooms unlit.
    let lane = line(&hub, "placement-7");
    let moved = lane.replace("(26.0, 3.3, 0.0)", "(26.5, 3.3, 0.0)");
    let copy = lane.replace("placement-7", "ours-lane").replace("(26.0, 3.3, 0.0)", "(30.0, 3.3, 0.0)");
    let ours = [
        edited(&edited(&hub, &lane, &(moved + &copy)), &line(&hub, "placement-6"), ""),
        edited(&rooms, &first_light, &unlit(&first_light)),
        temple.clone(),
    ];
    // Theirs: a temple light raised and the temple's last placement taken out; another light of the rooms unlit.
    let raised = line(&temple, "light-23");
    let last_placement = temple.lines().rfind(|line| line.contains("(id: \"placement-")).expect("one");
    let theirs = [
        hub.clone(),
        edited(&rooms, &last_light, &unlit(&last_light)),
        edited(
            &edited(&temple, &raised, &raised.replace("(-2.6, 6.2, -115.0)", "(-2.6, 6.4, -115.0)")),
            &(last_placement.to_owned() + "\n"),
            "",
        ),
    ];

    let mut merged: Vec<String> = Vec::new();
    for (at, layer) in LAYERS.iter().enumerate() {
        let name = Path::new("content/zones/lantern_ward").join(layer);
        let done = merge(&name, &base[at], &ours[at], &theirs[at]);
        assert!(done.conflicts.is_empty(), "{layer}: {}", done.summary());
        // The rooms, which both sides edited, go by path as a layer, which is how adjacent lines don't clash.
        if at == 1 {
            assert!(matches!(done.how, How::ByPath { kind: Kind::ZoneLayer, .. }), "{:?}", done.how);
        }
        merged.push(done.text);
    }
    let path = write_split(&root, &zone, &[merged[0].clone(), merged[1].clone(), merged[2].clone()]);
    let read = read_whole(&root);
    let whole = read.document();
    let at =
        |id: &str| whole.placements.iter().find(|placement| placement.id == id).map(|placement| placement.at);
    assert_eq!(at("placement-7"), Some([26.5, 3.3, 0.0]), "ours moved it");
    assert_eq!(at("ours-lane"), Some([30.0, 3.3, 0.0]), "ours added it");
    assert_eq!(at("placement-6"), None, "ours took it out");
    let light = |id: &str| whole.lights.iter().find(|light| light.id == id).expect(id).clone();
    assert_eq!(light("light-23").position, [-2.6, 6.4, -115.0], "theirs moved it");
    let shipped = shipped();
    assert_eq!(whole.placements.len() + 1, shipped.placements.len(), "one added, two taken out, one by each");
    let id_of = |line: &str| {
        line.split("(id: \"").nth(1).and_then(|rest| rest.split('"').next()).expect("an ID").to_owned()
    };
    assert!(!light(&id_of(&first_light)).at_night, "ours unlit it");
    assert!(!light(&id_of(&last_light)).at_night, "theirs unlit it");

    // It plans as the cook would, against the shipped content's prefabs and meshes, each by its sidecar (the
    // sources a cook generates beside some needn't be there).
    let tree = SourceTree::scan(&repository("content")).expect("scanned");
    let assets: Vec<SourceAsset> = (tree.sidecars.iter())
        .filter_map(|sidecar| {
            let meta = meta::read(sidecar).ok()?;
            Some(SourceAsset { path: sidecar.with_extension(""), meta })
        })
        .collect();
    let prefabs = zone::prefab_sources(assets.iter());
    let sources: HashMap<_, _> = assets.iter().map(|asset| (asset.meta.id, asset.clone())).collect();
    let id =
        meta::read(&meta::sidecar_path(&repository("content").join(WARD))).expect("the ward's sidecar").id;
    let plan = ZonePlan::new(id, read, &prefabs, &sources, &Sources::default())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    assert!(plan.places().count() > 5);
    // And its placements and instances still hold to the colliders they claim, as the cook holds them.
    let colliders = repository("content").join("zones/lantern_ward/lantern_ward.colliders.ron");
    let colliders = ColliderDocument::from_ron(&fs::read_to_string(colliders).expect("the ward's colliders"))
        .expect("they read")
        .cook()
        .expect("they cook");
    assert!(plan.has_claims());
    zone::claims::check(&plan, colliders.to_cooked().expect("they write").as_slice())
        .unwrap_or_else(|error| panic!("the merged ward's claims: {error}"));
}

/// Every file under `from`, copied to `to`.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("made");
    for entry in fs::read_dir(from).expect("a folder") {
        let path = entry.expect("an entry").path();
        let target = to.join(path.file_name().expect("a name"));
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copied");
        }
    }
}

/// Every file under `dir`, by its path there, with its bytes.
fn files(dir: &Path, under: &Path, into: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(dir).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            files(&path, under, into);
        } else {
            into.insert(path.strip_prefix(under).expect("under").to_owned(), fs::read(&path).expect("read"));
        }
    }
}

/// The row's "Done when" (M6 T8b): the content tree cooked as it is and with the ward split into three layers, every
/// cooked file and every pack byte for byte the same. Its own key moves, since it holds the zone's source's hash and
/// its layers', and no key is in a cooked file or a pack. Fails, saying so, without `cargo xtask content`'s cache.
#[test]
#[ignore = "cooks the content tree twice; run `cargo xtask content` first for its cache"]
#[allow(clippy::print_stdout, reason = "the counts are for a person reading --nocapture")]
fn the_lantern_ward_in_three_layers_cooks_to_the_same_packs() {
    let cache = repository("target/content/cache");
    // Asked for by name, it says what it needs rather than passing without having looked.
    assert!(cache.is_dir(), "no cache at {}: run `cargo xtask content` first", cache.display());
    let dir = TestDir::new("cook");
    let mut cooked = Vec::new();
    for layered in [false, true] {
        let name = if layered { "layered" } else { "whole" };
        let root = dir.0.join(name).join("content");
        copy_tree(&repository("content"), &root);
        if layered {
            let (zone, layers) = split(&fs::read_to_string(root.join(WARD)).expect("the ward"));
            write_split(&root, &zone, &layers);
        }
        let out = dir.0.join(name).join("out");
        let options = CookOptions { cook: Cook::Desktop, cache: Some(&cache), locked: true, editor: false };
        let report = cook_dir(&root, &out, &options).unwrap_or_else(|error| panic!("{name}: {error}"));
        let packs = dir.0.join(name).join("packs");
        pack_cooked(&report, &packs, Some(&cache)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let keys: BTreeMap<PathBuf, String> = (report.assets.iter())
            .map(|asset| {
                (asset.output.strip_prefix(&out).expect("under").to_owned(), format!("{:?}", asset.key))
            })
            .collect();
        let mut bytes = BTreeMap::new();
        for asset in &report.assets {
            let relative = Path::new("out").join(asset.output.strip_prefix(&out).expect("under"));
            bytes.insert(relative, fs::read(&asset.output).expect("cooked"));
        }
        files(&packs, &dir.0.join(name), &mut bytes);
        cooked.push((bytes, keys));
    }
    let [(whole, whole_keys), (layered, layered_keys)] = [cooked.remove(0), cooked.remove(0)];
    assert_eq!(whole.keys().collect::<Vec<_>>(), layered.keys().collect::<Vec<_>>(), "the same files");
    let differ: Vec<&PathBuf> =
        whole.iter().filter(|(path, bytes)| layered[*path] != **bytes).map(|(path, _)| path).collect();
    assert!(differ.is_empty(), "differ: {differ:?}");
    let packs = whole.keys().filter(|path| path.starts_with("packs")).count();
    let rekeyed: Vec<&PathBuf> =
        whole_keys.iter().filter(|(path, key)| layered_keys[*path] != **key).map(|(path, _)| path).collect();
    println!(
        "{} cooked files and {packs} packs, byte for byte; keys moved: {rekeyed:?}",
        whole.len() - packs
    );
    assert!(rekeyed.iter().all(|path| path.to_string_lossy().contains("lantern_ward")), "{rekeyed:?}");
}
