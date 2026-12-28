//! What a session says (M4 F2): sessions kept as a playtest build keeps them, around runs of the replay suite
//! whose scripts say what they do, read back by [`Report::read`] and held to what the scripts do.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sapphire_core::thermal::{ThermalReading, ThermalState};
use sapphire_gameplay::TimelineId;
use sapphire_gameplay::replay::{ARCHITECTURE, Player, Recorder, Replay, ReplayCommand};
use sapphire_playtest::{About, Build, Check, DOCUMENT_FILE, Device, MetEnd, Report, SESSIONS_DIR, Session};
use sapphire_script::scenarios::ALL;

const FRAME: Duration = Duration::from_micros(16_667);

/// What `dodge-counter`'s player lands, by its script: see `a_scripted_fight_reports_what_its_script_does`.
const HITS_LANDED: u32 = 2;
const DAMAGE_DEALT: u64 = 48;

/// A directory of its own, gone with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sapphire-report-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn about() -> About {
    About {
        build: Build { app: "Sapphire".into(), version: "0.1.0".into(), id: "0.1.0+local".into() },
        device: Device {
            os: "Android".into(),
            class: "Mobile".into(),
            emulator: false,
            architecture: ARCHITECTURE.into(),
            ram_mib: 8_192,
            cores: 8,
        },
        began: Some(1_794_344_673),
    }
}

fn committed(name: &str) -> Replay {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays").join(format!("{name}.sreplay"));
    Replay::decode(&fs::read(path).unwrap()).unwrap()
}

/// A session of one run, the suite's `name` played a frame a step: every tenth frame late, the phone warming to
/// `Severe` from tick 600, and a mark at each of `marks`. Gives the session's directory.
fn session_of(scratch: &Scratch, name: &str, marks: &[u64]) -> PathBuf {
    let mut session =
        Session::begin(&scratch.0.join(SESSIONS_DIR), about(), Arc::new(common::Plain)).unwrap();
    session.crash_capture_at_launch("signal record");
    let dir = session.dir().to_owned();
    let replay = committed(name);
    let mut player = Player::new(replay.clone(), &ALL).unwrap();
    while player.step() {
        let tick = player.simulation().tick();
        let state = if tick >= 600 { ThermalState::Severe } else { ThermalState::Nominal };
        let headroom = match tick {
            0..=200 => None,
            201..=400 => Some(0.20),
            401..=600 => Some(0.95),
            _ => Some(1.05),
        };
        let frame = if tick.is_multiple_of(10) { FRAME * 2 } else { FRAME };
        session.frame(frame, FRAME, ThermalReading { state, headroom, ..ThermalReading::default() }, tick);
        if marks.contains(&tick) {
            session.mark(Some("that hurt"));
        }
    }
    session.run_ended(replay, player.finish().trail);
    session.end(None);
    dir
}

/// The rows after those the document counts are a keep's that never ended, so whatever a power cut left there is no
/// part of the session.
#[test]
fn a_session_reads_past_what_a_cut_keep_left_in_its_frames() {
    let scratch = Scratch::new("cut");
    let dir = session_of(&scratch, "dodge-counter", &[]);
    let whole = sapphire_playtest::Kept::read(&dir).unwrap();
    let path = dir.join(sapphire_playtest::FRAMES_FILE);
    let kept = fs::read(&path).unwrap();
    for cut in [&b"19.0,1,1000,\n"[..], b"\0\0\0\0\n\0", b"19.0,1,\xff\xfe\n"] {
        fs::write(&path, [&kept[..], cut].concat()).unwrap();
        let read = sapphire_playtest::Kept::read(&dir).unwrap_or_else(|error| panic!("{cut:?}: {error}"));
        assert_eq!(read.frames, whole.frames, "{cut:?}");
    }
    // A row it counts still has to read.
    fs::write(&path, [&kept[..kept.len() - 8], b"\xff\xff\xff\xff\xff\xff\xff\n"].concat()).unwrap();
    assert!(sapphire_playtest::Kept::read(&dir).is_err());
}

/// `dodge-counter` on the duel: the player dodges five times, three of them perfect, two of those answered by
/// the counter; the dodge that came too late is the one hit it takes, and nobody falls. Its file's presses
/// are those nine, and its idle stretches the rests between its rounds that no press breaks for a second.
#[test]
fn a_scripted_fight_reports_what_its_script_does() {
    let scratch = Scratch::new("duel");
    let dir = session_of(&scratch, "dodge-counter", &[256]);
    let report = Report::read(&dir, &ALL).unwrap();

    assert!(report.to_text().contains("Crash capture at launch: signal record"));
    assert_eq!(report.runs.len(), 1);
    let run = &report.runs[0];
    assert_eq!((run.number, run.scenario.as_str(), run.ticks), (1, "duel", 1000));
    assert_eq!(run.check, Check::Same, "it replays to the checksum the session kept");
    assert_eq!(run.parts.len(), 1, "a duel has no zone, so no encounter");
    let part = &run.parts[0];
    assert_eq!((part.from, part.to, part.encounter.as_ref()), (1, 1000, None));
    let counts = part.counts;
    assert_eq!((counts.dodges, counts.perfect_dodges, counts.counters), (5, 3, 2));
    assert_eq!((counts.hits_taken, counts.falls), (1, 0));
    assert!(counts.damage_taken > 0);
    // Its two counters land, on ticks 61 and 661, as gameplay's dodges tests hold; the plain answer at 501 and
    // the swing at 651, dodge-cancelled before its blade was live, land nothing.
    assert_eq!(counts.hits_landed, HITS_LANDED, "{counts:?}");
    assert_eq!(counts.damage_dealt, DAMAGE_DEALT, "{counts:?}");
    assert_eq!(counts.presses, 9);
    assert!((counts.presses_a_second - 9.0 / (1000.0 / 60.0)).abs() < 1e-9);
    // Each round of 200 ticks walks for 46, then rests for 154 but for its presses: 141, 143, 98, 141 and 151
    // ticks of rest a second or longer, the third round's 47 between two presses too short to count.
    assert!((counts.idle_seconds - 674.0 / 60.0).abs() < 1e-9, "{}", counts.idle_seconds);
    assert_eq!(run.whole, counts, "one part is the whole run");

    let frames = part.frames.as_ref().expect("rows in the run");
    // 1,000 frames, every tenth twice as long: 18.3 s of play, a row a second.
    assert_eq!(frames.seconds, 18);
    assert!(frames.frames.abs_diff(frames.late * 10) < 10, "one late in ten: {frames:?}");
    assert!((frames.worst_ms - 33.33).abs() < 0.01, "{frames:?}");
    assert_eq!((frames.hottest.as_str(), frames.least_headroom), ("Severe", Some(0.20)));
    assert_eq!(frames.peak_forecast_usage, Some(1.05));
    assert_eq!(report.frames.as_ref().unwrap().peak_forecast_usage, Some(1.05));
    assert!(report.to_text().contains("peak forecast usage 1.05"));

    assert_eq!(report.marks.len(), 1);
    let mark = &report.marks[0];
    assert_eq!((mark.run, mark.tick, mark.label.as_deref()), (1, 256, Some("that hurt")));
    assert_eq!(mark.file.as_deref(), Some("runs/1/duel-1.sreplay"));
    let command = mark.command.as_deref().unwrap();
    assert!(command.contains("--at-tick 256") && command.contains("runs/1/duel-1.sreplay"), "{command}");

    // What's written reads back, and the text says the same.
    let text = report.to_ron().unwrap();
    assert_eq!(Report::from_ron(&text).unwrap(), report);
    let text = report.to_text();
    assert!(text.contains("5 dodges, 3 perfect, 2 counters"), "{text}");
    assert!(text.contains(&format!("dealt {DAMAGE_DEALT} in {HITS_LANDED} hits")), "{text}");
    assert!(text.contains("--at-tick 256"), "{text}");
}

/// A session whose run doesn't reach the checksum the device kept says so, and still counts what it played; one
/// from another architecture isn't held to it.
#[test]
fn a_run_that_differs_from_the_device_says_so() {
    let scratch = Scratch::new("differs");
    let dir = session_of(&scratch, "dodge-counter", &[]);
    let path = dir.join(DOCUMENT_FILE);
    let text = fs::read_to_string(&path).unwrap();
    let report = Report::read(&dir, &ALL).unwrap();
    let kept = &report.runs[0];
    let checksum = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .find_map(|line| {
            line.trim().strip_prefix("checksum: \"").map(|rest| rest.trim_end_matches("\",").to_owned())
        })
        .expect("the run's checksum");
    fs::write(&path, text.replace(&checksum, "0123456789abcdef")).unwrap();
    let differs = Report::read(&dir, &ALL).unwrap();
    assert!(
        matches!(&differs.runs[0].check, Check::Differs { reached, ticks: 1000 } if *reached == checksum),
        "{:?}",
        differs.runs[0].check
    );
    assert_eq!(differs.runs[0].whole, kept.whole);

    let other = if ARCHITECTURE == "x86_64" { "aarch64" } else { "x86_64" };
    fs::write(
        &path,
        text.replace(&format!("architecture: \"{ARCHITECTURE}\""), &format!("architecture: \"{other}\"")),
    )
    .unwrap();
    assert_eq!(Report::read(&dir, &ALL).unwrap().runs[0].check, Check::OtherArchitecture);

    fs::remove_file(dir.join(kept.file.replace(".sreplay", ".journal"))).unwrap();
    assert!(matches!(Report::read(&dir, &ALL).unwrap().runs[0].check, Check::Unread { .. }));
}

#[test]
fn a_refused_terminal_command_invalidates_a_matching_checksum() {
    let scratch = Scratch::new("command");
    let mut session =
        Session::begin(&scratch.0.join(SESSIONS_DIR), about(), Arc::new(common::Plain)).unwrap();
    let dir = session.dir().to_owned();
    let replay = committed("dodge-counter");
    let mut player = Player::new(replay.clone(), &ALL).unwrap();
    player.run_to_end();
    let mut recorder = Recorder::resume(replay);
    // Nothing changes in the simulation when a missing timeline fails to start.
    recorder.command(ReplayCommand::PlayTimeline(TimelineId::from_raw(77)));
    session.run_ended(recorder.finish(), player.finish().trail);
    session.end(None);

    let report = Report::read(&dir, &ALL).unwrap();
    let check = &report.runs[0].check;
    assert!(
        matches!(check, Check::Unread { reason } if reason.contains("tick 1000") && reason.contains("77")),
        "{check:?}"
    );
}

#[test]
fn marks_offer_a_quoted_command_only_for_a_readable_run_and_tick() {
    let scratch = Scratch::new("mark");
    let dir = session_of(&scratch, "dodge-counter", &[256]);
    let mut kept = sapphire_playtest::Kept::read(&dir).unwrap();
    let display = Path::new("QA Session's");
    let mark = |kept| Report::of(display, kept, &ALL).marks.remove(0);
    let command = mark(kept.clone()).command.unwrap();
    let path = Path::new(r"QA Session'\''s").join("runs/1/duel-1.sreplay");
    assert!(command.contains(&format!("--replay '{}' --at-tick 256 ", path.display())), "{command}");
    for tick in [0, 1001] {
        kept.document.marks[0].tick = tick;
        assert!(mark(kept.clone()).command.is_none());
    }
    fs::remove_file(dir.join(kept.document.runs[0].journal.as_ref().unwrap())).unwrap();
    let report = Report::read(&dir, &ALL).unwrap();
    assert!(report.marks[0].command.is_none());
    assert!(report.to_text().contains("cannot view this run"));
    assert!(!report.to_text().contains("--at-tick"));
}

/// A session's document comes off a tester's device: the files its runs name are read and written in the
/// session's directory alone.
#[test]
fn a_run_that_names_a_file_outside_its_session_is_refused() {
    let scratch = Scratch::new("outside");
    let dir = session_of(&scratch, "dodge-counter", &[]);
    let kept = sapphire_playtest::Kept::read(&dir).unwrap();
    let run = &kept.document.runs[0];
    let (file, journal) = (run.file.clone(), run.journal.clone().unwrap());
    let outside = scratch.0.join("duel-1.sreplay");
    fs::write(&outside, "someone's").unwrap();
    fs::copy(dir.join(&journal), scratch.0.join("duel-1.journal")).unwrap();
    fs::create_dir(dir.join("runs/1/checksums.x")).unwrap();
    let absolute = |name: &str| scratch.0.join(name).to_str().unwrap().replace('\\', "/");
    for (file, journal, architecture) in [
        ("../../duel-1.sreplay", journal.as_str(), ARCHITECTURE),
        (&absolute("duel-1.sreplay"), &journal, ARCHITECTURE),
        ("", &journal, ARCHITECTURE),
        (&file, "runs/../../../duel-1.journal", ARCHITECTURE),
        (&file, &absolute("duel-1.journal"), ARCHITECTURE),
        (&file, &journal, "x/../../../../../checksums"),
    ] {
        let mut document = kept.document.clone();
        document.runs[0].file = file.to_owned();
        document.runs[0].journal = Some(journal.to_owned());
        document.device.architecture = architecture.to_owned();
        fs::write(dir.join(DOCUMENT_FILE), sapphire_serialize::to_ron(&document).unwrap()).unwrap();
        let read = sapphire_playtest::Kept::read(&dir).unwrap();
        let settled = read.settle(&dir);
        assert!(fs::read(&outside).unwrap() == b"someone's", "{file:?} was written");
        assert!(!scratch.0.join("checksums.txt").exists(), "{architecture:?} was written");
        settled.unwrap();
        let error = read.runs[0].as_ref().expect_err(&format!("{file:?} from {journal:?} was read"));
        assert!(error.contains("isn't a path inside the session"), "{error}");
    }
}

/// A pull from a phone may bring links with the session: a run's folder that is one isn't in the session.
#[cfg(unix)]
#[test]
fn a_run_whose_folder_is_a_link_is_refused() {
    let scratch = Scratch::new("linked");
    let dir = session_of(&scratch, "dodge-counter", &[]);
    let (runs, outside) = (dir.join("runs"), scratch.0.join("outside"));
    fs::rename(&runs, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &runs).unwrap();
    let held = || {
        let mut files: Vec<_> =
            fs::read_dir(outside.join("1")).unwrap().map(|file| file.unwrap().file_name()).collect();
        files.sort();
        files
    };
    let before = held();
    let read = sapphire_playtest::Kept::read(&dir).unwrap();
    read.settle(&dir).unwrap();
    assert_eq!(held(), before, "settling wrote through the link");
    let error = read.runs[0].as_ref().unwrap_err();
    assert!(error.contains("isn't a path inside the session"), "{error}");
}

#[test]
fn old_reports_retain_the_minimum_without_inventing_a_peak() {
    let scratch = Scratch::new("old-forecast");
    let dir = session_of(&scratch, "dodge-counter", &[256]);
    let report = Report::read(&dir, &ALL).unwrap();
    let old: String = report
        .to_ron()
        .unwrap()
        .replace("version: 3,", "version: 2,")
        .lines()
        .filter(|line| {
            !line.contains("peak_forecast_usage:")
                && !line.contains("unavailable:")
                && !line.contains("crash_capture:")
        })
        .map(|line| format!("{line}\n"))
        .collect();
    let old = Report::from_ron(&old).unwrap();
    assert_eq!(old.frames.as_ref().unwrap().peak_forecast_usage, None);
    assert!(old.to_text().contains("Crash capture at launch: unknown"));
    assert!(old.to_text().contains("minimum forecast usage 0.20 (peak unknown)"));
}

/// A report written before M4 F3 (version 1) reads, counting no hits landed: it didn't count them.
#[test]
fn a_version_1_report_upgrades() {
    let scratch = Scratch::new("upgrade");
    let dir = session_of(&scratch, "dodge-counter", &[256]);
    let report = Report::read(&dir, &ALL).unwrap();
    let text = report.to_ron().unwrap();
    assert!(text.contains("version: 3,"), "{text}");
    let old: String = text
        .replace("version: 3,", "version: 1,")
        .lines()
        .filter(|line| !line.contains("damage_dealt:") && !line.contains("hits_landed:"))
        .map(|line| format!("{line}\n"))
        .collect();
    let upgraded = Report::from_ron(&old).unwrap();
    assert_eq!(upgraded.runs[0].whole.hits_landed, 0);
    assert_eq!(upgraded.runs[0].whole.damage_dealt, 0);
    let mut expected = report.clone();
    for run in &mut expected.runs {
        for counts in std::iter::once(&mut run.whole).chain(run.parts.iter_mut().map(|part| &mut part.counts))
        {
            counts.hits_landed = 0;
            counts.damage_dealt = 0;
        }
    }
    assert_eq!(upgraded, expected);
}

/// `ward-market` runs through the Market Court's gate, whose trigger starts its encounter, and fights there: the
/// run before the gate is outside any encounter, the fight is the market's, by its document.
#[test]
fn a_zones_run_is_cut_by_its_encounters() {
    let scratch = Scratch::new("market");
    let dir = session_of(&scratch, "ward-market", &[]);
    let report = Report::read(&dir, &ALL).unwrap();
    let run = &report.runs[0];
    assert_eq!(run.check, Check::Same);
    let parts = &run.parts;
    assert!(parts.len() >= 2, "{parts:?}");
    assert_eq!(parts[0].from, 1);
    assert!(parts[0].encounter.is_none(), "the run to the gate");
    let market = parts[1].encounter.as_ref().expect("the market's fight");
    assert_eq!(market.document.as_deref(), Some("content/zones/lantern_ward/market.encounter.ron"));
    assert_eq!(parts[1].from, parts[0].to + 1);
    assert!(parts.windows(2).all(|pair| pair[1].from == pair[0].to + 1), "every tick in one part");
    assert_eq!(parts.last().unwrap().to, u64::from(run.ticks));
    assert!(matches!(market.end, MetEnd::Cleared | MetEnd::RunEnded));
    assert!(parts[1].counts.presses > parts[0].counts.presses, "the fight is where it presses");
}
