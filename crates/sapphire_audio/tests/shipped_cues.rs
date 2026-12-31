//! The shipped cues as version 4 trees (M6 U4a, at version 4 since U4b with no curves) pick what their version 2
//! lists did, pinned here, start for start: each start draws its three numbers, and the sound it plays is the list's
//! at the first number's remainder by its length, the rule a list was played by. A footstep switches on the surface:
//! stone, and every surface it has no case for, plays its version 2 list; grass plays its own (M6 A6).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Cue, CueNode};
use sapphire_assets::sound::DecodedSound;
use sapphire_audio::{
    AudioFrame, AudioSystem, CueRandom, CueRequest, CueRng, CueTarget, Listener, MockBackend, MockCall,
    ParameterValue, SURFACE,
};
use sapphire_core::Name;

/// Each shipped cue's list as its version 2 document named it, in order, by its path under `content/`: what its
/// tree must play as, pinned here so a migration that moved a sound would show. Two sounds differ from that
/// document's, whose IDs were other files' than its comments said: the stone footstep's last, and a swing's second.
const VERSION_2_LISTS: &[(&str, &[&str])] = &[
    (
        "audio/body_fall.cue.ron",
        &[
            "c809c414-06c1-427c-9e02-eefbb416362f",
            "c43cb1f9-8221-404f-a627-bfd883d9921a",
            "cc5659e7-9b0b-4681-a62e-3b8f4e96e3da",
            "a08af5a0-b008-4429-a6ce-37a14a41f27a",
            "2676b21b-4b59-4e77-a249-c8932609924f",
        ],
    ),
    (
        "audio/click.cue.ron",
        &["ad3e7ae5-c55b-4d88-ac49-7399a1bb8963", "a9d7b59e-e5cd-46bf-a451-82bc7393bfee"],
    ),
    (
        "audio/finish.cue.ron",
        &[
            "4f008635-c078-4eb9-97cc-685c825f81a3",
            "755a5791-846b-4be9-94f6-e20c07ed154f",
            "84f562b4-c48d-458b-9670-0fb42dec8560",
            "7c2d817d-aecc-4ef5-8e4a-93219fe04f42",
            "67253d58-e308-4587-a6df-9589abe4e44b",
        ],
    ),
    (
        "audio/hit.cue.ron",
        &[
            "d42dee34-66b1-4881-9cdc-fae3c88401ae",
            "08ee89b5-53c9-4b0c-82ab-cd505aba4461",
            "522e7afd-4878-4e5b-bae7-d47ec8a1eb77",
            "123708e5-d958-4c3c-b95c-fa22e8dc847c",
            "6735d0ec-8290-4ec1-8e2c-b458b810e8c2",
        ],
    ),
    (
        "audio/hit_heavy.cue.ron",
        &[
            "777260c4-e322-4f49-9a56-69565c28b7a0",
            "0e14a582-77a5-4b7d-802a-02fd9e44ce69",
            "8278ada5-1bc2-4c18-ae9f-31f93beb36ff",
            "71cef129-9401-413f-a80a-e352056d300f",
            "888ae611-e1d1-4760-913e-3ae13212c0b3",
        ],
    ),
    (
        "audio/hit_light.cue.ron",
        &[
            "050c7d4c-0c6f-49d1-b977-8741fa916335",
            "05be4dff-d970-42ad-b417-ebdc762c59e4",
            "6eed52da-1f33-47f3-bc86-5150a2ff3d82",
            "5c14d5d3-6654-4e08-a6d0-9cb2feafd43d",
            "fde4093a-174e-4f83-bd32-c7266c4b5a82",
        ],
    ),
    (
        "audio/hit_medium.cue.ron",
        &[
            "777260c4-e322-4f49-9a56-69565c28b7a0",
            "0e14a582-77a5-4b7d-802a-02fd9e44ce69",
            "8278ada5-1bc2-4c18-ae9f-31f93beb36ff",
            "71cef129-9401-413f-a80a-e352056d300f",
            "888ae611-e1d1-4760-913e-3ae13212c0b3",
        ],
    ),
    (
        "audio/perfect_dodge.cue.ron",
        &[
            "f4fab061-b3da-4559-a683-452e7b627465",
            "f478dc54-8b38-47b7-a293-6456ccff2aed",
            "71de2cd2-7c48-45aa-836c-b74d8d95b339",
            "a1f5d1f8-c2cf-4204-a502-99b205664b3b",
            "56374f65-c921-4c1d-ab38-43a2e1ecf2e1",
        ],
    ),
    (
        "audio/poise_break.cue.ron",
        &[
            "4f008635-c078-4eb9-97cc-685c825f81a3",
            "755a5791-846b-4be9-94f6-e20c07ed154f",
            "84f562b4-c48d-458b-9670-0fb42dec8560",
            "7c2d817d-aecc-4ef5-8e4a-93219fe04f42",
            "67253d58-e308-4587-a6df-9589abe4e44b",
        ],
    ),
    (
        "audio/skid.cue.ron",
        &[
            "b6dd6b1f-1eb7-43e3-8ed9-49ded116db1c",
            "2335d401-1961-4411-8190-59a1d4e3ebe9",
            "9b379deb-aa7d-4b2f-8159-b39a982efe2b",
            "4b4b02d9-d31e-4477-aa2e-1cee335c363d",
            "1ef48620-eb67-42fa-88e8-ede168d1bf64",
        ],
    ),
    (
        "audio/step.cue.ron",
        &[
            "b6dd6b1f-1eb7-43e3-8ed9-49ded116db1c",
            "2335d401-1961-4411-8190-59a1d4e3ebe9",
            "9b379deb-aa7d-4b2f-8159-b39a982efe2b",
            "4b4b02d9-d31e-4477-aa2e-1cee335c363d",
            "1ef48620-eb67-42fa-88e8-ede168d1bf64",
        ],
    ),
    (
        "audio/swing.cue.ron",
        &["66fe7f41-fcfd-43ac-9bc5-1c9ac00d21db", "5914f5e5-5a79-4e82-9bdc-89243a59f4ff"],
    ),
    ("vo/en/guide_greet.cue.ron", &["e7310479-f739-4644-a40b-df0045b33f19"]),
    ("vo/en/perfect-dodge.cue.ron", &["868d5969-ea82-4ac9-836e-8a63a5daef19"]),
    ("vo/en/swap-in.cue.ron", &["43f2881d-f499-4ff8-8629-14fcae5f3e09"]),
    ("vo/ja/guide_greet.cue.ron", &["ac3761db-59af-4faa-9a6f-f72e6c7dd684"]),
    ("vo/ja/perfect-dodge.cue.ron", &["87e3bd86-d202-4d31-ba26-4c7f18da2a8c"]),
    ("vo/ja/swap-in.cue.ron", &["8b3529b7-72fd-4c9a-b105-a0665d2999fc"]),
];

/// Those that never were a list: a prop's, by what it's made of (M7 D3b).
const SINCE: [&str; 4] = [
    "audio/prop_hit.cue.ron",
    "audio/prop_landed.cue.ron",
    "audio/prop_roll.cue.ron",
    "audio/prop_scrape.cue.ron",
];

/// Starts drawn of each cue.
const STARTS: usize = 1000;

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content")
}

/// Every shipped cue document, by path, read: the game's and each voice language's.
fn shipped() -> Vec<(PathBuf, Cue)> {
    let mut folders = vec![content().join("audio")];
    for entry in std::fs::read_dir(content().join("vo")).expect("the voice folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            folders.push(path);
        }
    }
    let mut cues = Vec::new();
    for folder in folders {
        for entry in std::fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.to_string_lossy().ends_with(".cue.ron") {
                let text = std::fs::read_to_string(&path).expect("reads");
                let cue =
                    Cue::from_document(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                assert!(text.contains("version: 4,"), "{} isn't at version 4", path.display());
                cues.push((path, cue));
            }
        }
    }
    cues.sort_by(|a, b| a.0.cmp(&b.0));
    cues
}

/// Every file under `folder`, however deep, whose name ends with `suffix`.
fn files_under(folder: &Path, suffix: &str, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            files_under(&path, suffix, found);
        } else if path.to_string_lossy().ends_with(suffix) {
            found.push(path);
        }
    }
}

/// The first quoted asset ID in `line`, and what follows its closing quote.
fn quoted_id(line: &str) -> Option<(&str, &str)> {
    let mut rest = line;
    while let Some((_, after)) = rest.split_once('"') {
        let (text, tail) = after.split_once('"')?;
        if text.len() == 36 && text.bytes().all(|byte| byte == b'-' || byte.is_ascii_hexdigit()) {
            return Some((text, tail));
        }
        rest = tail;
    }
    None
}

/// The sounds `cue`'s starts play with `seed`, asked as `request` makes them, `STARTS` of them.
fn played(cue: &Cue, seed: u64, request: impl Fn(AssetId) -> CueRequest) -> Vec<AssetId> {
    const ID: AssetId = AssetId::from_text("0a0a0a0a-0000-4000-8000-000000000001");
    let mut system = AudioSystem::new(MockBackend::new());
    let silence = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.0; 480] };
    for sound in cue.sounds() {
        system.add_sound(sound, &silence);
    }
    system.add_cue(ID, cue.clone());
    let mut rng = CueRng::new(seed);
    let mut sounds = Vec::with_capacity(STARTS);
    for _ in 0..STARTS {
        let asked = [request(ID)];
        let frame = AudioFrame { cues: &asked, ..AudioFrame::new(1.0 / 60.0, Listener::default()) };
        system.update(&frame, &mut rng);
        // Each voice ends as soon as it has started, so no limit or cap ever stands in the way.
        for call in system.backend_mut().take_calls() {
            if let MockCall::StartVoice { slot, sound, .. } = call {
                sounds.push(sound);
                system.backend_mut().finish(slot);
            }
        }
    }
    sounds
}

/// What a version 2 list played with `seed`: the first of each start's three numbers, by its remainder.
fn listed(list: &[AssetId], seed: u64) -> Vec<AssetId> {
    let mut rng = CueRng::new(seed);
    (0..STARTS)
        .map(|_| {
            let (pick, _, _) = (rng.next_u32(), rng.next_unit(), rng.next_unit());
            list[pick as usize % list.len()]
        })
        .collect()
}

#[test]
fn every_shipped_cue_picks_as_its_list_did() {
    let cues = shipped();
    let names: Vec<_> = cues
        .iter()
        .map(|(path, _)| path.strip_prefix(content()).expect("under content").to_owned())
        .collect();
    let pinned: Vec<_> = VERSION_2_LISTS.iter().map(|(name, _)| PathBuf::from(name)).collect();
    let (since, lists): (Vec<_>, Vec<_>) =
        names.iter().zip(&cues).partition(|(name, _)| SINCE.iter().any(|since| name.ends_with(since)));
    assert_eq!(since.len(), SINCE.len(), "one that was never a list has gone: {since:?}");
    let names: Vec<_> = lists.iter().map(|(name, _)| (*name).clone()).collect();
    assert_eq!(names, pinned, "a cue added or gone: pin its list");
    for ((_, (path, cue)), (_, ids)) in lists.into_iter().zip(VERSION_2_LISTS) {
        // The tree names the version 2 list's sounds, in its order: one random node over them, or one sound, or
        // for a footstep its first case's (stone's), ahead of the cases added since (M6 A6: grass).
        let list: Vec<_> = ids.iter().map(|id| AssetId::from_text(id)).collect();
        let sounds = cue.sounds();
        assert_eq!(sounds[..list.len().min(sounds.len())], list, "{}", path.display());
        if !matches!(cue.play, CueNode::Switch(_)) {
            assert_eq!(sounds.len(), list.len(), "{}", path.display());
        }
        let flat = |node: &CueNode| match node {
            CueNode::Sound(_) => true,
            CueNode::Random(random) => {
                random.weights.is_empty()
                    && random.avoid_repeat == 0
                    && random.of.iter().all(|node| matches!(node, CueNode::Sound(_)))
            }
            _ => false,
        };
        let shaped = match &cue.play {
            CueNode::Switch(switch) => switch.cases.iter().all(|case| flat(&case.play)),
            node => flat(node),
        };
        assert!(shaped, "{} isn't a list's shape: {:?}", path.display(), cue.play);
        for seed in [1, 2, 77] {
            let expected = listed(&list, seed);
            let flat = played(cue, seed, |id| CueRequest::new(id, CueTarget::Flat));
            assert_eq!(flat, expected, "{} with seed {seed}", path.display());
            let as_v2 = Cue { play: CueNode::one_of(list.clone()), ..cue.clone() };
            assert_eq!(played(&as_v2, seed, |id| CueRequest::new(id, CueTarget::Flat)), expected);
        }
    }
}

/// An ID says nothing to a reader, so the cues and scores name each sound's file in a comment beside it. A list
/// whose IDs were copied from the wrong rows plays other sounds with nothing said: the comment has to be the file
/// the ID's sidecar belongs to.
#[test]
fn every_sound_beside_a_file_name_is_that_file() {
    let mut sidecars = Vec::new();
    files_under(&content(), ".ogg.meta", &mut sidecars);
    let files: BTreeMap<String, String> = sidecars
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).expect("reads");
            let id = text.lines().find_map(quoted_id).expect("a sidecar has an ID").0.to_owned();
            let name = path.file_name().expect("a name").to_string_lossy();
            (id, name.trim_end_matches(".ogg.meta").to_owned())
        })
        .collect();
    let mut documents = Vec::new();
    files_under(&content(), ".cue.ron", &mut documents);
    files_under(&content(), ".score.ron", &mut documents);
    documents.sort();
    let (mut named, mut wrong) = (0, Vec::new());
    for path in &documents {
        let text = std::fs::read_to_string(path).expect("reads");
        for (index, line) in text.lines().enumerate() {
            let Some((id, tail)) = quoted_id(line) else { continue };
            // `// kit: file`, `// folder/file` or `// file`.
            let Some((_, comment)) = tail.split_once("//") else { continue };
            let Some(says) = comment.split(['/', ' ']).next_back() else { continue };
            named += 1;
            let is = files.get(id).map_or("no sound", String::as_str);
            if is != says {
                wrong.push(format!("{}:{}: {id} is {is}, not {says}", path.display(), index + 1));
            }
        }
    }
    assert!(named > 50, "only {named} sounds are named: the comments' form changed");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_footstep_switches_on_the_surface_with_stone_its_default_and_grass_its_own() {
    let (_, step) =
        shipped().into_iter().find(|(path, _)| path.ends_with("audio/step.cue.ron")).expect("a step");
    let CueNode::Switch(switch) = &step.play else { panic!("{:?}", step.play) };
    assert_eq!((switch.on.as_str(), switch.default.as_str()), ("surface", "stone"));
    assert_eq!(Name::new(&switch.on), SURFACE);
    let (_, ids) = VERSION_2_LISTS.iter().find(|(name, _)| *name == "audio/step.cue.ron").expect("pinned");
    let expected = listed(&ids.iter().map(|id| AssetId::from_text(id)).collect::<Vec<_>>(), 5);
    let on = |surface: &'static str| {
        move |id| CueRequest::new(id, CueTarget::Flat).with(SURFACE, ParameterValue::Case(Name::new(surface)))
    };
    for surface in ["stone", "metal"] {
        assert_eq!(played(&step, 5, on(surface)), expected, "{surface}");
    }
    // Grass (M6 A6) and a crate's wood (M7 D3b) each pick among their own five, by the same rule, and never a stone's.
    let cases: Vec<_> = switch.cases.iter().map(|case| case.when.as_str()).collect();
    assert_eq!(cases, ["stone", "grass", "wood"]);
    let since: Vec<_> = step.sounds()[ids.len()..].to_vec();
    assert_eq!(since.len(), 10);
    assert_eq!(played(&step, 5, on("grass")), listed(&since[..5], 5));
    assert_eq!(played(&step, 5, on("wood")), listed(&since[5..], 5));
}

/// M6 U12a: an update lists the starts it made of its frame's cue requests, each by its request's place, with the
/// sounds its tree picked, as its voices started them: twenty starts of a shipped list in one frame pick as its
/// version 2 list did, a layer lists each of its sounds, and a request refused (a cue nobody added) lists nothing.
#[test]
fn an_update_lists_what_each_start_picked() {
    const ID: AssetId = AssetId::from_text("0a0a0a0a-0000-4000-8000-000000000002");
    const LAYER: AssetId = AssetId::from_text("0a0a0a0a-0000-4000-8000-000000000003");
    const NOBODY: AssetId = AssetId::from_text("0a0a0a0a-0000-4000-8000-000000000004");
    let (_, ids) =
        VERSION_2_LISTS.iter().find(|(name, _)| *name == "audio/hit_heavy.cue.ron").expect("pinned");
    let list: Vec<AssetId> = ids.iter().map(|id| AssetId::from_text(id)).collect();
    let (_, heavy) =
        shipped().into_iter().find(|(path, _)| path.ends_with("audio/hit_heavy.cue.ron")).expect("shipped");
    let mut system = AudioSystem::new(MockBackend::new());
    let silence = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.0; 480] };
    for &sound in &list {
        system.add_sound(sound, &silence);
    }
    system.add_cue(ID, Cue { limit: None, group: None, ..heavy.clone() });
    let layer = CueNode::Layer(vec![CueNode::one_of(list[..2].to_vec()), CueNode::Sound(list[4])]);
    system.add_cue(LAYER, Cue { play: layer, limit: None, group: None, ..heavy });
    let frame = |cues| AudioFrame { cues, ..AudioFrame::new(1.0 / 60.0, Listener::default()) };

    let asked = [CueRequest::new(ID, CueTarget::Flat); 20];
    system.update(&frame(&asked), &mut CueRng::new(3));
    let started = system.started_cues();
    assert_eq!(started.iter().map(|start| start.request).collect::<Vec<_>>(), (0..20).collect::<Vec<_>>());
    let picks: Vec<AssetId> = started.iter().flat_map(|start| start.sounds().to_vec()).collect();
    let mut expected = listed(&list, 3);
    expected.truncate(20);
    assert_eq!(picks, expected, "as the version 2 list picked");
    let voices: Vec<AssetId> = system
        .backend_mut()
        .take_calls()
        .into_iter()
        .filter_map(|call| if let MockCall::StartVoice { sound, .. } = call { Some(sound) } else { None })
        .collect();
    assert_eq!(voices, picks, "as the voices started");

    let asked = [CueRequest::new(LAYER, CueTarget::Flat), CueRequest::new(NOBODY, CueTarget::Flat)];
    system.update(&frame(&asked), &mut CueRng::new(3));
    let started = system.started_cues();
    assert_eq!(started.len(), 1, "the cue nobody added started nothing");
    assert_eq!((started[0].request, started[0].cue, started[0].sounds().len()), (0, LAYER, 2));
    assert_eq!(started[0].sounds()[1], list[4]);

    // Each cue's own voices, as they are now (M6 U12a): a stop's are gone before any update.
    assert_eq!(system.cue_voices(ID).0, 20);
    assert_eq!(system.cue_voices(LAYER), (2, 0), "a layer of two, with no curves to follow");
    assert_eq!(system.cue_voices(NOBODY), (0, 0));
    system.stop_voices();
    assert_eq!((system.cue_voices(ID), system.cue_voices(LAYER)), ((0, 0), (0, 0)));
}
