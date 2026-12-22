//! Installing a staged release: what it puts where, a fault at every step of it, what it refuses, and which
//! release an app starts on. V1's saves were proved the same way (`sapphire_save`'s `test_support`): each
//! step of the disk's either fails, as a full disk does, or dies there, as a killed process does, by a panic
//! that nothing after it runs past. `install_kill.rs` kills real processes.

#![allow(clippy::print_stdout, reason = "the fault test says how many steps it covered")]

mod common;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::server::{Host, Served};
use common::{
    APP_BUILD, Content, EXPIRES, Expected, GROUP, NOW, ShippedDir, TRUSTED, TestDir, UNTRUSTED,
    assert_staged_whole, assert_starts_on, district, first_release, header, is_table_request, listing,
    retries, second_release, stage, stage_group, staged_hashes, third_release, toc, voiced,
};
use sapphire_assets::manifest::ManifestError;
use sapphire_patch::{
    DISK_RESERVE, Download, DownloadError, Group, GroupOutcome, HttpTransport, InstallError, InstallOutcome,
    InstallSteps, Installation, Location, Outcome, Request, Roots, Shipped, ShippedFile, Timeouts, pack_path,
};
use sapphire_platform::{OsSteps, ReplaceSteps};

/// An app that shipped `shipped` as release 1, under `dir`: where it shipped, its root and its staging.
struct App {
    shipped: PathBuf,
    root: PathBuf,
    staging: PathBuf,
}

impl App {
    fn new(dir: &TestDir, shipped: &Content) -> Self {
        let app = Self { shipped: dir.join("shipped"), root: dir.join("root"), staging: dir.join("staging") };
        shipped.write_install(&app.shipped, 1);
        app
    }

    fn open(&self) -> Installation<ShippedDir> {
        Installation::open(ShippedDir(self.shipped.clone()), &self.root, &[]).expect("opens")
    }

    fn install(&self) -> Result<InstallOutcome, InstallError> {
        self.open().install(&self.staging, NOW, APP_BUILD)
    }
}

/// What the root holds once a launch on `installation`'s current release is confirmed: the lock, and if
/// it's a patch's, its manifest and what it didn't ship.
fn settled(installation: &Installation<ShippedDir>) -> Vec<String> {
    let mut names = vec!["lock".to_owned()];
    if installation.is_patched() {
        names.push("release.smanifest".to_owned());
        let current = installation.current();
        let packs = current.packs.iter().map(|pack| installation.pack(&pack.name));
        let files = current.files.iter().map(|file| installation.file(&file.path));
        for location in packs.chain(files).flatten() {
            if let Location::Patched(path) = location {
                let relative = path.strip_prefix(installation.root()).expect("under the root");
                names.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    names.sort();
    names
}

/// A patch over what the app shipped, then a patch over that: each new pack assembled from kept and fetched
/// blocks, each unchanged one left where it was, and the release before removed only by the next confirmed
/// launch.
#[test]
fn an_install_switches_releases_and_the_next_good_launch_removes_the_old() {
    let dir = TestDir::new("install_switches");
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(&dir, &first);
    let mut fresh = app.open();
    assert_starts_on(&fresh, &app.shipped, &first, 1);
    assert!(!fresh.is_patched());
    assert_eq!(fresh.confirm_launch().expect("confirms"), Default::default(), "nothing to remove");

    stage(&app.staging, &first, &second, 2);
    let mut installation = app.open();
    assert_eq!(
        installation.install(&app.staging, NOW, APP_BUILD).expect("installs"),
        InstallOutcome::Installed { from: 1, to: 2 }
    );
    assert_starts_on(&installation, &app.shipped, &second, 2);
    assert_starts_on(&app.open(), &app.shipped, &second, 2);
    // Only what changed lives under the root; the rest is still what the app shipped.
    assert_eq!(installation.pack("fonts"), Some(Location::Shipped));
    assert!(matches!(installation.pack("shared"), Some(Location::Patched(_))));
    assert!(matches!(installation.pack("audio"), Some(Location::Patched(_))));
    assert!(matches!(installation.pack("audio_extra"), Some(Location::Patched(_))));
    assert_eq!(installation.file("documents/game.flow.ron"), Some(Location::Shipped));
    assert!(matches!(installation.file("documents/ui/menus.ron"), Some(Location::Patched(_))));
    assert_eq!(listing(&app.staging), ["lock"], "the staging is cleared");
    assert_eq!(
        installation.install(&app.staging, NOW, APP_BUILD).unwrap_err().to_string(),
        "nothing is staged to install"
    );

    // A launch on release 2 installs 3 and then says it launched well: 2's packs stay, since it may still
    // mount them, until a launch on 3 is confirmed.
    stage(&app.staging, &second, &third, 3);
    let mut on_two = app.open();
    on_two.confirm_launch().expect("confirms");
    let before = listing(&app.root);
    assert_eq!(
        on_two.install(&app.staging, NOW, APP_BUILD).expect("installs"),
        InstallOutcome::Installed { from: 2, to: 3 }
    );
    assert_starts_on(&on_two, &app.shipped, &third, 3);
    on_two.confirm_launch().expect("confirms");
    let after = listing(&app.root);
    assert!(before.iter().all(|name| after.contains(name)), "{before:?} {after:?}");
    let mut installation = app.open();
    assert_starts_on(&installation, &app.shipped, &third, 3);
    let cleaned = installation.confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root), settled(&installation));
    assert_eq!(cleaned.left, 0);
    assert!(cleaned.removed >= 3, "release 2's shared, loc and audio_extra, and its screen: {cleaned:?}");
    assert_starts_on(&app.open(), &app.shipped, &third, 3);

    // The same release again is nothing to do, and clears what's staged.
    stage(&app.staging, &third, &third, 3);
    assert_eq!(app.install().expect("up to date"), InstallOutcome::UpToDate { version: 3 });
    assert_eq!(listing(&app.staging), ["lock"]);
}

/// A launch that stands on release 2 while another installation has put 3 on the disk removes nothing at its
/// confirm, since 2's files are what it reads (M6 K2c: a boot whose updater installed 3 and that didn't stand on it,
/// after a lost device or a failure past the rename). It stands on 2 still, and the launch on 3 clears as before.
#[test]
fn a_launch_confirmed_on_a_release_the_disk_has_left_removes_nothing() {
    let dir = TestDir::new("confirm_left");
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(&dir, &first);
    // It installs 2 before it mounts anything, as a launch finding a release staged does: it stands on 2, which it
    // didn't open, so only the guard keeps 2's files.
    stage(&app.staging, &first, &second, 2);
    let mut on_two = app.open();
    assert_eq!(
        on_two.install(&app.staging, NOW, APP_BUILD).expect("installs"),
        InstallOutcome::Installed { from: 1, to: 2 }
    );
    // The boot's updater, an installation of its own, installs 3.
    stage(&app.staging, &second, &third, 3);
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 2, to: 3 });
    let before = listing(&app.root);
    assert_eq!(on_two.confirm_launch().expect("confirms"), Default::default(), "nothing removed");
    assert_eq!(listing(&app.root), before);
    assert_starts_on(&on_two, &app.shipped, &second, 2);

    let mut on_three = app.open();
    let cleaned = on_three.confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root), settled(&on_three));
    assert!(cleaned.removed > 0 && cleaned.left == 0, "{cleaned:?}");
}

/// What a shipped directory was asked: opens and reads at offsets, by path.
#[derive(Clone, Default)]
struct Asked {
    opens: Arc<Mutex<BTreeMap<String, usize>>>,
    reads: Arc<Mutex<BTreeMap<String, usize>>>,
}

/// A shipped directory that counts what it's asked.
#[derive(Clone)]
struct Counted {
    dir: ShippedDir,
    asked: Asked,
}

struct CountedFile {
    file: File,
    path: String,
    asked: Asked,
}

impl Shipped for Counted {
    type File = CountedFile;

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.dir.read(path)
    }

    fn open(&self, path: &str) -> io::Result<CountedFile> {
        *self.asked.opens.lock().expect("counts").entry(path.to_owned()).or_default() += 1;
        Ok(CountedFile { file: self.dir.open(path)?, path: path.to_owned(), asked: self.asked.clone() })
    }
}

impl ShippedFile for CountedFile {
    fn read_at(&mut self, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        *self.asked.reads.lock().expect("counts").entry(self.path.clone()).or_default() += 1;
        self.file.read_at(offset, len)
    }
}

/// An install reads a shipped pack's kept blocks one by one, through one open file: once to read its tables for
/// the plan and once for the blocks, never once a block (M5 M7: opening a 1 GiB pack for each of its 44,842
/// blocks was a third of its install).
#[test]
fn an_install_opens_each_shipped_pack_once_for_its_blocks() {
    let dir = TestDir::new("install_opens");
    let (first, second) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    let shipped = Counted { dir: ShippedDir(app.shipped.clone()), asked: Asked::default() };
    let asked = shipped.asked.clone();
    let mut installation = Installation::open(shipped, &app.root, &[]).expect("opens");
    assert_eq!(
        installation.install(&app.staging, NOW, APP_BUILD).expect("installs"),
        InstallOutcome::Installed { from: 1, to: 2 }
    );
    assert_starts_on(&app.open(), &app.shipped, &second, 2);

    let (opens, reads) = (asked.opens.lock().expect("counts"), asked.reads.lock().expect("counts"));
    // The texture's unedited blocks come from the shipped `shared`, and the sound's from `audio`.
    for pack in ["shared.spack", "audio.spack"] {
        assert!(reads[pack] > 4, "{pack}'s tables and its kept blocks: {reads:?}");
    }
    assert!(
        opens.values().all(|&opened| opened <= 2),
        "each pack opened for its tables and its blocks: {opens:?}"
    );
}

/// A download from a localhost host, then the install of what it staged, end to end.
#[test]
fn what_a_download_stages_installs() {
    let dir = TestDir::new("install_downloaded");
    let (first, second) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    let host = Host::start(second.host(&second.signed(2, EXPIRES, TRUSTED)));
    let download = |installation: &Installation<ShippedDir>| {
        let request = Request {
            installed: installation.installed().expect("reads the install"),
            staging: app.staging.clone(),
            now: NOW,
            app_build: APP_BUILD,
            checking: retries(),
            retries: retries(),
            room: None,
            group: None,
        };
        let transport =
            HttpTransport::new(&host.url(), Roots::Platform, Timeouts::default()).expect("a host");
        Download::start(request, transport).expect("starts").join()
    };
    let mut installation = app.open();
    assert!(matches!(download(&installation).expect("downloads"), Outcome::Staged(_)));
    assert_eq!(
        installation.install(&app.staging, NOW, APP_BUILD).expect("installs"),
        InstallOutcome::Installed { from: 1, to: 2 }
    );
    assert_starts_on(&app.open(), &app.shipped, &second, 2);
    // The next check finds the installed release current, through the patched packs' tables.
    assert_eq!(download(&installation).expect("checks"), Outcome::UpToDate { version: 2 });
}

/// A patch to one asset of a pack in parts (M6 K2) fetches that part's tables, stages its changed block, and
/// installs, asks room for and holds that part alone; the same patch to the pack whole rewrites the whole pack
/// (M5 M7's finding).
#[test]
fn a_patch_to_one_part_installs_that_part_alone() {
    let mut installs = Vec::new();
    for parts in [1, 4] {
        let dir = TestDir::new(&format!("install_parts_{parts}"));
        let (first, second) = (district(parts, false), district(parts, true));
        let app = App::new(&dir, &first);
        let host = Host::start(second.host(&second.signed(2, EXPIRES, TRUSTED)));
        let expected = Expected::between(&first, &second);
        let changed: Vec<&String> = second
            .packs
            .iter()
            .filter(|(name, bytes)| first.packs[*name] != **bytes)
            .map(|(name, _)| name)
            .collect();
        let part = if parts == 1 { "zone_district" } else { "zone_district.1" };
        assert_eq!(changed, [part], "asset 5 is in part 5 % {parts}");
        assert_eq!((expected.tables.len(), expected.blocks.len()), (1, 1), "one part's tables and one block");

        let installation = app.open();
        let to_install = installation.bytes_to_install(&second.manifest(2, EXPIRES));
        assert_eq!(to_install, second.packs[part].len() as u64, "the touched part's bytes");
        let request = Request {
            installed: installation.installed().expect("reads the install"),
            staging: app.staging.clone(),
            now: NOW,
            app_build: APP_BUILD,
            checking: retries(),
            retries: retries(),
            room: Some(installation.room()),
            group: None,
        };
        let transport =
            HttpTransport::new(&host.url(), Roots::Platform, Timeouts::default()).expect("a host");
        assert!(matches!(
            Download::start(request, transport).expect("starts").join(),
            Ok(Outcome::Staged(_))
        ));
        assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
        let installed = app.open();
        assert_starts_on(&installed, &app.shipped, &second, 2);
        let held: Vec<String> =
            listing(&app.root).into_iter().filter(|name| name.starts_with("packs/")).collect();
        assert_eq!(held.len(), 1, "the root holds the one part it replaced: {held:?}");
        installs.push(to_install);
    }
    let [whole, part] = installs[..] else { unreachable!() };
    assert!(part * 3 < whole, "a part's install is about a quarter of the whole pack's: {part} of {whole}");
}

/// The real steps, counting what an install writes and clones (M6 K2b); with `refused`, each clone fails with that
/// kind of error: `Unsupported` for a disk that can't clone, another for a clone the system won't make.
struct Written {
    refused: Option<io::ErrorKind>,
    cloned: usize,
    bytes: u64,
}

impl ReplaceSteps for Written {
    fn write_temp(&mut self, temp: &mut File, bytes: &[u8]) -> io::Result<()> {
        self.bytes += bytes.len() as u64;
        OsSteps.write_temp(temp, bytes)
    }
}

impl InstallSteps for Written {
    fn clone_file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if let Some(kind) = self.refused {
            return Err(io::Error::new(kind, "a clone refused"));
        }
        OsSteps.clone_file(from, to)?;
        self.cloned += 1;
        Ok(())
    }
}

/// A patch to one block of a part (M6 K2b, exit test 8: one texture of the same size edited) clones the current
/// part and writes its tables and that block alone, with the zeros that align it, where the disk clones; on a disk
/// that can't, or where the clone fails for any other reason (a sandbox's `PermissionDenied`), it assembles the
/// whole part, as K2 did. Either way the part in place is the release's, byte for byte, and the manifest is the
/// last thing written.
#[test]
fn a_patch_to_one_block_of_a_part_writes_that_block_alone() {
    for refused in [None, Some(io::ErrorKind::Unsupported), Some(io::ErrorKind::PermissionDenied)] {
        let dir = TestDir::new(&format!("install_one_block_{refused:?}"));
        let can_clone = refused.is_none() && dir.clones();
        let (first, second) = (district(4, false), district(4, true));
        let app = App::new(&dir, &first);
        stage(&app.staging, &first, &second, 2);
        let part = "zone_district.1";
        let (old, new) = (&first.packs[part], &second.packs[part]);
        let (old_toc, new_toc) = (toc(old), toc(new));
        let blocks = |toc: &sapphire_assets::pack::Toc| -> Vec<sapphire_assets::pack::Block> {
            toc.entries().iter().flat_map(|entry| toc.blocks(entry).iter().copied()).collect()
        };
        let old_blocks = blocks(&old_toc);
        let changed: Vec<_> =
            blocks(&new_toc).into_iter().filter(|block| !old_blocks.contains(block)).collect();
        assert_eq!(changed.len(), 1, "one block of asset 5 changed, at its offset and length: {changed:?}");
        let tables = header(new).data_offset;

        let mut steps = Written { refused, cloned: 0, bytes: 0 };
        let mut installation = app.open();
        let outcome = installation.install_with(&app.staging, NOW, APP_BUILD, &mut steps).expect("installs");
        assert_eq!(outcome, InstallOutcome::Installed { from: 1, to: 2 });
        assert_starts_on(&app.open(), &app.shipped, &second, 2);
        let manifest = fs::metadata(app.root.join("release.smanifest")).expect("the manifest").len();
        let written = steps.bytes - manifest;
        println!(
            "a patch to one block of a part of {} bytes, clones refused {refused:?}, {} cloned: {written} bytes \
             written for it",
            new.len(),
            steps.cloned
        );
        if can_clone {
            assert_eq!(steps.cloned, 1, "the touched part, cloned from the one the app shipped");
            // With the alignment's zeros before it, before the first block and before the kept block after it:
            // under 16 bytes each.
            let block = tables + u64::from(changed[0].stored_len);
            assert!(
                (block..block + 48).contains(&written),
                "its tables and the changed block, {block} bytes: {written} of {}",
                new.len()
            );
        } else {
            assert_eq!(steps.cloned, 0);
            assert_eq!(written, new.len() as u64, "the part assembled whole");
        }
    }
}

/// A disk that says it has `.0` bytes free, to an install's room check; its other steps are the real ones.
struct Cramped(u64);

impl ReplaceSteps for Cramped {}

impl InstallSteps for Cramped {
    fn free_space(&mut self, _dir: &Path) -> io::Result<u64> {
        Ok(self.0)
    }
}

/// The requests in `served` that fetch something a release moves: a changed file, or a pack's blocks, so not
/// the manifest or a pack's tables.
fn fetches(served: &[Served]) -> Vec<&Served> {
    served
        .iter()
        .filter(|served| {
            let asked = &served.asked;
            asked.path.contains("files/")
                || asked.path.contains("packs/")
                    && asked.range.as_ref().is_none_or(|range| !is_table_request(range))
        })
        .collect()
}

/// A release that fits the staging but not its install is refused before any of it is fetched (M5 Z3: the boot
/// asked for room to stage only, so it downloaded what the install then refused, every launch): the download
/// asks for what's left to stage and what the install will write, with the install's reserve. An install that
/// finds the room gone since it was staged keeps the staging, and the next launch's download stops at the
/// same check, fetching nothing, until the disk has room.
#[test]
fn a_patch_whose_install_cant_fit_is_refused_before_it_is_fetched() {
    let dir = TestDir::new("install_no_room");
    let (first, second) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    let host = Host::start(second.host(&second.signed(2, EXPIRES, TRUSTED)));
    let expected = Expected::between(&first, &second);
    let to_stage = expected.block_bytes() + expected.file_bytes;
    let to_install = app.open().bytes_to_install(&second.manifest(2, EXPIRES));
    assert!(to_stage > 0 && to_install > to_stage, "{to_stage} {to_install}");
    let download = |free: u64| {
        let installation = app.open();
        let request = Request {
            installed: installation.installed().expect("reads the install"),
            staging: app.staging.clone(),
            now: NOW,
            app_build: APP_BUILD,
            checking: retries(),
            retries: retries(),
            room: Some(installation.room().with_free_space(move |_| Ok(free))),
            group: None,
        };
        let transport =
            HttpTransport::new(&host.url(), Roots::Platform, Timeouts::default()).expect("a host");
        Download::start(request, transport).expect("starts").join()
    };

    // Room to stage it, with the reserve, but not to install it too.
    let free = to_stage + DISK_RESERVE + to_install - 1;
    match download(free) {
        Err(DownloadError::NoRoom { version: 2, needed, free: found }) => {
            assert_eq!((needed, found), (to_stage + to_install, free));
        }
        other => panic!("refused for room before a block is fetched: {other:?}"),
    }
    assert!(fetches(&host.log()).is_empty(), "the manifest and the tables only: {:?}", host.log());
    assert!(staged_hashes(&app.staging).0.is_empty(), "no block staged");
    assert_starts_on(&app.open(), &app.shipped, &first, 1);

    // Staged with room, then the room went before the install: refused, and the staging stays.
    assert!(matches!(download(u64::MAX).expect("downloads"), Outcome::Staged(_)));
    let short = DISK_RESERVE + to_install - 1;
    let error = app.open().install_with(&app.staging, NOW, APP_BUILD, &mut Cramped(short)).unwrap_err();
    assert!(matches!(error, InstallError::NoRoom { version: 2, .. }), "{error}");
    assert_starts_on(&app.open(), &app.shipped, &first, 1);
    assert_staged_whole(&app.staging, &first, &second);

    // The next launch's check: nothing left to stage, and still no room to install, so nothing is fetched.
    let asked = host.log().len();
    match download(short) {
        Err(DownloadError::NoRoom { version: 2, needed, .. }) => assert_eq!(needed, to_install),
        other => panic!("refused for room again: {other:?}"),
    }
    assert!(fetches(&host.log()[asked..]).is_empty(), "{:?}", &host.log()[asked..]);
    assert_staged_whole(&app.staging, &first, &second);

    // Once there's room, what was staged installs.
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
    assert_starts_on(&app.open(), &app.shipped, &second, 2);
}

/// How a fault meets a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// The step returns an error, as a full disk's does, and the app lives on.
    Fail,
    /// The process dies there: a panic nothing cleans up after.
    Die,
}

struct Died;

/// The real steps, counted from 1, with a fault at the `at`-th: a write it hits writes half its bytes first.
/// Notes which step renamed the manifest into place, and which renamed anything, and how many parts were cloned.
/// Without clones, it answers a clone as a disk that can't (M6 K2b), and the install assembles every part.
struct Faulty {
    at: usize,
    fault: Fault,
    count: usize,
    pointer: PathBuf,
    commit: Option<usize>,
    renames: Vec<usize>,
    clones: bool,
    cloned: usize,
    /// The steps that were clones.
    clone_steps: Vec<usize>,
}

impl Faulty {
    fn new(at: usize, fault: Fault, root: &Path) -> Self {
        Self {
            at,
            fault,
            count: 0,
            pointer: root.join("release.smanifest"),
            commit: None,
            renames: Vec::new(),
            clones: true,
            cloned: 0,
            clone_steps: Vec::new(),
        }
    }

    fn with_clones(self, clones: bool) -> Self {
        Self { clones, ..self }
    }

    fn hit(&mut self) -> io::Result<()> {
        self.count += 1;
        if self.count != self.at {
            return Ok(());
        }
        match self.fault {
            Fault::Fail => Err(io::Error::other("injected")),
            Fault::Die => panic::resume_unwind(Box::new(Died)),
        }
    }
}

impl ReplaceSteps for Faulty {
    fn write_temp(&mut self, temp: &mut File, bytes: &[u8]) -> io::Result<()> {
        let written = if self.count + 1 == self.at { bytes.len() / 2 } else { bytes.len() };
        OsSteps.write_temp(temp, &bytes[..written])?;
        self.hit()
    }

    fn sync_temp(&mut self, temp: &File) -> io::Result<()> {
        self.hit()?;
        OsSteps.sync_temp(temp)
    }

    fn rename(&mut self, temp: &Path, target: &Path) -> io::Result<()> {
        self.hit()?;
        if target == self.pointer {
            self.commit = Some(self.count);
        }
        self.renames.push(self.count);
        OsSteps.rename(temp, target)
    }

    fn sync_dir(&mut self, dir: &Path) -> io::Result<()> {
        self.hit()?;
        OsSteps.sync_dir(dir)
    }
}

impl InstallSteps for Faulty {
    fn remove(&mut self, path: &Path) -> io::Result<()> {
        self.hit()?;
        fs::remove_file(path)
    }

    fn clone_file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if !self.clones {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "a disk without clones"));
        }
        self.clone_steps.push(self.count + 1);
        self.hit()?;
        OsSteps.clone_file(from, to)?;
        self.cloned += 1;
        Ok(())
    }
}

/// Copies the directory `from` to `to`, made afresh.
fn copy_dir(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    for name in listing(from) {
        let target = to.join(&name);
        fs::create_dir_all(target.parent().expect("in a directory")).expect("makes a directory");
        fs::copy(from.join(&name), target).expect("copies");
    }
    fs::create_dir_all(to).expect("makes the directory");
}

/// Installs `next` over an app that shipped `releases[0]` as release 1 and installed each after it as the
/// next version, failing or dying at every step of the install in turn. After each, the app must start on
/// exactly one whole release: the current one until the manifest's rename, the new one from it on. Another
/// install must then finish the job, and a confirmed launch leave only the new release. With `clones`, parts are
/// cloned from the current ones where the disk can, and the steps include each clone (M6 K2b); without, every
/// part is assembled whole. Returns how many steps an install took, and how many parts it cloned.
fn fault_every_step(name: &str, releases: &[&Content], next: &Content, clones: bool) -> (usize, usize) {
    let dir = TestDir::new(name);
    let template = App::new(&dir, releases[0]);
    // The app as each run finds it: the earlier patches installed and confirmed, and `next` staged.
    for (index, pair) in releases.windows(2).enumerate() {
        stage(&template.staging, pair[0], pair[1], index as u64 + 2);
        template.install().expect("installs an earlier release");
    }
    template.open().confirm_launch().expect("confirms");
    let current = releases[releases.len() - 1];
    let version = releases.len() as u64 + 1;
    stage(&template.staging, current, next, version);

    let run = |at: usize, fault: Fault| {
        let app = App {
            shipped: template.shipped.clone(),
            root: dir.join(&format!("root-{at}-{fault:?}")),
            staging: dir.join(&format!("staging-{at}-{fault:?}")),
        };
        copy_dir(&template.root, &app.root);
        copy_dir(&template.staging, &app.staging);
        let mut steps = Faulty::new(at, fault, &app.root).with_clones(clones);
        let mut installation = app.open();
        let result = panic::catch_unwind(AssertUnwindSafe(|| {
            installation.install_with(&app.staging, NOW, APP_BUILD, &mut steps)
        }));
        (app, installation, result, steps)
    };

    let (clean, _, result, steps) = run(0, Fault::Fail);
    assert_eq!(
        result.ok().map(|result| result.expect("installs")),
        Some(InstallOutcome::Installed { from: version - 1, to: version })
    );
    let (total, commit) = (steps.count, steps.commit.expect("the manifest was renamed into place"));
    let (cloned, clone_steps) = (steps.cloned, steps.clone_steps);
    assert_starts_on(&clean.open(), &clean.shipped, next, version);
    let _ = fs::remove_dir_all(&clean.root);

    for at in 1..=total {
        for fault in [Fault::Fail, Fault::Die] {
            let (app, installation, result, _) = run(at, fault);
            let context = format!("{fault:?} at step {at} of {total} (the manifest's rename is {commit})");
            // A clone that fails only means the part is assembled whole: the install goes on to its end.
            if fault == Fault::Fail && clone_steps.contains(&at) {
                let outcome = result.ok().and_then(Result::ok);
                assert_eq!(
                    outcome,
                    Some(InstallOutcome::Installed { from: version - 1, to: version }),
                    "{context}"
                );
                assert_starts_on(&app.open(), &app.shipped, next, version);
                let _ = fs::remove_dir_all(&app.root);
                let _ = fs::remove_dir_all(&app.staging);
                continue;
            }
            let switched = at > commit;
            let (expected, expected_version) =
                if switched { (next, version) } else { (current, version - 1) };
            match result {
                Err(payload) => assert!(payload.is::<Died>(), "{context}: another panic"),
                // A step that fails before the rename fails the install; one after it only leaves the staging.
                Ok(Err(error)) => {
                    assert!(matches!(error, InstallError::Io { .. }), "{context}: {error}");
                    assert!(!switched || at == commit + 1, "{context}: failed after the switch");
                    assert_eq!(installation.version(), expected_version, "{context}: what the app holds");
                }
                Ok(Ok(_)) => assert!(switched, "{context}: an install that failed said it didn't"),
            }
            let reopened = app.open();
            assert_starts_on(&reopened, &app.shipped, expected, expected_version);

            // The next try finishes it, from what was left.
            let mut resumed = app.open();
            let outcome = resumed.install(&app.staging, NOW, APP_BUILD);
            let outcome = outcome.unwrap_or_else(|error| panic!("{context}: the next install: {error}"));
            assert_eq!(
                matches!(outcome, InstallOutcome::UpToDate { .. }),
                switched,
                "{context}: {outcome:?}"
            );
            assert_starts_on(&resumed, &app.shipped, next, version);
            // The next launch, on the new release, says it went well.
            let mut relaunched = app.open();
            relaunched.confirm_launch().expect("confirms");
            assert_eq!(listing(&app.root), settled(&relaunched), "{context}: what a confirmed launch leaves");
            assert!(listing(&app.staging).iter().all(|name| name == "lock"), "{context}: the staging stays");
            let _ = fs::remove_dir_all(&app.root);
            let _ = fs::remove_dir_all(&app.staging);
        }
    }
    (total, cloned)
}

#[test]
fn a_fault_at_every_step_of_an_install_over_the_shipped_release_leaves_one_whole_release() {
    for clones in [true, false] {
        let name = format!("install_faults_shipped_{clones}");
        let (steps, cloned) = fault_every_step(&name, &[&first_release()], &second_release(), clones);
        println!(
            "installing release 2 over the shipped release, {cloned} parts cloned: {steps} steps, each failed and \
             died at"
        );
        assert!(steps > 20, "{steps} steps: blocks, flushes, renames, the manifest and the staging");
        let can_clone = clones && TestDir::new(&format!("{name}_probe")).clones();
        assert_eq!(cloned > 0, can_clone, "parts cloned where the disk can and the steps let it");
    }
}

#[test]
fn a_fault_at_every_step_of_an_install_over_a_patch_leaves_one_whole_release() {
    let (first, second) = (first_release(), second_release());
    for clones in [true, false] {
        let name = format!("install_faults_patched_{clones}");
        let (steps, cloned) = fault_every_step(&name, &[&first, &second], &third_release(), clones);
        println!(
            "installing release 3 over release 2, a patch, {cloned} parts cloned: {steps} steps, each failed and \
             died at"
        );
        assert!(steps > 20);
        let can_clone = clones && TestDir::new(&format!("{name}_probe")).clones();
        assert_eq!(cloned > 0, can_clone, "parts cloned where the disk can and the steps let it");
    }
}

/// What an install won't do: and each time, the app still starts on its current release, whole.
#[test]
fn an_install_refuses_what_it_cant_trust_or_finish() {
    let dir = TestDir::new("install_refuses");
    let (first, second) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    let refused = |error: InstallError| {
        assert_starts_on(&app.open(), &app.shipped, &first, 1);
        error
    };

    assert!(matches!(refused(app.install().unwrap_err()), InstallError::NothingStaged));

    // Staged, then expired before it was installed.
    stage(&app.staging, &first, &second, 2);
    let error = app.open().install(&app.staging, EXPIRES, APP_BUILD).unwrap_err();
    assert!(matches!(refused(error), InstallError::Refused(ManifestError::Expired { .. })));
    // Signed by a key the shipped release doesn't name.
    fs::write(app.staging.join("release.smanifest"), second.signed(2, EXPIRES, UNTRUSTED)).unwrap();
    assert!(matches!(refused(app.install().unwrap_err()), InstallError::Refused(ManifestError::Untrusted)));
    // Changing what the simulation reads.
    let mut flow = second.clone();
    flow.files.insert("documents/game.flow.ron".to_owned(), (b"(start: fight)".to_vec(), false));
    stage(&app.staging, &first, &flow, 2);
    let error = refused(app.install().unwrap_err());
    assert_eq!(
        error.to_string(),
        "release 2 changes documents/game.flow.ron, which the simulation reads, so only an app build may change it"
    );

    // A staged block lost, or torn: nothing switches, and what's half made goes at the next confirmed launch.
    let _ = fs::remove_dir_all(&app.staging);
    stage(&app.staging, &first, &second, 2);
    let blocks = app.staging.join("blocks");
    let block = fs::read_dir(&blocks).unwrap().next().unwrap().unwrap().path();
    fs::write(&block, b"torn").unwrap();
    assert!(matches!(refused(app.install().unwrap_err()), InstallError::Unavailable { .. }));
    assert!(!block.exists(), "a staged block that fails its hash goes, so a download fetches it again");
    let mut installation = app.open();
    installation.confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root), ["lock"]);

    // A download running holds the staging.
    stage(&app.staging, &first, &second, 2);
    let held = sapphire_patch::Staging::open(&app.staging).expect("opens");
    assert!(matches!(refused(app.install().unwrap_err()), InstallError::Staging(_)));
    drop(held);
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
}

/// The installed patch is the current release only while it's usable; else the app starts on what it
/// shipped, and the next confirmed launch removes the patch.
#[test]
fn an_app_starts_on_what_it_shipped_when_the_patch_is_stale_or_broken() {
    let dir = TestDir::new("install_stale");
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    app.install().expect("installs");
    assert_starts_on(&app.open(), &app.shipped, &second, 2);

    // A patched pack lost: the patch isn't whole, so the app starts on what it shipped.
    let Some(Location::Patched(shared)) = app.open().pack("shared") else { panic!("a patched pack") };
    let kept = fs::read(&shared).unwrap();
    fs::remove_file(&shared).unwrap();
    assert_starts_on(&app.open(), &app.shipped, &first, 1);
    fs::write(&shared, &kept[..kept.len() - 1]).unwrap();
    assert_starts_on(&app.open(), &app.shipped, &first, 1);
    fs::write(&shared, &kept).unwrap();
    assert_starts_on(&app.open(), &app.shipped, &second, 2);

    // An app update that ships release 3 starts on it, past the patch, and its first good launch removes it.
    let _ = fs::remove_dir_all(&app.shipped);
    third.write_install(&app.shipped, 3);
    // The shipped manifest is what the app build carries, signed as release 3.
    let mut updated = app.open();
    assert_starts_on(&updated, &app.shipped, &third, 3);
    assert!(!updated.is_patched());
    updated.confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root), ["lock"]);

    // A patch whose simulation documents aren't what this app build shipped isn't started on either.
    let _ = fs::remove_dir_all(&app.shipped);
    first.write_install(&app.shipped, 1);
    stage(&app.staging, &first, &second, 2);
    app.install().expect("installs");
    let mut rebuilt = first.clone();
    rebuilt.files.insert("documents/game.flow.ron".to_owned(), (b"(start: fight)".to_vec(), false));
    rebuilt.write_install(&app.shipped, 1);
    let installation = app.open();
    assert_starts_on(&installation, &app.shipped, &rebuilt, 1);
}

// Optional groups (M6 U13b): a voice language fetched, installed beside the release, patched and deleted.

impl App {
    /// An app that shipped `shipped` as release 1 without the packs of the optional groups `left_out`.
    fn without(dir: &TestDir, shipped: &Content, left_out: &[&str]) -> Self {
        let app = Self { shipped: dir.join("shipped"), root: dir.join("root"), staging: dir.join("staging") };
        shipped.write_install_without(&app.shipped, 1, left_out);
        app
    }

    /// A download from `host` over the install as it is, of `group` if one is named, asking `free` of the disk
    /// if given.
    fn download(
        &self,
        host: &Host,
        group: Option<&str>,
        free: Option<u64>,
    ) -> Result<Outcome, DownloadError> {
        let installation = self.open();
        let room = free.map(|free| installation.room().with_free_space(move |_| Ok(free)));
        let request = Request {
            installed: installation.installed().expect("reads the install"),
            staging: self.staging.clone(),
            now: NOW,
            app_build: APP_BUILD,
            checking: retries(),
            retries: retries(),
            room,
            group: group.map(str::to_owned),
        };
        let transport =
            HttpTransport::new(&host.url(), Roots::Platform, Timeouts::default()).expect("a host");
        Download::start(request, transport).expect("starts").join()
    }
}

/// The packs of `content`'s group [`GROUP`], by name.
fn group_packs(content: &Content) -> Vec<(&String, &Vec<u8>)> {
    content.packs.iter().filter(|(name, _)| content.groups.contains_key(*name)).collect()
}

/// The bytes of `content`'s group: its packs whole.
fn group_size(content: &Content) -> u64 {
    group_packs(content).iter().map(|(_, bytes)| bytes.len() as u64).sum()
}

/// A package that ships its base language alone: the group isn't held and fails nothing, its size shows from the
/// manifest, a download of it fetches its packs and nothing else, its install holds it beside the shipped release
/// and places it over the content, a confirmed launch keeps it, and a delete leaves the root as it was.
#[test]
fn a_group_comes_alone_from_the_host_and_installs_beside_the_release() {
    let dir = TestDir::new("group_fetch");
    let voiced = voiced(0);
    let app = App::without(&dir, &voiced, &[GROUP]);
    let size = group_size(&voiced);
    let installation = app.open();
    assert_eq!(installation.version(), 1, "a group the app didn't ship fails no release");
    let bare = Group { name: GROUP.to_owned(), size, held: false, shipped: false };
    assert_eq!(installation.groups(), std::slice::from_ref(&bare));
    assert_eq!(installation.group_bytes_to_install(GROUP), Some(size));
    assert_eq!(installation.group_bytes_to_install("vo_en"), None, "the base language is no group");
    assert!(installation.files_over().is_empty());

    let host = Host::start(voiced.host(&voiced.signed(1, EXPIRES, TRUSTED)));
    let Outcome::Staged(staged) = app.download(&host, Some(GROUP), Some(u64::MAX)).expect("downloads") else {
        panic!("the group is staged");
    };
    assert_eq!((staged.group.as_deref(), staged.manifest.version), (Some(GROUP), 1));
    // The check's manifest, then the group's tables and blocks: nothing else.
    let log = host.log();
    assert_eq!(log[0].asked.path, "release.smanifest");
    let paths: Vec<String> =
        group_packs(&voiced).iter().map(|(_, bytes)| pack_path(&header(bytes).hash())).collect();
    assert!(log[1..].iter().all(|served| paths.contains(&served.asked.path)), "{log:?}");
    let sent: u64 = log[1..].iter().map(|served| served.sent).sum();
    let least: u64 = group_packs(&voiced)
        .iter()
        .map(|(_, bytes)| {
            let toc = toc(bytes);
            let blocks: u64 = toc
                .entries()
                .iter()
                .flat_map(|entry| toc.blocks(entry))
                .map(|block| u64::from(block.stored_len))
                .sum();
            header(bytes).data_offset + blocks
        })
        .sum();
    assert!(
        (least..=size).contains(&sent),
        "{sent} bytes for a group of {size}, its tables and blocks {least}"
    );

    let mut installation = app.open();
    assert_eq!(
        installation.install_group(&app.staging, GROUP).expect("installs"),
        GroupOutcome::Installed { group: GROUP.to_owned(), written: size }
    );
    let installed = app.open();
    assert!(installed.holds(GROUP));
    assert_eq!(installed.groups(), [Group { held: true, ..bare.clone() }]);
    assert_starts_on(&installed, &app.shipped, &voiced, 1);
    let mut over: Vec<String> = installed.files_over().into_iter().map(|(path, _)| path).collect();
    over.sort();
    assert_eq!(over, ["vo_ja.1.spack", "vo_ja.spack"], "the group over the shipped release, no manifest");
    app.open().confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root).iter().filter(|name| name.starts_with("packs/")).count(), 2, "it stays");
    assert!(listing(&app.staging).iter().all(|name| name == "lock"), "the staging is cleared");

    let mut installation = app.open();
    assert_eq!(
        installation.delete_group(GROUP).expect("deletes"),
        GroupOutcome::Deleted { group: GROUP.to_owned(), removed: 2 }
    );
    assert_eq!(app.open().groups(), [bare]);
    assert_eq!(listing(&app.root), ["lock"]);
    assert!(matches!(app.open().delete_group("vo_en"), Err(InstallError::NoSuchGroup { .. })));

    // A group the app shipped is held, and can't be deleted.
    let shipped_dir = TestDir::new("group_shipped");
    let whole = App::new(&shipped_dir, &voiced);
    assert_eq!(whole.open().groups(), [Group { name: GROUP.to_owned(), size, held: true, shipped: true }]);
    assert!(matches!(whole.open().delete_group(GROUP), Err(InstallError::GroupShipped { .. })));
}

/// Open item 2: a group asked of a host whose release is newer is refused, with nothing but the manifest
/// fetched; the boot's check installs that release, and the group comes of it after.
#[test]
fn a_group_asked_of_a_newer_host_is_refused_until_the_release_is_installed() {
    let dir = TestDir::new("group_newer");
    let (first, second) = (voiced(0), voiced(1));
    let app = App::without(&dir, &first, &[GROUP]);
    let host = Host::start(second.host(&second.signed(2, EXPIRES, TRUSTED)));
    let refused = app.download(&host, Some(GROUP), None);
    assert!(
        matches!(refused, Err(DownloadError::NewerFirst { installed: 1, offered: 2, .. })),
        "{refused:?}"
    );
    assert_eq!(host.log().len(), 1, "the manifest alone");
    // The boot's check fetches and installs it, and the group comes of it after.
    let Outcome::Staged(staged) = app.download(&host, None, None).expect("downloads") else {
        panic!("the patch is staged");
    };
    assert_eq!((staged.group, staged.manifest.version), (None, 2));
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
    assert!(!app.open().holds(GROUP));

    let Outcome::Staged(staged) = app.download(&host, Some(GROUP), None).expect("downloads") else {
        panic!("the group is staged");
    };
    assert_eq!((staged.group.as_deref(), staged.manifest.version), (Some(GROUP), 2));
    app.open().install_group(&app.staging, GROUP).expect("installs");
    let installed = app.open();
    assert!(installed.holds(GROUP));
    assert_starts_on(&installed, &app.shipped, &second, 2);
}

/// A patch updates the groups an install holds and skips one it doesn't, which the release's install never
/// asks room for, fetches or fails for.
#[test]
fn a_patch_updates_a_held_group_and_skips_one_not_held() {
    let (first, second) = (voiced(0), voiced(1));
    let changed = &second.packs["vo_ja.1"];
    assert_ne!(changed, &first.packs["vo_ja.1"], "the patch touches the group's second part");
    for held in [true, false] {
        let dir = TestDir::new(&format!("group_patch_{held}"));
        let app = if held { App::new(&dir, &first) } else { App::without(&dir, &first, &[GROUP]) };
        let host = Host::start(second.host(&second.signed(2, EXPIRES, TRUSTED)));
        let to_install = app.open().bytes_to_install(&second.manifest(2, EXPIRES));
        let part = changed.len() as u64;
        let without_group = Expected::between(&first, &second);
        assert!(matches!(app.download(&host, None, Some(u64::MAX)), Ok(Outcome::Staged(_))));
        let asked_group =
            host.log().iter().any(|served| served.asked.path == pack_path(&header(changed).hash()));
        assert_eq!(asked_group, held, "held {held}: the group's changed part fetched only if held");
        assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
        let installed = app.open();
        assert_eq!(installed.holds(GROUP), held);
        assert_starts_on(&installed, &app.shipped, &second, 2);
        let others = without_group.tables.len();
        assert!(others > 1, "the patch changes packs besides the group");
        if held {
            assert!(to_install > part, "the part is counted with the rest: {to_install}");
            // The app shipped it: patched, it's still the app's, so its older copy in the app never shows through.
            assert!(installed.groups().iter().all(|group| group.shipped), "{:?}", installed.groups());
            let refused = app.open().delete_group(GROUP);
            assert!(matches!(refused, Err(InstallError::GroupShipped { .. })), "{refused:?}");
            // Its patched part lost: shipped, and not held, so the app's stale copy is never taken for it.
            fs::remove_file(app.root.join(pack_path(&header(changed).hash()))).expect("loses the part");
            let lost = app.open();
            assert_eq!(lost.version(), 2, "a lost group file fails no release");
            assert!(lost.groups().iter().all(|group| group.shipped && !group.held), "{:?}", lost.groups());
        } else {
            let counted = TestDir::new("group_patch_count");
            let with_part = App::new(&counted, &first);
            let held_count = with_part.open().bytes_to_install(&second.manifest(2, EXPIRES));
            assert_eq!(held_count - to_install, part, "the group not held isn't counted");
        }
    }
}

/// An app update past a patch, and a patch that lost a group's file, each start on what they should, with the
/// group's absence never failing a release: held by hash across releases, it stays through an update that
/// leaves it as it was.
#[test]
fn an_app_update_past_a_patch_and_a_lost_group_file_start_on_what_they_should() {
    let dir = TestDir::new("group_stale");
    let (first, second, third) = (voiced(0), voiced(1), voiced(2));
    let app = App::without(&dir, &first, &[GROUP]);
    stage_group(&app.staging, &first, 1, GROUP);
    app.open().install_group(&app.staging, GROUP).expect("installs the group");
    stage(&app.staging, &first, &second, 2);
    app.install().expect("installs the patch");
    let patched = app.open();
    assert!(patched.holds(GROUP) && patched.version() == 2);

    // A group's file lost: the patch still starts, without the group.
    let Some(Location::Patched(part)) = patched.pack("vo_ja.1") else { panic!("a patched part") };
    let kept = fs::read(&part).unwrap();
    fs::remove_file(&part).unwrap();
    let lost = app.open();
    assert_eq!((lost.version(), lost.holds(GROUP)), (2, false));
    assert_starts_on(&lost, &app.shipped, &second, 2);
    fs::write(&part, &kept).unwrap();
    assert!(app.open().holds(GROUP));

    // An app update to release 3, its group unchanged since 2 and not shipped: it starts on its own release and
    // still holds the group, whose files its first good launch keeps.
    let _ = fs::remove_dir_all(&app.shipped);
    third.write_install_without(&app.shipped, 3, &[GROUP]);
    let mut updated = app.open();
    assert!(!updated.is_patched());
    assert!(updated.holds(GROUP));
    assert_starts_on(&updated, &app.shipped, &third, 3);
    updated.confirm_launch().expect("confirms");
    let packs: Vec<String> =
        listing(&app.root).into_iter().filter(|name| name.starts_with("packs/")).collect();
    assert_eq!(packs.len(), 2, "the group's two parts, and nothing of release 2's patch: {packs:?}");
    assert!(app.open().holds(GROUP));
}

/// A group that won't fit is refused before a block of it is fetched, and an install that finds the room gone
/// keeps the staging until there is room.
#[test]
fn the_room_check_refuses_a_group_that_wont_fit() {
    let dir = TestDir::new("group_no_room");
    let voiced = voiced(0);
    let app = App::without(&dir, &voiced, &[GROUP]);
    let size = group_size(&voiced);
    let host = Host::start(voiced.host(&voiced.signed(1, EXPIRES, TRUSTED)));
    let free = size + DISK_RESERVE - 1;
    match app.download(&host, Some(GROUP), Some(free)) {
        Err(DownloadError::NoRoom { version: 1, needed, free: found }) => {
            assert!(needed > size && found == free, "{needed} {found}");
        }
        other => panic!("refused for room before a block is fetched: {other:?}"),
    }
    assert!(fetches(&host.log()).is_empty(), "the manifest and the tables only: {:?}", host.log());
    assert!(staged_hashes(&app.staging).0.is_empty(), "no block staged");

    assert!(matches!(app.download(&host, Some(GROUP), None), Ok(Outcome::Staged(_))));
    let error = app
        .open()
        .install_group_with(&app.staging, GROUP, &mut Cramped(DISK_RESERVE + size - 1))
        .unwrap_err();
    assert!(matches!(error, InstallError::NoRoomForGroup { needed, .. } if needed == size), "{error}");
    assert!(!app.open().holds(GROUP));
    app.open().install_group(&app.staging, GROUP).expect("installs once there's room");
    assert!(app.open().holds(GROUP));
}

/// A group's install failed or killed at every step: the group is held or not, never half, it's held from its
/// last part's rename on, and another install finishes it from what was left.
#[test]
fn a_fault_at_every_step_of_a_group_install_leaves_it_held_or_not() {
    let dir = TestDir::new("group_faults");
    let voiced = voiced(0);
    let template = App::without(&dir, &voiced, &[GROUP]);
    stage_group(&template.staging, &voiced, 1, GROUP);
    let run = |at: usize, fault: Fault| {
        let app = App {
            shipped: template.shipped.clone(),
            root: dir.join(&format!("root-{at}-{fault:?}")),
            staging: dir.join(&format!("staging-{at}-{fault:?}")),
        };
        copy_dir(&template.staging, &app.staging);
        let mut steps = Faulty::new(at, fault, &app.root);
        let result = panic::catch_unwind(AssertUnwindSafe(|| {
            app.open().install_group_with(&app.staging, GROUP, &mut steps)
        }));
        (app, result, steps)
    };
    let (clean, result, steps) = run(0, Fault::Fail);
    assert!(matches!(result, Ok(Ok(GroupOutcome::Installed { .. }))));
    let total = steps.count;
    let last_rename = *steps.renames.last().expect("each part is renamed into place");
    assert_eq!(steps.renames.len(), 2, "one rename a part");
    assert!(clean.open().holds(GROUP));
    for at in 1..=total {
        for fault in [Fault::Fail, Fault::Die] {
            let (app, result, _) = run(at, fault);
            let context =
                format!("{fault:?} at step {at} of {total} (the last part's rename is {last_rename})");
            if let Err(payload) = &result {
                assert!(payload.is::<Died>(), "{context}: another panic");
            }
            let opened = app.open();
            assert_eq!(opened.holds(GROUP), at > last_rename, "{context}");
            assert_starts_on(&opened, &app.shipped, &voiced, 1);
            app.open()
                .install_group(&app.staging, GROUP)
                .unwrap_or_else(|error| panic!("{context}: {error}"));
            let mut resumed = app.open();
            assert!(resumed.holds(GROUP), "{context}: the next install finishes it");
            assert_starts_on(&resumed, &app.shipped, &voiced, 1);
            resumed.confirm_launch().expect("confirms");
            assert_eq!(
                listing(&app.root).into_iter().filter(|name| name.starts_with("packs/")).count(),
                2,
                "{context}: the two parts, and nothing half made"
            );
            let _ = fs::remove_dir_all(&app.root);
            let _ = fs::remove_dir_all(&app.staging);
        }
    }
    println!("installing a group of two parts: {total} steps, each failed and died at");
}

/// A delete failed or killed at every step: the group is held until its first part is removed and gone from then
/// on, and the next delete or confirmed launch removes what's left.
#[test]
fn a_fault_at_every_step_of_a_delete_leaves_the_group_held_or_gone() {
    let dir = TestDir::new("group_delete_faults");
    let voiced = voiced(0);
    let template = App::without(&dir, &voiced, &[GROUP]);
    stage_group(&template.staging, &voiced, 1, GROUP);
    template.open().install_group(&template.staging, GROUP).expect("installs");
    let run = |at: usize, fault: Fault| {
        let app = App {
            shipped: template.shipped.clone(),
            root: dir.join(&format!("root-{at}-{fault:?}")),
            staging: dir.join(&format!("staging-{at}-{fault:?}")),
        };
        copy_dir(&template.root, &app.root);
        let mut steps = Faulty::new(at, fault, &app.root);
        let result =
            panic::catch_unwind(AssertUnwindSafe(|| app.open().delete_group_with(GROUP, &mut steps)));
        (app, result, steps)
    };
    let (_, result, steps) = run(0, Fault::Fail);
    assert!(matches!(result, Ok(Ok(GroupOutcome::Deleted { removed: 2, .. }))));
    let total = steps.count;
    for at in 1..=total {
        for (fault, next) in [(Fault::Fail, true), (Fault::Die, true), (Fault::Die, false)] {
            let (app, result, _) = run(at, fault);
            let context = format!("{fault:?} at step {at} of {total}");
            if let Err(payload) = &result {
                assert!(payload.is::<Died>(), "{context}: another panic");
            }
            // The first step removes the first part, or fails to: only then is the group still held.
            assert_eq!(app.open().holds(GROUP), at == 1, "{context}");
            if next {
                app.open().delete_group(GROUP).unwrap_or_else(|error| panic!("{context}: {error}"));
            } else {
                app.open().confirm_launch().expect("confirms");
            }
            if at > 1 || next {
                assert_eq!(listing(&app.root), ["lock"], "{context}: nothing of the group is left");
            }
            let _ = fs::remove_dir_all(&app.root);
        }
    }
    println!("deleting a group of two parts: {total} steps, each failed and died at");
}

/// Two packs of one header hash are one file (M6 U13b): a delete of one group leaves the file another held
/// group's pack is, so that group stays whole.
#[test]
fn a_delete_leaves_a_file_a_kept_pack_shares() {
    let dir = TestDir::new("group_delete_shared");
    let mut voiced = voiced(0);
    for part in 0..2u32 {
        let ja = sapphire_assets::pack::part_name(GROUP, part);
        let ko = sapphire_assets::pack::part_name("vo_ko", part);
        let bytes = voiced.packs[&ja].clone();
        voiced.packs.insert(ko.clone(), bytes);
        voiced.groups.insert(ko, "vo_ko".to_owned());
    }
    let app = App::without(&dir, &voiced, &[GROUP, "vo_ko"]);
    stage_group(&app.staging, &voiced, 1, GROUP);
    app.open().install_group(&app.staging, GROUP).expect("installs");
    let installation = app.open();
    assert!(installation.holds(GROUP) && installation.holds("vo_ko"), "one file each, so both are held");
    let before = listing(&app.root);
    assert_eq!(
        app.open().delete_group(GROUP).expect("deletes"),
        GroupOutcome::Deleted { group: GROUP.to_owned(), removed: 0 },
        "every file of the group is one a kept pack is too"
    );
    assert_eq!(listing(&app.root), before);
    assert!(app.open().holds("vo_ko"), "the kept group is whole");
}
