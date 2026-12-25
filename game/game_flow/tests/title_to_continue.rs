//! The game's flow over real runs with no window (M3 G1): from the title a new game, a trip out of the flow's
//! zone and back, a checkpoint reached and saved, the pause's way back to the title under the wipe, and the
//! title's continue landing where the save says, here and in a game started over from the same save. Each of
//! the run's steps allocates nothing, nor does the flow after a step that saves nothing. Installs
//! `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::path::PathBuf;

use game_combat::combat::{Combat, CombatOption};
use game_flow::document::FlowDocument;
use game_flow::flow::{Banner, FlowCommand, FlowState, Run};
use game_flow::game::{FlowContent, Game, GameSetup};
use game_flow::progress::{self, Progress, progress_store};
use sapphire_core::Name;
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_gameplay::{ActorId, EncounterPhase, FlagValues, TickActions, ZoneStart};
use sapphire_serialize::AssetId;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

/// content/zones/proving_ground/proving_ground.zone.ron
const GROUND: AssetId = AssetId::from_text("e8c21831-7d98-4a79-b592-912b806cf3e2");
/// content/zones/proving_hub/proving_hub.zone.ron
const HUB: AssetId = AssetId::from_text("5f3ac6de-0b7c-4f21-9d3e-7a1e64c2b805");
/// content/zones/proving_ground/cart_yard.encounter.ron, whose clearing wins.
const CART_YARD: AssetId = AssetId::from_text("5d3a9e21-7c44-4b0e-9f16-0a8ce3b7d214");
/// The proving ground's platform checkpoint, where the save puts a continued run.
const PLATFORM: [f32; 3] = [-13.5, 1.0, -20.0];

/// `ground-trip` in the proving ground, which its cart yard's clearing wins.
const FLOW: &str = r#"(type: "sapphire::game::FlowDocument", version: 1, data: (
    scenario: "ground-trip",
    zone: "e8c21831-7d98-4a79-b592-912b806cf3e2",
    beats: [(when: Cleared("5d3a9e21-7c44-4b0e-9f16-0a8ce3b7d214"), then: Victory)],
    music: (title: "waiting", victory: "cleared", defeat: "waiting"),
    holds: (banner: 2.0, defeat: 3.0, victory: 5.0),
))"#;

/// A directory of the test's own, gone when it is.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("game_flow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory of its own");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn game(dir: &Scratch) -> Game {
    let content =
        FlowContent { document: FlowDocument::from_ron(FLOW).expect("reads"), registered: Vec::new() };
    let store = progress_store(&dir.0, |path, bytes| std::fs::write(path, bytes));
    Game::new(content, GameSetup { store: Some(store), ..GameSetup::default() })
        .expect("the game has what it names")
}

/// `steps` of the run with nobody pressing anything, each followed by the flow, as the show does: none
/// allocates. Returns whether the flow allocated after any of them.
fn steps(game: &mut Game, combat: &mut Combat, steps: u32) -> bool {
    let mut neutral = |_: u64, _: &[ActorId]| TickActions::NEUTRAL;
    let mut flow_allocated = false;
    for _ in 0..steps {
        assert!(game.flow().runs_steps(), "the flow runs the run's steps");
        combat.step(&mut neutral);
        if PER_THREAD_COUNTS {
            assert_eq!(combat.last_step_allocations(), 0, "a step allocates nothing");
        }
        let (opened, counts) = alloc::count_in_scope(|| game.after_step(combat));
        assert_eq!(opened, None, "no beat opens a dialogue here");
        flow_allocated |= counts.allocations > 0;
    }
    flow_allocated
}

fn player(combat: &Combat) -> [f32; 3] {
    let id = combat.cast()[0];
    combat.simulation().actor(id).expect("the player stands").position.to_array()
}

fn near(at: [f32; 3], to: [f32; 3]) -> bool {
    at.iter().zip(to).all(|(at, to)| (at - to).abs() < 2.0)
}

#[test]
fn a_new_game_goes_out_and_back_saves_at_a_checkpoint_and_continues_there() {
    let dir = Scratch::new("title-to-continue");
    let mut game = game(&dir);
    assert_eq!(game.flow().state(), FlowState::Title { stood: Run::New });
    assert!(!game.flow().can_continue(), "nothing saved yet");
    let mut combat = Combat::new(&game.first_run()).expect("the run behind the title stands");

    // The title's new game plays the run that's standing, and saves where a new game starts.
    assert_eq!(game.command(FlowCommand::NewGame), None);
    assert_eq!(game.flow().state(), FlowState::Playing);
    assert_eq!(game.progress().map(|saved| saved.zone), Some(GROUND));
    let allocated = steps(&mut game, &mut combat, 30);
    assert!(!allocated || !PER_THREAD_COUNTS, "the flow after a step that saves nothing allocates nothing");
    let start = game.progress().cloned();

    // Out through an exit to the hub, where nothing's saved, and back.
    combat.enter_zone(HUB, "", Name::new("player_start").as_u64(), |_| None).expect("the hub's on the shelf");
    steps(&mut game, &mut combat, 10);
    let sim = combat.simulation();
    let row = sim.current_zone().and_then(|id| sim.zone_ground(id)).expect("in a zone");
    assert_eq!(row.asset(), HUB);
    assert_eq!(game.progress().cloned(), start, "away from the flow's zone, nothing's saved");
    combat.enter_zone(GROUND, "", Name::new("player_start").as_u64(), |_| None).expect("and back");
    steps(&mut game, &mut combat, 10);
    assert_eq!(game.progress().cloned(), start, "back where it started, nothing's new");

    // The platform, as a beat's align brings the player there: reached on the next step, and saved.
    combat.return_to_checkpoint("platform").expect("the ground has one");
    steps(&mut game, &mut combat, 5);
    let saved = game.progress().cloned().expect("a save");
    assert_eq!(saved.start.checkpoint.as_deref(), Some("platform"), "the checkpoint's saved");

    // The pause goes back to the title: the wipe covers, the run the save says stands, the wipe clears.
    assert_eq!(game.command(FlowCommand::Pause), None);
    assert_eq!(game.command(FlowCommand::ToTitle), None);
    assert!(!game.flow().runs_steps(), "nothing steps under the wipe");
    assert_eq!(game.wipe(false, false), None, "not covered yet");
    let option = game.wipe(true, false).expect("covered: the saved run stands");
    let CombatOption::Run { start, .. } = &option else { panic!("a run: {option:?}") };
    assert_eq!(start.zone.as_ref().and_then(|zone| zone.checkpoint.as_deref()), Some("platform"));
    combat.finish().expect("nothing kept");
    let mut combat = Combat::new(&option).expect("the saved run stands");
    assert_eq!(game.wipe(true, true), None);
    assert_eq!(game.flow().state(), FlowState::Title { stood: Run::Saved });
    game.finish();
    assert!(game.flow().can_continue());

    // The title's continue plays it, from the platform.
    assert_eq!(game.command(FlowCommand::Continue), None);
    assert_eq!(game.flow().state(), FlowState::Playing);
    assert!(near(player(&combat), PLATFORM), "the run starts where the save says: {:?}", player(&combat));
    steps(&mut game, &mut combat, 5);
    assert_eq!(game.progress().cloned(), Some(saved.clone()), "standing there again moves nothing on");
    game.finish();
    assert_eq!(game.stats().saves.failed, 0);

    // And a game started over from the same save, as the next launch is.
    let store = progress_store(&dir.0, |path, bytes| std::fs::write(path, bytes));
    assert_eq!(progress::load(&store), Some(saved));
    let mut next = self::game(&dir);
    assert_eq!(next.flow().state(), FlowState::Title { stood: Run::Saved });
    let combat = Combat::new(&next.first_run()).expect("the saved run stands behind the title");
    assert!(near(player(&combat), PLATFORM), "the next launch's continue starts there too");
}

/// Going back to a zone a trip left shows no banner for the checkpoint reached there before: only one reached
/// since does.
#[test]
fn a_zone_gone_back_to_shows_no_banner_for_its_old_checkpoint() {
    /// Steps for longer than a banner holds, and says whether a checkpoint's showed.
    fn banner(game: &mut Game, combat: &mut Combat) -> bool {
        let mut shown = false;
        for _ in 0..5 {
            steps(game, combat, 1);
            shown |= game.flow().banner() == Some(Banner::Checkpoint);
            game.update(1.0);
        }
        assert_eq!(game.flow().banner(), None, "its hold is over");
        shown
    }

    let dir = Scratch::new("banner-after-a-trip");
    let mut game = game(&dir);
    let mut combat = Combat::new(&game.first_run()).expect("the run behind the title stands");
    game.command(FlowCommand::NewGame);
    banner(&mut game, &mut combat);
    let travel = |combat: &mut Combat, zone: AssetId| {
        combat.enter_zone(zone, "", Name::new("player_start").as_u64(), |_| None).expect("on the shelf");
    };
    // The first way back starts the ground over, on the shelf's copy, which the next trip leaves as it is.
    for zone in [HUB, GROUND] {
        travel(&mut combat, zone);
        banner(&mut game, &mut combat);
    }
    combat.return_to_checkpoint("platform").expect("the ground has one");
    assert!(banner(&mut game, &mut combat), "a checkpoint's reached");
    travel(&mut combat, HUB);
    banner(&mut game, &mut combat);

    travel(&mut combat, GROUND);
    assert!(!banner(&mut game, &mut combat), "reached before, and only gone back to");
    let zone = combat.simulation().zone().expect("the ground");
    let latest = zone.latest_checkpoint().and_then(|id| zone.checkpoint_name(id));
    assert_eq!(latest, Some("platform"), "still where the player would come back to");
    combat.return_to_checkpoint("lane_end").expect("the ground has one");
    assert!(banner(&mut game, &mut combat), "another one reached there shows");
}

#[test]
fn a_failed_stand_requires_a_fresh_run_before_continuing() {
    let dir = Scratch::new("retry-kept-run");
    let record = dir.0.join("record");
    std::fs::create_dir(&record).unwrap();
    let content = FlowContent { document: FlowDocument::from_ron(FLOW).unwrap(), registered: Vec::new() };
    let mut game =
        Game::new(content, GameSetup { record: Some(record.clone()), ..GameSetup::default() }).unwrap();
    let mut combat = Combat::new(&game.first_run()).unwrap();
    game.command(FlowCommand::NewGame);
    combat.return_to_checkpoint("platform").unwrap();
    steps(&mut game, &mut combat, 5);
    game.command(FlowCommand::Pause);
    game.command(FlowCommand::ToTitle);

    // The original run still stands. A choice made under the wipe must not activate it.
    std::fs::remove_dir(&record).unwrap();
    let requested = game.wipe(true, false).unwrap();
    game.command(FlowCommand::Continue);
    assert!(Combat::new(&requested).is_err());
    game.stand_failed();
    game.wipe(false, true);
    assert_eq!(game.flow().state(), FlowState::Retry);
    game.command(FlowCommand::Continue);
    assert!(!game.flow().runs_steps());

    // Even a failure after ending the old run must put the title back.
    std::fs::create_dir(&record).unwrap();
    let prepared = Combat::new(&game.wipe(true, false).unwrap()).unwrap();
    combat.finish().unwrap();
    drop(prepared);
    game.stand_failed();
    game.wipe(false, true);
    assert_eq!(game.flow().state(), FlowState::Retry);
    game.command(FlowCommand::Continue);
    assert!(!game.flow().runs_steps());

    let requested = game.wipe(true, false).unwrap();
    let mut combat = Combat::new(&requested).unwrap();
    game.wipe(false, true);
    assert_eq!(combat.simulation().tick(), 0);
    assert!(near(player(&combat), PLATFORM));
    steps(&mut game, &mut combat, 1);
    combat.finish().unwrap();
    assert!(record.join("ground-trip-1.sreplay").is_file());
    assert!(record.join("ground-trip-4.sreplay").is_file());
}

/// A save written on the step the run was won, its last fight cleared, continues into the cleared ground
/// rather than into the win again, which would go back to the title over the same save for ever: what a save
/// brought cleared began and ended before this run.
#[test]
fn a_save_made_at_the_win_continues_without_winning_again() {
    let dir = Scratch::new("won-then-continue");
    let store = progress_store(&dir.0, |path, bytes| std::fs::write(path, bytes));
    let won = Progress {
        zone: GROUND,
        start: ZoneStart { checkpoint: None, cleared: vec![CART_YARD] },
        flags: FlagValues::default(),
        looks: Vec::new(),
    };
    store.write(&store.snapshot(&won).expect("snapshots")).expect("writes");
    let mut game = game(&dir);
    assert_eq!(game.flow().state(), FlowState::Title { stood: Run::Saved });
    let mut combat = Combat::new(&game.first_run()).expect("the saved run stands");
    assert_eq!(game.command(FlowCommand::Continue), None);
    steps(&mut game, &mut combat, 10);
    let zone = combat.simulation().zone().expect("the ground");
    let yard = zone.encounters().iter().find(|held| held.id() == CART_YARD).expect("the cart yard");
    assert_eq!(yard.phase(), EncounterPhase::Cleared, "as the save says");
    assert_eq!(game.flow().state(), FlowState::Playing, "won before this run, so not won again");
}

/// content/zones/lantern_ward/lantern_ward.zone.ron
const WARD: AssetId = AssetId::from_text("f15b7d04-631d-59b5-8c42-338147fc4e86");
/// The ward's encounters: market, garden, court and terrace.
const WARD_FIGHTS: [&str; 4] = [
    "9c124ff2-ab3d-4b6c-a281-79dc6eade2ec",
    "f2a2a203-7ac5-4a8b-91ec-4366daa62246",
    "3e7d6965-beed-4aee-86c8-ea292239a816",
    "a03f7333-c342-4c3b-bbc4-dd3a096e9297",
];

/// `ward-court`, whose court checkpoint brings the gate's cutscene, aligned to it, and whose terrace wins.
const GATE_FLOW: &str = r#"(type: "sapphire::game::FlowDocument", version: 1, data: (
    scenario: "ward-court",
    zone: "f15b7d04-631d-59b5-8c42-338147fc4e86",
    beats: [
        (when: Reached("court"), align: Some("court"), then: Timeline("7c42b73f-d94d-4eb2-b064-2637819640a8")),
        (when: Cleared("a03f7333-c342-4c3b-bbc4-dd3a096e9297"), then: Victory),
    ],
    music: (title: "waiting", victory: "cleared", defeat: "waiting"),
    holds: (banner: 2.0, defeat: 3.0, victory: 5.0),
))"#;

#[test]
fn the_title_uses_the_latest_compatible_place_or_stands_fresh_without_writing() {
    use game_flow::game::SaveStatus;
    use sapphire_save::Slot;

    for stale in [
        ZoneStart { checkpoint: Some("renamed".to_owned()), cleared: Vec::new() },
        ZoneStart { checkpoint: None, cleared: vec![CART_YARD] },
    ] {
        for seeds in 0..=2 {
            let dir = Scratch::new("stale");
            let store = progress_store(&dir.0, |path, bytes| std::fs::write(path, bytes));
            let mut saved = Progress::new_game(WARD);
            saved.start.checkpoint = Some("court".to_owned());
            for _ in 0..seeds {
                store.write(&store.snapshot(&saved).unwrap()).unwrap();
            }
            saved.start = stale.clone();
            store.write(&store.snapshot(&saved).unwrap()).unwrap();
            let slots = || [Slot::A, Slot::B].map(|slot| std::fs::read(store.slot_path(slot)).ok());
            let before = slots();
            let document = FlowDocument::from_ron(GATE_FLOW).unwrap();
            let setup = GameSetup { store: Some(store.clone()), ..GameSetup::default() };
            let mut game = Game::new(FlowContent { document, registered: vec![] }, setup).unwrap();
            let expected = if seeds == 0 { SaveStatus::Incompatible } else { SaveStatus::Recovered };
            assert_eq!(game.save_status(), expected);
            assert_eq!(game.flow().can_continue(), seeds > 0);
            Combat::new(&game.first_run()).expect("the title's run stands");
            game.finish();
            assert_eq!(slots(), before);

            if seeds > 0 {
                let recovered = game.progress().cloned().unwrap();
                game.command(FlowCommand::NewGame);
                game.finish();
                let fresh = store.load().unwrap().unwrap();
                assert_eq!(fresh.value, Progress::new_game(WARD));
                assert_eq!(fresh.generation, seeds + 2);
                std::fs::write(store.slot_path(fresh.slot), b"damaged").unwrap();
                assert_eq!(store.load().unwrap().unwrap().value, recovered);
            }
        }
    }
}

/// `ward-ground-trip`, which reaching the court wins.
const REACH_FLOW: &str = r#"(type: "sapphire::game::FlowDocument", version: 1, data: (
    scenario: "ward-ground-trip",
    zone: "f15b7d04-631d-59b5-8c42-338147fc4e86",
    beats: [(when: Reached("court"), then: Victory)],
    music: (title: "waiting", victory: "cleared", defeat: "waiting"),
    holds: (banner: 2.0, defeat: 3.0, victory: 5.0),
))"#;

/// A run won by reaching a checkpoint is saved there, so a continue stands on it. Like one won by a fight, it
/// plays on rather than winning again, until the player reaches the checkpoint anew.
#[test]
fn a_run_won_at_a_checkpoint_continues_there_without_winning_again() {
    let content =
        FlowContent { document: FlowDocument::from_ron(REACH_FLOW).expect("reads"), registered: Vec::new() };
    let mut game = Game::new(content, GameSetup::default()).expect("the game has what it names");
    let mut combat = Combat::new(&game.first_run()).expect("the run behind the title stands");
    game.command(FlowCommand::NewGame);
    steps(&mut game, &mut combat, 1);
    combat.return_to_checkpoint("court").expect("the ward has one");
    steps(&mut game, &mut combat, 1);
    assert!(matches!(game.flow().state(), FlowState::Victory { .. }), "{:?}", game.flow().state());
    assert_eq!(game.progress().and_then(|saved| saved.start.checkpoint.as_deref()), Some("court"));

    // The win's hold ends at the title, over the run the save says.
    game.update(6.0);
    let option = game.wipe(true, false).expect("covered: the saved run stands");
    let mut combat = Combat::new(&option).expect("the saved run stands");
    game.wipe(true, true);
    assert_eq!(game.flow().state(), FlowState::Title { stood: Run::Saved });
    game.command(FlowCommand::Continue);
    steps(&mut game, &mut combat, 10);
    assert_eq!(game.flow().state(), FlowState::Playing, "won before this run, so not won again");
    combat.return_to_checkpoint("start").expect("the ward has one");
    steps(&mut game, &mut combat, 10);
    assert_eq!(game.flow().state(), FlowState::Playing, "nor as the player leaves it");
    combat.return_to_checkpoint("court").expect("the ward has one");
    steps(&mut game, &mut combat, 1);
    assert!(matches!(game.flow().state(), FlowState::Victory { .. }), "reached in this run");
}

/// A beat's step that saves nothing allocates nothing either: a continue at the court, which the save
/// already holds, plays the gate on its first step, aligned to the court, both recorded commands.
#[test]
fn a_beats_step_that_saves_nothing_allocates_nothing() {
    let dir = Scratch::new("beat-allocates-nothing");
    let store = progress_store(&dir.0, |path, bytes| std::fs::write(path, bytes));
    let mut cleared: Vec<AssetId> = WARD_FIGHTS.iter().map(|id| AssetId::from_text(id)).collect();
    cleared.sort_unstable();
    let at_court = Progress {
        zone: WARD,
        start: ZoneStart { checkpoint: Some("court".to_owned()), cleared },
        flags: FlagValues::default(),
        looks: Vec::new(),
    };
    store.write(&store.snapshot(&at_court).expect("snapshots")).expect("writes");
    let content =
        FlowContent { document: FlowDocument::from_ron(GATE_FLOW).expect("reads"), registered: Vec::new() };
    let store = progress_store(&dir.0, |path, bytes| std::fs::write(path, bytes));
    let mut game = Game::new(content, GameSetup { store: Some(store), ..GameSetup::default() })
        .expect("the game has what it names");
    assert_eq!(game.flow().state(), FlowState::Title { stood: Run::Saved });
    let mut combat = Combat::new(&game.first_run()).expect("the saved run stands");
    assert_eq!(game.command(FlowCommand::Continue), None);
    let allocated = steps(&mut game, &mut combat, 1);
    assert!(
        matches!(game.flow().state(), FlowState::Cutscene { .. }),
        "the gate plays: {:?}",
        game.flow().state()
    );
    assert_eq!(game.stats().refused, 0, "its align and its timeline took");
    assert_eq!(game.progress().cloned(), Some(at_court), "nothing new to save");
    assert!(!allocated || !PER_THREAD_COUNTS, "the beat's step allocates nothing");
}

#[test]
fn only_the_latest_confirmed_progress_is_resumable() {
    use game_flow::game::SaveStatus;
    use std::sync::atomic::{AtomicBool, Ordering};

    static FULL: AtomicBool = AtomicBool::new(true);
    let dir = Scratch::new("retry");
    let store = progress_store(&dir.0, |path, bytes| {
        if FULL.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("full"));
        }
        std::fs::write(path, bytes)
    });
    let content = FlowContent { document: FlowDocument::from_ron(FLOW).unwrap(), registered: vec![] };
    let mut playing = Game::new(content, GameSetup { store: Some(store), ..GameSetup::default() }).unwrap();
    let mut combat = Combat::new(&playing.first_run()).unwrap();
    playing.command(FlowCommand::NewGame);
    assert!(!playing.flow().can_continue());
    combat.return_to_checkpoint("platform").unwrap();
    steps(&mut playing, &mut combat, 5);
    playing.finish();
    assert!(playing.stats().saves.failed >= 2);
    assert_eq!(playing.save_status(), SaveStatus::Failed);
    assert!(!playing.flow().can_continue());
    assert!(!game(&dir).flow().can_continue());
    FULL.store(false, Ordering::Relaxed);
    playing.update(1.1);
    playing.finish();
    assert_eq!(playing.save_status(), SaveStatus::Ready);
    assert!(playing.flow().can_continue());
    let reopened = game(&dir);
    assert_eq!(reopened.progress().unwrap().start.checkpoint.as_deref(), Some("platform"));
}

/// Progress whose retries ran out while the disk was full is written by a quit once there's room.
#[test]
fn a_quit_writes_progress_whose_retries_ran_out() {
    use game_flow::game::SaveStatus;
    use std::sync::atomic::{AtomicBool, Ordering};

    static FULL: AtomicBool = AtomicBool::new(true);
    let dir = Scratch::new("late-room");
    let store = progress_store(&dir.0, |path, bytes| {
        if FULL.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("full"));
        }
        std::fs::write(path, bytes)
    });
    let content = FlowContent { document: FlowDocument::from_ron(FLOW).unwrap(), registered: vec![] };
    let mut playing = Game::new(content, GameSetup { store: Some(store), ..GameSetup::default() }).unwrap();
    let mut combat = Combat::new(&playing.first_run()).unwrap();
    playing.command(FlowCommand::NewGame);
    combat.return_to_checkpoint("platform").unwrap();
    steps(&mut playing, &mut combat, 5);
    // Each trip to the background spends a try.
    for _ in 0..3 {
        playing.finish();
    }
    assert_eq!(playing.save_status(), SaveStatus::Failed);
    FULL.store(false, Ordering::Relaxed);
    playing.finish();
    assert_eq!(playing.save_status(), SaveStatus::Ready);
    assert_eq!(game(&dir).progress().unwrap().start.checkpoint.as_deref(), Some("platform"));
}
