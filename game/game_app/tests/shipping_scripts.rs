//! A game with no script compiler plays its scripts and its conversations as every build does (M7 ED12), and
//! says so of one it wasn't made with. `cargo test -p game_app --test shipping_scripts` builds this as a
//! shipping game is built, with no compiler in reach of the VM; a run of the whole workspace's tests turns
//! `sapphire_script`'s `compile` on for all of it, where the same results hold and only an edit differs.
//! With `SAPPHIRE_NO_COMPILER` set, as in CI's step for it, a build with that feature fails.
//!
//! It's in this package because Cargo turns on what any dev-dependency of the tested one asks for. The pipeline, which
//! some of the game's crates test with, brings the compiler in under `sapphire_script`, where `COMPILES` can't see it,
//! so CI also reads this test's executable with `cargo xtask check-shipped`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_combat::combat::{Combat, CombatOption};
use game_combat::dialogue::DialogueRunner;
use sapphire_dialogue::Dialogue;
use sapphire_gameplay::DialogueId;
use sapphire_gameplay::replay::{ARCHITECTURE, ChecksumFile, Player, Replay, RunStart, checksums_file_name};
use sapphire_script::scenarios::{ALL, ward_guide};
use sapphire_script::{COMPILES, host_of};

const GUIDE: DialogueId = DialogueId::from_raw(0);

fn replays() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays")
}

#[test]
fn this_build_is_the_one_it_says() {
    assert!(
        !(COMPILES && std::env::var_os("SAPPHIRE_NO_COMPILER").is_some()),
        "a feature turned `sapphire_script/compile` on: a shipping game would hold Luau's compiler"
    );
}

/// The fights with a script of their own and one whose boss names a script, each to its last checksum.
#[test]
fn scripted_fights_play_to_the_checksums_they_always_had() {
    let checksums = std::fs::read_to_string(replays().join(checksums_file_name(ARCHITECTURE)));
    let checksums = ChecksumFile::parse(&checksums.expect("this architecture's checksums")).expect("reads");
    for name in ["arena-scripted", "dialogue-flag", "ward-terrace"] {
        let file = std::fs::read(replays().join(format!("{name}.sreplay"))).expect("committed");
        // A chunk that isn't the recorded one is refused here, by the tables' hash.
        let mut player = Player::new(Replay::decode(&file).expect("reads"), &ALL).expect("starts");
        player.run_to_end();
        let stats = host_of(player.simulation()).stats();
        assert!(stats.hooks_fired > 0 && stats.hooks_failed == 0, "{name}: {stats:?}");
        let played = player.finish();
        let recorded = checksums.get(name).expect("recorded");
        assert_eq!(recorded.ticks(), played.trail.ticks(), "{name}");
        assert!(recorded.first_difference(&played.trail).is_none(), "{name} plays another fight");
    }
}

fn guide_run() -> Combat {
    let option = CombatOption::Run {
        scenario: "dialogue-flag".to_owned(),
        start: RunStart::default(),
        script: None,
        keep: None,
    };
    Combat::new(&option).expect("sets up")
}

/// One conversation from its opening: each line shown with how many choices it offers, answering each line that
/// has any with the next of `answers`.
fn talk(runner: &mut DialogueRunner, run: &mut Combat, answers: &[u8]) -> Vec<(String, usize)> {
    let mut answers = answers.iter();
    let mut shown = Vec::new();
    runner.open(GUIDE, run).expect("it opens");
    while let Some(view) = runner.view() {
        let choices = view.choices.iter().flatten().count();
        shown.push((view.line.to_owned(), choices));
        let went = if view.next {
            runner.next(run)
        } else {
            runner.choose(*answers.next().expect("an answer"), run)
        };
        assert!(went.expect("goes on"), "{shown:?}");
        assert!(shown.len() < 16, "it never ends: {shown:?}");
    }
    assert!(answers.next().is_none(), "an answer nobody asked for: {shown:?}");
    shown
}

fn lines(expected: &[(&str, usize)]) -> Vec<(String, usize)> {
    expected.iter().map(|&(line, choices)| (format!("dialogue-guide-{line}"), choices)).collect()
}

/// The guide, left and entered again twice: the branch and the choice each ask a condition, and each answers by
/// the flags the visit before left.
#[test]
fn a_conditional_conversation_left_and_entered_again_answers_by_the_flags() {
    let mut run = guide_run();
    let mut runner = DialogueRunner::new(vec![Arc::new(ward_guide())]);
    runner.bind(&run);
    // Asks again, which a stranger hears from the start, and leaves the ward dark.
    let first = talk(&mut runner, &mut run, &[1, 2]);
    assert_eq!(first, lines(&[("greet", 0), ("ask", 3), ("greet", 0), ("ask", 3)]));
    // Lights it, and is thanked.
    let second = talk(&mut runner, &mut run, &[0]);
    assert_eq!(second, lines(&[("greet", 0), ("ask", 3), ("thanks", 0), ("farewell", 0)]));
    // With it lit, asking again isn't offered.
    let third = talk(&mut runner, &mut run, &[1]);
    assert_eq!(third, lines(&[("greet", 0), ("ask", 2)]));
    run.finish().expect("nothing kept");
}

/// The guide with one condition written another way that means the same.
fn changed() -> Dialogue {
    let mut dialogue = ward_guide();
    dialogue.presentation.source.push('\n');
    dialogue
}

/// A conversation with conditions the build wasn't made with doesn't open, and says which one and why; the run
/// goes on, and its others open. A build with a compiler takes it for an edit.
#[test]
fn conditions_the_build_wasnt_made_with_dont_open_and_the_run_goes_on() {
    let mut run = guide_run();
    let mut runner = DialogueRunner::new(vec![Arc::new(changed())]);
    runner.bind(&run);
    let opened = runner.open(GUIDE, &mut run);
    if COMPILES {
        opened.expect("an edit opens");
        return;
    }
    let refused = opened.expect_err("nothing to ask them with").to_string();
    assert!(refused.contains("dialogue 0") && refused.contains("no compiler"), "{refused}");
    assert!(!runner.is_open() && runner.view().is_none() && runner.take_ended().is_none());

    let mut runner = DialogueRunner::new(vec![Arc::new(ward_guide())]);
    assert_eq!(talk(&mut runner, &mut run, &[2]), lines(&[("greet", 0), ("ask", 3)]));
    run.finish().expect("nothing kept");
}
