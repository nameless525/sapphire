//! The simulation beside the renderer (m2-plan D2): `--replay` and `--record` in the real app, against
//! the same run with nothing beside it. A driver that changes a thread's float state, or a step that
//! leans on anything the renderer touches, shows here and nowhere else.
//!
//! Refusals come before any GPU work, so those run everywhere. The runs that draw need a GPU and cooked
//! content, so they're `#[ignore]`d: `cargo xtask content`, then
//! `cargo test -p sapphire_sandbox --test replays -- --ignored --test-threads=1`. CI's `App tests` job
//! runs them on lavapipe.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sapphire_gameplay::replay::{
    ARCHITECTURE, ChecksumFile, FORMAT_VERSION, Played, Player, RecordedTrail, Recording, Replay, SCENARIOS,
    checksums_file_name, find_script,
};
use sapphire_gameplay::{ActorActions, ActorId, Buttons, TickActions};

/// A directory of this test's own, gone when it ends.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sapphire_sandbox_replays_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn text(&self, name: &str) -> String {
        self.path(name).to_str().expect("a UTF-8 temp path").to_owned()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent).expect("apps/<app>").to_owned()
}

fn sandbox(args: &[&str], content: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"))
        .args(args)
        .env("SAPPHIRE_LOG", "info")
        .env_remove("RUST_LOG")
        .env("SAPPHIRE_CONTENT_DIR", content)
        .output()
        .expect("the sandbox starts")
}

fn log_of(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stderr), String::from_utf8_lossy(&output.stdout))
}

/// The melee scenario on the sweep script, as a headless recording does it.
/// `melee-sweep`'s actions on `tick`, from its document.
fn melee_sweep(tick: u64, cast: &[ActorId]) -> TickActions {
    find_script("melee-sweep").expect("listed").actions(tick, cast)
}

fn record(ticks: u32, source: impl Fn(u64, &[ActorId]) -> TickActions) -> (Replay, Played) {
    let scenario = &SCENARIOS[0];
    let mut recording = Recording::new(scenario, scenario.config).expect("sets up");
    let mut source = source;
    for _ in 0..ticks {
        recording.step(&mut source).expect("short");
    }
    recording.finish()
}

/// Plays a replay's bytes with nothing beside it, on the scenarios the app plays, whose kinds' scripts are
/// bound: the ward's boss's, which `ward-court` names.
fn headless(bytes: &[u8]) -> Played {
    let scenarios = &game_combat::combat::SCENARIOS;
    let mut player = Player::new(Replay::decode(bytes).expect("reads"), scenarios).expect("starts");
    player.run_to_end();
    player.finish()
}

/// A replay and its checksums, from a headless run, in a directory as `tests/replays/` lays them out.
fn suite_of(temp: &Temp, name: &str, replay: &Replay, played: &Played) -> Vec<u8> {
    let bytes = replay.encode();
    fs::write(temp.path(&format!("{name}.sreplay")), &bytes).expect("writes");
    let mut file = ChecksumFile::new(ARCHITECTURE);
    file.set(name, RecordedTrail::from_trail(&played.trail));
    fs::write(temp.path(&checksums_file_name(ARCHITECTURE)), file.to_text()).expect("writes");
    bytes
}

/// Asserts the run failed as it started, with a message holding each of `parts`, and drew nothing.
fn assert_refused(output: &Output, capture: &Path, parts: &[&str]) {
    let log = log_of(output);
    assert!(!output.status.success(), "it exited with {}:\n{log}", output.status);
    let failure = log.lines().find(|line| line.contains("app initialization failed"));
    let failure = failure.unwrap_or_else(|| panic!("its start didn't fail:\n{log}"));
    for part in parts {
        assert!(failure.contains(part), "the failure doesn't say {part:?}:\n{log}");
    }
    assert!(!log.contains("panicked"), "{log}");
    assert!(!capture.exists(), "no capture from a run it refused");
}

/// Every row fails before the GPU: their content directory doesn't exist, and a good file would fail
/// on that later and differently.
#[test]
fn a_replay_that_cant_run_is_refused_before_any_gpu_work() {
    let temp = Temp::new("refused");
    let capture = temp.path("never.png");
    let no_content = temp.path("no-such-content");
    let run = |extra: &[&str]| {
        let capture = capture.to_str().expect("UTF-8");
        let args = [&["--capture", capture, "--size", "16x16"], extra].concat();
        sandbox(&args, &no_content)
    };

    let missing = temp.text("missing.sreplay");
    assert_refused(&run(&["--replay", &missing]), &capture, &["--replay", "missing.sreplay"]);

    let garbage = temp.path("garbage.sreplay");
    fs::write(&garbage, b"not a replay").expect("writes");
    assert_refused(&run(&["--replay", &temp.text("garbage.sreplay")]), &capture, &["isn't a replay file"]);

    // A later format: the version is read before anything that may have moved.
    let (replay, played) = record(30, melee_sweep);
    let bytes = suite_of(&temp, "good", &replay, &played);
    let later = temp.path("later.sreplay");
    let mut newer = bytes.clone();
    newer[8] = FORMAT_VERSION as u8 + 1;
    fs::write(&later, &newer).expect("writes");
    assert_refused(
        &run(&["--replay", &temp.text("later.sreplay")]),
        &capture,
        &[&format!("version {}", FORMAT_VERSION + 1), "record it again"],
    );

    // A move that changed since it was recorded.
    let mut moved = replay.clone();
    moved.set_tables_hash(replay.tables_hash() ^ 1);
    fs::write(temp.path("moved.sreplay"), moved.encode()).expect("writes");
    assert_refused(&run(&["--replay", &temp.text("moved.sreplay")]), &capture, &["re-record", "--update"]);

    // Past its end, and with frames starting before tick 0.
    let good = temp.text("good.sreplay");
    let past = run(&["--replay", &good, "--capture-ticks", "31"]);
    assert_refused(&past, &capture, &["past the replay's end", "tick 30"]);
    let before = run(&["--replay", &good, "--capture-frames", "32", "--capture-step", "1"]);
    assert_refused(&before, &capture, &["start before tick 0"]);

    // The checksums beside it don't read.
    fs::write(temp.path(&checksums_file_name(ARCHITECTURE)), "not checksums\n").expect("writes");
    assert_refused(&run(&["--replay", &good]), &capture, &["checksums.", "line 1"]);

    // The arena plays only its own scenario's fights: another's actors aren't standing in the square.
    fs::remove_file(temp.path(&checksums_file_name(ARCHITECTURE))).expect("there");
    let elsewhere = run(&["--arena", "--replay", &good]);
    assert_refused(&elsewhere, &capture, &["--arena", "arena's colliders", "`melee`"]);

    // A fight with no file plays a script it has, and fights only in the arena.
    let bad_fight = run(&["--arena", "--fight", "--script", "none"]);
    assert_refused(&bad_fight, &capture, &["no script `none`", "fight-back"]);
    assert_refused(&run(&["--fight", "--script", "idle"]), &capture, &["--fight", "--arena"]);

    // What a recording can get wrong.
    let out = temp.text("recorded.sreplay");
    let bad_scenario = run(&["--record", &out, "--scenario", "none", "--script", "idle"]);
    assert_refused(&bad_scenario, &capture, &["no scenario `none`", "melee"]);
    let bad_script = run(&["--record", &out, "--scenario", "melee", "--script", "none"]);
    assert_refused(&bad_script, &capture, &["no script `none`", "melee-sweep"]);
    assert!(!temp.path("recorded.sreplay").exists());
    let taken = run(&["--record", &good, "--scenario", "melee", "--script", "idle"]);
    assert_refused(&taken, &capture, &["exists", "delete it first"]);
    assert_eq!(fs::read(temp.path("good.sreplay")).expect("there"), bytes);
    let nowhere = temp.text("no-such-directory/recorded.sreplay");
    let unwritable = run(&["--record", &nowhere, "--scenario", "melee", "--script", "idle"]);
    assert_refused(&unwritable, &capture, &["directory doesn't exist"]);
}

/// The cheapest frames the renderer draws: the renderer is beside the simulation here, not under test.
/// A `dev` build keeps off the file system and the default live link port, which others may hold.
const PINS: [&str; 13] = [
    "--size",
    "64x36",
    "--aa",
    "msaa",
    "--shadows",
    "off",
    "--fog",
    "off",
    "--plain-sky",
    "--plain-post",
    "--no-hot-reload",
    "--live-link",
    "off",
];

fn content() -> PathBuf {
    workspace().join("target").join("content").join("desktop")
}

fn run_app(args: &[&str]) -> Output {
    sandbox(&[args, &PINS].concat(), &content())
}

fn assert_reached(output: &Output, ticks: u32, end: u64) {
    let log = log_of(output);
    assert!(output.status.success(), "it exited with {}:\n{log}", output.status);
    let line = log.lines().find(|line| line.contains("replay reached its recorded checksums"));
    let line = line.unwrap_or_else(|| panic!("no replay line in its log:\n{log}"));
    for part in [format!("ticks={ticks}"), format!("checksum={end:016x}"), "allocations=0".to_owned()] {
        assert!(line.contains(&part), "{part} isn't in: {line}");
    }
}

/// The property: every tick drawn, with the renderer and its driver on this thread between steps, and
/// the app reaches each of a headless run's checksums. The app compares them itself, per tick, against
/// a file a headless run wrote.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_capture_beside_the_renderer_reaches_the_headless_checksums() {
    let temp = Temp::new("capture");
    let (replay, _) = record(120, melee_sweep);
    let played = headless(&replay.encode());
    suite_of(&temp, "duel", &replay, &played);

    let capture = temp.path("drawn.png");
    let output = run_app(&[
        "--capture",
        capture.to_str().expect("UTF-8"),
        "--capture-frames",
        "120",
        "--capture-step",
        "1",
        "--replay",
        &temp.text("duel.sreplay"),
    ]);
    assert_reached(&output, 120, played.trail.end());
    assert!(capture.exists());
}

/// The views of a fight (M2 T1) look at every tick of it, through the facade, and the fight is the same
/// one: the app compares each checksum with a headless run's, and each view's lines reach the frame.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn the_combat_views_change_nothing_the_checksums_see() {
    let temp = Temp::new("views");
    let (replay, _) = record(120, melee_sweep);
    let played = headless(&replay.encode());
    suite_of(&temp, "duel", &replay, &played);

    let capture = temp.path("drawn.png");
    let output = run_app(&[
        "--capture",
        capture.to_str().expect("UTF-8"),
        "--capture-frames",
        "120",
        "--capture-step",
        "1",
        "--replay",
        &temp.text("duel.sreplay"),
        "--debug-draw",
        "combat",
    ]);
    assert_reached(&output, 120, played.trail.end());
    assert!(capture.exists());
}

/// The arena's replay in the arena, as a golden scene plays it, from the committed file: the app stands
/// its character on the actor and reaches the checksum the headless runner reaches.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn the_arena_plays_its_committed_replay() {
    let replay = workspace().join("tests").join("replays").join("arena-walk.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let temp = Temp::new("arena");
    let capture = temp.path("drawn.png");
    let output = run_app(&[
        "--capture",
        capture.to_str().expect("UTF-8"),
        "--arena",
        "--replay",
        replay.to_str().expect("UTF-8"),
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "{log}");
    assert!(log.contains("allocations=0"), "{log}");
    assert!(capture.exists(), "{log}");
}

/// Animation levels and jobs (M5 C1) change nothing the simulation sees: the arena's skirmish and its waves,
/// posed in jobs and less often far off and not at all out of sight, reach the headless run's checksum with no
/// allocation in a step, as they do with every fighter posed every frame one after another.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn animation_levels_change_nothing_the_checksums_see() {
    let temp = Temp::new("levels");
    for name in ["arena-skirmish", "arena-waves"] {
        let replay = workspace().join("tests").join("replays").join(format!("{name}.sreplay"));
        let played = headless(&fs::read(&replay).expect("committed"));
        for (levels, jobs) in [("on", "on"), ("off", "off")] {
            let capture = temp.path(&format!("{name}-{levels}.png"));
            let output = run_app(&[
                "--capture",
                capture.to_str().expect("UTF-8"),
                "--arena",
                "--replay",
                replay.to_str().expect("UTF-8"),
                "--anim-levels",
                levels,
                "--anim-jobs",
                jobs,
            ]);
            let log = log_of(&output);
            assert!(output.status.success(), "{name}, levels {levels}: {log}");
            assert!(
                log.contains(&format!("checksum={:016x}", played.trail.end())),
                "{name}, levels {levels}: {log}"
            );
            assert!(log.contains("allocations=0"), "{name}, levels {levels}: {log}");
            assert!(capture.exists(), "{log}");
        }
    }
}

/// A replay that goes between zones (M3 W4), in the arena, as its goldens play it: each trip holds the fight
/// under the wipe while the next zone comes in, and every tick reaches the headless run's checksum, with no
/// allocation in a fixed step. A bench plays it to its end, however long the loads held it, and so does a
/// capture of its end, whose held steps draw the frames a trip waits on (M3 Z2: it never ended before).
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn the_arena_goes_between_zones_and_reaches_its_checksums() {
    let replay = workspace().join("tests").join("replays").join("zone-trip.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let output = run_app(&[
        "--bench",
        "1",
        "--draw-every",
        "8",
        "--size",
        "64x36",
        "--arena",
        "--replay",
        replay.to_str().expect("UTF-8"),
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "{log}");
    assert!(log.contains("allocations=0"), "{log}");
    let arrivals = log.lines().filter(|line| line.contains("arrived in a zone")).count();
    assert_eq!(arrivals, 5, "each entry a trip: {log}");
    assert!(!log.contains("a trip went wrong"), "{log}");

    let temp = Temp::new("zone_trip_end");
    let capture = temp.path("end.png");
    let output = run_app(&[
        "--capture",
        capture.to_str().expect("UTF-8"),
        "--size",
        "64x36",
        "--arena",
        "--replay",
        replay.to_str().expect("UTF-8"),
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "{log}");
    assert_eq!(log.lines().filter(|line| line.contains("arrived in a zone")).count(), 5, "{log}");
    assert!(capture.exists(), "{log}");
}

/// A zone's ambient characters (M5 C10) are presentation alone: `zone-trip`'s replay, whose trips stand it in the
/// proving hub among its people and take it out again, reaches every one of a headless run's checksums with them
/// and without them, tick for tick against the committed trail, with no allocation in a fixed step.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_zones_ambient_characters_change_nothing_the_checksums_see() {
    let replay = workspace().join("tests").join("replays").join("zone-trip.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    for ambient in ["on", "off"] {
        let output = run_app(&[
            "--bench",
            "1",
            "--draw-every",
            "8",
            "--size",
            "64x36",
            "--arena",
            "--replay",
            replay.to_str().expect("UTF-8"),
            "--ambient",
            ambient,
        ]);
        let log = log_of(&output);
        assert!(output.status.success(), "ambient {ambient}: {log}");
        assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "ambient {ambient}: {log}");
        assert!(log.contains("replay reached its recorded checksums"), "ambient {ambient}: {log}");
        assert!(log.contains("allocations=0"), "ambient {ambient}: {log}");
        assert_eq!(log.lines().filter(|line| line.contains("arrived in a zone")).count(), 5, "{log}");
    }
}

/// A zone's people stand where its data and their seed put them at a tick (M5 C10): the proving hub drawn at one
/// tick twice is the same picture to the byte, and drawn there over frames twice as far apart, as at half the
/// frame rate, the same people in the same poses, to within what a pose's float rounding and its gestures'
/// blend show; and none of them stands with `--ambient off`.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_zones_people_stand_the_same_at_a_tick_however_the_frames_came() {
    use sapphire_testkit::golden::Image;
    let temp = Temp::new("ambient_people");
    let capture = |name: &str, step: &str, ambient: &str| -> Image {
        let path = temp.path(&format!("{name}.png"));
        let output = sandbox(
            &[
                "--capture",
                path.to_str().expect("UTF-8"),
                "--zone",
                "proving_hub:player_start",
                "--tier",
                "desktop-high",
                "--ao",
                "off",
                "--aa",
                "off",
                "--size",
                "320x180",
                "--capture-ticks",
                "900",
                "--capture-frames",
                "4",
                "--capture-step",
                step,
                "--ambient",
                ambient,
                "--no-hot-reload",
                "--live-link",
                "off",
            ],
            &content(),
        );
        assert!(output.status.success(), "{name}: {}", log_of(&output));
        Image::read_png(&path).expect("a PNG")
    };
    // Pixels whose worst channel differs by more than `by`.
    let apart = |a: &Image, b: &Image, by: u8| {
        a.rgba
            .chunks(4)
            .zip(b.rgba.chunks(4))
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > by))
            .count()
    };
    let once = capture("once", "1", "on");
    let again = capture("again", "1", "on");
    assert!(once.rgba == again.rgba, "two runs at one tick: {} pixels apart", apart(&once, &again, 0));
    let halved = capture("halved", "2", "on");
    let moved = apart(&once, &halved, 24);
    assert!(moved < 40, "at half the frame rate, {moved} pixels move by more than 24");
    let nobody = capture("nobody", "1", "off");
    let people = apart(&once, &nobody, 24);
    assert!(people > 400, "the hub's people cover {people} pixels");
}

/// A zone's ambient characters cost what C1 and D5 say they may (M5 C11): no one holds spring bones'
/// state at any distance, so their count row is never exercised, and the hub's people farther off draw
/// and skin past their first level as D5's rule gives them, which `--character-lods off` takes away. The
/// character the stage stands stays whole, so every skinned instance past level 0 is one of the people.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_zones_people_hold_no_springs_and_draw_at_their_levels() {
    let bench = |lods: &str| {
        let output = sandbox(
            &[
                "--bench",
                "120",
                "--draw-every",
                "4",
                "--zone",
                "proving_hub:player_start",
                "--tier",
                "desktop-high",
                "--size",
                "640x360",
                "--weather",
                "dry",
                "--character-lods",
                lods,
                "--no-hot-reload",
                "--live-link",
                "off",
            ],
            &content(),
        );
        let log = log_of(&output);
        assert!(output.status.success(), "--character-lods {lods}: {log}");
        log
    };
    // A row's worst over the drawn frames, or 0 when the bench says it wasn't exercised.
    let worst = |log: &str, row: &str| -> u64 {
        let named = format!("row=\"{row}\"");
        let line = log
            .lines()
            .find(|line| {
                line.contains("count row") && line.contains(&named) && line.contains("phase=\"drawn\"")
            })
            .unwrap_or_else(|| panic!("no {row} row: {log}"));
        if line.contains("not exercised") {
            return 0;
        }
        let at = line.find(" worst=").unwrap_or_else(|| panic!("no worst: {line}")) + " worst=".len();
        line[at..].split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok()).expect("a count")
    };
    let on = bench("on");
    assert!(worst(&on, "ambient characters in view") > 0, "{on}");
    assert_eq!(worst(&on, "ambient spring rigs"), 0, "{on}");
    let coarser = worst(&on, "skinned instances above level 0");
    assert!(coarser > 0, "no one past level 0: {on}");
    let off = bench("off");
    assert_eq!(worst(&off, "skinned instances above level 0"), 0, "{off}");
}

/// The rule that governs a zone's streaming (M3 W2): the simulation streams nothing. The arena's replay
/// walks through the town with the town's zone off, on as its tier has it, on another budget and radius
/// by which cells come and go all the way, and on a phone's settings, and every run reaches every one of
/// a headless run's checksums, with no allocation in a fixed step.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn the_town_streaming_changes_nothing_the_checksums_see() {
    let replay = workspace().join("tests").join("replays").join("arena-walk.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let temp = Temp::new("streaming");
    let capture = temp.path("drawn.png");
    let runs: [&[&str]; 6] = [
        &["--stream", "off"],
        &[],
        &["--stream", "1:8"],
        &["--stream", "1000:48"],
        &["--tier", "mobile-low"],
        &["--tier", "mobile-low", "--stream", "4:16"],
    ];
    for extra in runs {
        let mut args = vec![
            "--capture",
            capture.to_str().expect("UTF-8"),
            "--arena",
            "--replay",
            replay.to_str().expect("UTF-8"),
        ];
        args.extend_from_slice(extra);
        let output = run_app(&args);
        let log = log_of(&output);
        assert!(output.status.success(), "{extra:?}: {log}");
        assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "{extra:?}: {log}");
        assert!(log.contains("allocations=0"), "{extra:?}: {log}");
    }
}

/// The Lantern Ward's gate cutscene (M3 Q3) on the arena's stage stood in the ward's court, from the
/// committed replay that watches it: on a desktop's tier and a phone's, the app plays it between the steps
/// its recording started it between, holds the fight through it, lets it end by itself, and reaches every
/// one of a headless run's checksums with no allocation in a fixed step. No frame of it ends with a place
/// in reach of the view still to come, the cuts' places asked for ahead of them included.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn the_wards_gate_plays_between_its_steps_and_streams_nothing_late() {
    let replay = workspace().join("tests").join("replays").join("ward-court-watched.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let temp = Temp::new("ward");
    let capture = temp.path("drawn.png");
    for tier in ["desktop-low", "mobile-low"] {
        let output = run_app(&[
            "--capture",
            capture.to_str().expect("UTF-8"),
            "--arena",
            "--replay",
            replay.to_str().expect("UTF-8"),
            "--tier",
            tier,
        ]);
        let log = log_of(&output);
        assert!(output.status.success(), "{tier}: {log}");
        assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "{tier}: {log}");
        assert!(log.contains("allocations=0"), "{tier}: {log}");
        let started = log.lines().find(|line| line.contains("a timeline started")).expect("the gate started");
        assert!(started.contains("id=0") && started.contains("tick=30"), "{tier}: {started}");
        let ended = log.lines().find(|line| line.contains("a timeline ended")).expect("the gate ended");
        assert!(ended.contains("state=Finished") && ended.contains("stream_misses=0"), "{tier}: {ended}");
    }
}

/// The player's ultimate (M3 Q3b) in the arena, from the committed replay that fires it: on a desktop's tier
/// and a phone's, its cinematic starts on the move's first step, never holds the fight, can't be skipped and
/// so ends by itself, and the run reaches a headless run's checksums with no allocation in a fixed step and
/// nothing streamed late.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn the_players_ultimate_plays_its_cinematic_on_its_steps() {
    let replay = workspace().join("tests").join("replays").join("arena-ultimate.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let temp = Temp::new("ultimate");
    let capture = temp.path("drawn.png");
    for tier in ["desktop-low", "mobile-low"] {
        let output = run_app(&[
            "--capture",
            capture.to_str().expect("UTF-8"),
            "--arena",
            "--replay",
            replay.to_str().expect("UTF-8"),
            "--tier",
            tier,
        ]);
        let log = log_of(&output);
        assert!(output.status.success(), "{tier}: {log}");
        assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "{tier}: {log}");
        assert!(log.contains("allocations=0"), "{tier}: {log}");
        let started = log.lines().find(|line| line.contains("a timeline started")).expect("it started");
        assert!(started.contains("id=0") && started.contains("tick=61"), "{tier}: {started}");
        let ended = log.lines().find(|line| line.contains("a timeline ended")).expect("it ended");
        assert!(ended.contains("state=Finished") && ended.contains("stream_misses=0"), "{tier}: {ended}");
    }
}

/// One `a fight ended` line of a log, as the numbers it gives.
struct FightEnded {
    ticks: u32,
    fell_at: Option<u32>,
    checksum: u64,
    line: String,
}

fn fights_ended(log: &str) -> Vec<FightEnded> {
    let field = |line: &str, name: &str| {
        let start = line.find(name).unwrap_or_else(|| panic!("no {name} in: {line}")) + name.len();
        line[start..].split_whitespace().next().expect("a value").to_owned()
    };
    log.lines()
        .filter(|line| line.contains("a fight ended"))
        .map(|line| {
            let fell_at = field(line, " fell_at=");
            let fell_at = match fell_at.as_str() {
                "None" => None,
                some => Some(
                    some.strip_prefix("Some(")
                        .and_then(|tick| tick.strip_suffix(')'))
                        .expect("a reported defeat tick")
                        .parse()
                        .expect("a number"),
                ),
            };
            FightEnded {
                ticks: field(line, " ticks=").parse().expect("a number"),
                fell_at,
                checksum: u64::from_str_radix(&field(line, " checksum="), 16).expect("hex"),
                line: line.to_owned(),
            }
        })
        .collect()
}

/// Runs the window's stock fight with the same script and end tick in two captures. The fixed bodies
/// participate in combat, so both runs load them from the same cook. A frame every eight ticks, animated,
/// prepared and recorded, must produce the same simulation results as drawing one frame at the end, through
/// two full fights and the first part of a third. One frame in [`FIGHT_DRAW_EVERY`] runs its graph, small:
/// what the simulation could see of the renderer is all on the CPU's side, and lavapipe takes over a second
/// to draw each of these frames at full size.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_fight_with_no_file_plays_beside_the_renderer_and_starts_over() {
    const CAPTURE_TICK: u32 = 4400;
    const DEFEAT_TICK: u32 = 1455;
    const RESTART_TICK: u32 = DEFEAT_TICK + 240;

    let temp = Temp::new("fight");
    let capture = |name, cadence: &[&str], drawn: u32| {
        let path = temp.path(name);
        let tick = CAPTURE_TICK.to_string();
        let mut args = vec![
            "--capture",
            path.to_str().expect("UTF-8"),
            "--capture-ticks",
            &tick,
            "--size",
            "320x180",
            "--arena",
            "--fight",
            "--script",
            "fight-back",
        ];
        args.extend_from_slice(cadence);
        let output = run_app(&args);
        let log = log_of(&output);
        assert!(output.status.success(), "{log}");
        assert!(path.exists(), "{log}");
        let captured = log.lines().find(|line| line.contains("captured frame")).expect("a capture line");
        assert!(captured.contains(&format!(" drawn={drawn} ")), "{captured}");
        let fights = fights_ended(&log);
        assert_eq!(fights.len(), 3, "two ended and one going on:\n{log}");
        for (number, fight) in fights.iter().enumerate() {
            assert!(fight.line.contains(&format!(" fight={} ", number + 1)), "{}", fight.line);
            assert!(fight.line.contains("allocations=0"), "{}", fight.line);
        }
        fights
    };

    let every = &["--capture-frames", "550", "--capture-step", "8", "--draw-every", FIGHT_DRAW_EVERY];
    // 549 frames before the captured one, every 50th from the first drawn.
    let frequent = capture("frequent.png", every, 12);
    let single = capture("single.png", &[], 1);
    for (fight, reference) in frequent.iter().zip(&single) {
        assert_eq!(
            (fight.ticks, fight.fell_at, fight.checksum),
            (reference.ticks, reference.fell_at, reference.checksum),
            "{}\n{}",
            fight.line,
            reference.line
        );
    }
    // Both completed fights end the same way, then the third starts from tick zero again.
    assert_eq!(frequent[0].checksum, frequent[1].checksum, "the second fight repeats the first");
    for fight in &frequent[..2] {
        assert!(fight.line.contains("enemy_health=0"), "{}", fight.line);
        assert!(!fight.line.contains("player_health=0"), "{}", fight.line);
        assert_eq!(fight.fell_at, Some(DEFEAT_TICK), "{}", fight.line);
        assert_eq!(fight.ticks, RESTART_TICK, "{}", fight.line);
    }
    assert_eq!(frequent[2].fell_at, None, "{}", frequent[2].line);
    assert_eq!(frequent[2].ticks, CAPTURE_TICK - 2 * RESTART_TICK, "{}", frequent[2].line);
}

/// A long run on a tier that draws every other tick (M2 Z1's soak): `--offscreen` takes two ticks a frame
/// on Mobile-Low, as a phone does, plays a fight's sound through the mixer with no device, and logs what
/// a long run needs to say whether anything grows.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn offscreen_runs_mobile_low_at_its_own_rate() {
    let replay = workspace().join("tests").join("replays").join("arena-fight-still.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let output = run_app(&[
        "--offscreen",
        "--frames",
        "150",
        "--size",
        "320x180",
        "--tier",
        "mobile-low",
        "--arena",
        "--fight",
        "--script",
        "idle",
        "--cues",
        "--hud",
        "live",
        "--live-link",
        "off",
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    let fights = fights_ended(&log);
    assert_eq!(fights.len(), 1, "{log}");
    assert_eq!(fights[0].ticks, 300, "two a frame: {}", fights[0].line);
    assert_eq!(fights[0].checksum, played.trail.at(300).expect("within it"), "{}", fights[0].line);
    let stats = log.lines().find(|line| line.contains("frame stats")).expect("a stats line");
    for field in ["mean_ms=", "allocs_per_frame=", "live_bytes="] {
        assert!(stats.contains(field), "{field}: {stats}");
    }
}

/// The same with `--offscreen`, as an agent runs a fight, for as long as it's left running, every frame
/// beside the renderer and one in [`FIGHT_DRAW_EVERY`] drawn. Only `dev` builds have it.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn an_agent_runs_a_fight_offscreen_by_its_script() {
    let replay = workspace().join("tests").join("replays").join("arena-fight-still.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let output = run_app(&[
        "--offscreen",
        "--frames",
        "300",
        "--size",
        "320x180",
        "--draw-every",
        FIGHT_DRAW_EVERY,
        "--arena",
        "--fight",
        "--script",
        "idle",
        "--live-link",
        "off",
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    let fights = fights_ended(&log);
    assert_eq!(fights.len(), 1, "{log}");
    assert_eq!(fights[0].ticks, 300, "{}", fights[0].line);
    assert_eq!(fights[0].checksum, played.trail.at(300).expect("within it"), "{}", fights[0].line);
}

/// A bench of a fight plays it whole, three times, starting over between: first as it comes, then for
/// CPU times, then with GPU timing on. Each reaches the headless checksums and none goes past the end.
/// Its trace has a line a frame, each with the tick it fell on, and its fixed steps allocate nothing. A restart's
/// frames step nothing until the next fight stands (M6 J2).
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_bench_of_a_fight_plays_it_whole_beside_the_renderer() {
    let temp = Temp::new("bench");
    let (replay, _) = record(120, melee_sweep);
    let played = headless(&replay.encode());
    suite_of(&temp, "duel", &replay, &played);

    let trace = temp.path("trace.csv");
    let output = run_app(&[
        "--bench",
        "1",
        "--replay",
        &temp.text("duel.sreplay"),
        "--size",
        "320x180",
        "--bench-trace",
        trace.to_str().expect("UTF-8"),
    ]);
    assert_reached(&output, 120, played.trail.end());
    let log = log_of(&output);
    assert!(!log.contains("the replay ended early"), "{log}");
    assert_eq!(log.matches("replay reached its recorded checksums").count(), 3, "{log}");
    for row in ["row=\"cpu frame\"", "row=\"simulation\"", "row=\"animation and ik\""] {
        assert!(log.contains(row), "{row}: {log}");
    }

    let trace = fs::read_to_string(&trace).expect("written");
    let mut lines = trace.lines();
    let header: Vec<&str> = lines.next().expect("a header").split(',').collect();
    let column = |name: &str| header.iter().position(|field| *field == name).expect(name);
    let (phase, tick, steps) = (column("phase"), column("tick"), column("steps"));
    let step_allocations = column("step_allocations");
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split(',').collect()).collect();
    // A phase's rows, and how many its restart took before the next fight stood (M6 J2): those step nothing, the
    // ended fight still at its last tick, and the frame the next one stands on steps its first.
    let of_phase = |name: &str| -> (usize, Vec<&[&str]>) {
        let of_phase: Vec<&[&str]> =
            rows.iter().filter(|row| row[phase] == name).map(Vec::as_slice).collect();
        (of_phase.iter().take_while(|row| row[steps] == "0").count(), of_phase)
    };
    for name in ["first", "cpu", "gpu"] {
        let (waiting, of_phase) = of_phase(name);
        if name == "first" {
            assert_eq!(waiting, 0, "the first phase plays the fight as it comes, starting nothing over");
        }
        let ticks: Vec<&str> = of_phase[waiting..].iter().map(|row| row[tick]).collect();
        assert_eq!(ticks.first().copied(), Some("1"), "{name} starts at the fight's first tick");
        assert_eq!(ticks.last().copied(), Some("120"), "{name} reaches its last");
        assert_eq!(ticks.len(), 120, "{name}: a frame a tick on this tier");
    }
    for row in rows.iter().filter(|row| row[phase] != "first") {
        assert_eq!(row[step_allocations], "0", "rule R6, at tick {}", row[tick]);
    }
    // A timing flag can accompany partial pass timings without a complete frame span.
    // This fixture plays one fight per phase. The GPU phase's restart, through the frame its fight stands on, is
    // left out of the summary.
    let (timed, span) = (column("gpu_timed"), column("gpu_span"));
    let (waiting, gpu_rows) = of_phase("gpu");
    let span_samples =
        gpu_rows[waiting + 1..].iter().filter(|row| row[timed] == "1" && !row[span].is_empty()).count();
    // The row's own line, not the one that says nothing gave it a span (M3 Z1).
    let lines = || log.lines().filter(|line| line.contains("row=\"gpu frame\""));
    let frame_row = lines().find(|line| !line.contains("not exercised"));
    assert_eq!(frame_row.is_some(), span_samples > 0, "{log}");
    assert_eq!(lines().any(|line| line.contains("not exercised")), span_samples == 0, "{log}");
    if let Some(frame_row) = frame_row {
        assert!(frame_row.contains(&format!(" samples={span_samples} ")), "{log}");
    }
}

/// An encounter's waves come in the middle of a fight, each warrior in a fixed step of its own, on the real
/// show's stage, and the gate holds there as it does in a fight whose everyone stands at the start.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_wave_comes_on_in_a_bench_with_no_heap_in_its_steps() {
    let temp = Temp::new("waves");
    let trace = temp.path("trace.csv");
    let replay = workspace().join("tests").join("replays").join("arena-waves.sreplay");
    let output = sandbox(
        &[
            "--bench",
            "1",
            "--bench-trace",
            trace.to_str().expect("UTF-8"),
            "--arena",
            "--replay",
            replay.to_str().expect("UTF-8"),
            "--tier",
            "desktop-low",
            "--size",
            "64x36",
            "--cues",
            "--hud",
            "live",
            "--no-hot-reload",
            "--live-link",
            "off",
        ],
        &content(),
    );
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert_eq!(log.matches("replay reached its recorded checksums").count(), 3, "{log}");

    let trace = fs::read_to_string(&trace).expect("written");
    let mut lines = trace.lines();
    let header: Vec<&str> = lines.next().expect("a header").split(',').collect();
    let column = |name: &str| header.iter().position(|field| *field == name).expect(name);
    let (tick, step_allocations) = (column("tick"), column("step_allocations"));
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split(',').collect()).collect();
    assert!(rows.iter().any(|row| row[tick] == "900"), "it reached the last wave");
    // Tick 1's are what stands the warriors in the first pass, since a bench's first follow of a fight is after
    // its first step, and any arena fight's start over in the others.
    for row in rows.iter().filter(|row| row[tick] != "1") {
        assert_eq!(row[step_allocations], "0", "rule R6, at tick {}", row[tick]);
    }
}

/// An encounter someone walks into (M3 W5), on each tier's settings: its fighters stand by on the way in, so its
/// trigger finds them ready and no step stands one; no pipeline builds after the load; and while it runs the zone's
/// streaming is held and asks for nothing. That a wave then takes no heap is the stage's own test
/// (`an_encounter_warms_on_the_way_in_and_its_waves_take_no_heap`).
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn an_encounter_walked_into_is_warm_before_its_trigger_fires() {
    for tier in ["desktop-low", "mobile-low"] {
        let replay = workspace().join("tests").join("replays").join("square-street.sreplay");
        let output = sandbox(
            &[
                "--bench",
                "1",
                "--draw-every",
                DRAW_EVERY,
                "--arena",
                "--replay",
                replay.to_str().expect("UTF-8"),
                "--tier",
                tier,
                "--size",
                "64x36",
                "--cues",
                "--hud",
                "live",
                "--no-hot-reload",
                "--live-link",
                "off",
            ],
            &content(),
        );
        let log = log_of(&output);
        assert!(output.status.success(), "{tier}: {log}");
        // A bench that draws one frame in many plays the fight once.
        assert_eq!(log.matches("replay reached its recorded checksums").count(), 1, "{tier}: {log}");
        let started: Vec<&str> = log.lines().filter(|line| line.contains("an encounter started")).collect();
        assert_eq!(started.len(), 1, "{tier}: {log}");
        for line in started {
            assert!(line.contains("warm=true"), "{tier}: {line}");
        }
        assert!(log.contains("an encounter holds the zone's streaming"), "{tier}: {log}");
        let stats = log.lines().find(|line| line.contains("warmed a fight's encounters")).expect("logged");
        for part in ["started_cold: 0", "stood_in_step: 0", "asked_while_held: 0"] {
            assert!(stats.contains(part), "{tier}: {stats}");
        }
        assert!(!stats.contains("held_frames: 0,"), "{tier}: {stats}");
        let rows: Vec<&str> = log.lines().filter(|line| line.contains("fight pipelines")).collect();
        assert!(!rows.is_empty(), "{tier}: {log}");
        for row in rows {
            assert!(row.contains("first_use=0"), "{tier}: {row}");
        }
    }
}

/// A walk through a zone as a bench reads it (M3 Z1, exit test 8): the ward's walk stands on the ward's own ground
/// and streams it, reaching every checksum with nothing built after the load, and says what it held at its start,
/// its most and its end; and each of the trip's five goes through every step, from its exit to its wipe gone.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_bench_of_a_zone_walk_reads_its_memory_and_times_each_trip() {
    let bench = |replay: &str, tier: &str| {
        let output = inventory_bench(replay, tier, None, true);
        let log = log_of(&output);
        assert!(output.status.success(), "{replay} on {tier}: {log}");
        assert_eq!(
            log.matches("replay reached its recorded checksums").count(),
            1,
            "{replay} on {tier}: {log}"
        );
        let memory = log.lines().find(|line| line.contains("zone memory")).expect("logged");
        for part in ["resident_mib=", "mesh_pool_mib=", "entities=", "process_mib="] {
            assert!(memory.contains(part), "{replay} on {tier}: {memory}");
        }
        log
    };
    for tier in ["desktop-low", "mobile-low"] {
        let log = bench("walk-the-ward", tier);
        let pipelines = log.lines().find(|line| line.contains("fight pipelines")).expect("logged");
        assert!(pipelines.contains("first_use=0"), "{tier}: {pipelines}");
        assert!(!log.contains("zone trip, from its exit"), "{tier}: the ward's walk takes no exit");
    }
    let log = bench("zone-trip", "desktop-low");
    let trips: Vec<&str> = log.lines().filter(|line| line.contains("zone trip, from its exit")).collect();
    assert_eq!(trips.len(), 5, "{log}");
    for trip in trips {
        for step in ["covered=", "swapped=", "first_cells=", "clear="] {
            assert!(trip.contains(step), "{trip}");
        }
    }
}

/// A bench of a committed replay on `tier`'s settings, as a phone's or a laptop's run has them: not [`PINS`],
/// because the count is of what those settings build. Every tick of the replay steps, and every frame prepares and
/// records, but only one frame in [`DRAW_EVERY`] runs its graph: lavapipe takes over a second to draw a frame here,
/// and under one to build the load's pipelines. So a build anywhere but a graph's passes counts on the frame it
/// happens, and a build in its passes on the next frame drawn. With `hud` false the fight draws no HUD, so the
/// interface's pipeline is declared only by what else draws through it.
fn inventory_bench(replay: &str, tier: &str, without: Option<&str>, hud: bool) -> Output {
    let replay = workspace().join("tests").join("replays").join(format!("{replay}.sreplay"));
    let mut args = vec![
        "--bench",
        "1",
        "--draw-every",
        DRAW_EVERY,
        "--arena",
        "--replay",
        replay.to_str().expect("UTF-8"),
        "--tier",
        tier,
        "--size",
        "64x36",
        "--cues",
        "--no-hot-reload",
        "--live-link",
        "off",
    ];
    if hud {
        args.extend(["--hud", "live"]);
    }
    if let Some(entry) = without {
        args.extend(["--inventory-without", entry]);
    }
    sandbox(&args, &content())
}

/// One frame in this many runs its graph: 17 of the 3,147 frames two tiers' whole plays below take, and 2 of the 300
/// of each zone walk.
const DRAW_EVERY: &str = "200";

/// A long fight's frames beside the renderer, one in this many drawn: each is animated, prepared and recorded,
/// and the rest of lavapipe's second a frame is lost.
const FIGHT_DRAW_EVERY: &str = "50";

/// Every shipped tier, whose settings each build a set of their own: the rule is no first-use build on any of them.
const TIERS: [&str; 4] = ["desktop-high", "desktop-low", "mobile-high", "mobile-low"];

/// The arena's stage draws through this and nothing else does, on every tier.
const UNIQUE_KEY: &str = "mesh environment flags 0x0 Float32";

/// A bench of `replay` on `tier`, with the live HUD or none, builds nothing after its load, and says so.
fn assert_no_misses(replay: &str, tier: &str, hud: bool) {
    let output = inventory_bench(replay, tier, None, hud);
    let log = log_of(&output);
    assert!(output.status.success(), "{replay} on {tier}, HUD {hud}: {log}");
    let rows: Vec<&str> = log.lines().filter(|line| line.contains("fight pipelines")).collect();
    assert!(!rows.is_empty(), "{replay} on {tier}: {log}");
    for row in rows {
        for part in ["first_use=0", "rebuilt=0"] {
            assert!(row.contains(part), "{replay} on {tier}: {row}");
        }
    }
}

/// Exit test 7: after a load, no frame of the recorded walk builds a pipeline, nor of a recorded fight, whose hits
/// draw what a walk doesn't, on every tier's settings; and take one entry of what the load declared out and the
/// same bench fails, naming what it had to build. A key is missed at the load, so it costs no frames on any tier.
/// What no table lists doesn't vary by tier, so it runs on one, as does the ultimate's fight with no HUD, whose
/// cut-in draws through the interface with no HUD to declare it.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_load_leaves_no_pipeline_to_build_and_a_missing_entry_fails_naming_it() {
    for tier in TIERS {
        assert_no_misses("arena-walk", tier, true);
        assert_no_misses("arena-fight-won", tier, true);
        assert_no_misses("zone-trip", tier, true);
        assert_inventory_miss("arena-walk", tier, UNIQUE_KEY, UNIQUE_KEY);
    }
    for (entry, named) in [("skinning", "skinning: "), ("sky", "sky: "), ("ui", "ui: ")] {
        assert_inventory_miss("arena-walk", "mobile-low", entry, named);
    }
    for (entry, named) in [("effects", "effects: "), ("post", "post: ")] {
        assert_inventory_miss("arena-fight-won", "mobile-low", entry, named);
    }
    // A fight with no HUD whose ultimate plays a cut-in: its panel is the interface's, declared by the cut-ins
    // (M6 line 56, from Z2's `hud-look` probe, which built the interface at the first cut-in).
    assert_no_misses("arena-ultimate", "mobile-high", false);
}

/// Exit test 7 where exit test 1 walks (M3 C1): a zone found by its stem declares its keys and its probe grid
/// when it opens, so no frame of walking it builds a pipeline on any tier's settings; and leave its grid out
/// and the same bench fails, naming the ambient pass. `--bench` adds its warm-up to the frames it asks for. Every
/// frame walks, streams, prepares and records, but only one in [`DRAW_EVERY`] runs its graph: on lavapipe the
/// High tiers' 300 drawn frames, twice each, ran past CI's 45 minutes.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn walking_a_zone_builds_no_pipeline_and_a_grid_left_out_is_named() {
    let bench = |tier: &str, without: &[&'static str]| {
        let mut args = vec![
            "--bench",
            "240",
            "--zone",
            "lantern_ward",
            "--zone-walk",
            "tour",
            "--draw-every",
            DRAW_EVERY,
            "--tier",
            tier,
            "--size",
            "64x36",
            "--no-hot-reload",
            "--live-link",
            "off",
        ];
        args.extend(without);
        sandbox(&args, &content())
    };
    for tier in TIERS {
        let output = bench(tier, &[]);
        let log = log_of(&output);
        assert!(output.status.success(), "{tier}: {log}");
        let row =
            log.lines().find(|line| line.contains("zone walk")).unwrap_or_else(|| panic!("{tier}: {log}"));
        for part in ["first_use=0", "rebuilt=0"] {
            assert!(row.contains(part), "{tier}: {row}");
        }
        let streaming =
            log.lines().rfind(|line| line.contains(" streaming ")).unwrap_or_else(|| panic!("{tier}: {log}"));
        assert!(streaming.contains("failed=0"), "{tier}: {streaming}");
        let output = bench(tier, &["--inventory-without", "ambient"]);
        let log = log_of(&output);
        assert!(!output.status.success(), "{tier} without its grid: it passed: {log}");
        assert!(log.contains("pipeline inventory missed") && log.contains("ambient: "), "{tier}: {log}");
    }
}

/// A zone walk runs its tier's motion (M6 W1b): its springs, its animation levels and its ragdolls' cap, as a clip's
/// and a graph's stages do (`Scene::set_motion_tier`). Before, a zone's setup set the world's tier alone, so a phone's
/// walk ran Desktop-High's. Each tier's walk says on its `zone walk` line the tier it was given (`motion_tier=`) and
/// the tier whose springs the scene runs (`springs_tier=`, read from the scene's spring quality).
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_zone_walk_runs_its_tiers_motion() {
    for (tier, name) in [("mobile-low", "Mobile-Low"), ("desktop-low", "Desktop-Low")] {
        let output = sandbox(
            &[
                "--bench",
                "30",
                "--zone",
                "lantern_ward",
                "--zone-walk",
                "tour",
                "--draw-every",
                "30",
                "--tier",
                tier,
                "--size",
                "64x36",
                "--no-hot-reload",
                "--live-link",
                "off",
            ],
            &content(),
        );
        let log = log_of(&output);
        assert!(output.status.success(), "{tier}: {log}");
        let row =
            log.lines().find(|line| line.contains("zone walk")).unwrap_or_else(|| panic!("{tier}: {log}"));
        assert!(row.contains(&format!(" motion_tier={name}")), "{tier}: {row}");
        // The springs it ran, read from the scene, not the tier it was told: Desktop-High's before.
        assert!(row.contains(&format!(" springs_tier={name}")), "{tier}: {row}");
    }
}

/// A capture declares no inventory: what its load uploads builds as it goes, and none of that stalls a frame, so
/// it counts as prewarmed and its log names no first use. What a frame builds still counts: a debug view, built
/// on the frame that first shows it.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_capture_counts_its_load_as_prewarmed_and_names_what_a_frame_built() {
    let temp = Temp::new("capture_first_use");
    let capture = |name: &str, extra: &[&str]| {
        let path = temp.text(name);
        let mut args = vec!["--capture", &path, "--size", "64x36", "--capture-ticks", "2", "--arena"];
        args.extend(extra);
        let output = sandbox(&args, &content());
        let log = log_of(&output);
        assert!(output.status.success(), "{name}: {log}");
        let row = log.lines().find(|line| line.contains("captured frame"));
        let row = row.unwrap_or_else(|| panic!("{name}: {log}")).to_owned();
        (row, log)
    };
    let (row, log) = capture("arena.png", &[]);
    assert!(row.contains(" first_use=0") && !row.contains(" prewarmed=0 "), "{row}");
    assert!(!log.contains("built on first use"), "{log}");
    let (row, log) = capture("wireframe.png", &["--debug-view", "wireframe"]);
    assert!(!row.contains(" first_use=0"), "{row}");
    assert!(log.contains("built on first use") && log.contains("family=debug"), "{log}");
}

/// A bench on `tier` with `entry` left out fails, saying `named`.
fn assert_inventory_miss(replay: &str, tier: &str, entry: &str, named: &str) {
    let output = inventory_bench(replay, tier, Some(entry), true);
    let log = log_of(&output);
    assert!(!output.status.success(), "{tier} without {entry}: it passed: {log}");
    let failure = log.lines().position(|line| line.contains("pipeline inventory missed"));
    let failure = failure.unwrap_or_else(|| panic!("{tier} without {entry}: {log}"));
    let names = log.lines().skip(failure).any(|line| line.contains(named));
    assert!(names, "{tier} without {entry} doesn't say {named:?}: {log}");
}

/// A fight with no file has no end of its own: a bench measures the frames it asked for in each phase,
/// starting over between them, with the real mixer and no device, and the whole frame's rows.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_bench_of_a_fight_with_no_file_starts_it_over_between_phases() {
    let output = run_app(&[
        "--bench",
        "8",
        "--size",
        "160x90",
        "--arena",
        "--fight",
        "--script",
        "fight-back",
        "--cues",
        "--hud",
        "live",
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert_eq!(log.matches("a fight ended").count(), 3, "two start-overs and the end: {log}");
    assert!(log.contains("measured=[8, 8, 8]"), "{log}");
    assert!(log.contains("row=\"audio update\""), "{log}");
}

/// The check has teeth, and a capture of another fight is never written: these checksums come from
/// actions that differ at one tick, and the app names the tick where the worlds part.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_run_that_leaves_its_checksums_fails_naming_the_tick_and_draws_nothing() {
    let temp = Temp::new("diverged");
    let (replay, _) = record(120, melee_sweep);
    let (_, other) = record(120, |tick: u64, cast: &[ActorId]| {
        let mut actions = melee_sweep(tick, cast);
        if tick == 49 {
            let was = actions.get(cast[1]);
            let pressed = ActorActions { buttons: was.buttons | Buttons::JUMP, ..was };
            actions.set(cast[1], pressed).expect("room");
        }
        actions
    });
    suite_of(&temp, "duel", &replay, &other);

    let capture = temp.path("never.png");
    let frames = temp.path("frames");
    let previous = temp.path("never-00049.png");
    fs::write(&previous, "accepted").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"))
        .args(PINS)
        .arg("--capture")
        .arg(&capture)
        .arg("--replay")
        .arg(temp.path("duel.sreplay"))
        .args([
            "--capture-ticks",
            "51",
            "--capture-frames",
            "3",
            "--capture-every",
            "1",
            "--capture-step",
            "1",
        ])
        .env("SAPPHIRE_CAPTURE_SEQUENCE", &frames)
        .env("SAPPHIRE_LOG", "info")
        .env("SAPPHIRE_CONTENT_DIR", content())
        .output()
        .unwrap();
    let log = log_of(&output);
    assert!(!output.status.success(), "{log}");
    assert!(log.contains("first differs at tick 50"), "{log}");
    assert!(!capture.exists(), "{log}");
    assert_eq!(fs::read(previous).unwrap(), b"accepted");
    assert!(!temp.path("never-00050.png").exists());
    assert_eq!(fs::read_dir(frames).unwrap().count(), 0);
}

/// A capture part-way through is held to as far as it got, and nothing is recorded to compare with
/// is a warning, for a replay outside the suite.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_capture_part_way_is_held_to_as_far_as_it_got() {
    let temp = Temp::new("partway");
    let (replay, played) = record(120, melee_sweep);
    suite_of(&temp, "duel", &replay, &played);
    let capture = temp.path("drawn.png");
    let capture = capture.to_str().expect("UTF-8");
    let duel = temp.text("duel.sreplay");
    let output = run_app(&["--capture", capture, "--capture-ticks", "45", "--replay", &duel]);
    assert_reached(&output, 45, played.trail.at(45).expect("within the run"));

    fs::remove_file(temp.path(&checksums_file_name(ARCHITECTURE))).expect("removes");
    let output = run_app(&["--capture", capture, "--replay", &duel]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert!(log.contains("nothing recorded for it"), "{log}");
}

/// What the app writes is what a headless recording writes, byte for byte, with a frame on every tick.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn a_recording_in_the_app_is_a_headless_recording() {
    let temp = Temp::new("record");
    let capture = temp.path("drawn.png");
    let output = run_app(&[
        "--capture",
        capture.to_str().expect("UTF-8"),
        "--capture-ticks",
        "90",
        "--capture-frames",
        "90",
        "--capture-step",
        "1",
        "--record",
        &temp.text("recorded.sreplay"),
        "--scenario",
        "melee",
        "--script",
        "melee-sweep",
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert!(log.contains("recorded a replay"), "{log}");
    let written = fs::read(temp.path("recorded.sreplay")).expect("written");
    let (replay, played) = record(90, melee_sweep);
    assert_eq!(written, replay.encode());
    assert_eq!(headless(&written).trail, played.trail);
}

/// A replay of the committed suite, against its committed checksums where this architecture has them.
#[test]
#[ignore = "needs a GPU and cooked content (`cargo xtask content`)"]
fn the_committed_suite_runs_in_the_app() {
    let dir = workspace().join("tests").join("replays");
    let replay = dir.join("melee-sweep.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let temp = Temp::new("committed");
    let capture = temp.path("drawn.png");
    let output = run_app(&[
        "--capture",
        capture.to_str().expect("UTF-8"),
        "--replay",
        replay.to_str().expect("UTF-8"),
    ]);
    let log = log_of(&output);
    assert!(output.status.success(), "{log}");
    assert!(log.contains(&format!("checksum={:016x}", played.trail.end())), "{log}");
    assert!(log.contains("allocations=0"), "{log}");
}

/// The shipped desktop cook with the `ci` district's pack beside it (M5 X4), or a failure saying how to make it.
#[cfg(feature = "dev")]
fn district_content() -> PathBuf {
    let dir = workspace().join("target").join("bench").join("ci").join("with-content").join("desktop");
    assert!(
        dir.join("zone_district.spack").is_file(),
        "the `ci` district isn't cooked beside the content in {}: run `cargo xtask bench-content --preset ci \
         --with-content` (CI's app tests lay it out from their bundle: `app_tests_bundle.py unpack`)",
        dir.display()
    );
    dir
}

/// The no-hitch rule on the benchmark nature zone's fight (M6 W1), `bench/scale.ron`'s `nature-fight`: the party
/// of three against the clearing's six (`sapphire_replay`'s `tests/nature.rs`), on the `ci` nature zone cooked
/// beside the district, played by a fight's bench under `--draw-every` cold and then warm on Desktop-High and
/// Mobile-Low, as the district's fight is below. The run reaches the replay's checksum, and its row reads no first
/// use, no pipeline built on the frame's thread, none rebuilt and no frame that waited for one.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn the_nature_encounter_plays_with_no_hitch_cold_and_warm() {
    let content = district_content();
    assert!(content.join("zone_nature.spack").is_file(), "no nature zone in {}", content.display());
    let replay = workspace().join("tests").join("replays").join("nature-encounter.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    for (tier, cache) in
        [("desktop-high", "cold"), ("desktop-high", "warm"), ("mobile-low", "cold"), ("mobile-low", "warm")]
    {
        let what = format!("{tier}, {cache}");
        let output = sandbox(
            &[
                "--bench",
                "1",
                "--draw-every",
                "25",
                "--arena",
                "--replay",
                replay.to_str().expect("UTF-8"),
                "--party",
                "--time-of-day",
                "19.75",
                "--tier",
                tier,
                "--size",
                "64x36",
                "--hud",
                "live",
                "--no-hot-reload",
                "--live-link",
                "off",
            ],
            &content,
        );
        let log = log_of(&output);
        assert!(output.status.success(), "{what}: {log}");
        let end = format!("checksum={:016x}", played.trail.end());
        assert!(log.lines().any(|line| line.contains(&end)), "{what}: no {end}: {log}");
        let rows: Vec<&str> = log.lines().filter(|line| line.contains("fight pipelines")).collect();
        assert!(!rows.is_empty(), "{what}: {log}");
        for row in rows {
            for part in ["first_use=0", "frame_thread=0", "frame_waits=0", "rebuilt=0"] {
                assert!(row.contains(part), "{what}: {row}");
            }
        }
    }
}

/// A counting walk of the nature zone on `tier` (`args` with the run's own), as the encounter's bench is held:
/// it ends well and its `zone walk` row reads no first use, no pipeline built on the frame's thread, no frame that
/// waited for one and none rebuilt. Returns its log.
#[cfg(feature = "dev")]
fn walked_with_no_hitch(content: &Path, what: &str, tier: &str, args: &[&str]) -> String {
    let mut all = args.to_vec();
    all.extend(["--tier", tier, "--size", "64x36", "--no-hot-reload", "--live-link", "off"]);
    let output = sandbox(&all, content);
    let log = log_of(&output);
    assert!(output.status.success(), "{what}: {log}");
    let row = log.lines().find(|line| line.contains("zone walk")).unwrap_or_else(|| panic!("{what}: {log}"));
    for part in [" first_use=0", " frame_thread=0", " frame_waits=0", " rebuilt=0"] {
        assert!(row.contains(part), "{what}: {row}");
    }
    log
}

/// Exit test 7's loads (M6 Z1c): the nature zone, the district, the look-dev town and the arena each build every
/// pipeline once on all four tiers, and so does the nature zone under the exit run's day, whose storm and snow a tool's
/// plan lays over the zone's, and with the tier's cover off (V5's `weather-cover` probe; M6 W28-fix: foliage's wet
/// twins were built as the bare pipelines again on the three tiers whose foliage takes wet). A bench fails when
/// its load built one twice, the first time without a constant the
/// zone decides (its fog volumes', its water's fog, its probe grid's, the storm deck's shadow), naming it
/// (`check_built_once`); and as a name can't tell every pipeline from another, the load's builds are the pipelines
/// its device holds after it, since one built again is dropped for its second. The phones read the desktop cook, as
/// the encounters do. What a load built is counted before its first frame, so of a zone's bench frames only the first
/// runs its graph ([`DRAW_EVERY`]), which also makes it a bench by counts, its textures whole and its zone streamed by
/// steps: all 61 frames drawn, the test ran 85 minutes on lavapipe in line 48's CI and was cancelled. 67 s on the Mac
/// Studio. Lavapipe still ran past 45 minutes with the zones' frames lost, so the App tests lanes skip it and
/// `nightly-metal` runs it, after the cook that lays out the benchmark.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn a_load_builds_each_pipeline_once_on_every_tier() {
    // The debug panels' pipeline, which egui builds itself.
    const EGUI: u64 = 1;
    let content = district_content();
    let plan = workspace().join("bench").join("nature").join("day.weather_plan.ron");
    let plan = plan.to_str().expect("UTF-8");
    let loads: [(&str, &[&str]); 6] = [
        ("nature", &["--zone", "nature", "--time-of-day", "18.75"]),
        ("nature, cover off", &["--zone", "nature", "--time-of-day", "18.75", "--cover", "off"]),
        ("nature's day", &["--zone", "nature", "--time-of-day", "7", "--weather-plan", plan]),
        ("district", &["--zone", "district", "--time-of-day", "19.75"]),
        ("town", &["--look-dev", "hero"]),
        ("arena", &["--arena"]),
    ];
    for tier in ["desktop-high", "desktop-low", "mobile-high", "mobile-low"] {
        for (load, flags) in loads {
            let mut args = vec!["--bench", "1", "--tier", tier, "--size", "64x36"];
            args.extend(flags);
            // A zone's bench may lose frames; the town's and the arena's are the cheap ones.
            if flags.contains(&"--zone") {
                args.extend(["--draw-every", DRAW_EVERY]);
            }
            args.extend(["--no-hot-reload", "--live-link", "off"]);
            let log = log_of(&{
                let output = sandbox(&args, &content);
                assert!(output.status.success(), "{load}, {tier}: {}", log_of(&output));
                output
            });
            let row = log.lines().find(|line| line.contains("load pipelines"));
            let row = row.unwrap_or_else(|| panic!("{load}, {tier}: {log}"));
            let figure = |name: &str| -> u64 {
                let at = row.find(&format!(" {name}=")).unwrap_or_else(|| panic!("no {name}: {row}"));
                let value = row[at + name.len() + 2..].split(' ').next();
                value.and_then(|value| value.parse().ok()).unwrap_or_else(|| panic!("{name}: {row}"))
            };
            assert_eq!(figure("built_twice"), 0, "{load}, {tier}: {row}");
            assert!(figure("built") > 0, "{load}, {tier}: {row}");
            let alive = figure("alive");
            assert_eq!(figure("built") + EGUI, alive, "{load}, {tier}: one it built is gone: {row}");
        }
    }
}

/// A count row's figure `field` (`p50`, `worst`, `total`) from a bench's log.
#[cfg(feature = "dev")]
fn count_row(log: &str, row: &str, field: &str) -> u64 {
    let line = log
        .lines()
        .find(|line| line.contains("count row") && line.contains(&format!("row=\"{row}\"")))
        .unwrap_or_else(|| panic!("no {row} row: {log}"));
    let at =
        line.find(&format!(" {field}=")).unwrap_or_else(|| panic!("no {field}: {line}")) + field.len() + 2;
    line[at..].split(' ').next().and_then(|figure| figure.parse().ok()).unwrap_or_else(|| panic!("{line}"))
}

/// Exit test 7's hitches in W1's zone (M6 W1b): the every-feature walk (`bench/scale.ron`'s `nature-all`, the zone's
/// `all` rail at 32 m/s from 18:45 at 60x), counted under `--draw-every` cold and then warm on Desktop-High and
/// Mobile-Low as the encounter's play is, on the `ci` nature zone beside the district. Three events the ward's walk
/// (`zero_hitches`) can't meet: **a trip into a zone with an ocean** from one with none (`--trip-from`, a `dev` step
/// through the stage's own trip path: the walk stands in the district and at frame 120 travels into the nature zone
/// as a game's next zone comes, then walks), **rain starting** (the zone's plan turns to rain at 19:00, frame
/// [`RAIN_FRAME`], and the trip must have arrived before it, so the zone came dry), and **the camera going under
/// water** at the coast (the rail's end, down the beach under the sea). Every frame steps, prepares and records,
/// one in 25 drawn (a frame not drawn misses no pipeline a drawn one would build: see
/// [`the_exit_runs_day_plays_with_no_hitch_cold_and_warm_on_desktop_high`], M6 Z3), and the run's row reads no
/// first use, no pipeline built on the frame's thread, no frame that waited and none rebuilt; and it met each
/// event: the trip arrived before the rain (`zone trip step`), rain fell on some drawn frames, and some drawn frames
/// were under water, as some were in the valley's mist and the cave's dark. The bench runs 11,000 frames where the
/// arrival and the rail take about 8,560 on Metal (a trip of 118 frames, the rail's 8,306), so a cold trip on a slow
/// GPU, which keeps 60 frames a second while it comes, still reaches the sea. Mobile-Low reads the desktop cook, as
/// the encounter's does (lavapipe has no ASTC).
/// The every-feature walk's frame the weather plan's rain starts at: 19:00, 15 minutes of the day after 18:45, at
/// 60x and 60 steps a second.
#[cfg(feature = "dev")]
const RAIN_FRAME: u64 = 15 * 60;

#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn the_every_feature_walk_plays_with_no_hitch_cold_and_warm_on_desktop_high() {
    every_feature_walk("desktop-high");
}

#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn the_every_feature_walk_plays_with_no_hitch_cold_and_warm_on_mobile_low() {
    every_feature_walk("mobile-low");
}

#[cfg(feature = "dev")]
fn every_feature_walk(tier: &str) {
    let content = district_content();
    assert!(content.join("zone_nature.spack").is_file(), "no nature zone in {}", content.display());
    for cache in ["cold", "warm"] {
        let what = format!("{tier}, {cache}");
        eprintln!("{what}: starting the every-feature walk");
        let args = [
            "--bench",
            "11000",
            "--draw-every",
            "25",
            "--zone",
            "nature",
            "--zone-walk",
            "all:32",
            "--time-of-day",
            "18.75",
            "--day-length",
            "1440",
            "--trip-from",
            "district@120",
        ];
        let log = walked_with_no_hitch(&content, &what, tier, &args);
        let trip = log.lines().find(|line| line.contains("zone trip step"));
        let trip = trip.unwrap_or_else(|| panic!("{what}: no trip: {log}"));
        assert!(trip.split_whitespace().any(|field| field == "asked=120"), "{what}: {trip}");
        let coming = trip.split(" coming_frames=").nth(1).and_then(|rest| rest.split(' ').next());
        let coming: u64 =
            coming.and_then(|frames| frames.parse().ok()).unwrap_or_else(|| panic!("{what}: {trip}"));
        eprintln!("{what}: {trip}");
        assert!(coming < RAIN_FRAME - 120, "{what}: missed arrival before frame {RAIN_FRAME}: {trip}");
        for row in
            ["precipitation drops", "water frames under water", "fog volumes drawn", "dark fog volumes drawn"]
        {
            assert!(count_row(&log, row, "total") > 0, "{what}: no {row}");
        }
        eprintln!("{what}: every-feature walk passed");
    }
}

/// Exit test 15's day (M6 Y9) held as the every-feature walk is (M6 W1b): the zone's `day` rail at 600x under
/// `bench/nature/day.weather_plan.ron`, from 07:00 through a storm starting, a strike, a cave entered, the blizzard, a
/// snow region entered and an aurora night, counted cold and then warm on Desktop-High and Mobile-Low.
/// Each run's row reads no first use, nothing built on the frame's thread, no wait and nothing rebuilt; and its count
/// rows show precipitation fell, the snow covered, the cave's dark drew, the sky's optics drew (M6 Z3: the aurora,
/// from 21:30) and a strike's flash lit drawn frames ([`EXIT_DAY_STRIKE`]).
///
/// One in seven drawn, as Y9's walk: the shortest of them, the lightning's flash, lives 33 frames. A frame not drawn
/// misses no pipeline (M6 Z3): it steps, prepares and records as a drawn one does, and only skips executing the graph
/// (`sapphire_stage`'s `frame.rs`, `lose_frames`). Every pipeline is built at warm-up, in `prepare`, or in
/// `Renderer::record`'s own body (water's debug pipeline, the one built lazily, is asked for there), never in a pass's
/// record closure, so a lost frame builds and counts every pipeline a drawn one would; an effect's variant its
/// library didn't declare isn't built or drawn on any frame, drawn or lost. A test a tier, each a CI lane of its own:
/// the four walks in one outran the lane's 75 minutes on lavapipe (M6 line 45's CI, 2026-12-12).
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn the_exit_runs_day_plays_with_no_hitch_cold_and_warm_on_desktop_high() {
    exit_runs_day("desktop-high");
}

/// Exit test 15's day on Mobile-Low: see [`the_exit_runs_day_plays_with_no_hitch_cold_and_warm_on_desktop_high`].
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn the_exit_runs_day_plays_with_no_hitch_cold_and_warm_on_mobile_low() {
    exit_runs_day("mobile-low");
}

/// The strike laid in exit test 15's day (M6 Z3, `--strike`): at 12:00, 30 s of the world's clock after 07:00 at 600x
/// (tick 1,800), straight ahead of the camera and 600 m out. The plan's own strikes are a pure function of its seed,
/// the clock and the camera's 200 m cell, and at seed 7 none of them falls on the walk (M6 Z3, on Metal), so the
/// walk lays its own. Noon is the storm's middle: settled since 10:30 (tick 1,260) and an hour and twenty minutes
/// before the cave (13:20), so the camera is out under the deck and the bolt stands in the open, inside the
/// weather's own band (300 to 1,600 m) on its near side. Its flash lives 0.55 s, so drawn frames see it on both
/// tiers (four or five: 33 ticks lit, a tick a frame, a frame in seven drawn), and its bolt draws through the load's
/// declared `lightning_bolt` (`vfx mesh layers`). The counted tour of the same day lays the same strike
/// (`sapphire_testkit`'s `counts::EXIT_DAY`).
#[cfg(feature = "dev")]
const EXIT_DAY_STRIKE: &str = "30,0,600";

/// Exit test 15's day walked cold and then warm on `tier`, each run held to no hitch, with its count rows. The
/// strike's own events aren't held: `world events` counts the world's effects' own events, and the bolt, a mesh
/// effect, fires none.
#[cfg(feature = "dev")]
fn exit_runs_day(tier: &str) {
    let content = district_content();
    assert!(content.join("zone_nature.spack").is_file(), "no nature zone in {}", content.display());
    let plan = workspace().join("bench").join("nature").join("day.weather_plan.ron");
    for cache in ["cold", "warm"] {
        let what = format!("{tier}, {cache}");
        let args = [
            "--bench",
            "7000",
            "--draw-every",
            "7",
            "--zone",
            "nature",
            "--zone-walk",
            "day:32",
            "--time-of-day",
            "7",
            "--day-length",
            "144",
            "--weather-plan",
            plan.to_str().expect("UTF-8"),
            "--strike",
            EXIT_DAY_STRIKE,
        ];
        let log = walked_with_no_hitch(&content, &what, tier, &args);
        // The strike's flash, and its bolt drawn (`lightning flash` is the frame's light, lit with the bolt dropped).
        let strike = ["lightning flash", "vfx mesh layers"];
        for row in ["precipitation drops", "cover snow", "dark fog volumes drawn", "sky optics"]
            .into_iter()
            .chain(strike)
        {
            assert!(count_row(&log, row, "total") > 0, "{what}: no {row}");
        }
    }
}

/// Exit test 1's no-hitch rule on the benchmark district's fight (M5 B5), as `zero_hitches` holds the ward's walk:
/// the party's walk up the avenue into the plaza's twelve, with the hub's people about it, played on the `ci`
/// district by a fight's bench under `--draw-every`, on Desktop-High and Mobile-Low. Each tier plays it twice,
/// cold and then warm: the first process builds every pipeline its warm-up names with nothing held from before
/// (an offscreen GPU keeps no pipeline cache), and the second does it again over the driver's shader cache the
/// first filled. The bench fails on any frame that builds a pipeline the load didn't (`check_first_uses`), and
/// the run's row must read no first use, no pipeline built on the frame's thread and no frame that waited for
/// one. Crowd on and off alike reach the replay's checksums, since the people are presentation alone.
///
/// And what it played, by count, no pixels compared, on every drawn frame from tick 402, when all twelve stand
/// (`sapphire_replay`'s `tests/district.rs`): the HUD draws, and on every run the twelve and the party member on
/// the field are animated, posed or held (13 animated characters at least past the crowd's people; one held
/// off screen counts too, so this isn't that they were drawn). Only Desktop-High with the crowd off shows them
/// skinned unpadded (13 skinned instances at least); with the crowd on the same bound holds with people's skins
/// in it. Mobile-Low's levels can hold a fighter's pose across the frames between two drawn ones, so it can
/// skin 12 of the 13: main does at tick 452 with the crowd off (M6 X4), and only people's skins made up the
/// count with it on, so Mobile-Low isn't held to it. Each of the party's three kinds, the heroine,
/// Aster and Wren, is the one on the field for some of those frames (who is, at each tick, read from the same
/// replay played headless, which the stage's checksum matches); with the crowd on, people stand in view about
/// the plaza on some of those frames. The game's own lane, `game_app`'s `zero_hitches`, plays the ward and not
/// this.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` district beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn the_district_encounter_plays_with_no_hitch_cold_and_warm() {
    /// From this tick all twelve stand, to the end.
    const ALL_STAND: u64 = 402;
    /// A frame in this many draws: twice the fights' rate, since this one is short (1,600 ticks, which
    /// Mobile-Low plays in 800 frames).
    const DRAW_EVERY: &str = "25";
    let content = district_content();
    let temp = Temp::new("district");
    let replay = workspace().join("tests").join("replays").join("district-encounter.sreplay");
    let bytes = fs::read(&replay).expect("committed");
    let played = headless(&bytes);
    // Who's on the field after each tick, by the party's place: the heroine, Aster, Wren.
    let mut player =
        Player::new(Replay::decode(&bytes).expect("reads"), &game_combat::combat::SCENARIOS).expect("starts");
    let party: Vec<ActorId> = player.simulation().party().slots().map(|slot| slot.actor).collect();
    assert_eq!(party.len(), 3, "a party of three kinds");
    let mut fielded = vec![0];
    while player.step() {
        let active = player.simulation().party().active().expect("formed");
        fielded.push(party.iter().position(|&member| member == active).expect("a member"));
    }
    let runs = [
        ("desktop-high", "on", "cold"),
        ("desktop-high", "on", "warm"),
        ("mobile-low", "on", "cold"),
        ("mobile-low", "on", "warm"),
        ("desktop-high", "off", "warm"),
    ];
    for (tier, crowd, cache) in runs {
        let what = format!("{tier}, crowd {crowd}, {cache}");
        let trace = temp.path(&format!("{tier}-{crowd}-{cache}.csv"));
        let output = sandbox(
            &[
                "--bench",
                "1",
                "--draw-every",
                DRAW_EVERY,
                "--bench-trace",
                trace.to_str().expect("UTF-8"),
                "--arena",
                "--replay",
                replay.to_str().expect("UTF-8"),
                "--party",
                "--ambient",
                crowd,
                "--mount",
                "zone_proving_hub",
                "--tier",
                tier,
                "--size",
                "64x36",
                "--hud",
                "live",
                "--no-hot-reload",
                "--live-link",
                "off",
            ],
            &content,
        );
        let log = log_of(&output);
        assert!(output.status.success(), "{what}: {log}");
        let end = format!("checksum={:016x}", played.trail.end());
        assert!(log.lines().any(|line| line.contains(&end)), "{what}: no {end}: {log}");
        let rows: Vec<&str> = log.lines().filter(|line| line.contains("fight pipelines")).collect();
        assert!(!rows.is_empty(), "{what}: {log}");
        for row in rows {
            for part in ["first_use=0", "frame_thread=0", "frame_waits=0", "rebuilt=0"] {
                assert!(row.contains(part), "{what}: {row}");
            }
        }

        let text = fs::read_to_string(&trace).expect("the bench's trace");
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().expect("a header").split(',').collect();
        let column = |name: &str| header.iter().position(|held| *held == name).expect("a column");
        let (frame, tick, skinned, ui, people) = (
            column("frame"),
            column("tick"),
            column("skinned"),
            column("ui_draws"),
            column("ambient_in_view"),
        );
        let (animated, spawned) = (column("animated"), column("ambient_spawned"));
        let every: u64 = DRAW_EVERY.parse().expect("a number");
        let (mut drawn, mut most_people, mut by_kind) = (0, 0, [0_u32; 3]);
        for line in lines {
            let cells: Vec<&str> = line.split(',').collect();
            let number = |at: usize| cells[at].parse::<u64>().expect("a count");
            if number(frame) % every != 0 || number(tick) < ALL_STAND {
                continue;
            }
            drawn += 1;
            let fighters = number(animated).saturating_sub(number(spawned));
            assert!(
                fighters >= 13,
                "{what}: tick {}: {fighters} of the fight animated: {line}",
                number(tick)
            );
            if tier == "desktop-high" {
                assert!(number(skinned) >= 13, "{what}: tick {}: {line}", number(tick));
            }
            assert!(number(ui) >= 1, "{what}: tick {}: no HUD: {line}", number(tick));
            most_people = most_people.max(number(people));
            by_kind[fielded[(number(tick) as usize).min(fielded.len() - 1)]] += 1;
        }
        assert!(drawn > 20, "{what}: {drawn} frames drawn with all twelve standing");
        assert!(
            by_kind.iter().all(|&frames| frames >= 3),
            "{what}: drawn frames by kind on the field: {by_kind:?}"
        );
        assert_eq!(most_people > 0, crowd == "on", "{what}: {most_people} people in view at most");
    }
}

/// The fight that ships (M6 B5) on the `ci` district, as `bench/scale.ron`'s `counted-ships` plays it: the district
/// fight at midday with the probe grid and the reflection probes, its cues on and the heroine's ultimate
/// (`district-ultimate`), by a fight's bench under `--draw-every` on Desktop-High and Mobile-Low. It reaches the
/// replay's checksum, builds no pipeline its load didn't (no first use, none on the frame's thread, no frame that
/// waited), and draws what it's measured for, by count: effect sprites and the effects' pixels on some drawn frames,
/// and the cut-in on every drawn frame inside the ticks `fight-ships-cutin` reads (`--bench-ticks`) and on none
/// outside them. With `--cutins off`, the pair's other side, no frame draws a cut-in and the effects are the same.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` district beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn the_fight_that_ships_draws_its_effects_and_its_cut_in_with_no_hitch() {
    const DRAW_EVERY: &str = "3";
    let manifest = fs::read_to_string(workspace().join("bench").join("scale.ron")).expect("the manifest");
    let (first, last) = manifest
        .split("\"--bench-ticks\", \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next()?.split_once('-'))
        .expect("the cut-in pair's ticks");
    let cut_in = first.parse::<u64>().expect("a tick")..=last.parse::<u64>().expect("a tick");
    let content = district_content();
    let temp = Temp::new("ships");
    let replay = workspace().join("tests").join("replays").join("district-ultimate.sreplay");
    let played = headless(&fs::read(&replay).expect("committed"));
    let mut effects = Vec::new();
    for (tier, cutins) in [("desktop-high", "on"), ("mobile-low", "on"), ("desktop-high", "off")] {
        let what = format!("{tier}, cut-ins {cutins}");
        let trace = temp.path(&format!("{tier}-{cutins}.csv"));
        let output = sandbox(
            &[
                "--bench",
                "1",
                "--draw-every",
                DRAW_EVERY,
                "--bench-trace",
                trace.to_str().expect("UTF-8"),
                "--arena",
                "--replay",
                replay.to_str().expect("UTF-8"),
                "--party",
                "--time-of-day",
                "13",
                "--ambient",
                "on",
                "--mount",
                "zone_proving_hub",
                "--tier",
                tier,
                "--size",
                "64x36",
                "--hud",
                "live",
                "--cues",
                "--cutins",
                cutins,
                "--no-hot-reload",
                "--live-link",
                "off",
            ],
            &content,
        );
        let log = log_of(&output);
        assert!(output.status.success(), "{what}: {log}");
        let end = format!("checksum={:016x}", played.trail.end());
        assert!(log.lines().any(|line| line.contains(&end)), "{what}: no {end}: {log}");
        let rows: Vec<&str> = log.lines().filter(|line| line.contains("fight pipelines")).collect();
        assert!(!rows.is_empty(), "{what}: {log}");
        for row in rows {
            for part in ["first_use=0", "frame_thread=0", "frame_waits=0", "rebuilt=0"] {
                assert!(row.contains(part), "{what}: {row}");
            }
        }

        let text = fs::read_to_string(&trace).expect("the bench's trace");
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().expect("a header").split(',').collect();
        let column = |name: &str| header.iter().position(|held| *held == name).expect("a column");
        let (frame, tick, sprites, pixels, insets) = (
            column("frame"),
            column("tick"),
            column("sprites"),
            column("effect_pixels"),
            column("pipelines_insets"),
        );
        let every: u64 = DRAW_EVERY.parse().expect("a number");
        let (mut with_effects, mut cut_in_frames, mut most_pixels) = (0, 0, 0);
        for line in lines {
            let cells: Vec<&str> = line.split(',').collect();
            let number = |at: usize| cells[at].parse::<u64>().expect("a count");
            if number(frame) % every != 0 {
                continue;
            }
            if number(sprites) > 0 && number(pixels) > 0 {
                with_effects += 1;
            }
            most_pixels = most_pixels.max(number(pixels));
            // Played, the cut-in draws on every frame the pair reads, so the pair's ticks and the cut-in's agree
            // both ways: a cinematic retimed fails here, not in a pair that quietly reads frames with none.
            if cutins == "on" && cut_in.contains(&number(tick)) {
                assert!(number(insets) > 0, "{what}: no cut-in drawn at tick {}: {line}", number(tick));
            }
            if number(insets) > 0 {
                assert!(
                    cut_in.contains(&number(tick)),
                    "{what}: a cut-in drawn at tick {}: {line}",
                    number(tick)
                );
                cut_in_frames += 1;
            }
        }
        assert!(with_effects > 10, "{what}: {with_effects} drawn frames with effects");
        assert_eq!(cut_in_frames > 0, cutins == "on", "{what}: {cut_in_frames} drawn frames with a cut-in");
        effects.push((tier, with_effects, most_pixels));
    }
    assert_eq!(effects[0], effects[2], "the cut-in changes no effect drawn: {effects:?}");
}

/// Exit test 2's "nothing loads on the frame's thread" on the benchmark district (M5 Z2): the lane's counting walk
/// of the `ci` district's tour on Desktop-High, and with textures streaming as a game's do on Desktop-High and
/// Mobile-Low, read, decode and check nothing on the bench's thread, by the walk's line and its count row.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU and the `ci` district beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn walking_the_district_loads_nothing_on_the_frames_thread() {
    let content = district_content();
    for (tier, streaming) in
        [("desktop-high", None), ("desktop-high", Some("on")), ("mobile-low", Some("on"))]
    {
        let what = format!("{tier}, texture streaming {}", streaming.unwrap_or("as the lane's"));
        let mut args = vec![
            "--bench",
            "3720",
            "--draw-every",
            "7",
            "--tier",
            tier,
            "--size",
            "320x180",
            "--zone",
            "district",
            "--zone-walk",
            "tour",
            "--time-of-day",
            "19.75",
            "--no-hot-reload",
            "--live-link",
            "off",
        ];
        if let Some(streaming) = streaming {
            args.extend(["--texture-streaming", streaming]);
        }
        let output = sandbox(&args, &content);
        let log = log_of(&output);
        assert!(output.status.success(), "{what}: {log}");
        let walk =
            log.lines().find(|line| line.contains("zone walk")).unwrap_or_else(|| panic!("{what}: {log}"));
        for part in [
            "frame_thread_loads=0",
            "frame_thread_reads=0",
            "frame_thread_decodes=0",
            "frame_thread_builds=0",
        ] {
            assert!(walk.contains(part), "{what}: {walk}");
        }
        let row = log
            .lines()
            .find(|line| line.contains("row=\"frame thread loads\""))
            .unwrap_or_else(|| panic!("{what}: no row: {log}"));
        assert!(row.contains("count row not exercised"), "{what}: {row}");
    }
}
