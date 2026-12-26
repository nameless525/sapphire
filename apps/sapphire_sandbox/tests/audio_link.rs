//! A pushed cue changes the next play (M6 U12b), end to end: a dev sandbox offscreen plays `--cue swing` through the
//! real mixer into its offline output (`--offline-audio`: no device opens, nothing is heard), and live link pushes an
//! audio pack whose `swing` has another priority and a volume curve, then another with the curve changed. Read
//! through the link's audio report: the next start plays the edited cue, while a voice playing at the push plays on
//! as it started, by U4b's rule: at its start's priority, and, once the curve it follows changes, holding what it
//! sounds like rather than following. On the proving ground, whose ambience joins the mixer as the zone's
//! (`follow_zone`), the cue plays all the same and a push changes it, and a pushed bed's sound is held by the stage's
//! one rule, as a zone's loop: still streamed, not decoded whole.
//!
//! It needs a `dev` build, a GPU and cooked content: `cargo xtask content`, then
//! `cargo test -p sapphire_sandbox --features dev --test audio_link -- --ignored`.
#![cfg(feature = "dev")]

mod serve;

#[path = "support/link_files.rs"]
mod link_files;
use link_files::LinkFiles;

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Cue, CueCurve, CurvePoint, CurveTarget};
use sapphire_assets::pack::{PackAsset, PackReader, write_pack};
use sapphire_assets::sound::Sound;
use sapphire_livelink::Client;
use sapphire_livelink::protocol::AudioReport;
use sapphire_time::Stopwatch;

/// `content/audio/swing.cue.ron`'s sidecar, as `--cue swing` names it.
const SWING: AssetId = AssetId::from_text("e595fa42-bdd3-4e6e-845c-52684b76f8ed");
/// `content/audio/ambience/breeze.cue.ron`'s sidecar: the proving ground's breeze, a bed over the whole ground.
const BREEZE: AssetId = AssetId::from_text("81cacce7-4f03-4f65-ad44-1d2e82f63e2c");
/// How long a sandbox has to build its scene's pipelines, slowly on a CPU rasterizer.
const STARTUP: Duration = Duration::from_secs(300);
/// How long the mixer has to show something it should within a moment, under a loaded machine.
const PATIENCE: Duration = Duration::from_secs(60);

/// The dev sandbox, offscreen, mixing `--cue swing` offline, listening on a port of its own.
struct App {
    child: Child,
    files: LinkFiles,
}

impl App {
    /// The sandbox with `extra` after the fixed flags: a zone, say.
    fn start(extra: &[&str]) -> Self {
        let cook = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/content/desktop");
        Self::with_content(extra, &cook, false)
    }

    fn with_content(extra: &[&str], cook: &Path, watch: bool) -> Self {
        let files = LinkFiles::new();
        let file = fs::File::create(&files.log).expect("a log");
        // A swing every tenth of a second, each a few tenths long: voices of it overlap, so one plays across a push.
        let child = Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"))
            .args(["--offscreen", "--size", "160x90", "--frames", "72000"])
            .args((!watch).then_some("--no-hot-reload"))
            .args(["--live-link", "listen=127.0.0.1:0", "--live-link-address"])
            .arg(&files.said)
            .args(["--offline-audio", "--cue", "swing", "--cue-repeat", "0.1"])
            .args(extra)
            .env("SAPPHIRE_LOG", "info")
            .env_remove("RUST_LOG")
            .env("SAPPHIRE_CONTENT_DIR", cook)
            .arg("--quit-on-stdin-eof")
            .stdin(Stdio::piped())
            .stdout(file.try_clone().expect("the log"))
            .stderr(Stdio::from(file))
            .spawn()
            .expect("the sandbox starts");
        Self { child, files }
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.files.log).unwrap_or_default()
    }

    fn connect(&mut self) -> Client {
        let started = Stopwatch::start();
        loop {
            if let Some(address) =
                fs::read_to_string(&self.files.said).ok().and_then(|text| text.parse().ok())
                && let Ok(mut client) = Client::connect(address)
                && client.status().is_ok()
            {
                return client;
            }
            self.assert_running();
            assert!(started.elapsed() < STARTUP, "it never answered:\n{}", self.log());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn assert_running(&mut self) {
        if let Some(status) = self.child.try_wait().expect("the sandbox's status") {
            panic!("the sandbox exited with {status}:\n{}", self.log());
        }
    }

    /// Asks for the audio until `done` finds what it wants.
    fn until<T>(
        &mut self,
        client: &mut Client,
        what: &str,
        mut done: impl FnMut(&AudioReport) -> Option<T>,
    ) -> T {
        let started = Stopwatch::start();
        loop {
            let report = client.audio().expect("an audio report");
            if let Some(found) = done(&report) {
                return found;
            }
            self.assert_running();
            assert!(started.elapsed() < PATIENCE, "never saw {what}: {report:#?}\n{}", self.log());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        serve::stop(&mut self.child, &self.files.log);
    }
}

/// The cooked audio pack with `swing`'s priority set to `priority`, everything else as it was.
fn with_swing_priority(pack: &[u8], priority: u8, curve_db: f32) -> Vec<u8> {
    with_changed(pack, priority, curve_db, None)
}

/// [`with_swing_priority`], and `sound`, if any, given a mouth curve: the same stream, other bytes, so a push
/// changes its hash and the stage reads it again and holds it anew.
fn with_changed(pack: &[u8], priority: u8, curve_db: f32, sound: Option<AssetId>) -> Vec<u8> {
    let reader = PackReader::new(pack).expect("the cooked audio pack reads");
    let toc = reader.toc();
    let assets = toc
        .entries()
        .iter()
        .map(|entry| {
            let mut bytes = reader.read(entry.id).expect("an asset reads").to_vec();
            if entry.id == SWING {
                let mut cue =
                    Cue::read(&reader.read(SWING).expect("swing reads")).expect("a cue").to_owned_cue();
                cue.priority = priority;
                // A volume curve on a parameter nothing sets, reading its default: the voice follows it, and a
                // curve changed by a push makes a voice playing hold what it sounds like (U4b's rule).
                cue.curves = vec![CueCurve {
                    on: "u12b_push".to_owned(),
                    target: CurveTarget::Volume,
                    points: vec![CurvePoint { at: 0.0, value: 0.0 }, CurvePoint { at: 1.0, value: curve_db }],
                    default: 0.0,
                }];
                bytes = cue.to_cooked().expect("cooks").to_vec();
            }
            if Some(entry.id) == sound {
                let held = Sound::read(&bytes).expect("a sound").to_sound();
                bytes = held.with_mouth().expect("decodes").to_cooked().expect("cooks").to_vec();
            }
            let dependencies = toc.dependencies(entry).to_vec();
            let mut asset = PackAsset::encode(entry.id, entry.kind, entry.codec, &bytes, dependencies, 3)
                .expect("encodes");
            asset.pipeline_keys = toc.pipeline_keys_of(entry).to_vec();
            asset.name = toc.named().find(|(named, _)| named.id == entry.id).map(|(_, name)| name.to_owned());
            asset
        })
        .collect();
    write_pack(assets).expect("a pack")
}

#[test]
#[ignore = "needs a dev build, a GPU and cooked content"]
fn a_disk_recook_reaches_the_same_mixer_as_a_push() {
    let cook = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/content/desktop");
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("audio-recook-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    // Only the private audio copy changes. Share the remaining immutable packs with the cook.
    for entry in fs::read_dir(&cook).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            let to = root.join(entry.file_name());
            if entry.file_name() == "audio.spack" || fs::hard_link(entry.path(), &to).is_err() {
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }
    let path = root.join("audio.spack");
    let cooked = fs::read(&path).unwrap();
    let (before, after) = swing_priorities(&cooked);
    let mut app = App::with_content(&[], &root, true);
    let mut client = app.connect();
    let heard = |report: &AudioReport, priority| {
        let mut swings = report.voices.iter().filter(|voice| voice.cue == SWING).peekable();
        swings.peek()?;
        swings.all(|voice| voice.priority == priority).then_some(())
    };
    app.until(&mut client, "the original swing", |report| heard(report, before));
    let next = root.join("audio.partial");
    let land = |pack: &[u8]| {
        fs::write(&next, pack).unwrap();
        fs::rename(&next, &path).unwrap();
    };
    // The recook lands damaged first, the swing unreadable under the table it should have, then whole.
    let recooked = with_swing_priority(&cooked, after, -6.0);
    let mut damaged = recooked.clone();
    let reader = PackReader::new(&recooked).unwrap();
    let swing = reader.toc().stored_range(reader.toc().find(SWING).unwrap());
    damaged[swing.start as usize..swing.end as usize].fill(0);
    land(&damaged);
    let started = Stopwatch::start();
    while !app.log().contains("pack changed") {
        app.assert_running();
        assert!(started.elapsed() < PATIENCE, "the damaged pack never landed:\n{}", app.log());
        std::thread::sleep(Duration::from_millis(5));
    }
    land(&recooked);
    app.until(&mut client, "the recooked swing", |report| heard(report, after));
    client.push_pack("audio", &cooked).expect("push the original");
    app.until(&mut client, "the restored swing", |report| heard(report, before));
    drop(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "needs a dev build, a GPU and cooked content"]
fn a_pushed_cue_plays_at_the_next_start_and_a_playing_voice_plays_on() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cooked = fs::read(workspace.join("target/content/desktop/audio.spack")).expect("a desktop cook");
    let before = {
        let reader = PackReader::new(&cooked).expect("reads");
        Cue::read(&reader.read(SWING).expect("swing reads")).expect("a cue").priority
    };
    let after = if before < 200 { before + 40 } else { before - 40 };
    let mut app = App::start(&[]);
    let mut client = app.connect();

    // The run mixes: a swing plays, the mix's buses are metered and its counters are the mixer's.
    let playing = app.until(&mut client, "a swing playing", |report| {
        report.voices.iter().any(|voice| voice.cue == SWING).then(|| report.clone())
    });
    assert!(playing.playing && playing.counters.voices >= 1, "{playing:#?}");
    assert!(playing.buses.len() >= 5 && playing.buses.iter().all(|bus| bus.rms_db.is_some()), "{playing:#?}");
    assert!(playing.voices.iter().filter(|voice| voice.cue == SWING).all(|voice| voice.priority == before));
    assert!(
        playing.voices.iter().filter(|voice| voice.cue == SWING).all(|voice| !voice.following),
        "no curves"
    );

    // The first push: another priority, and a curve. One report with both: a swing started before the push,
    // playing on at the priority it started with and following nothing, and one started after, at the pushed cue's
    // and following its curve.
    let outcome =
        client.push_pack("audio", &with_swing_priority(&cooked, after, -6.0)).expect("the push lands");
    assert!(outcome.changed >= 1, "{outcome:?}");
    let both = app.until(&mut client, "an old swing beside a new one", |report| {
        let swings = || report.voices.iter().filter(|voice| voice.cue == SWING);
        (swings().any(|voice| voice.priority == before && !voice.following)
            && swings().any(|voice| voice.priority == after && voice.following))
        .then(|| report.clone())
    });
    // Every later start plays the pushed cue: once the voices from before have ended, none is left at the old.
    let later = app.until(&mut client, "only pushed swings", |report| {
        let swings: Vec<_> = report.voices.iter().filter(|voice| voice.cue == SWING).collect();
        (!swings.is_empty() && swings.iter().all(|voice| voice.priority == after && voice.following))
            .then(|| report.clone())
    });
    assert!(later.counters.cues_played > both.counters.cues_played, "{later:#?}");

    // The second push changes the curve (U4b's rule): a swing that followed the first push's curve holds what it
    // sounds like, no longer following, beside one started after, following the new curve.
    let again = if after < 200 { after + 1 } else { after - 1 };
    let outcome =
        client.push_pack("audio", &with_swing_priority(&cooked, again, -12.0)).expect("the push lands");
    assert!(outcome.changed >= 1, "{outcome:?}");
    app.until(&mut client, "a holding swing beside a following one", |report| {
        let swings = || report.voices.iter().filter(|voice| voice.cue == SWING);
        (swings().any(|voice| voice.priority == after && !voice.following)
            && swings().any(|voice| voice.priority == again && voice.following))
        .then_some(())
    });
    let text = app.log();
    assert!(text.contains("a pushed pack's audio added again"), "{text}");
    assert!(!text.contains("audio stream started"), "no device opens:\n{text}");
}

/// The cooked audio pack's priority for `swing`, and another to push.
fn swing_priorities(cooked: &[u8]) -> (u8, u8) {
    let reader = PackReader::new(cooked).expect("reads");
    let before = Cue::read(&reader.read(SWING).expect("swing reads")).expect("a cue").priority;
    (before, if before < 200 { before + 40 } else { before - 40 })
}

#[test]
#[ignore = "needs a dev build, a GPU and cooked content"]
fn on_a_zone_with_sounds_the_cue_plays_and_a_pushed_bed_still_streams() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cooked = fs::read(workspace.join("target/content/desktop/audio.spack")).expect("a desktop cook");
    let (before, after) = swing_priorities(&cooked);
    let mut app = App::start(&["--zone", "proving_ground"]);
    let mut client = app.connect();

    // `--offline-audio`'s cue plays on a zone with sounds (line 29's review: the ambience alone came first, and no
    // cue played), and the zone's ambience joins it through `follow_zone`: the breeze, streamed.
    let playing = app.until(&mut client, "a swing beside the breeze, streamed", |report| {
        let swing = report.voices.iter().any(|voice| voice.cue == SWING && voice.priority == before);
        let breeze = report.voices.iter().find(|voice| voice.cue == BREEZE);
        (swing && report.counters.streams >= 1)
            .then_some(())
            .and(breeze)
            .map(|breeze| (breeze.sound, report.clone()))
    });
    let (bed, playing) = playing;
    let whole = {
        let reader = PackReader::new(&cooked).expect("reads");
        let sound = Sound::read(&reader.read(bed).expect("the bed reads")).expect("a sound").to_sound();
        u64::from(sound.frames) * u64::from(sound.channels) * 2
    };
    // Held whole, the mixer keeps a sound within ±1 as 16-bit samples (`SoundStorage`), its smallest: the breeze, 8 s
    // mono at 48 kHz, is 0.77 MB so, which the bound below would see four times over.
    assert!(whole > 500_000, "the bed decoded whole would show: {whole} bytes");

    // A push changes the cue and the bed's sound: the next swing plays at the pushed priority, and the bed's sound,
    // read again, is held as the zone's loop it is, streamed, not decoded whole as an effect's.
    let outcome =
        client.push_pack("audio", &with_changed(&cooked, after, -6.0, Some(bed))).expect("the push lands");
    assert!(outcome.changed >= 2, "{outcome:?}");
    let pushed = app.until(&mut client, "a pushed swing", |report| {
        report
            .voices
            .iter()
            .any(|voice| voice.cue == SWING && voice.priority == after)
            .then(|| report.clone())
    });
    let added = Stopwatch::start();
    while !app.log().contains("a pushed pack's audio added again") {
        app.assert_running();
        assert!(added.elapsed() < PATIENCE, "never added again:\n{}", app.log());
        std::thread::sleep(Duration::from_millis(20));
    }
    let report = client.audio().expect("an audio report");
    // Streamed again, the bed adds nothing decoded (its rings are made once): the bytes stay where they were, within
    // a quarter of the bed held whole. The voice playing at the push keeps the stream it started with under either
    // rule, so the streams open say nothing here: the bytes are what tell.
    for later in [&pushed, &report] {
        assert!(
            later.counters.decoded_bytes < playing.counters.decoded_bytes + whole / 4,
            "the pushed bed isn't held whole: {} before, {} now, {whole} whole",
            playing.counters.decoded_bytes,
            later.counters.decoded_bytes,
        );
    }
    let text = app.log();
    assert!(text.contains("a zone's ambience joined the mixer"), "{text}");
    assert!(!text.contains("audio stream started"), "no device opens:\n{text}");
}
