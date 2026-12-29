//! A game whose main thread's floating-point state was spoiled before its first instruction, by a library's
//! start-up code say, still reads its documents and plays its recordings as every other does (M7 D1).
//!
//! What a document says is parsed once a process and kept, so a table read before anything guarded it stays wrong
//! however well the steps after are kept. A test that makes a clean run first fills those tables rightly, and can't
//! see that. So each state gets a process of its own here, where nothing is read before the thread's spoiled, and
//! what it plays is held to the checksums on disk.

use std::io::Write;
use std::path::Path;
use std::process::Command;

use game_combat::combat::SCENARIOS;
use game_combat::documents::FightDocuments;
use sapphire_assets::documents::{MANIFEST_FILE, SHIPPED_DIR, shipped_path};
use sapphire_gameplay::replay::{ARCHITECTURE, ChecksumFile, Player, Replay, checksums_file_name};
use sapphire_math::float_state::{DefaultFloats, FloatState};

/// Set, to the place of a state in [`FloatState::SPOILED`], for a child process of
/// [`a_thread_spoiled_from_the_start_plays_what_was_recorded`].
const CHILD: &str = "SAPPHIRE_COMBAT_SPOILED_CHILD";
/// What a child prints once it's played everything, so one that found no test to run isn't taken for a pass.
const PLAYED: &str = "played every recording as it was made";

/// A fight in the arena, and one whose player enters zones between its steps.
const RECORDINGS: [&str; 2] = ["arena-fight-won", "zone-trip"];

/// The content of a game that ships its own copies of the two documents a simulation reads, so both those and the
/// compiled-in ones are parsed.
fn content(path: &str) -> Result<Vec<u8>, String> {
    let manifest = "(type: \"sapphire::assets::GameDocuments\", version: 1, \
                    data: (targeting: Some(\"targeting.ron\"), body: Some(\"body.ron\")))";
    let files = [
        (format!("{SHIPPED_DIR}/{MANIFEST_FILE}"), manifest),
        (
            shipped_path("targeting.ron"),
            include_str!("../../../crates/sapphire_simulation/default_targeting.ron"),
        ),
        (shipped_path("body.ron"), include_str!("../../../crates/sapphire_body_pose/default_body.ron")),
    ];
    let found = files.iter().find(|(name, _)| name == path);
    found.map(|(_, text)| text.as_bytes().to_vec()).ok_or_else(|| format!("no {path}"))
}

/// Plays every one of [`RECORDINGS`] on what the game's documents say, to the checksums on disk.
fn play_what_was_recorded() {
    let documents = FightDocuments::read_with(&content).expect("they read");
    let replays = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays");
    let checksums = std::fs::read_to_string(replays.join(checksums_file_name(ARCHITECTURE)));
    let checksums = ChecksumFile::parse(&checksums.expect("this architecture's checksums")).expect("reads");
    for name in RECORDINGS {
        let file = std::fs::read(replays.join(format!("{name}.sreplay"))).expect("committed");
        let replay = Replay::decode(&file).expect("reads");
        // Tables that aren't the recorded ones are refused here, by their hash.
        let mut player = Player::tuned(replay, &SCENARIOS, &documents.live())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        player.run_to_end();
        let played = player.finish();
        let recorded = checksums.get(name).expect("recorded");
        assert_eq!(recorded.ticks(), played.trail.ticks(), "{name}");
        assert_eq!(recorded.first_difference(&played.trail), None, "{name} plays another fight");
    }
}

/// A child's whole work. Nothing in this process has read a document yet: it's asked for this test alone.
#[test]
fn plays_on_a_spoiled_thread_for_a_parent_process() {
    let Some(state) = std::env::var_os(CHILD) else { return };
    let state: usize = state.to_str().and_then(|state| state.parse().ok()).expect("a state's place");
    let (_, state) = FloatState::SPOILED[state];
    // SAFETY: what computes with floats before the game takes a `DefaultFloats` is what this test is to catch.
    unsafe {
        state.spoil_while(|| {
            assert_eq!(DefaultFloats::hold().found(), Some(state), "it's spoiled");
            play_what_was_recorded();
        });
    }
    // Past the harness's capture.
    std::io::stdout().write_all(format!("{PLAYED}\n").as_bytes()).expect("stdout");
}

#[test]
fn a_thread_spoiled_from_the_start_plays_what_was_recorded() {
    for (place, (name, _)) in FloatState::SPOILED.iter().enumerate() {
        let output = Command::new(std::env::current_exe().expect("this test binary"))
            .args(["--exact", "plays_on_a_spoiled_thread_for_a_parent_process"])
            .env(CHILD, place.to_string())
            .output()
            .expect("the test binary runs again");
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && said.contains(PLAYED), "{name}: {output:?}");
    }
}
