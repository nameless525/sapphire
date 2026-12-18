//! A real kill: a helper process installs a staged release, and this one kills it at a moment that changes
//! each round. After every kill the app must start on exactly one whole release, the one it had or the one
//! being installed; a round after a kill goes on from what the kill left, and once an install finishes the
//! next round starts afresh.
//!
//! `Child::kill` is `SIGKILL` on Unix and `TerminateProcess` on Windows: nothing runs in the helper after
//! it. It's the process that dies, not the OS, so the page cache survives every kill; a power cut is
//! `durable_replace`'s flushes, whose docs say where each OS's guarantee stops.
//!
//! An optional group's install (M6 U13b) is killed the same way: after every kill the group is held whole or not
//! at all, and the next round's install finishes it.
//!
//! The kills aim at the install itself, not at the helper's start or exit: the helper says on its stdout when its
//! install begins, and when it has returned with how long it took by its own clock; each round sleeps from the first
//! word a random part of a little more than an install's length (the median of five runs' own times). Timed from
//! the spawn, as they were, the kills mostly landed in the process's start or after the install was over (a macOS
//! runner had 2 of 240 group kills land mid-install, 2026-12-18).
//!
//! Its own `main` (`harness = false`), because the test binary is also the helper.

#![allow(clippy::print_stdout, reason = "with no harness, this says how the kills landed")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{
    APP_BUILD, GROUP, NOW, ShippedDir, TestDir, assert_starts_on, first_release, listing, second_release,
    stage, stage_group, voiced,
};
use sapphire_patch::{InstallOutcome, Installation};

const ROUNDS: usize = 120;

/// What a helper writes to its stdout as its install begins.
const BEGINS: &str = "installing";
/// What a helper writes to its stdout once its install has returned `Ok`, before the install's length in
/// microseconds.
const ENDS: &str = "installed";

/// The helper: installs what's staged in `staging` over the app that shipped `shipped`, with its root at
/// `root`, and exits 0 once it's installed.
fn installer(shipped: &Path, root: &Path, staging: &Path) -> ExitCode {
    let mut installation = Installation::open(ShippedDir(shipped.to_owned()), root, &[]).expect("opens");
    tell(BEGINS);
    let started = clock();
    match installation.install(staging, NOW, APP_BUILD) {
        Ok(InstallOutcome::Installed { .. } | InstallOutcome::UpToDate { .. }) => {
            tell(&format!("{ENDS} {}", started.elapsed().as_micros()));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("the helper's install: {error}");
            ExitCode::from(2)
        }
    }
}

/// The group's helper: installs the group staged in `staging` beside the release the app shipped.
fn group_installer(shipped: &Path, root: &Path, staging: &Path) -> ExitCode {
    let mut installation = Installation::open(ShippedDir(shipped.to_owned()), root, &[]).expect("opens");
    tell(BEGINS);
    let started = clock();
    match installation.install_group(staging, GROUP) {
        Ok(_) => {
            tell(&format!("{ENDS} {}", started.elapsed().as_micros()));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("the helper's group install: {error}");
            ExitCode::from(2)
        }
    }
}

/// Now, for the helper to time its own install: timed by the test, the length could come out near zero when the test
/// is woken late on a loaded machine and reads both of the helper's words at once.
fn clock() -> Instant {
    #[allow(
        clippy::disallowed_methods,
        reason = "spreads the kills over an install's length; nothing here ships"
    )]
    Instant::now()
}

/// Tells the test where the helper's install is, at once: the test times its kills from [`BEGINS`].
fn tell(word: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{word}").expect("tells the test");
    out.flush().expect("tells the test now");
}

/// Starts the helper `exe` as `role` on `shipped`, `root` and `staging`, its stdout piped to say where its
/// install is. The pipe stays open as long as the `Child`, so the helper's last word never meets a closed pipe.
fn start(exe: &Path, role: &str, shipped: &Path, root: &Path, staging: &Path) -> Child {
    Command::new(exe)
        .arg(role)
        .arg(shipped)
        .arg(root)
        .arg(staging)
        .stdout(Stdio::piped())
        .spawn()
        .expect("starts")
}

/// Waits until the helper says `word`, and returns what it said after it; `None` if it ended without saying it
/// (its exit status tells why).
fn hear(out: &mut impl BufRead, word: &str) -> Option<String> {
    let mut line = String::new();
    out.read_line(&mut line).expect("reads the helper");
    if line.is_empty() {
        return None;
    }
    let rest = line.trim_end().strip_prefix(word);
    let rest = rest.unwrap_or_else(|| panic!("the helper said {line:?}, not {word:?}"));
    Some(rest.trim_start().to_owned())
}

/// How long the helper's install takes, from its start to its return by the helper's own clock: the median of five
/// runs, each from `afresh` and not killed. A median, so the first, cold run doesn't set it.
fn install_length(spawn: impl Fn() -> Child, afresh: impl Fn()) -> Duration {
    let mut lengths: Vec<Duration> = (0..5)
        .map(|_| {
            afresh();
            let mut helper = spawn();
            let mut out = BufReader::new(helper.stdout.as_mut().expect("piped"));
            let begun = hear(&mut out, BEGINS).is_some();
            let micros = hear(&mut out, ENDS);
            drop(out);
            let status = helper.wait().expect("waits");
            assert!(begun && status.success(), "an install that isn't killed finishes: {status}");
            let micros = micros.expect("the helper says how long its install took");
            Duration::from_micros(micros.parse().expect("a length in microseconds"))
        })
        .collect();
    afresh();
    lengths.sort();
    lengths[lengths.len() / 2]
}

/// Plays a round: spawns the helper, waits for its install to begin, sleeps a random part of 1.2 × `length` and
/// kills it if it's still running. Returns whether it was killed; a helper that wasn't has exited 0.
fn kill_round(spawn: impl Fn() -> Child, length: Duration, random: &mut u64, round: usize) -> bool {
    let mut helper = spawn();
    if hear(&mut BufReader::new(helper.stdout.as_mut().expect("piped")), BEGINS).is_none() {
        let status = helper.wait().expect("reaps the helper");
        panic!("round {round}: the helper ended before its install began: {status}");
    }
    let wait = length.mul_f64(1.2).as_micros() as u64;
    thread::sleep(Duration::from_micros(next_random(random) % wait.max(1)));
    let killed = helper.try_wait().expect("polls").is_none();
    if killed {
        helper.kill().expect("kills the helper");
    }
    let status = helper.wait().expect("reaps the helper");
    assert!(killed || status.success(), "round {round}: the helper failed: {status}");
    killed
}

/// Kills a group's install at a moment that changes each round: held whole or not at all after each.
fn group_kill_loop(dir: &TestDir) {
    let content = voiced(0);
    let (shipped, root, staging) =
        (dir.join("group-shipped"), dir.join("group-root"), dir.join("group-staging"));
    content.write_install_without(&shipped, 1, &[GROUP]);
    let exe = std::env::current_exe().expect("this test's path");
    let spawn = || start(&exe, "--group-installer", &shipped, &root, &staging);
    let afresh = || {
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&staging);
        stage_group(&staging, &content, 1, GROUP);
    };
    let length = install_length(spawn, afresh);

    let mut random = 0x0047_726f_7570_7321;
    let (mut held, mut not, mut half, mut rounds) = (0, 0, 0, 0);
    // Half the rounds at least, and then on until enough have landed each way to prove anything, as a margin
    // for a machine whose installs vary.
    for round in 0..ROUNDS {
        if round >= ROUNDS / 2 && half >= 3 && held >= 3 {
            break;
        }
        rounds += 1;
        let killed = kill_round(spawn, length, &mut random, round);
        let installation = Installation::open(ShippedDir(shipped.clone()), &root, &[]).expect("opens");
        assert_starts_on(&installation, &shipped, &content, 1);
        if installation.holds(GROUP) {
            held += 1;
            afresh();
        } else {
            assert!(killed, "round {round}: the group's install finished and it isn't held");
            not += 1;
            if listing(&root).iter().any(|name| name.starts_with("packs/")) {
                half += 1;
            }
        }
    }
    println!(
        "{rounds} rounds over a {length:?} group install: {not} killed before it was held ({half} with a part in \
         place or half made), {held} held"
    );
    assert!(half >= 3, "too few kills landed mid-install to prove anything");
    assert!(held >= 3, "too few group installs finished");
}

/// xorshift64: the kills only need to spread out, and to be the same each run.
fn next_random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn kill_loop(dir: &TestDir) {
    let (first, second) = (first_release(), second_release());
    let (shipped, root, staging) = (dir.join("shipped"), dir.join("root"), dir.join("staging"));
    first.write_install(&shipped, 1);
    let exe = std::env::current_exe().expect("this test's path");
    let spawn = || start(&exe, "--installer", &shipped, &root, &staging);
    let afresh = || {
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&staging);
        stage(&staging, &first, &second, 2);
    };
    let length = install_length(spawn, afresh);

    let mut random = 0x5361_7070_6869_7265;
    let (mut before, mut after, mut finished, mut mid) = (0, 0, 0, 0);
    for round in 0..ROUNDS {
        let killed = kill_round(spawn, length, &mut random, round);

        let mut installation = Installation::open(ShippedDir(shipped.clone()), &root, &[]).expect("opens");
        if installation.version() == 2 {
            assert_starts_on(&installation, &shipped, &second, 2);
            if killed {
                after += 1
            } else {
                finished += 1
            }
            installation.confirm_launch().expect("confirms");
            afresh();
        } else {
            assert!(killed, "round {round}: the install finished on release {}", installation.version());
            assert_starts_on(&installation, &shipped, &first, 1);
            before += 1;
            // Killed with some of release 2 already in place under the root.
            if listing(&root).iter().any(|name| name.starts_with("packs/")) {
                mid += 1;
            }
        }
    }
    println!(
        "{ROUNDS} rounds over a {length:?} install: {before} killed before the switch ({mid} with packs half \
         made), {after} killed after it, {finished} finished"
    );
    assert!(mid >= 5, "too few kills landed mid-install to prove anything");
    assert!(after + finished >= 5, "too few installs finished");
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--installer") => {
            return installer(Path::new(&args[2]), Path::new(&args[3]), Path::new(&args[4]));
        }
        Some("--group-installer") => {
            return group_installer(Path::new(&args[2]), Path::new(&args[3]), Path::new(&args[4]));
        }
        // Libtest's own questions: this has no ignored tests to run or list.
        Some("--ignored" | "--list") => return ExitCode::SUCCESS,
        _ => {}
    }
    let dir = TestDir::new("install_kill");
    kill_loop(&dir);
    group_kill_loop(&dir);
    ExitCode::SUCCESS
}
