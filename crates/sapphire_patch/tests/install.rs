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
    assert_staged_whole, assert_starts_on, district, district_shortened, first_release, header,
    is_table_request, listing, retries, second_release, stage, stage_group, staged_hashes, third_release,
    toc, voiced,
};
use sapphire_assets::manifest::ManifestError;
use sapphire_assets::pack::HEADER_LEN;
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
    // Its own trial ends, for it stood; 3's goes on, and falls back on 2 as before.
    let after = listing(&app.root);
    let ended: Vec<_> = before.iter().filter(|name| !after.contains(name)).collect();
    assert!(matches!(ended[..], [trial] if trial.ends_with(".trial")), "{ended:?}");
    assert_eq!(after.len(), before.len() - 1);
    assert_starts_on(&on_two, &app.shipped, &second, 2);

    let mut on_three = app.open();
    let cleaned = on_three.confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root), settled(&on_three));
    assert!(cleaned.removed > 0 && cleaned.left == 0, "{cleaned:?}");
}

/// A release that comes in over one on trial has what stood before both behind it, until the one under it stands after
/// all, as a boot does whose update doesn't load: then that one is, and an older copy of the game standing later
/// doesn't change it.
#[test]
fn a_release_that_stands_under_a_newer_one_is_what_that_one_falls_back_on() {
    let dir = TestDir::new("stands_under");
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(&dir, &first);
    let mut on_shipped = app.open();
    stage(&app.staging, &first, &second, 2);
    let mut on_two = app.open();
    on_two.install(&app.staging, NOW, APP_BUILD).expect("installs");
    stage(&app.staging, &second, &third, 3);
    app.install().expect("installs");
    on_two.confirm_launch().expect("confirms");
    on_shipped.confirm_launch().expect("confirms");
    for _ in 0..2 {
        assert_starts_on(&launch(&app), &app.shipped, &third, 3);
    }
    let mut back = launch(&app);
    assert_starts_on(&back, &app.shipped, &second, 2);
    back.confirm_launch().expect("confirms");
    assert_starts_on(&app.open(), &app.shipped, &second, 2);
}

/// A lost boot can retry on its original host even if a background installer
/// switched releases before the game adopted its new host.
#[test]
fn a_content_view_keeps_its_verified_manifest_with_its_packs_across_a_commit() {
    let dir = TestDir::new("pinned_manifest");
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    app.install().unwrap();
    let shipped = sapphire_platform::Host::with_content_at(&app.shipped);
    let mut running = app.open();
    let old = shipped.content().with_files_over(running.files_over()).unwrap();
    let signed = old.read("release.smanifest").unwrap();

    stage(&app.staging, &second, &third, 3);
    app.install().unwrap();
    running.confirm_launch().unwrap();
    assert_eq!(running.version(), 2);
    let again = shipped.content().with_files_over(running.files_over()).unwrap();
    let fresh = shipped.content().with_files_over(app.open().files_over()).unwrap();
    assert_ne!(fresh.read("release.smanifest").unwrap(), signed);
    assert_ne!(second.packs["shared"], third.packs["shared"]);
    assert_eq!(fresh.read("shared.spack").unwrap(), third.packs["shared"]);
    for view in [old, again] {
        assert_eq!(view.read("release.smanifest").unwrap(), signed);
        let mut bytes = vec![0; signed.len()];
        view.open_reader("release.smanifest").unwrap().read_exact_at(0, &mut bytes).unwrap();
        assert_eq!(bytes, signed);
        assert_eq!(view.read("shared.spack").unwrap(), second.packs["shared"]);
    }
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
#[derive(Default)]
struct Written {
    refused: Option<io::ErrorKind>,
    cloned: usize,
    bytes: u64,
    /// The writes, each a run of bytes (M6 K2d), and their lengths.
    writes: usize,
    lengths: Vec<usize>,
}

impl ReplaceSteps for Written {
    fn write_temp(&mut self, temp: &mut File, bytes: &[u8]) -> io::Result<()> {
        self.bytes += bytes.len() as u64;
        self.writes += 1;
        self.lengths.push(bytes.len());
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

        let mut steps = Written { refused, ..Written::default() };
        let mut installation = app.open();
        let outcome = installation.install_with(&app.staging, NOW, APP_BUILD, &mut steps).expect("installs");
        assert_eq!(outcome, InstallOutcome::Installed { from: 1, to: 2 });
        assert_starts_on(&app.open(), &app.shipped, &second, 2);
        let manifest = fs::metadata(app.root.join("release.smanifest")).expect("the manifest").len();
        // The trial's write isn't the part's either.
        let trial: usize = steps.lengths[steps.lengths.len() - 2];
        let written = steps.bytes - manifest - trial as u64;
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

#[test]
fn duplicate_files_cross_once_and_repair_requires_room_for_one_copy() {
    let dir = TestDir::new("file_repair");
    let first = first_release();
    let app = App::new(&dir, &first);
    let mut next = first.clone();
    let paths = ["documents/ui/menus.ron", "documents/ui/alias.ron"];
    for path in paths {
        next.files.insert(path.to_owned(), (b"new".to_vec(), true));
    }
    let host = Host::start(next.host(&next.signed(2, EXPIRES, TRUSTED)));
    for _ in 0..2 {
        app.download(&host, None, Some(DISK_RESERVE + 6)).unwrap();
    }
    assert_eq!(fetches(&host.log()).len(), 1);
    let target = app.root.join(sapphire_patch::file_path(blake3::hash(b"new").as_bytes()));
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    for len in 0..=3 {
        fs::write(&target, vec![0; len]).unwrap();
        let error =
            app.open().install_with(&app.staging, NOW, APP_BUILD, &mut Cramped(DISK_RESERVE)).unwrap_err();
        assert!(matches!(error, InstallError::NoRoom { needed: 3, .. }));
        assert_eq!(fs::metadata(&target).unwrap().len(), len as u64);
    }
    app.open().install_with(&app.staging, NOW, APP_BUILD, &mut Cramped(DISK_RESERVE + 3)).unwrap();
    for path in paths {
        assert_eq!(app.open().file(path), Some(Location::Patched(target.clone())));
    }
    assert_eq!(fs::read(target).unwrap(), b"new");
}

#[test]
fn failed_assembly_and_a_killed_writers_part_do_not_block_retry() {
    struct FailedSync;
    impl ReplaceSteps for FailedSync {
        fn sync_temp(&mut self, _: &File) -> io::Result<()> {
            Err(io::Error::other("failed sync"))
        }
    }
    impl InstallSteps for FailedSync {
        fn sync_part(&mut self, part: &File) -> io::Result<()> {
            self.sync_temp(part)
        }
    }

    struct Retry(u64);
    impl ReplaceSteps for Retry {}
    impl InstallSteps for Retry {
        fn free_space(&mut self, dir: &Path) -> io::Result<u64> {
            Ok(self.0 - u64::from(dir.join("abandoned.spack.part").exists()))
        }
    }

    let dir = TestDir::new("retry_space");
    let (first, next) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &next, 2);
    assert!(app.open().install_with(&app.staging, NOW, APP_BUILD, &mut FailedSync).is_err());
    assert!(!listing(&app.root).iter().any(|name| name.ends_with(".part")));
    fs::write(app.root.join("packs/abandoned.spack.part"), [0]).unwrap();
    let needed = app.open().bytes_to_install(&next.manifest(2, EXPIRES));
    app.open().install_with(&app.staging, NOW, APP_BUILD, &mut Retry(needed + DISK_RESERVE)).unwrap();
    assert_starts_on(&app.open(), &app.shipped, &next, 2);
}

/// How a fault meets a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// The step returns an error, as a full disk's does, and the app lives on.
    Fail,
    /// The process dies there: a panic nothing cleans up after.
    Die,
}

/// A patch that changes a block's stored length moves every block after it in its part (M6 K2d, exit test 8: a real
/// edit compresses to another length). The part is cloned where the disk clones and cut at the end of the last block
/// it keeps, and the moved blocks go out in runs: two writes for the part, its tables and everything from the
/// shortened block on, where they were a write a block; assembled whole, the part, under a MiB, is one. Either way the
/// part in place is the release's, byte for byte.
#[test]
fn a_patch_that_moves_blocks_writes_them_in_runs() {
    for refused in [None, Some(io::ErrorKind::Unsupported)] {
        let dir = TestDir::new(&format!("install_moved_{refused:?}"));
        let can_clone = refused.is_none() && dir.clones();
        let (first, second) = (district(4, false), district_shortened(4));
        let part = "zone_district.1";
        let (old, new) = (&first.packs[part], &second.packs[part]);
        assert!(new.len() < old.len(), "asset 5's second block stores shorter");
        let (old_toc, new_toc) = (toc(old), toc(new));
        let blocks = |toc: &sapphire_assets::pack::Toc| -> Vec<sapphire_assets::pack::Block> {
            toc.entries().iter().flat_map(|entry| toc.blocks(entry).iter().copied()).collect()
        };
        let old_blocks = blocks(&old_toc);
        let new_blocks = blocks(&new_toc);
        let moved = new_blocks
            .iter()
            .filter(|block| old_blocks.iter().any(|old| old.hash == block.hash && old.offset != block.offset))
            .count();
        assert!(moved >= 10, "the blocks after the shortened one move: {moved} of {}", new_blocks.len());
        let app = App::new(&dir, &first);
        stage(&app.staging, &first, &second, 2);

        let mut steps = Written { refused, ..Written::default() };
        let outcome = app.open().install_with(&app.staging, NOW, APP_BUILD, &mut steps).expect("installs");
        assert_eq!(outcome, InstallOutcome::Installed { from: 1, to: 2 });
        assert_starts_on(&app.open(), &app.shipped, &second, 2);
        // The trial's write and the manifest's are the last.
        let part_writes = steps.writes - 2;
        println!(
            "a patch moving {moved} of {} blocks of a part of {} bytes, clones refused {refused:?}, {} cloned: \
             {part_writes} writes",
            new_blocks.len(),
            new.len(),
            steps.cloned
        );
        assert_eq!(steps.cloned, usize::from(can_clone));
        let runs = if can_clone { 2 } else { 1 };
        assert_eq!(part_writes, runs, "the part's tables and its blocks, in runs of up to a MiB");
    }
}

/// A run of moved blocks longer than a MiB goes out in writes of a MiB at most (M6 K2d): the district in one part of
/// about 4 MiB, asset 5's second block stored shorter, so about 2.7 MiB moves.
#[test]
fn moved_blocks_past_a_mib_go_out_in_runs_of_a_mib() {
    const RUN: usize = 1 << 20;
    let dir = TestDir::new("install_moved_runs");
    let (first, second) = (district(1, false), district_shortened(1));
    let part = "zone_district";
    assert!(second.packs[part].len() > 3 * RUN, "the part is over 3 MiB");
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    let mut steps = Written::default();
    let outcome = app.open().install_with(&app.staging, NOW, APP_BUILD, &mut steps).expect("installs");
    assert_eq!(outcome, InstallOutcome::Installed { from: 1, to: 2 });
    assert_starts_on(&app.open(), &app.shipped, &second, 2);
    // The trial's write and the manifest's are the last.
    let part_writes = &steps.lengths[..steps.lengths.len() - 2];
    let written: usize = part_writes.iter().sum();
    println!("{written} bytes of the part written in {} writes, {} cloned", part_writes.len(), steps.cloned);
    assert!(written > 2 * RUN, "the moved blocks, cloned or not: {written} bytes");
    assert!(part_writes.iter().all(|length| *length <= RUN), "each a MiB at most: {part_writes:?}");
    assert!(part_writes.len() >= written.div_ceil(RUN), "split at a MiB: {part_writes:?}");
}

/// What a release's install flushes how (M6 K2d): each part and file, and the packs' and files' directories, only
/// to the disk (`InstallSteps::sync_part`), then the manifest's temp and its directory each with the full flush,
/// which persists everything flushed before it: two full flushes for the release, the first before the switch. Every
/// flush is the full one where the parts' directories are on another device than the manifest, and for a part at a
/// path the current release names (an unheld group's pack made required unchanged). A group's install has no
/// manifest to commit it, so each of its parts and its directory takes the full flush.
#[test]
fn a_release_is_committed_by_the_manifest_s_two_full_flushes() {
    /// The flushes and the manifest's rename, in order.
    #[derive(Default)]
    struct Flushes {
        pointer: PathBuf,
        seen: Vec<&'static str>,
        /// Whether the `packs` and `files` directories answer as on another device than the root.
        apart: bool,
    }

    impl ReplaceSteps for Flushes {
        fn sync_temp(&mut self, temp: &File) -> io::Result<()> {
            self.seen.push("full");
            OsSteps.sync_temp(temp)
        }

        fn rename(&mut self, temp: &Path, target: &Path) -> io::Result<()> {
            if target == self.pointer {
                self.seen.push("switch");
            }
            OsSteps.rename(temp, target)
        }

        fn sync_dir(&mut self, dir: &Path) -> io::Result<()> {
            self.seen.push("full dir");
            OsSteps.sync_dir(dir)
        }
    }

    impl InstallSteps for Flushes {
        fn sync_part(&mut self, part: &File) -> io::Result<()> {
            self.seen.push("part");
            OsSteps.sync_part(part)
        }

        fn sync_part_dir(&mut self, dir: &Path) -> io::Result<()> {
            self.seen.push("part dir");
            OsSteps.sync_part_dir(dir)
        }

        fn same_device(&mut self, a: &Path, b: &Path) -> io::Result<bool> {
            Ok(!self.apart && OsSteps.same_device(a, b)?)
        }
    }

    let (first, second) = (first_release(), second_release());
    let made = second.packs.iter().filter(|(name, bytes)| first.packs.get(*name) != Some(*bytes)).count()
        + second.files.iter().filter(|(path, file)| first.files.get(*path) != Some(*file)).count();
    for apart in [false, true] {
        let dir = TestDir::new(&format!("install_flushes_{apart}"));
        let app = App::new(&dir, &first);
        stage(&app.staging, &first, &second, 2);
        let pointer = app.root.join("release.smanifest");
        let mut steps = Flushes { pointer, seen: Vec::new(), apart };
        app.open().install_with(&app.staging, NOW, APP_BUILD, &mut steps).expect("installs");
        assert_starts_on(&app.open(), &app.shipped, &second, 2);
        // On another device than the manifest, the manifest's full flush can't persist the parts.
        let (part, part_dir) = if apart { ("full", "full dir") } else { ("part", "part dir") };
        let mut expected = vec![part; made];
        // The trial is flushed as the parts are, and its directory too.
        expected.extend([part_dir, part_dir, part, part_dir, "full", "switch", "full dir"]);
        assert_eq!(steps.seen, expected, "{made} parts and files made, then the commit; apart: {apart}");
    }

    // A group the app doesn't hold, made required unchanged: its packs go where release 1 names them, which a
    // launch reads as the group held by their tables, not their blocks, so each takes the full flush.
    let dir = TestDir::new("install_flushes_named");
    let unheld = voiced(0);
    let mut required = unheld.clone();
    required.groups.clear();
    let app = App::without(&dir, &unheld, &[GROUP]);
    stage_group(&app.staging, &unheld, 1, GROUP);
    stage(&app.staging, &unheld, &required, 2);
    let mut steps = Flushes { pointer: app.root.join("release.smanifest"), ..Flushes::default() };
    app.open().install_with(&app.staging, NOW, APP_BUILD, &mut steps).expect("installs");
    assert_starts_on(&app.open(), &app.shipped, &required, 2);
    let parts = unheld.groups.values().filter(|group| *group == GROUP).count();
    let mut expected = vec!["full"; parts];
    expected.extend(["part dir", "part dir", "part", "part dir", "full", "switch", "full dir"]);
    assert_eq!(steps.seen, expected, "the group's {parts} parts, at paths release 1 names, then the commit");

    // A group fetched beside the release: no manifest commits it.
    let dir = TestDir::new("install_flushes_group");
    let voiced = voiced(0);
    let app = App::without(&dir, &voiced, &[GROUP]);
    stage_group(&app.staging, &voiced, 1, GROUP);
    let mut steps = Flushes { pointer: app.root.join("release.smanifest"), ..Flushes::default() };
    let mut installation = app.open();
    installation.install_group_with(&app.staging, GROUP, &mut steps).expect("installs the group");
    assert!(installation.holds(GROUP));
    let parts = voiced.groups.values().filter(|group| *group == GROUP).count();
    let mut expected = vec!["full"; parts];
    expected.push("full dir");
    assert_eq!(steps.seen, expected, "each of the group's {parts} parts, then its directory");
}

/// A block the new part moves is read from the current release's pack without its hash (M6 K2d): the part's
/// read-back hashes it where it landed, so a current pack that lost the block's bytes fails the part, and the app
/// stays on its release.
#[test]
fn a_moved_block_the_current_pack_lost_fails_the_part_at_its_read_back() {
    let dir = TestDir::new("install_moved_lost");
    let (first, second) = (district(4, false), district_shortened(4));
    let part = "zone_district.1";
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    let (old_toc, new_toc) = (toc(&first.packs[part]), toc(&second.packs[part]));
    let last = |toc: &sapphire_assets::pack::Toc| {
        toc.entries().iter().flat_map(|entry| toc.blocks(entry).iter().copied()).last().expect("a block")
    };
    let (old, new) = (last(&old_toc), last(&new_toc));
    assert!(old.hash == new.hash && old.offset != new.offset, "the part's last block moves");
    let shipped = app.shipped.join(sapphire_assets::pack::file_name(part));
    let mut bytes = fs::read(&shipped).expect("the shipped part");
    bytes[old.offset as usize + 100] ^= 0xff;
    fs::write(&shipped, bytes).expect("damages it");

    let error = app.install().expect_err("the part doesn't verify");
    assert!(matches!(&error, InstallError::NotWhole { pack } if pack == part), "{error}");
    let installation = app.open();
    assert_eq!(installation.version(), 1, "the app stays on its release");
    assert!(
        !listing(&app.root).iter().any(|name| name.ends_with(".spack")),
        "nothing is renamed into place: {:?}",
        listing(&app.root)
    );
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
    /// Whether the `packs` and `files` directories answer as on the root's device (M6 K2d).
    same: bool,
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
            same: true,
        }
    }

    fn with(self, setup: Setup) -> Self {
        Self { clones: setup.clones, same: !setup.apart, ..self }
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

    fn sync_part(&mut self, part: &File) -> io::Result<()> {
        self.hit()?;
        OsSteps.sync_part(part)
    }

    fn sync_part_dir(&mut self, dir: &Path) -> io::Result<()> {
        self.hit()?;
        OsSteps.sync_part_dir(dir)
    }

    fn same_device(&mut self, a: &Path, b: &Path) -> io::Result<bool> {
        Ok(self.same && OsSteps.same_device(a, b)?)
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
/// part is assembled whole. Returns how many steps an install took, and how many parts it cloned. `setup` says
/// the rest (M6 K2d).
fn fault_every_step(name: &str, releases: &[&Content], next: &Content, setup: Setup) -> (usize, usize) {
    let dir = TestDir::new(name);
    let template = match setup.unheld {
        Some(group) => App::without(&dir, releases[0], &[group]),
        None => App::new(&dir, releases[0]),
    };
    // The app as each run finds it: the earlier patches installed and confirmed, and `next` staged.
    for (index, pair) in releases.windows(2).enumerate() {
        stage(&template.staging, pair[0], pair[1], index as u64 + 2);
        template.install().expect("installs an earlier release");
    }
    template.open().confirm_launch().expect("confirms");
    let current = releases[releases.len() - 1];
    let version = releases.len() as u64 + 1;
    if let Some(group) = setup.unheld {
        // What the app lacks of the group, staged as its own download would.
        stage_group(&template.staging, current, version - 1, group);
    }
    stage(&template.staging, current, next, version);

    let run = |at: usize, fault: Fault| {
        let app = App {
            shipped: template.shipped.clone(),
            root: dir.join(&format!("root-{at}-{fault:?}")),
            staging: dir.join(&format!("staging-{at}-{fault:?}")),
        };
        copy_dir(&template.root, &app.root);
        copy_dir(&template.staging, &app.staging);
        let mut steps = Faulty::new(at, fault, &app.root).with(setup);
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

/// How [`fault_every_step`]'s app is made: whether parts may be cloned; whether its `packs` and `files` directories
/// answer as on another device than its root, so every flush is the full one (M6 K2d); and an optional group the app
/// didn't ship, staged with the release, which `next` makes required (M6 K2d: its parts go where the current release
/// names them, and take the full flush).
#[derive(Clone, Copy, Debug, Default)]
struct Setup {
    clones: bool,
    apart: bool,
    unheld: Option<&'static str>,
}

impl Setup {
    fn clones(clones: bool) -> Self {
        Self { clones, ..Self::default() }
    }
}

#[test]
fn a_fault_at_every_step_of_an_install_over_the_shipped_release_leaves_one_whole_release() {
    for clones in [true, false] {
        let name = format!("install_faults_shipped_{clones}");
        let (steps, cloned) =
            fault_every_step(&name, &[&first_release()], &second_release(), Setup::clones(clones));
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
        let (steps, cloned) =
            fault_every_step(&name, &[&first, &second], &third_release(), Setup::clones(clones));
        println!(
            "installing release 3 over release 2, a patch, {cloned} parts cloned: {steps} steps, each failed and \
             died at"
        );
        assert!(steps > 20);
        let can_clone = clones && TestDir::new(&format!("{name}_probe")).clones();
        assert_eq!(cloned > 0, can_clone, "parts cloned where the disk can and the steps let it");
    }
}

/// The full flushes' two cases (M6 K2d), failed and died at every step: an app whose `packs` and `files`
/// directories are on another device than its root, and a release that makes required, unchanged, a group the app
/// didn't ship.
#[test]
fn a_fault_at_every_step_of_an_install_with_full_flushes_leaves_one_whole_release() {
    let apart = Setup { clones: true, apart: true, unheld: None };
    let (steps, _) = fault_every_step("install_faults_apart", &[&first_release()], &second_release(), apart);
    println!("installing release 2 with its parts on another device: {steps} steps, each failed and died at");
    assert!(steps > 20);

    let unheld = voiced(0);
    let mut required = unheld.clone();
    required.groups.clear();
    let named = Setup { clones: true, apart: false, unheld: Some(GROUP) };
    let (steps, _) = fault_every_step("install_faults_named", &[&unheld], &required, named);
    println!(
        "installing release 2, a group the app lacked made required: {steps} steps, each failed and died at"
    );
    assert!(steps > 10);
}

/// A file at the place of a pack of a group the new release has and the app doesn't hold, torn as a power cut leaves
/// another install's part (M6 K2d), is checked whole before the commit and removed: the release never counts it as
/// its group's by its tables alone. One that's whole stays.
#[test]
fn a_torn_file_where_an_unheld_group_s_pack_goes_is_removed_before_the_commit() {
    let dir = TestDir::new("install_unheld_torn");
    let (first, second) = (voiced(0), voiced(1));
    let app = App::without(&dir, &first, &[GROUP]);
    stage(&app.staging, &first, &second, 2);
    let manifest = second.manifest(2, EXPIRES);
    let place = |name: &str| {
        let pack = manifest.pack(name).expect("the release has it");
        app.root.join(pack_path(&pack.header_hash))
    };
    let (whole, torn) = (place("vo_ja"), place("vo_ja.1"));
    fs::create_dir_all(whole.parent().expect("packs")).expect("makes packs");
    fs::write(&whole, &second.packs["vo_ja"]).expect("a whole part");
    let mut bytes = second.packs["vo_ja.1"].clone();
    let at = bytes.len() / 2;
    bytes[at..].fill(0);
    fs::write(&torn, &bytes).expect("a torn part, at its size");

    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
    let installation = app.open();
    assert_eq!(installation.version(), 2);
    assert!(!torn.exists(), "the torn part goes");
    assert!(whole.exists(), "the whole one stays");
    assert!(!installation.holds(GROUP), "the group isn't held by a torn part's size");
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

    // A previous attempt left a pack at its full size with intact tables. The final cue,
    // after the sound's contiguous blocks and alignment padding, must be checked too.
    let mut torn = second.packs["audio"].clone();
    let target = app.root.join(pack_path(&header(&torn).hash()));
    *torn.last_mut().unwrap() ^= 1;
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, torn).unwrap();
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
    assert!(fs::read(target).unwrap() == second.packs["audio"], "the damaged cue must be replaced");
}

/// A patch may name a key this build doesn't trust for its successor. One signed by that key alone would start
/// nothing, so it neither downloads nor replaces the patch the app runs on; signed by the old key too, it does.
#[test]
fn a_release_only_a_rotated_key_signed_leaves_the_installed_patch() {
    const ROTATED: u8 = UNTRUSTED;
    let dir = TestDir::new("rotated_key");
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(&dir, &first);
    let manifest = app.staging.join("release.smanifest");
    stage(&app.staging, &first, &second, 2);
    fs::write(&manifest, second.signed_naming(2, EXPIRES, &[TRUSTED], ROTATED)).unwrap();
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });

    let alone = third.signed_naming(3, EXPIRES, &[ROTATED], ROTATED);
    stage(&app.staging, &second, &third, 3);
    fs::write(&manifest, &alone).unwrap();
    let refused = app.install().unwrap_err();
    assert_eq!(app.open().version(), 2, "the patch stays, after {refused}");
    assert!(matches!(refused, InstallError::Refused(ManifestError::Untrusted)), "{refused}");
    let host = Host::start(third.host(&alone));
    let refused = app.download(&host, None, None).unwrap_err();
    assert!(matches!(refused, DownloadError::Refused(ManifestError::Untrusted)), "{refused}");

    stage(&app.staging, &second, &third, 3);
    fs::write(&manifest, third.signed_naming(3, EXPIRES, &[TRUSTED, ROTATED], ROTATED)).unwrap();
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 2, to: 3 });
    assert_eq!(app.open().version(), 3);
}

/// A rotation to its end: a patch names the new key, the next is signed by both, and the new key alone signs from
/// then on. A build that trusts it takes that release over the patch; one that doesn't keeps the patch.
#[test]
fn a_rotation_ends_on_the_new_key_alone_for_a_build_that_trusts_it() {
    const ROTATED: u8 = UNTRUSTED;
    let dir = TestDir::new("rotation");
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(&dir, &first);
    let staged = |from: &Content, to: &Content, version, signers: &[u8]| {
        stage(&app.staging, from, to, version);
        let signed = to.signed_naming(version, EXPIRES, signers, ROTATED);
        fs::write(app.staging.join("release.smanifest"), signed).unwrap();
    };
    staged(&first, &second, 2, &[TRUSTED]);
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
    staged(&second, &third, 3, &[TRUSTED, ROTATED]);
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 2, to: 3 });

    staged(&third, &second, 4, &[ROTATED]);
    assert!(matches!(app.install(), Err(InstallError::Refused(ManifestError::Untrusted))));
    assert_eq!(app.open().version(), 3);
    let trusts = [common::key(ROTATED).verifying_key().to_bytes()];
    let updated = || Installation::open(ShippedDir(app.shipped.clone()), &app.root, &trusts).expect("opens");
    assert_eq!(updated().version(), 3, "the shipped release still names the old key");
    let outcome = updated().install(&app.staging, NOW, APP_BUILD).expect("installs");
    assert_eq!(outcome, InstallOutcome::Installed { from: 3, to: 4 });
    assert_eq!(updated().version(), 4);
}

#[test]
fn a_manifest_read_error_cannot_retire_the_installed_release() {
    let dir = TestDir::new("manifest_unreadable");
    let (first, second) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    app.install().unwrap();
    let pointer = app.root.join("release.smanifest");
    let saved = fs::read(&pointer).unwrap();
    fs::remove_file(&pointer).unwrap();
    fs::create_dir(&pointer).unwrap();
    let mut fallback = app.open();
    assert_eq!(fallback.version(), 1);
    assert!(matches!(fallback.confirm_launch(), Err(InstallError::Io { .. })));
    fs::remove_dir(&pointer).unwrap();
    fs::write(pointer, saved).unwrap();
    assert_starts_on(&app.open(), &app.shipped, &second, 2);
}

#[test]
fn a_rolled_back_build_skips_a_newer_builds_patch_without_removing_it() {
    let dir = TestDir::new("app_build");
    let (first, second) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    app.install().unwrap();
    let minimum = second.manifest(2, EXPIRES).min_app_build;
    let open =
        |build| Installation::open_for_build(ShippedDir(app.shipped.clone()), &app.root, &[], build).unwrap();
    let mut older = open(minimum - 1);
    assert_eq!(older.version(), 1);
    older.confirm_launch().unwrap();
    assert_eq!(older.version(), 1);
    assert_eq!(open(minimum).version(), 2);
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

/// A patch the app no longer starts on doesn't hold up the next: an install or a group's over a pointer that an
/// app update passed, or whose pack was lost, stands on what the app shipped, as the launch does.
#[test]
fn an_install_replaces_a_patch_the_app_no_longer_starts_on() {
    let dir = TestDir::new("install_over_stale");
    let (first, second, third) = (voiced(0), voiced(1), voiced(2));
    let app = App::without(&dir, &first, &[GROUP]);
    stage(&app.staging, &first, &second, 2);
    app.install().expect("installs");

    // A patched pack lost: the app starts on release 1, and the same patch installs again.
    let Some(Location::Patched(shared)) = app.open().pack("shared") else { panic!("a patched pack") };
    fs::remove_file(&shared).unwrap();
    stage(&app.staging, &first, &second, 2);
    assert_eq!(app.install().expect("installs again"), InstallOutcome::Installed { from: 1, to: 2 });
    assert_starts_on(&app.open(), &app.shipped, &second, 2);

    // An app update ships release 3, past the patch: a group and then release 4 install before any launch on it
    // is confirmed.
    let _ = fs::remove_dir_all(&app.shipped);
    third.write_install_without(&app.shipped, 3, &[GROUP]);
    let mut updated = app.open();
    stage_group(&app.staging, &third, 3, GROUP);
    updated.install_group(&app.staging, GROUP).expect("installs the group");
    assert!(updated.holds(GROUP));
    stage(&app.staging, &third, &second, 4);
    assert_eq!(
        updated.install(&app.staging, NOW, APP_BUILD).expect("installs"),
        InstallOutcome::Installed { from: 3, to: 4 }
    );
    assert_starts_on(&app.open(), &app.shipped, &second, 4);
}

/// Flips a byte of the file at `path`, `at` bytes in, as storage that rots does: its length stays.
fn rot(path: &Path, at: usize) {
    let mut bytes = fs::read(path).unwrap();
    bytes[at] ^= 0x10;
    fs::write(path, bytes).unwrap();
}

/// A patch that rotted where a launch reads it, at its size still, starts nothing: a pack's header or tables, which
/// a mount refuses, or a document. The app starts on what it shipped, and the same patch installs over it.
#[test]
fn a_patch_whose_tables_or_documents_rotted_is_none_and_installs_again() {
    let (first, second) = (first_release(), second_release());
    let tables = header(&second.packs["shared"]).data_offset as usize;
    for at in [0, 40, HEADER_LEN, tables - 1] {
        let dir = TestDir::new(&format!("install_rot_{at}"));
        let app = App::new(&dir, &first);
        stage(&app.staging, &first, &second, 2);
        app.install().expect("installs");
        let Some(Location::Patched(shared)) = app.open().pack("shared") else { panic!("a patched pack") };
        rot(&shared, at);
        assert_starts_on(&app.open(), &app.shipped, &first, 1);
        app.open().installed().expect("an update can still be planned");
        stage(&app.staging, &first, &second, 2);
        assert_eq!(app.install().expect("installs again"), InstallOutcome::Installed { from: 1, to: 2 });
        assert_starts_on(&app.open(), &app.shipped, &second, 2);
    }

    let dir = TestDir::new("install_rot_document");
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    app.install().expect("installs");
    let menus = app.open().file("documents/ui/menus.ron");
    let Some(Location::Patched(menus)) = menus else { panic!("a patched document") };
    rot(&menus, 0);
    let mut installation = app.open();
    assert_starts_on(&installation, &app.shipped, &first, 1);
    installation.confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root), ["lock"], "the first good launch without it clears it");
}

/// A pack or a document that can't be read just now says nothing of what it holds: the app starts on what it
/// shipped, nothing older replaces the patch and nothing removes it, and it's back once it reads. The same release
/// installs over it, or storage that goes on failing would refuse every update.
#[cfg(unix)]
#[test]
fn a_patch_that_cant_be_read_for_now_is_kept() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = TestDir::new("install_unreadable");
    let (first, second) = (voiced(0), voiced(1));
    let app = App::without(&dir, &first, &[GROUP]);
    stage_group(&app.staging, &first, 1, GROUP);
    app.open().install_group(&app.staging, GROUP).expect("installs the group");
    stage(&app.staging, &first, &second, 3);
    app.install().expect("installs");
    let before = listing(&app.root);
    let readable = |path: &Path, on: bool| {
        fs::set_permissions(path, fs::Permissions::from_mode(if on { 0o644 } else { 0 })).unwrap();
        fs::read(path).is_ok()
    };
    let Some(Location::Patched(shared)) = app.open().pack("shared") else { panic!("a patched pack") };
    if readable(&shared, false) {
        return; // Root reads it whatever its mode.
    }
    let mut fallback = app.open();
    assert_eq!(fallback.version(), 1);
    assert!(matches!(fallback.confirm_launch(), Err(InstallError::Unreadable { version: 3, .. })));
    stage(&app.staging, &first, &second, 2);
    let refused = fallback.install(&app.staging, NOW, APP_BUILD).unwrap_err();
    let newer = ManifestError::NotNewer { installed: 3, offered: 2 };
    assert!(matches!(&refused, InstallError::Refused(error) if *error == newer), "{refused}");
    assert_eq!(listing(&app.root), before);
    assert!(readable(&shared, true));
    assert_starts_on(&app.open(), &app.shipped, &second, 3);

    let Some(Location::Patched(menus)) = app.open().file("documents/ui/menus.ron") else { panic!("patched") };
    assert!(!readable(&shared, false) && !readable(&menus, false));
    stage(&app.staging, &first, &second, 3);
    assert_eq!(app.install().expect("installs over it"), InstallOutcome::Installed { from: 1, to: 3 });
    assert_starts_on(&app.open(), &app.shipped, &second, 3);

    // A group's pack the same: still held, so a confirmed launch keeps it.
    let Some(Location::Patched(part)) = app.open().pack("vo_ja.1") else { panic!("a patched part") };
    assert!(!readable(&part, false));
    let mut patched = app.open();
    assert!(patched.version() == 3 && patched.holds(GROUP));
    patched.confirm_launch().expect("confirms");
    assert!(readable(&part, true), "it's still there");
}

/// A pack that rotted in a block opens still. What finds it, a failed load or an install that keeps the block, says so,
/// and the next launch removes the pack: the app starts on what it shipped, and the release installs again, whole.
#[test]
fn a_block_that_rotted_is_found_by_the_launch_after_it_is_suspected() {
    let (first, second, third) = (district(4, false), district(4, true), district_shortened(4));
    let part = "zone_district.1";
    let last = toc(&second.packs[part]);
    let last = last.entries().iter().flat_map(|entry| last.blocks(entry)).last().expect("a block").offset;
    for by_install in [false, true] {
        let dir = TestDir::new(&format!("install_rot_block_{by_install}"));
        let app = App::new(&dir, &first);
        stage(&app.staging, &first, &second, 2);
        app.install().expect("installs");
        launch(&app).confirm_launch().expect("confirms");
        let Some(Location::Patched(damaged)) = app.open().pack(part) else { panic!("a patched part") };
        // A block the third release keeps and moves.
        rot(&damaged, last as usize + 100);
        assert_eq!(launch(&app).version(), 2, "a launch reads no blocks");
        if by_install {
            stage(&app.staging, &second, &third, 3);
            let refused = app.install().unwrap_err();
            assert!(matches!(refused, InstallError::NotWhole { .. }), "{refused}");
        } else {
            app.open().suspect();
        }
        assert!(listing(&app.root).contains(&"suspect".to_owned()));
        assert_starts_on(&launch(&app), &app.shipped, &first, 1);
        assert!(!damaged.exists() && !listing(&app.root).contains(&"suspect".to_owned()));
        stage(&app.staging, &first, &second, 2);
        assert_eq!(app.install().expect("installs again"), InstallOutcome::Installed { from: 1, to: 2 });
        assert_starts_on(&launch(&app), &app.shipped, &second, 2);

        // Suspected for nothing, everything stays.
        app.open().suspect();
        let before = listing(&app.root);
        assert_starts_on(&launch(&app), &app.shipped, &second, 2);
        assert_eq!(listing(&app.root).len(), before.len() - 1, "the marker alone goes");
    }
}

/// An optional group's pack that can't be read, for good, stops no update: one the update changes is fetched whole, and
/// one no current release holds goes, with its group no longer held. Nor does a trial that can't be read.
#[cfg(unix)]
#[test]
fn an_update_comes_in_past_a_group_s_pack_that_cant_be_read() {
    use std::os::unix::fs::PermissionsExt as _;

    let (first, second, third) = (voiced(0), voiced(1), voiced(2));
    let app_holding = |dir: &TestDir| {
        let app = App::without(dir, &first, &[GROUP]);
        stage_group(&app.staging, &first, 1, GROUP);
        app.open().install_group(&app.staging, GROUP).expect("installs the group");
        app
    };
    let unreadable = |path: &Path| {
        fs::set_permissions(path, fs::Permissions::from_mode(0o0)).expect("sets its mode");
        fs::read(path).is_err()
    };

    let dir = TestDir::new("group_unreadable");
    let app = app_holding(&dir);
    let Some(Location::Patched(part)) = app.open().pack("vo_ja.1") else { panic!("a patched part") };
    if !unreadable(&part) {
        return; // Root reads it whatever its mode.
    }
    let host = Host::start(second.host(&second.signed(2, EXPIRES, TRUSTED)));
    assert!(matches!(app.download(&host, None, None), Ok(Outcome::Staged(_))));
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
    assert!(app.open().holds(GROUP));
    assert_starts_on(&app.open(), &app.shipped, &second, 2);

    // The whole patch unreadable: the app stands on the shipped release, whose group went with the good launch.
    app.open().confirm_launch().expect("confirms");
    for name in listing(&app.root).iter().filter(|name| name.starts_with("packs/")) {
        assert!(unreadable(&app.root.join(name)));
    }
    assert_eq!(app.open().version(), 1);
    stage(&app.staging, &first, &third, 3);
    assert_eq!(app.install().expect("installs over it"), InstallOutcome::Installed { from: 1, to: 3 });
    assert!(!app.open().holds(GROUP), "a pack nothing could read isn't held");
    assert_starts_on(&app.open(), &app.shipped, &third, 3);

    // Nor does the trial of a release that hasn't stood.
    let trials = || listing(&app.root).into_iter().filter(|name| name.ends_with(".trial"));
    for trial in trials() {
        assert!(unreadable(&app.root.join(trial)));
    }
    stage(&app.staging, &third, &second, 4);
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 3, to: 4 });
    assert_starts_on(&app.open(), &app.shipped, &second, 4);
}

/// Launches `app` as a boot does up to where it would read the content.
fn launch(app: &App) -> Installation<ShippedDir> {
    let mut installation = app.open();
    installation.begin_launch().expect("counts the start");
    installation
}

/// An app on `second` as release 2, which stood, with `third` installed over it as release 3: its first start.
fn on_trial(dir: &TestDir) -> (App, Content, Content, Content) {
    let (first, second, third) = (first_release(), second_release(), third_release());
    let app = App::new(dir, &first);
    stage(&app.staging, &first, &second, 2);
    app.install().expect("installs");
    launch(&app).confirm_launch().expect("confirms");
    stage(&app.staging, &second, &third, 3);
    app.install().expect("installs");
    (app, first, second, third)
}

/// A release whose starts all end before the game stands gives way to the last that stood, after three. The host
/// that still offers it has nothing new, and a later one is taken.
#[test]
fn a_release_that_never_stands_gives_way_to_the_last_that_stood() {
    let dir = TestDir::new("given_up");
    let (app, _, second, third) = on_trial(&dir);
    for _ in 0..2 {
        assert_starts_on(&launch(&app), &app.shipped, &third, 3);
    }
    let mut back = launch(&app);
    assert_starts_on(&back, &app.shipped, &second, 2);
    assert_starts_on(&app.open(), &app.shipped, &second, 2);

    stage(&app.staging, &second, &third, 3);
    assert!(matches!(back.install(&app.staging, NOW, APP_BUILD), Err(InstallError::GivenUp { version: 3 })));
    let host = Host::start(third.host(&third.signed(3, EXPIRES, TRUSTED)));
    let offered = app.download(&host, None, None).expect("nothing went wrong");
    assert!(matches!(offered, Outcome::UpToDate { version: 2 }), "{offered:?}");
    assert_eq!(host.log().len(), 1, "its manifest alone is fetched");

    back.confirm_launch().expect("confirms");
    let mut left = settled(&back);
    left.push("given-up".to_owned());
    left.sort();
    assert_eq!(listing(&app.root), left, "the release given up goes, and is remembered");
    let host = Host::start(third.host(&third.signed(4, EXPIRES, TRUSTED)));
    assert!(matches!(app.download(&host, None, None), Ok(Outcome::Staged(_))));
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 2, to: 4 });
    let mut later = launch(&app);
    later.confirm_launch().expect("confirms");
    assert_starts_on(&later, &app.shipped, &third, 4);
    assert_eq!(listing(&app.root), settled(&later));
}

/// A release that has stood once is never given up, whatever its launches come to after.
#[test]
fn a_release_that_stood_once_stays() {
    let dir = TestDir::new("stood");
    let (app, _, _, third) = on_trial(&dir);
    for _ in 0..2 {
        launch(&app);
    }
    app.open().confirm_launch().expect("confirms");
    for _ in 0..5 {
        assert_starts_on(&launch(&app), &app.shipped, &third, 3);
    }
}

/// With no patch before it, or one that's no longer whole, the release given up gives way to the shipped one.
#[test]
fn a_release_given_up_with_none_before_it_leaves_the_shipped_one() {
    let dir = TestDir::new("given_up_first");
    let (first, second) = (first_release(), second_release());
    let app = App::new(&dir, &first);
    stage(&app.staging, &first, &second, 2);
    app.install().expect("installs");
    for _ in 0..2 {
        assert_eq!(launch(&app).version(), 2);
    }
    let mut back = launch(&app);
    assert_starts_on(&back, &app.shipped, &first, 1);
    back.confirm_launch().expect("confirms");
    assert_eq!(listing(&app.root), ["given-up", "lock"]);

    let dir = TestDir::new("given_up_lost");
    let (app, first, ..) = on_trial(&dir);
    let lost = app.root.join(pack_path(&header(&second.packs["loc"]).hash()));
    fs::remove_file(lost).expect("release 2 loses a pack");
    for _ in 0..2 {
        assert_eq!(launch(&app).version(), 3);
    }
    assert_starts_on(&launch(&app), &app.shipped, &first, 1);
}

/// A trial that can't be read whole still says its release hasn't stood: it gets its starts again, then gives way to the
/// shipped release, since the one before was named in it.
#[test]
fn a_release_whose_trial_is_damaged_is_still_given_up() {
    for left in [0, 40] {
        let dir = TestDir::new(&format!("trial_damaged_{left}"));
        let (app, first, _, third) = on_trial(&dir);
        let trial = listing(&app.root).into_iter().find(|name| name.ends_with(".trial")).expect("a trial");
        fs::write(app.root.join(trial), vec![0; left]).expect("damages the trial");
        for _ in 0..3 {
            assert_starts_on(&launch(&app), &app.shipped, &third, 3);
        }
        assert_starts_on(&launch(&app), &app.shipped, &first, 1);
    }
}

/// A check of suspected packs that can't finish, or that a kill ends, neither comes back at every launch nor keeps the
/// start from being counted: a release that never stands is given up as ever, and what's damaged is found by the next
/// check asked for.
#[test]
fn a_check_cut_short_neither_comes_back_nor_keeps_a_start_from_counting() {
    let dir = TestDir::new("suspect_cut");
    let (app, first, second, third) = on_trial(&dir);
    let Some(Location::Patched(damaged)) = app.open().pack("shared") else { panic!("a patched pack") };
    let suspected = || listing(&app.root).contains(&"suspect".to_owned());
    let whole = fs::read(&damaged).expect("reads the pack");
    rot(&damaged, whole.len() - 200);
    app.open().suspect();
    let mut steps = Faulty::new(2, Fault::Die, &app.root);
    let killed = panic::catch_unwind(AssertUnwindSafe(|| app.open().begin_launch_with(&mut steps)));
    assert!(killed.is_err_and(|payload| payload.is::<Died>()));
    assert!(!suspected() && damaged.exists(), "killed as it removed the pack, with the marker gone");
    fs::write(&damaged, whole).expect("puts the pack back");

    // Each start fails, which suspects the packs, and the marker can't be removed.
    for _ in 0..2 {
        app.open().suspect();
        let mut installation = app.open();
        installation
            .begin_launch_with(&mut Faulty::new(1, Fault::Fail, &app.root))
            .expect("counts the start");
        assert!(suspected());
        assert_starts_on(&installation, &app.shipped, &third, 3);
    }
    let mut back = app.open();
    back.begin_launch_with(&mut Faulty::new(1, Fault::Fail, &app.root)).expect("gives it up");
    assert_starts_on(&back, &app.shipped, &second, 2);

    // Asked for again, the check finds a damaged pack.
    let Some(Location::Patched(damaged)) = app.open().pack("shared") else { panic!("a patched pack") };
    rot(&damaged, fs::metadata(&damaged).expect("its size").len() as usize - 200);
    assert_starts_on(&launch(&app), &app.shipped, &first, 1);
    assert!(!damaged.exists() && !suspected());
}

/// A release damaged before it stood gives way to the last that stood, whole, not to the shipped one, whether a launch
/// finds the damage itself or was asked to look for it. It isn't given up: it installs again.
#[test]
fn a_release_damaged_on_trial_gives_way_to_the_last_that_stood() {
    for damage in ["a block", "the header", "a lost file"] {
        let dir = TestDir::new(&format!("damaged_on_trial_{}", damage.replace(' ', "_")));
        let (app, first, second, third) = on_trial(&dir);
        let shared = || match app.open().pack("shared") {
            Some(Location::Patched(path)) => path,
            other => panic!("a patched pack, not {other:?}"),
        };
        let spoil = |path: &Path| match damage {
            "a block" => {
                rot(path, fs::metadata(path).expect("its size").len() as usize - 200);
                app.open().suspect();
            }
            "the header" => rot(path, 0),
            _ => fs::remove_file(path).expect("loses it"),
        };
        spoil(&shared());
        let mut back = launch(&app);
        assert_starts_on(&back, &app.shipped, &second, 2);
        assert_starts_on(&app.open(), &app.shipped, &second, 2);
        back.confirm_launch().expect("confirms");
        assert_eq!(listing(&app.root), settled(&back), "{damage}: release 2 whole, and nothing else");

        stage(&app.staging, &second, &third, 3);
        assert_eq!(app.install().expect("installs again"), InstallOutcome::Installed { from: 2, to: 3 });
        if damage != "a block" {
            // A later release installed before a launch looked has the same one behind it.
            spoil(&shared());
            stage(&app.staging, &first, &first, 4);
            assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 4 });
        }
        for _ in 0..2 {
            assert!(launch(&app).version() > 2);
        }
        assert_starts_on(&launch(&app), &app.shipped, &second, 2);
    }
}

/// A fault at every step of going back to the last release that stood leaves it whole: the launch stands on it where it
/// lives on, a good frame then removes nothing of it, and the next launch is on it.
#[test]
fn a_fault_at_every_step_of_going_back_keeps_the_release_that_stood() {
    let dir = TestDir::new("going_back_faults");
    let (template, _, second, _) = on_trial(&dir);
    let Some(Location::Patched(shared)) = template.open().pack("shared") else { panic!("a patched pack") };
    rot(&shared, fs::metadata(&shared).expect("its size").len() as usize - 200);
    template.open().suspect();
    let run = |at: usize, fault: Fault| {
        let app = App {
            shipped: template.shipped.clone(),
            root: dir.join(&format!("root-{at}-{fault:?}")),
            staging: dir.join("staging-none"),
        };
        copy_dir(&template.root, &app.root);
        let mut steps = Faulty::new(at, fault, &app.root);
        let mut installation = app.open();
        let result = panic::catch_unwind(AssertUnwindSafe(|| installation.begin_launch_with(&mut steps)));
        (app, installation, result, steps)
    };
    let (_, clean, _, steps) = run(0, Fault::Fail);
    assert_eq!(clean.version(), 2);
    // Its first two steps are the check's: the marker's removal, and the damaged pack's.
    assert!(steps.count > 2 && steps.commit.is_some());
    for at in 1..=steps.count {
        for fault in [Fault::Fail, Fault::Die] {
            let (app, mut installation, result, _) = run(at, fault);
            let context = format!("{fault:?} at step {at} of {}", steps.count);
            if fault == Fault::Fail {
                assert!(matches!(result, Ok(Ok(()))), "{context}");
                // A check that couldn't end leaves the damage to the load that meets it, which asks again.
                let found = at > 2;
                assert_eq!(installation.version(), if found { 2 } else { 3 }, "{context}");
                if found {
                    installation.confirm_launch().expect("confirms");
                }
            }
            app.open().suspect();
            let mut next = launch(&app);
            assert_starts_on(&next, &app.shipped, &second, 2);
            next.confirm_launch().expect("confirms");
            assert_eq!(listing(&app.root), settled(&next), "{context}");
        }
    }
    println!("went back in {} steps, each failed and died at", steps.count);
}

/// A start that ends in order takes itself back, however many there are, the one that installed the release too. One
/// that doesn't still counts, and so does one whose taking back a kill or a full disk stops.
#[test]
fn a_start_that_ends_in_order_isnt_held_against_the_release() {
    let dir = TestDir::new("ended_in_order");
    let (app, _, second, third) = on_trial(&dir);
    app.open().take_back_start().expect("the start that installed it");
    for _ in 0..7 {
        let ended = launch(&app);
        assert_starts_on(&ended, &app.shipped, &third, 3);
        ended.take_back_start().expect("takes it back");
    }
    // Three that don't: a write that fails, a kill in the write, and a crash.
    for fault in [Some(Fault::Fail), Some(Fault::Die), None] {
        let ended = launch(&app);
        assert_starts_on(&ended, &app.shipped, &third, 3);
        let Some(fault) = fault else { continue };
        let mut steps = Faulty::new(1, fault, &app.root);
        let result = panic::catch_unwind(AssertUnwindSafe(|| ended.take_back_start_with(&mut steps)));
        assert!(!matches!(result, Ok(Ok(()))));
    }
    let back = launch(&app);
    assert_starts_on(&back, &app.shipped, &second, 2);
    let before = listing(&app.root);
    back.take_back_start().expect("nothing to take back");
    assert_eq!(listing(&app.root), before);
}

/// A later release that comes in while one is on trial has the last that stood behind it, not that one.
#[test]
fn a_release_installed_over_one_on_trial_falls_back_past_it() {
    let dir = TestDir::new("given_up_twice");
    let (app, _, second, third) = on_trial(&dir);
    launch(&app);
    let fourth = first_release();
    stage(&app.staging, &third, &fourth, 4);
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 3, to: 4 });
    for _ in 0..2 {
        assert_starts_on(&launch(&app), &app.shipped, &fourth, 4);
    }
    assert_starts_on(&launch(&app), &app.shipped, &second, 2);
}

/// Another app build counts its own starts, and may take a release the one before gave up. An older build that can't
/// run the release counts nothing.
#[test]
fn another_app_build_gives_a_release_its_starts_again() {
    let dir = TestDir::new("given_up_build");
    let (app, _, second, third) = on_trial(&dir);
    let launch = |build| {
        let mut installation =
            Installation::open_for_build(ShippedDir(app.shipped.clone()), &app.root, &[], build).unwrap();
        installation.begin_launch().expect("counts the start");
        installation
    };
    for build in [1300, 1301] {
        for _ in 0..3 {
            assert_starts_on(&launch(build), &app.shipped, &third, 3);
        }
        for _ in 0..4 {
            assert_eq!(launch(1199).version(), 1, "the patches need build 1200");
        }
    }
    assert_starts_on(&launch(1301), &app.shipped, &second, 2);
    stage(&app.staging, &second, &third, 3);
    let refused = launch(1301).install(&app.staging, NOW, 1301).unwrap_err();
    assert!(matches!(refused, InstallError::GivenUp { version: 3 }), "{refused}");
    let outcome = launch(1302).install(&app.staging, NOW, 1302).expect("installs");
    assert_eq!(outcome, InstallOutcome::Installed { from: 2, to: 3 });
}

/// A fault at every step of a counted start and of giving a release up leaves one whole release, and the next launch
/// takes it from there.
#[test]
fn a_fault_at_every_step_of_giving_a_release_up_leaves_one_whole_release() {
    let dir = TestDir::new("given_up_faults");
    let (template, _, second, third) = on_trial(&dir);
    let mut steps_taken = Vec::new();
    for starts in 1..=3 {
        let run = |at: usize, fault: Fault| {
            let app = App {
                shipped: template.shipped.clone(),
                root: dir.join(&format!("root-{starts}-{at}-{fault:?}")),
                staging: dir.join("staging-none"),
            };
            copy_dir(&template.root, &app.root);
            let mut steps = Faulty::new(at, fault, &app.root);
            let mut installation = app.open();
            let result = panic::catch_unwind(AssertUnwindSafe(|| installation.begin_launch_with(&mut steps)));
            (app, installation, result, steps)
        };
        let (_, clean, result, steps) = run(0, Fault::Fail);
        assert!(matches!(result, Ok(Ok(()))));
        assert_eq!(clean.version(), if starts < 3 { 3 } else { 2 });
        for at in 1..=steps.count {
            for fault in [Fault::Fail, Fault::Die] {
                let (app, installation, result, _) = run(at, fault);
                let context = format!("{fault:?} at step {at} of {} from {starts} starts", steps.count);
                match result {
                    Err(payload) => assert!(payload.is::<Died>(), "{context}: another panic"),
                    Ok(result) => assert!(result.is_err(), "{context}"),
                }
                let switched = steps.commit.is_some_and(|commit| at > commit);
                let (expected, version) = if switched { (&second, 2) } else { (&third, 3) };
                assert_starts_on(&app.open(), &app.shipped, expected, version);
                assert_eq!(installation.version(), 3, "{context}: this launch goes on as it was");
                let mut launches = 0;
                while launch(&app).version() == 3 {
                    launches += 1;
                    assert!(launches <= 3, "{context}: never given up");
                }
                assert_starts_on(&app.open(), &app.shipped, &second, 2);
                launch(&app).confirm_launch().expect("confirms");
                assert!(
                    !listing(&app.root).iter().any(|name| name.ends_with(".tmp") || name.ends_with(".trial"))
                );
                let _ = fs::remove_dir_all(&app.root);
            }
        }
        steps_taken.push(steps.count);
        launch(&template);
    }
    println!("starts counted and a release given up in {steps_taken:?} steps, each failed and died at");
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
    stage(&app.staging, &first, &second, 2);
    let before = staged_hashes(&app.staging);
    assert!(!before.0.is_empty());
    let refused = app.download(&host, Some(GROUP), None);
    assert_eq!(staged_hashes(&app.staging), before);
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

#[test]
fn stale_writers_cannot_replace_a_newer_release_or_change_its_groups() {
    let dir = TestDir::new("stale_writers");
    let (first, next) = (voiced(0), voiced(1));
    let app = App::without(&dir, &first, &[GROUP]);
    stage_group(&app.staging, &first, 1, GROUP);
    app.open().install_group(&app.staging, GROUP).unwrap();
    let (mut patch, mut group, mut delete) = (app.open(), app.open(), app.open());
    let older = dir.join("older");
    stage(&older, &first, &next, 2);
    let voice = dir.join("voice");
    stage_group(&voice, &first, 1, GROUP);

    stage(&app.staging, &first, &next, 3);
    app.install().unwrap();
    assert!(matches!(
        patch.install(&older, NOW, APP_BUILD),
        Err(InstallError::Refused(ManifestError::NotNewer { installed: 3, offered: 2 }))
    ));
    assert!(matches!(
        group.install_group(&voice, GROUP),
        Err(InstallError::GroupOfAnotherRelease { staged: 1, current: 3, .. })
    ));
    assert!(matches!(
        delete.delete_group(GROUP),
        Err(InstallError::ReleaseChanged { expected: 1, current: 3 })
    ));
    assert!(app.open().holds(GROUP));
    assert_starts_on(&app.open(), &app.shipped, &next, 3);

    let pointer = app.root.join("release.smanifest");
    fs::write(&pointer, b"broken").unwrap();
    assert!(matches!(patch.install(&older, NOW, APP_BUILD), Err(InstallError::Refresh(_))));
    assert!(matches!(group.install_group(&voice, GROUP), Err(InstallError::Refresh(_))));
    assert_eq!(fs::read(pointer).unwrap(), b"broken");
}

#[test]
fn a_short_bundled_part_neither_claims_a_group_nor_displaces_its_download() {
    let dir = TestDir::new("short_bundled_group");
    let first = voiced(0);
    let app = App::without(&dir, &first, &[GROUP]);
    let part = app.shipped.join("vo_ja.1.spack");
    for bytes in [0, 17] {
        fs::write(&part, vec![0; bytes]).unwrap();
        let mut installation = app.open();
        assert!(!installation.holds(GROUP));
        installation.installed().expect("required packs still plan");
        stage_group(&app.staging, &first, 1, GROUP);
        installation.install_group(&app.staging, GROUP).unwrap();
        let mut reopened = app.open();
        assert!(reopened.holds(GROUP));
        assert!(matches!(reopened.pack("vo_ja.1"), Some(Location::Patched(_))));
        reopened.confirm_launch().unwrap();
        assert!(app.open().installed().unwrap().holds(GROUP));
        reopened.delete_group(GROUP).unwrap();
    }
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

/// A held group whose pack's tables rotted is only not held: the release starts and plans without it, a patch installs
/// past it, and the group installs again.
#[test]
fn a_group_whose_tables_rotted_is_not_held_and_installs_again() {
    let dir = TestDir::new("group_rot");
    let (first, second) = (voiced(0), voiced(1));
    let app = App::without(&dir, &first, &[GROUP]);
    let fetch = |release: &Content, version| {
        stage_group(&app.staging, release, version, GROUP);
        app.open().install_group(&app.staging, GROUP).expect("installs the group");
        assert!(app.open().holds(GROUP));
    };
    let rot_part = |name| {
        let Some(Location::Patched(part)) = app.open().pack(name) else { panic!("a patched part") };
        rot(&part, HEADER_LEN);
        assert!(!app.open().holds(GROUP));
        app.open().installed().expect("an update can still be planned");
    };
    fetch(&first, 1);
    rot_part("vo_ja.1");
    fetch(&first, 1);
    // The part release 2 leaves as it was: its install can't carry it over.
    rot_part("vo_ja");
    stage(&app.staging, &first, &second, 2);
    assert_eq!(app.install().expect("installs"), InstallOutcome::Installed { from: 1, to: 2 });
    let installed = app.open();
    assert!(!installed.holds(GROUP));
    assert_starts_on(&installed, &app.shipped, &second, 2);
    fetch(&second, 2);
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
    let Some(Location::Patched(part)) = app.open().pack("vo_ja.1") else { panic!("a patched part") };
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    fs::write(&part, [0]).unwrap();
    assert_eq!(app.open().group_bytes_to_install(GROUP), Some(size));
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
    // A missing second part doesn't flush the first removal again.
    let Some(Location::Patched(part)) = template.open().pack("vo_ja.1") else { panic!("a patched part") };
    fs::remove_file(part).unwrap();
    let (_, result, steps) = run(0, Fault::Fail);
    assert!(matches!(result, Ok(Ok(GroupOutcome::Deleted { removed: 1, .. }))));
    assert_eq!(steps.count, total, "two removal attempts and two flushes");
    println!("deleting a group of two parts: {total} steps, each failed and died at");
}

/// Two packs of one header hash are one file (M6 U13b): a delete of one group leaves the file another held
/// group's pack is, so that group stays whole. With every file shared the group would stay held too, so its delete is
/// refused rather than said to be done.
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
    let refused =
        app.open().delete_group(GROUP).expect_err("every file of the group is one a kept pack is too");
    assert!(matches!(&refused, InstallError::GroupShared { group } if group == GROUP), "{refused}");
    assert_eq!(listing(&app.root), before);
    assert!(app.open().holds(GROUP), "as the refusal says");
    assert!(app.open().holds("vo_ko"), "the kept group is whole");
}
