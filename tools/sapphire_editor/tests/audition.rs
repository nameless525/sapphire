//! The audio pane's audition (M6 U12a), as a person uses it: on the offline mixer, so no test opens a device, and
//! on a cook of the test's own (`audition_cook`), which it replaces as a cook made elsewhere would. Each has a twin
//! of the same name in `scripts.rs`, driven by commands alone. A save's cook is the editor's own cooker's, with a
//! stand-in for the pipeline that writes that pack (`audition_cook::StandIn`). The mix desk's (M6 U12b) are last: its
//! meters and snapshot toggles, a storm's kept voices, and a device's audio beside the audition's, over live link.

mod audition_cook;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use audition_cook::{
    Audition as Content, BRIGHT_TAKE, DESK_SNAPSHOT, Device, OTHER_TAKE, SOUNDS, STEM, StandIn, TAKE,
    brightness_db, cue_text, desk_mix, kept, level_db, mix, music_level, picks, score, score_on,
    slow_motion_of, take_level_db,
};
use egui::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use sapphire_assets::cue::{Bus, Cue, SILENCE_DB};
use sapphire_audio::{BusLevel, OfflineOutput, ScoreAdded};
use sapphire_editor::audition::desk::{category_text, counts_text, level_text};
use sapphire_editor::audition::{Audition, FIRE_COUNT, FIRE_SEED, Reloaded};
use sapphire_editor::commands::Command;
use sapphire_editor::shell::Pane;
use sapphire_editor::{Editor, Options};
use sapphire_render::quality::TierId;
use sapphire_stage::audio::voice_caps;
use sapphire_time::Stopwatch;

/// A folder of this test's own, gone when it ends.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("sapphire_editor_audition_{name}_{}_{unique}", std::process::id()));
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

/// A 48 kHz frame count.
const fn frames(seconds: f32) -> usize {
    (seconds * 48_000.0) as usize
}

/// An editor looking under `content`'s root, its cook `content`'s, with the audio pane in front and an offline
/// audition in its slot.
fn on_audition(content: &Content) -> Harness<'static, Editor> {
    let mut editor = Editor::new(Options {
        file: None,
        content: Some(content.cook.clone()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.documents_mut().set_roots(vec![content.root.clone()]);
    editor.documents_mut().rescan().expect("a look");
    editor.set_audio_slot(Box::new(Audition::offline()));
    editor.run(Command::OpenPane(Pane::Audio)).expect("the pane");
    let mut harness = Harness::builder()
        .with_size((1400.0, 1400.0))
        .with_accessibility_check(false)
        .with_step_dt(0.5)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
    harness.run_steps(3);
    harness
}

fn audition<'h>(harness: &'h mut Harness<'static, Editor>) -> &'h mut Audition<OfflineOutput> {
    harness.state_mut().audio_slot::<Audition<OfflineOutput>>().expect("the offline audition")
}

fn run(harness: &mut Harness<'static, Editor>, command: Command) {
    harness.state_mut().run(command).unwrap_or_else(|error| panic!("{error}"));
}

/// How loud the audition plays over one time round the take, from a tenth of a second on: the same wherever in its
/// loop the voice is.
fn loop_level(harness: &mut Harness<'static, Editor>) -> f32 {
    let take = audition(harness).sound(SOUNDS[0]).expect("held").seconds;
    let samples = audition(harness).render(frames(0.1 + take));
    level_db(&samples, 2 * frames(0.1))
}

/// Plays the cue alone from now, by the pane's Stop and Play, and how loud it plays.
fn played_level(harness: &mut Harness<'static, Editor>) -> f32 {
    harness.get_by_label("Stop").click();
    harness.run_steps(1);
    harness.get_by_label("Play").click();
    harness.run_steps(1);
    loop_level(harness)
}

/// Clicks the list's row called `label`.
fn click_row(harness: &mut Harness<'static, Editor>, label: &str) {
    harness.get_all(By::new().role(Role::Button).label(label)).next().expect("the row").click();
    harness.run_steps(2);
}

/// The row's own: a cue edited (a property through its command) and saved plays edited once its cook lands, on the
/// offline mixer, 12 dB down as edited; "fire 20 times" lists twenty seeded picks, as the game's mixer picks them
/// from the cue's tree; the cue's parameter is flagged as nothing in the game setting it, and its slider moves the
/// playing voice's curve.
#[test]
fn an_edited_cue_auditions_as_cooked_and_fires_twenty_seeded_picks() {
    let dir = TestDir::new("edited");
    let content = Content::new(&dir.0);
    content.cook(&mix(false), &score(-12.0, 120.0), false);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    assert_eq!(harness.state().current().expect("opened").path(), content.cue);
    let _ = harness.get_by_label("nothing in the game sets it");
    let _ = harness.get_by_label("swell (a number)");

    harness.get_by_label(&format!("Fire {FIRE_COUNT} times")).click();
    harness.run_steps(2);
    let cue = Cue::from_document(&cue_text(-20.0, -12.0)).expect("the cue");
    let expected = picks(&cue, FIRE_SEED);
    let fired: Vec<Vec<_>> =
        audition(&mut harness).fired().iter().map(|fired| fired.sounds.clone()).collect();
    assert_eq!(fired, expected, "as the game's mixer picks from the tree");
    assert!(fired.iter().all(|sounds| sounds.len() == 1));
    let _ = harness.get_by_label(&format!("Fired {FIRE_COUNT} times on seed {FIRE_SEED}"));
    assert!(harness.query_by_label_contains(&format!("20: {}", expected[19][0])).is_some());
    // Fired again, with the first fire's looped voices ended first: the same picks, none refused.
    harness.get_by_label(&format!("Fire {FIRE_COUNT} times")).click();
    harness.run_steps(2);
    let again: Vec<Vec<_>> =
        audition(&mut harness).fired().iter().map(|fired| fired.sounds.clone()).collect();
    assert_eq!(again, expected, "the same cue lists the same picks each time");
    let voices = audition(&mut harness).mixer().expect("open").cue_voices(content.cue_id()).0;
    assert_eq!(voices, FIRE_COUNT, "the first fire's voices ended before the second's");

    let before = played_level(&mut harness);
    assert!(before > -60.0, "it plays: {before} dB");
    // Edited, saved and cooked by the editor's cooker: it plays 12 dB down once that cook lands.
    harness.state_mut().cook_with(Box::new(StandIn(content.clone())));
    for half in ["volume_db[0]", "volume_db[1]"] {
        run(&mut harness, Command::SetProperty { path: half.into(), value: "-32.0".into() });
    }
    run(&mut harness, Command::Save);
    harness.state_mut().finish_cooks();
    assert_eq!(harness.state().cooks_landed(), 1);
    harness.run_steps(1);
    let id = content.cue_id();
    assert_eq!(audition(&mut harness).cue(id).expect("read").volume_db, [-32.0, -32.0], "the cook's again");
    let after = played_level(&mut harness);
    assert!((after - before + 12.0).abs() < 0.5, "{before} dB, then {after} dB");

    // The slider, moved as a pointer or a screen reader moves it: `swell` at 0 takes its curve 12 dB down, on the
    // voice playing (`AuditionParameter` is its script twin).
    let following = audition(&mut harness).mixer().expect("open").stats().voices_following;
    assert_eq!(following, 1, "the voice follows its curve");
    harness.get_all(By::new().role(Role::Slider)).next().expect("swell's slider").set_value_accesskit(0.0);
    harness.run_steps(2);
    let swelled = loop_level(&mut harness);
    assert!((swelled - after + 12.0).abs() < 0.5, "{after} dB, then {swelled} dB");
    assert_eq!(audition(&mut harness).parameter("swell"), Some(0.0));
    harness.get_by_label("Stop").click();
    harness.run_steps(1);
    assert_eq!(audition(&mut harness).parameter("swell"), None, "a stop clears what the sliders set");

    // Played with the pane hidden behind another tab, the mixer still moves on with the editor's frames.
    run(&mut harness, Command::AuditionPlay);
    run(&mut harness, Command::OpenPane(Pane::Preview));
    harness.run_steps(1);
    assert!(harness.query_by_label("Play").is_none(), "the audio pane isn't drawn");
    let moved = audition(&mut harness).moved();
    harness.run_steps(2);
    let on = audition(&mut harness).moved() - moved;
    assert!((on - 0.5).abs() < 1e-6, "two frames, a quarter second each at most: {on}");
}

/// Reloads (M6 U4b's rule): a cue cooked again with its tree and curves unchanged goes on following, and the pane
/// says so; with its curve changed, its voice playing holds and stops following. A mix that doesn't build keeps the
/// last, and the pane says why. A cue a voice lines table names is a line's, and its take streams; until then it's an
/// effect's, held whole.
#[test]
fn a_reloaded_cue_follows_or_holds_and_a_broken_mix_keeps_the_last() {
    let dir = TestDir::new("reloaded");
    let content = Content::new(&dir.0);
    let drone = score(-12.0, 120.0);
    content.cook(&mix(false), &drone, false);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    assert!(
        harness.get_all(By::new().label_contains("held whole, an effect's")).count() >= 1,
        "each sound says so"
    );
    run(&mut harness, Command::AuditionPlay);
    let id = content.cue_id();

    fs::write(&content.cue, cue_text(-26.0, -12.0)).expect("someone's save");
    content.cook(&mix(false), &drone, false);
    harness.run_steps(3);
    assert_eq!(audition(&mut harness).reloaded(id), Some(Reloaded::Following));
    let _ = harness.get_by_label("Reloaded: its voices playing go on following");
    assert_eq!(audition(&mut harness).mixer().expect("open").stats().voices_following, 1);
    // Played again with no stop: every voice of it follows the cue as it is, so Play itself clears what was said.
    harness.get_by_label("Play").click();
    harness.run_steps(1);
    assert_eq!(audition(&mut harness).mixer().expect("open").cue_voices(id), (2, 2));
    assert_eq!(audition(&mut harness).reloaded(id), None, "Play's own clear");

    // Stopped, then changed: no voice of it plays, though the mixer's count is as of its last frame.
    run(&mut harness, Command::AuditionStop);
    fs::write(&content.cue, cue_text(-26.0, -6.0)).expect("someone's save");
    content.cook(&mix(false), &drone, false);
    harness.run_steps(3);
    assert_eq!(audition(&mut harness).reloaded(id), Some(Reloaded::Quiet));
    assert!(harness.query_by_label_contains("Reloaded").is_none(), "nothing plays to follow or hold");
    run(&mut harness, Command::AuditionPlay);

    fs::write(&content.cue, cue_text(-26.0, -12.0)).expect("someone's save");
    content.cook(&mix(false), &drone, false);
    harness.run_steps(3);
    assert_eq!(audition(&mut harness).reloaded(id), Some(Reloaded::Holding));
    let _ = harness.get_by_label("Reloaded with a changed tree or curves: its voices playing are holding");
    // Its own voice, as the voices are now: the one the stop ended has gone from them.
    let voices = audition(&mut harness).mixer().expect("open").cue_voices(id);
    assert_eq!(voices, (1, 0), "playing, and holding");

    // Played again with no stop: the holding voice plays on beside the new one, and the pane still says so.
    harness.get_by_label("Play").click();
    harness.run_steps(1);
    assert_eq!(audition(&mut harness).mixer().expect("open").cue_voices(id), (2, 1));
    assert_eq!(audition(&mut harness).reloaded(id), Some(Reloaded::Holding), "a voice the reload saw plays");
    assert!(harness.query_by_label_contains("its voices playing are holding").is_some());
    // Fired: it ends what played first, so every voice follows, and Fire itself clears what was said.
    harness.get_by_label(&format!("Fire {FIRE_COUNT} times")).click();
    // One frame runs the click's command after the pane has drawn; the next draws what it did.
    harness.run_steps(2);
    let voices = audition(&mut harness).mixer().expect("open").cue_voices(id);
    assert_eq!(voices, (FIRE_COUNT, FIRE_COUNT));
    assert_eq!(audition(&mut harness).reloaded(id), None, "Fire's own clear");
    assert!(harness.query_by_label_contains("holding").is_none(), "its voices follow");
    // Stop's clear, apart: a holding reload, then a stop.
    fs::write(&content.cue, cue_text(-26.0, -6.0)).expect("someone's save");
    content.cook(&mix(false), &drone, false);
    harness.run_steps(3);
    assert_eq!(audition(&mut harness).reloaded(id), Some(Reloaded::Holding));
    harness.get_by_label("Stop").click();
    harness.run_steps(1);
    assert_eq!(audition(&mut harness).reloaded(id), None, "Stop's clear");

    content.cook(&mix(true), &drone, false);
    harness.run_steps(3);
    let problem = audition(&mut harness).mix_problem().expect("refused").to_owned();
    assert!(problem.contains("the last"), "{problem}");
    assert_eq!(audition(&mut harness).mix(), Some(&mix(false)), "the last plays on");
    assert!(harness.query_by_label_contains("Mix: ").is_some());

    content.cook(&mix(false), &drone, true);
    harness.run_steps(3);
    assert!(audition(&mut harness).mix_problem().is_none(), "the mix builds again");
    assert!(
        harness.get_all(By::new().label_contains("streamed, a voice line's")).count() >= 1,
        "each sound says so"
    );
}

#[test]
fn an_unknown_phase_never_replaces_the_audition_request() {
    let dir = TestDir::new("score_phase");
    let content = Content::new(&dir.0);
    let mut drone = score(-12.0, 120.0);
    content.cook(&mix(false), &drone, false);
    let mut harness = on_audition(&content);
    let ask = |phase: &str| Command::AuditionMusic { score: content.score.clone(), phase: phase.into() };
    let why = harness.state_mut().run(ask("runing")).expect_err("misspelling");
    assert!(why.contains("runing") && why.contains("running"), "{why}");
    assert!(audition(&mut harness).sound(STEM).is_none());

    run(&mut harness, ask("running"));
    harness.run_steps(2);
    assert!(harness.state_mut().run(ask("gone")).is_err());
    drone.phases[0].name = "walking".into();
    content.cook(&mix(false), &drone, false);
    harness.run_steps(3);
    let why = harness.state_mut().run(ask("running")).expect_err("removed phase");
    assert!(why.contains("running") && why.contains("walking"), "{why}");
    let mixer = audition(&mut harness).mixer().expect("offline");
    assert!(mixer.music_holds(STEM));
    assert_eq!(mixer.stats().music_unknown_phases, 0);

    run(&mut harness, ask("walking"));
    harness.run_steps(2);
    let mixer = audition(&mut harness).mixer().expect("offline");
    assert!(mixer.music_holds(STEM));
    assert_eq!(mixer.stats().music_unknown_phases, 0);
}

/// A score saved as it plays (M6 U9's swap): its volume changed plays on in place, and the pane says so; its tempo
/// changed restarts it.
#[test]
fn a_score_saved_as_it_plays_swaps_in_place_or_restarts() {
    let dir = TestDir::new("score");
    let content = Content::new(&dir.0);
    content.cook(&mix(false), &score(-12.0, 120.0), false);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "music");
    let _ = harness.get_by_label("Scores in the cook");
    harness.get_all(By::new().label("running")).next().expect("the phase").click();
    harness.run_steps(2);
    let _ = audition(&mut harness).render(frames(0.2));
    harness.run_steps(1);

    content.cook(&mix(false), &score(-9.0, 120.0), false);
    harness.run_steps(3);
    assert_eq!(audition(&mut harness).score_added(), Some(ScoreAdded::InPlace));
    let _ = harness.get_by_label("Reloaded in place: the music plays on");

    content.cook(&mix(false), &score(-9.0, 90.0), false);
    harness.run_steps(3);
    assert_eq!(audition(&mut harness).score_added(), Some(ScoreAdded::Restarted));
    let _ = harness.get_by_label_contains("Reloaded, restarted");
}

/// A cook that changes nothing of the score playing leaves it be, though the cue picked before holds the stem's sound
/// another way; one that recooks a stem's sound restarts it (a playing stem holds the sound it started with), and
/// it's heard on the new take, as the pane says. A streamed stem is never decoded whole.
#[test]
fn a_stem_recooked_as_its_score_plays_restarts_it() {
    let dir = TestDir::new("stem");
    let content = Content::new(&dir.0);
    let drone = score(-12.0, 120.0);
    content.cook(&mix(false), &drone, false);
    let mut harness = on_audition(&content);
    // `swell` read first, its takes held whole as an effect's; the stem is the score's own.
    click_row(&mut harness, "swell");
    click_row(&mut harness, "music");
    harness.get_all(By::new().label("running")).next().expect("the phase").click();
    harness.run_steps(2);
    let stem = audition(&mut harness).sound(STEM).expect("held").clone();
    assert_eq!(stem.holding, sapphire_audio::Holding::Streamed, "a stem of {} s streams", stem.seconds);
    assert!(stem.waveform.is_empty() && stem.seconds > 2.0, "its length from its frames, nothing decoded");

    // Moved on past the editor's own clock from here, so its frames move it no further.
    let mut clock = 1.0e6;
    let before = music_level(audition(&mut harness), &mut clock, 1.0, 4.0);

    content.cook(&mix(false), &drone, false);
    harness.run_steps(3);
    assert_eq!(audition(&mut harness).score_added(), None, "the same score: nothing to swap");
    assert!(!audition(&mut harness).stem_recooked(), "the same bytes aren't recooked");

    content.cook_with_take(&mix(false), &drone, false, OTHER_TAKE);
    harness.run_steps(3);
    assert!(audition(&mut harness).stem_recooked());
    assert_eq!(audition(&mut harness).score_added(), Some(ScoreAdded::Restarted));
    let _ = harness.get_by_label("Reloaded, restarted: a stem's sound was recooked");
    let after = music_level(audition(&mut harness), &mut clock, 2.0, 4.0);
    let takes = take_level_db(OTHER_TAKE) - take_level_db(TAKE);
    assert!(takes.abs() > 1.0, "the takes play {takes} dB apart");
    assert!(
        (after - before - takes).abs() < 0.6,
        "{before} dB, then {after} dB: the takes are {takes} dB apart"
    );
    // The old take looping on would leave the level where it was.
    assert!((after - before).abs() > 1.0, "{before} dB, then {after} dB: the new take is heard");
}

/// The rule one use over everything held makes (M6 U12b, carried N1), as the stage's load holds sounds: a sound an
/// effect and a stem share (`swell`'s take, the score's stem too) is held whole, an effect's, though a stem of its
/// length alone streams. It settles U12a's "a sound held two ways": it's held one way, the effect's.
#[test]
fn a_sound_an_effect_and_a_stem_share_is_held_whole() {
    let dir = TestDir::new("shared");
    let content = Content::new(&dir.0);
    content.cook(&mix(false), &score_on(SOUNDS[0], -12.0, 120.0), false);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    click_row(&mut harness, "music");
    harness.get_all(By::new().label("running")).next().expect("the phase").click();
    harness.run_steps(2);
    let shared = audition(&mut harness).sound(SOUNDS[0]).expect("held").clone();
    let whole = sapphire_audio::Holding::Whole(sapphire_audio::WholeBecause::Effect);
    assert_eq!(shared.holding, whole, "a stem of {} s an effect shares", shared.seconds);
    assert!(audition(&mut harness).sound(STEM).is_none(), "the score names no other");
}

/// A looped cue a cooked zone's bed names is a zone's (line 29's review of M6 U12b), as the game holds it: its
/// 3 s take streams as the zone's loop, and the pane says so, where with no zone it's an effect's, held whole.
#[test]
fn a_looped_cue_a_cooked_zone_names_streams_as_its_loop() {
    let dir = TestDir::new("zone");
    let content = Content::new(&dir.0);
    content.cook_in_a_zone(&mix(false), &score(-12.0, 120.0));
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    let held = audition(&mut harness).sound(SOUNDS[0]).expect("held").clone();
    assert_eq!(held.holding, sapphire_audio::Holding::Streamed, "a zone's loop of {} s", held.seconds);
    assert!(
        harness.get_all(By::new().label_contains("streamed, a zone's loop")).count() >= 1,
        "the pane says so"
    );
    assert!(harness.query_by_label_contains("held whole, an effect's").is_none());
}

/// Renders exactly `loops` times round the take more, then reads the effects bus's meter, and how loud the last
/// loop rendered: read at the same place in the loop each time, so two readings differ by the bus's gain alone, and
/// a whole loop's level is the same wherever in the loop it starts.
fn sfx_level_after(harness: &mut Harness<'static, Editor>, loops: usize) -> (BusLevel, f32) {
    let take = audition(harness).sound(SOUNDS[0]).expect("held").seconds;
    let frames = (take * 48_000.0).round() as usize;
    let mut rendered = Vec::new();
    for _ in 0..loops {
        // The meter's peak taken before the last loop, so it's that loop's.
        let _ = audition(harness).mixer().expect("open").bus_level(Bus::Sfx.index());
        rendered = audition(harness).render(frames);
    }
    let level = audition(harness).mixer().expect("open").bus_level(Bus::Sfx.index()).expect("metered");
    (level, level_db(&rendered, 0))
}

/// The row's desk (M6 U12b): each bus's meter shown as the mixer reads it, and a snapshot toggled on the desk moves
/// its bus by its own offset, read at the same place in the cue's loop: `desk` 6 dB down on the effects bus (within
/// 0.1 dB), `pause` silent, and both back. That a meter reads a tone's level is `sapphire_audio`'s `desk.rs` (within
/// 0.1 dB of the rendered RMS); that it changes no sample, its unit test and the mixer's pinned levels.
#[test]
fn a_snapshot_toggled_on_the_desk_moves_its_buses_by_its_offsets() {
    let dir = TestDir::new("desk_snapshot");
    let content = Content::new(&dir.0);
    content.cook(&desk_mix(), &score(-12.0, 120.0), false);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    harness.get_by_label("Play").click();
    harness.run_steps(2);
    let (before, before_heard) = sfx_level_after(&mut harness, 2);
    assert!(before.rms_db > SILENCE_DB + 10.0, "{before:?}");
    harness.run_steps(1);
    // As the frame's own update read it: its peak is the loudest since the last read, so here, nothing rendered
    // between, the RMS alone.
    let shown = audition(&mut harness).mixer().expect("open").bus_level(Bus::Sfx.index());
    let _ = harness.get_by_label(&format!("sfx: {}", level_text(shown)));
    let _ = harness.get_by_label("music: silent");

    harness.get_by_label(DESK_SNAPSHOT).click();
    harness.run_steps(4);
    assert_eq!(audition(&mut harness).snapshots().collect::<Vec<_>>(), [DESK_SNAPSHOT]);
    let (down, down_heard) = sfx_level_after(&mut harness, 2);
    assert!((down.rms_db - before.rms_db + 6.0).abs() < 0.1, "{before:?}, then {down:?}");
    assert!(
        (down_heard - before_heard + 6.0).abs() < 0.1,
        "rendered {before_heard} dB, then {down_heard} dB"
    );
    assert!((down.peak_db - before.peak_db + 6.0).abs() < 0.1, "{before:?}, then {down:?}");

    harness.get_by_label(DESK_SNAPSHOT).click();
    harness.get_by_label("pause").click();
    harness.run_steps(4);
    let (paused, _) = sfx_level_after(&mut harness, 1);
    assert_eq!(paused, BusLevel::SILENT, "a paused bus");
    harness.run_steps(1);
    let _ = harness.get_by_label("sfx: silent");

    harness.get_by_label("pause").click();
    // Two seconds: ten of the pause's release time constants.
    harness.run_steps(8);
    assert_eq!(audition(&mut harness).snapshots().count(), 0);
    // The pause held the voice where it was, so the loop's place has moved: its peak over a whole loop is the same.
    let (back, back_heard) = sfx_level_after(&mut harness, 2);
    assert!((back.peak_db - before.peak_db).abs() < 0.1, "{before:?}, then {back:?}");
    assert!((back_heard - before_heard).abs() < 0.1, "rendered {before_heard} dB, then {back_heard} dB");
}

/// The desk's `slow_motion`, which the world's clock drives rather than its name: toggled on, the audition's world
/// clock slows to its floor, so the snapshot is wholly in, the effects bus closes to 900 Hz and bends to 0.75 (the
/// shipped mix's numbers), and a bright cue is heard far darker; toggled off, all of it back.
#[test]
fn slow_motion_toggled_on_the_desk_is_heard() {
    let dir = TestDir::new("desk_slow");
    let content = Content::new(&dir.0);
    content.cook_with_take(&mix(false), &score(-12.0, 120.0), false, BRIGHT_TAKE);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    harness.get_by_label("Play").click();
    harness.run_steps(2);
    let take = audition(&mut harness).sound(SOUNDS[0]).expect("held").seconds;
    let before = brightness_db(&audition(&mut harness).render(frames(take)));
    assert_eq!(slow_motion_of(audition(&mut harness)), [0.0, f32::INFINITY, 1.0], "out");

    harness.get_by_label("slow_motion").click();
    harness.run_steps(4);
    let [depth, low_pass, pitch] = slow_motion_of(audition(&mut harness));
    assert!(depth > 0.999, "wholly in: {depth}");
    assert!((low_pass - 900.0).abs() < 1.0 && (pitch - 0.75).abs() < 1e-3, "{low_pass} Hz, {pitch}");
    let _ = audition(&mut harness).render(frames(0.5));
    let slowed = brightness_db(&audition(&mut harness).render(frames(take)));
    assert!(slowed < before - 6.0, "{before} dB, then {slowed} dB");

    harness.get_by_label("slow_motion").click();
    harness.run_steps(8);
    let [depth, low_pass, pitch] = slow_motion_of(audition(&mut harness));
    assert!(
        depth < 1e-3 && low_pass > 19_000.0 && (pitch - 1.0).abs() < 1e-3,
        "{depth}, {low_pass} Hz, {pitch}"
    );
    let _ = audition(&mut harness).render(frames(0.5));
    let back = brightness_db(&audition(&mut harness).render(frames(take)));
    assert!((back - before).abs() < 0.3, "{before} dB, then {back} dB");
}

#[test]
fn the_desk_follows_the_recooked_snapshot_driver() {
    use sapphire_assets::mix::SnapshotDriver;

    let dir = TestDir::new("recooked_slow");
    let content = Content::new(&dir.0);
    let mut desk = mix(false);
    let drone = score(-12.0, 120.0);
    content.cook(&desk, &drone, false);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    let toggle = || Command::AuditionSnapshot { name: "slow_motion".into(), on: true };
    run(&mut harness, toggle());
    for driver in [
        SnapshotDriver::WorldTimeScale { floor: 0.05 },
        SnapshotDriver::WorldTimeScale { floor: 0.8 },
        SnapshotDriver::Asked,
    ] {
        desk.snapshots.iter_mut().find(|s| s.name == "slow_motion").expect("slow motion").driver = driver;
        content.cook(&desk, &drone, false);
        run(&mut harness, Command::AuditionPlay);
        harness.run_steps(4);
        let [depth, cutoff, pitch] = slow_motion_of(audition(&mut harness));
        assert!(
            depth > 0.999 && (cutoff - 900.0).abs() < 1.0 && (pitch - 0.75).abs() < 1e-3,
            "{depth}, {cutoff} Hz, {pitch}"
        );
    }
    content.cook(&mix(true), &drone, false);
    harness.run_steps(4);
    assert!(audition(&mut harness).mix_problem().is_some());
    assert!(slow_motion_of(audition(&mut harness))[0] > 0.999);

    desk.snapshots.retain(|s| s.name != "slow_motion");
    content.cook(&desk, &drone, false);
    harness.run_steps(4);
    assert_eq!(audition(&mut harness).snapshots().count(), 0);
    assert!(harness.state_mut().run(toggle()).is_err());
}

/// The row's "what's playing": a storm of 200 starts of the cue under Mobile-Low's caps lists the voices U3 keeps
/// (24 real, 128 virtual, the rest refused), as the game's mixer keeps them on the mock, one row each; the desk's
/// counts are the mixer's stats, by category too.
#[test]
fn whats_playing_lists_a_storms_kept_voices_and_the_counts_are_the_stats() {
    let dir = TestDir::new("desk_storm");
    let content = Content::new(&dir.0);
    content.cook(&mix(false), &score(-12.0, 120.0), false);
    let mut harness = on_audition(&content);
    click_row(&mut harness, "swell");
    run(&mut harness, Command::AuditionStorm { count: 200, tier: "mobile-low".to_owned() });
    harness.run_steps(1);
    let caps = voice_caps(TierId::MobileLow);
    let cue = Cue::from_document(&cue_text(-20.0, -12.0)).expect("the cue");
    let mixer = audition(&mut harness).mixer().expect("open");
    let listed: Vec<bool> = mixer.playing().map(|voice| voice.real).collect();
    assert_eq!(listed, kept(&cue, 200, caps), "as U3 keeps them");
    assert_eq!(listed.iter().filter(|real| **real).count(), usize::from(caps.real));
    assert_eq!(listed.iter().filter(|real| !**real).count(), usize::from(caps.virtual_voices));
    let (counts, stats) = (mixer.voice_counts(), mixer.stats());
    assert_eq!(counts.real.iter().sum::<u32>() + counts.ending, stats.voices);
    assert_eq!(counts.virtual_voices.iter().sum::<u32>(), stats.virtual_voices);
    assert_eq!(counts.real[Bus::Sfx.index()], u32::from(caps.real));
    let counted = format!("Voices: {}", counts_text(&counts, stats.streams.open));
    let sfx = category_text(&counts, Bus::Sfx);
    let _ = harness.get_by_label(&counted);
    let _ = harness.get_by_label(&sfx);
    let _ = harness.get_by_label(&format!("What's playing: {} voices", listed.len()));
    let rows = harness.query_all_by_label_contains("swell on sfx: ").count();
    assert_eq!(rows, listed.len(), "a row a voice");

    // Stopped, the storm's caps go with it: the next storm keeps Desktop-High's.
    harness.get_by_label("Stop").click();
    harness.run_steps(1);
    run(&mut harness, Command::AuditionStorm { count: 200, tier: "desktop-high".to_owned() });
    let mixer = audition(&mut harness).mixer().expect("open");
    assert_eq!(mixer.playing().filter(|voice| voice.real).count(), 64);
    let refused = harness.state_mut().run(Command::AuditionStorm { count: 5, tier: "console".to_owned() });
    assert!(refused.is_err_and(|why| why.contains("mobile-low")));
}

/// The row's link: the desk's toggle follows a device's audio over live link and shows its bus levels and what it
/// plays beside the audition's; untoggled, the device's figures go.
#[test]
fn the_desk_shows_a_devices_audio_beside_the_auditions() {
    let dir = TestDir::new("desk_device");
    let content = Content::new(&dir.0);
    content.cook(&mix(false), &score(-12.0, 120.0), false);
    let device = Device::start(content.cue_id(), -14.0);
    let mut harness = on_audition(&content);
    run(&mut harness, Command::Link(device.address.to_string()));
    click_row(&mut harness, "swell");
    harness.get_by_label("The device's beside it").click();
    harness.run_steps(1);
    assert!(harness.state().link().audio_watched());
    let shown = format!("device sfx: {}", level_text(Some(BusLevel { peak_db: -11.0, rms_db: -14.0 })));
    let started = Stopwatch::start();
    while harness.query_by_label(&shown).is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "never showed the device's: {:?}, {:?}",
            harness.state().link().device_audio(),
            harness.state().link().audio_trouble()
        );
        harness.run_steps(1);
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = harness.get_by_label("device music: silent");
    let _ = harness.get_by_label("What the device plays: 1 voices");

    harness.get_by_label("The device's beside it").click();
    harness.run_steps(2);
    assert!(!harness.state().link().audio_watched());
    assert!(harness.query_by_label(&shown).is_none(), "its figures go");
    drop(device);
}
