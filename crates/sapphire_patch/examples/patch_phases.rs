//! One patch taken through the crate's API, phase by phase, as the game's boot takes it (`game_flow::update`):
//! what each phase costs, what it moves and what the patch directory holds (exit test 8, `docs/m6-exit-run.md`;
//! `tools/patch_rehearsal/rehearse.py` drives it):
//!
//! ```text
//! cargo run --profile tools -p sapphire_patch --example patch_phases -- <shipped content> <patch directory> <host>
//! ```
//!
//! It opens the installation (`<patch directory>/installed`), reads what's installed, downloads into
//! `<patch directory>/staging`, installs, hashes the packs it installed again (what the install's last check
//! reads), confirms the launch, then opens and checks once more, as every later launch does. It prints one
//! `key=value` line a measurement: the `_ms` ones are times, so worth reading only on a quiet machine, and the
//! rest are counts, including a sample. After `install_ms`, one line counts and times each of the install's steps on the
//! disk (M6 K2d): its writes, clones, flushes (`sync_file` and `sync_dir` the full ones, `sync_part` and
//! `sync_part_dir` those the manifest's full flush persists), renames and removals. The release is trusted by
//! [`TEST_KEY`], so it rehearses test releases only.

#![allow(clippy::print_stdout)]

use std::error::Error;
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use sapphire_assets::pack::{HEADER_LEN, PackHeader, Toc};
use sapphire_patch::{
    Download, HttpTransport, InstallOutcome, InstallSteps, Installation, Installed, Location, Outcome, Phase,
    Request, Retries, Room, Roots, TEST_KEY, Timeouts,
};
use sapphire_platform::{Host, OsSteps, ReplaceSteps};
use sapphire_time::Stopwatch;

type Failure = Box<dyn Error>;

/// The app build that reads the rehearsal's releases: none asks for a later one.
const APP_BUILD: u32 = u32::MAX;
const SAMPLE_INTERVAL_MS: u64 = 50;

fn main() -> Result<(), Failure> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [content, patch, url] = &args[..] else {
        return Err("usage: patch_phases <shipped content> <patch directory> <host>".into());
    };
    run(content, patch, url.to_str().ok_or("the host's URL isn't UTF-8")?)?;
    Ok(())
}

/// What a patch moved and held, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    /// What the download fetched, by its own count.
    pub received: u64,
    /// The packs the install wrote, read back whole.
    pub installed_packs: usize,
    pub installed_bytes: u64,
    /// What the patch directory holds once the launch is confirmed.
    pub settled: u64,
    /// Staged and installed files together, just before clearing the staging.
    pub held_before_clear: u64,
}

/// Takes the patch `url` serves over the content shipped in `content`, under `patch`.
pub fn run(content: &Path, patch: &Path, url: &str) -> Result<Counts, Failure> {
    let stop = AtomicBool::new(false);
    let peak = AtomicU64::new(0);
    thread::scope(|scope| {
        // What the patch directory holds, sampled while everything runs.
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                peak.fetch_max(held(patch).0, Ordering::Relaxed);
                thread::sleep(Duration::from_millis(SAMPLE_INTERVAL_MS));
            }
        });
        // The scope waits for the sampler, so a panic in a phase must stop it too.
        let _stop = StopOnDrop(&stop);
        phases(content, patch, url)
    })
    .inspect(|_| {
        println!("held_peak_sampled={} sample_interval_ms={SAMPLE_INTERVAL_MS}", peak.load(Ordering::Relaxed))
    })
}

/// Stops the sampler however the phases end.
struct StopOnDrop<'a>(&'a AtomicBool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn phases(content: &Path, patch: &Path, url: &str) -> Result<Counts, Failure> {
    let (root, staging) = (patch.join("installed"), patch.join("staging"));
    let shipped = Host::with_content_at(content).content().clone();
    let all = Stopwatch::start();

    let watch = Stopwatch::start();
    let mut installation = Installation::open(shipped.clone(), &root, &[TEST_KEY])?;
    println!("open_ms={}", ms(&watch));
    let watch = Stopwatch::start();
    let installed = installation.installed()?;
    println!("installed_tables_ms={}", ms(&watch));
    memory("after_tables");

    let watch = Stopwatch::start();
    let room = installation.room();
    let download = Download::start(
        request(installed, &staging, room),
        HttpTransport::new(url, Roots::Platform, Timeouts::default())?,
    )?;
    let (mut read_at, mut fetch_at, mut planned) = (None, None, 0);
    while !download.is_finished() {
        let progress = download.progress();
        match progress.phase {
            Phase::Reading => _ = read_at.get_or_insert_with(|| watch.elapsed()),
            Phase::Fetching => {
                fetch_at.get_or_insert_with(|| watch.elapsed());
                planned = progress.total;
            }
            _ => {}
        }
        thread::sleep(Duration::from_millis(1));
    }
    let outcome = download.join()?;
    let since_start = |at: Option<Duration>| at.map_or("-".to_owned(), millis);
    println!(
        "reading_from_ms={} fetching_from_ms={} download_ms={}",
        since_start(read_at),
        since_start(fetch_at),
        ms(&watch)
    );
    let Outcome::Staged(staged) = outcome else {
        return Err(format!("the host serves nothing newer: {outcome:?}").into());
    };
    let (staged_bytes, staged_files) = held(&staging);
    println!(
        "planned={planned} received={} staged_bytes={staged_bytes} staged_files={staged_files}",
        staged.received
    );
    memory("after_download");

    let watch = Stopwatch::start();
    let mut steps = Timed { patch, staging: &staging, before_clear: None, steps: Vec::new() };
    let outcome =
        installation.install_with(&staging, sapphire_time::calendar_seconds(), APP_BUILD, &mut steps)?;
    println!("install_ms={} outcome={outcome:?}", ms(&watch));
    steps.print();
    if !matches!(outcome, InstallOutcome::Installed { .. }) {
        return Err(format!("the staged release didn't install: {outcome:?}").into());
    }
    let held_before_clear = steps.before_clear.ok_or("the install didn't clear its staging")?;
    println!("held_before_clear={held_before_clear}");
    memory("after_install");
    println!("held_after_install={}", held(patch).0);

    let watch = Stopwatch::start();
    let (mut installed_packs, mut installed_bytes) = (0, 0);
    for pack in &installation.current().packs {
        if let Some(Location::Patched(path)) = installation.pack(&pack.name) {
            installed_bytes += read_back(&path)?;
            installed_packs += 1;
        }
    }
    println!(
        "read_back_ms={} installed_packs={installed_packs} installed_bytes={installed_bytes}",
        ms(&watch)
    );

    let watch = Stopwatch::start();
    installation.confirm_launch()?;
    println!("confirm_ms={}", ms(&watch));
    let (settled, settled_files) = held(patch);
    println!("settled={settled} settled_files={settled_files}");
    println!("patch_ms={}", ms(&all));

    // Every later launch: open, read every pack's tables, ask the host.
    let watch = Stopwatch::start();
    let installation = Installation::open(shipped, &root, &[TEST_KEY])?;
    let installed = installation.installed()?;
    println!("relaunch_tables_ms={}", ms(&watch));
    let room = installation.room();
    let transport = HttpTransport::new(url, Roots::Platform, Timeouts::default())?;
    let outcome = Download::start(request(installed, &staging, room), transport)?.join()?;
    println!("relaunch_ms={} relaunch_outcome={outcome:?}", ms(&watch));
    if !matches!(outcome, Outcome::UpToDate { .. }) {
        return Err(format!("the patched app isn't current: {outcome:?}").into());
    }
    Ok(Counts { received: staged.received, installed_packs, installed_bytes, settled, held_before_clear })
}

/// The install's steps on the disk, the real ones, each counted and timed: where an install's time goes that isn't
/// reading and hashing (M6 K2d). `install_<step>=<count>` and `install_<step>_ms=<time>`, one line.
struct Timed<'a> {
    patch: &'a Path,
    staging: &'a Path,
    before_clear: Option<u64>,
    steps: Vec<(&'static str, u32, Duration)>,
}

impl Timed<'_> {
    fn time<T>(&mut self, step: &'static str, run: impl FnOnce() -> T) -> T {
        let watch = Stopwatch::start();
        let done = run();
        let took = watch.elapsed();
        match self.steps.iter_mut().find(|(name, ..)| *name == step) {
            Some((_, count, time)) => (*count, *time) = (*count + 1, *time + took),
            None => self.steps.push((step, 1, took)),
        }
        done
    }

    fn print(&self) {
        let fields: Vec<String> = self
            .steps
            .iter()
            .map(|(name, count, time)| format!("install_{name}={count} install_{name}_ms={}", millis(*time)))
            .collect();
        println!("{}", fields.join(" "));
    }
}

impl ReplaceSteps for Timed<'_> {
    fn write_temp(&mut self, temp: &mut File, bytes: &[u8]) -> std::io::Result<()> {
        self.time("write", || OsSteps.write_temp(temp, bytes))
    }

    fn sync_temp(&mut self, temp: &File) -> std::io::Result<()> {
        self.time("sync_file", || OsSteps.sync_temp(temp))
    }

    fn rename(&mut self, temp: &Path, target: &Path) -> std::io::Result<()> {
        self.time("rename", || OsSteps.rename(temp, target))
    }

    fn sync_dir(&mut self, dir: &Path) -> std::io::Result<()> {
        self.time("sync_dir", || OsSteps.sync_dir(dir))
    }
}

impl InstallSteps for Timed<'_> {
    fn remove(&mut self, path: &Path) -> std::io::Result<()> {
        // Count staged and installed files together just before the first staging removal.
        if self.before_clear.is_none() && path.starts_with(self.staging) {
            self.before_clear = Some(held(self.patch).0);
        }
        self.time("remove", || OsSteps.remove(path))
    }

    fn clone_file(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.time("clone", || OsSteps.clone_file(from, to))
    }

    fn free_space(&mut self, dir: &Path) -> std::io::Result<u64> {
        self.time("free_space", || OsSteps.free_space(dir))
    }

    fn sync_part(&mut self, part: &File) -> std::io::Result<()> {
        self.time("sync_part", || OsSteps.sync_part(part))
    }

    fn sync_part_dir(&mut self, dir: &Path) -> std::io::Result<()> {
        self.time("sync_part_dir", || OsSteps.sync_part_dir(dir))
    }
}

/// What the game's boot asks its download for, on the installation at hand.
fn request(installed: Installed, staging: &Path, room: Room) -> Request {
    Request {
        installed,
        staging: staging.to_owned(),
        now: sapphire_time::calendar_seconds(),
        app_build: APP_BUILD,
        checking: Retries::default(),
        retries: Retries::default(),
        room: Some(room),
        group: None,
    }
}

/// Reads the pack at `path` as the install's last check does, its header, its tables and every block's stored
/// bytes hashed, and gives its size.
fn read_back(path: &Path) -> Result<u64, Failure> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut header = [0; HEADER_LEN];
    file.read_exact(&mut header)?;
    let header = PackHeader::read(&header)?;
    let range = header.toc_range();
    let mut toc = vec![0; usize::try_from(range.end - range.start)?];
    file.seek(SeekFrom::Start(range.start))?;
    file.read_exact(&mut toc)?;
    let toc = Toc::read(header, &toc, len)?;
    for block in toc.entries().iter().flat_map(|entry| toc.blocks(entry)) {
        let mut bytes = vec![0; block.stored_len as usize];
        file.seek(SeekFrom::Start(block.offset))?;
        file.read_exact(&mut bytes)?;
        if blake3::hash(&bytes).as_bytes() != &block.hash {
            return Err(format!("{}: a block isn't what its table says", path.display()).into());
        }
    }
    Ok(len)
}

/// The bytes of the files under `dir`, and how many there are. A file that goes while it's counted isn't there.
fn held(dir: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(metadata) = entry.metadata() else { continue };
        let (more, inside) = if metadata.is_dir() { held(&entry.path()) } else { (metadata.len(), 1) };
        bytes += more;
        files += inside;
    }
    (bytes, files)
}

fn memory(at: &str) {
    if let Some(memory) = sapphire_platform::process_memory() {
        println!("memory_{at}_now={} memory_{at}_most={}", memory.now, memory.most);
    }
}

fn ms(watch: &Stopwatch) -> String {
    millis(watch.elapsed())
}

fn millis(duration: Duration) -> String {
    format!("{:.1}", duration.as_secs_f64() * 1e3)
}
