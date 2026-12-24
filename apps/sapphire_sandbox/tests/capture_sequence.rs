//! `--capture-every` (M6 W25): what a sequence writes, run twice on a streamed walk and once against a plain capture.
//!
//! **The walk** goes through the benchmark's nature zone fast enough that places, plants and grass stream in between
//! the frames. Two runs write the same files, byte for byte, named by their ticks at each tier's own frame rate: with
//! MSAA, which Mobile-Low ships and Desktop-High is given here, because temporal AA's history carries on the code
//! value Metal's frames now and then differ by. The same pictures don't prove why: on a fast disk they'd match with
//! places landing late or in the reads' order. So the log has to say both that the zone streamed by steps and that
//! every step was settled.
//!
//! **The fight** streams nothing, so a sequence's last frame is a plain capture's of the same frames, with temporal
//! AA's history behind both.
//!
//! It draws, so it needs a dev build, a GPU and the `ci` benchmark, and is `#[ignore]`d: `cargo xtask bench-content
//! --preset ci --with-content`, then `cargo test -p sapphire_sandbox --features dev --test capture_sequence --locked
//! -- --ignored`. CI's app tests run it on lavapipe.
#![cfg(feature = "dev")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sapphire_testkit::golden::Image;

/// The frames each sequence plays.
const FRAMES: &str = "32";
/// The most a sequence's last frame and a plain capture's may be apart with temporal AA, as two runs of either may:
/// in code values, and in pixels.
const CODES: u8 = 4;
const PIXELS: usize = 24;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent).expect("apps/<app>").to_owned()
}

/// Captures `shot.png` in `dir`, emptied first, with `args`, and returns the PNGs written, by name, and the log.
fn capture(dir: &Path, args: &[&str]) -> (Vec<(String, Vec<u8>)>, String) {
    let content = workspace().join("target/bench/ci/with-content/desktop");
    assert!(
        content.join("zone_nature.spack").is_file(),
        "no nature zone cooked beside the content in {}: run `cargo xtask bench-content --preset ci --with-content`",
        content.display()
    );
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).expect("a folder");
    let output = Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"))
        .current_dir(workspace())
        .args(["--capture", dir.join("shot.png").to_str().expect("UTF-8"), "--size", "320x180"])
        .args(["--no-hot-reload", "--live-link", "off"])
        .args(args)
        .env("SAPPHIRE_LOG", "info")
        .env_remove("RUST_LOG")
        .env_remove("SAPPHIRE_CAPTURE_SEQUENCE")
        .env("SAPPHIRE_CONTENT_DIR", &content)
        .output()
        .expect("the sandbox starts");
    let log =
        format!("{}{}", String::from_utf8_lossy(&output.stderr), String::from_utf8_lossy(&output.stdout));
    assert!(output.status.success(), "{args:?}: it exited with {}:\n{log}", output.status);
    let mut written: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
        .expect("the folder")
        .map(|entry| entry.expect("a file").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "png"))
        .map(|path| {
            let name = path.file_name().expect("a name").to_string_lossy().into_owned();
            (name, fs::read(&path).expect("a PNG"))
        })
        .collect();
    written.sort();
    (written, log)
}

/// The number after `field=` in the log's last line that has one.
fn logged(log: &str, field: &str) -> Option<u32> {
    let (_, rest) = log.rsplit_once(&format!("{field}="))?;
    rest.split(|byte: char| !byte.is_ascii_digit()).next()?.parse().ok()
}

/// How far apart two frames are: the most by code values, and in how many pixels.
fn apart(a: &Image, b: &Image) -> (u8, usize) {
    let pixels = a.rgba.as_chunks::<4>().0.iter().zip(b.rgba.as_chunks::<4>().0);
    let by = pixels.map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
    by.fold((0, 0), |(most, differ), by| (most.max(by), differ + usize::from(by > 0)))
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("capture_sequence").join(name)
}

#[test]
#[ignore = "needs a dev build, a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn every_run_of_a_streamed_walks_sequence_writes_the_same_frames() {
    // Counted back from the capture's tick, 70, the first of the 32 frames at 39, or at 8 where they're 2 ticks apart.
    for (tier, aa, first) in [("desktop-high", Some("msaa"), 40), ("mobile-low", None, 10)] {
        let mut args =
            vec!["--zone", "nature", "--zone-walk", "walk:32", "--time-of-day", "10", "--tier", tier];
        args.extend(["--capture-frames", FRAMES, "--capture-ticks", "70", "--capture-every", "6"]);
        args.extend(aa.into_iter().flat_map(|aa| ["--aa", aa]));
        let (frames, log) = capture(&scratch(&format!("{tier}-first")), &args);
        let ticks = (first..=70).step_by(6).map(|tick| format!("shot-{tick:05}.png"));
        let expected: Vec<String> = ticks.chain(["shot.png".to_owned()]).collect();
        let names: Vec<&String> = frames.iter().map(|(name, _)| name).collect();
        assert_eq!(names, expected.iter().collect::<Vec<_>>(), "{tier}");
        let [.., (_, before), (_, last), (_, captured)] = &frames[..] else { panic!("{tier}: {names:?}") };
        assert!(last == captured, "{tier}: the last frame is the capture");
        assert!(before != last, "{tier}: the walk moves");
        // What makes the runs the same on any disk, which the pictures alone can't show.
        let paced =
            log.lines().any(|line| line.contains("zones stream at this pace") && line.contains("Steps"));
        assert!(paced, "{tier}: the zone didn't stream by steps:\n{log}");
        let settled = logged(&log, "settle_passes");
        assert!(
            settled >= Some(31),
            "{tier}: {settled:?} passes settled the 31 steps between the frames:\n{log}"
        );
        let (again, _) = capture(&scratch(&format!("{tier}-second")), &args);
        assert_eq!(again.len(), frames.len(), "{tier}");
        for ((name, one), (second, other)) in frames.iter().zip(&again) {
            assert!(name == second && one == other, "{tier}: {name} differs between two runs");
        }
    }
}

#[test]
#[ignore = "needs a dev build, a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn a_sequences_last_frame_is_a_plain_captures_where_nothing_streams() {
    let fight = [
        "--arena",
        "--replay",
        "tests/replays/arena-fight-won.sreplay",
        "--tier",
        "desktop-high",
        "--capture-frames",
        FRAMES,
        "--capture-ticks",
        "120",
    ];
    let (plain, _) = capture(&scratch("plain"), &[&fight[..], &["--capture-step", "1"]].concat());
    let (sequence, _) = capture(&scratch("sequence"), &[&fight[..], &["--capture-every", "10"]].concat());
    let [(_, _)] = &plain[..] else { panic!("a plain capture writes one file") };
    let names: Vec<&str> = sequence.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["shot-00090.png", "shot-00100.png", "shot-00110.png", "shot-00120.png", "shot.png"]);
    let read = |of: &str, name: &str| Image::read_png(&scratch(of).join(name)).expect("a PNG");
    let capture = read("plain", "shot.png");
    let (most, differ) = apart(&capture, &read("sequence", "shot-00120.png"));
    assert!(
        most <= CODES && differ <= PIXELS,
        "{differ} pixels differ from a plain capture's, by at most {most}"
    );
    let (_, moved) = apart(&capture, &read("sequence", "shot-00110.png"));
    assert!(moved > 100 * PIXELS, "the fight moves: {moved} pixels");
}

/// Mobile-Low's first rung sheds a level of bloom. A single frame must already show it at the hit.
#[test]
#[ignore = "needs a dev build, a GPU and the ci benchmark beside the cooked content"]
fn the_first_frame_draws_the_forced_rung() {
    let hit = |name: &str, flags: &[&str]| {
        let dir = scratch(name);
        let mut args = vec!["--look-dev", "hero", "--time-of-day", "12", "--tier", "mobile-low"];
        args.extend(["--replay", "tests/replays/fight.sreplay", "--cues"]);
        args.extend(["--capture-ticks", "71", "--capture-frames", "1"]);
        args.extend_from_slice(flags);
        capture(&dir, &args);
        Image::read_png(&dir.join("shot.png")).expect("the hit")
    };
    let forced = hit("forced", &["--rung", "1"]);
    let (most, differ) = apart(&forced, &hit("unforced", &[]));
    assert!(most > CODES && differ > PIXELS, "the hit must show the difference in bloom");
    let shed = hit("shed", &["--shed", "sky-face-rate", "--shed", "bloom-level"]);
    let (most, differ) = apart(&forced, &shed);
    assert!(
        most <= CODES && differ <= PIXELS,
        "{differ} pixels differ from explicit shedding by up to {most}"
    );
}
