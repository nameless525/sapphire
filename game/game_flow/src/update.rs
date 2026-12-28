//! Patches in the game (M4 P4): which release the game starts on, and the boot's check for a newer one.
//!
//! [`Patches::open`] runs first, before anything reads the content. It opens what the app shipped and what's
//! installed over it ([`sapphire_patch::Installation`]), first installing a release a download staged whole
//! (one an earlier launch fetched and was killed before installing, or a killed install's: `patch/staged`
//! says so), and gives the content with the current release's
//! packs and files placed over the shipped ones ([`Patches::host`], `ContentFs::with_files_over`): what every
//! reader mounts and reads from then on, the release manifest a shipping mount holds packs to included.
//!
//! [`Patches::check`] starts a download from the build's host, if it has one, as an [`Update`], which the boot
//! watches a frame at a time (`crate::boot`'s [`Step::Update`](crate::boot::Step::Update)): checking, fetching
//! into the staging, and installing once it's staged whole. The install runs on the updater's thread the moment
//! the download stops, not when a frame next looks (M6 K2b: the boot's poll was a frame's wait, about 18 ms of
//! exit test 8's hold). An install that switches releases gives the boot the new content to stand on, in the same
//! boot.
//!
//! **Nothing here stops the game.** The check waits at most `CHECK_DEADLINE` (3 s) for the host's release:
//! one try of its manifest, then the game goes on with what it has for this launch, whatever the network is
//! doing. Once a release is accepted, its download and install hold the boot until they end. No host, no
//! network, a release the build refuses (older, expired, signed by a key it doesn't trust, for a later app
//! build), a download that fails or a disk without room: each is logged, and the game starts on what it has. Only
//! the last is said to the player, on the title, with how much to free ([`Update::room_short`]). A kill mid-download
//! leaves what was staged whole, and the next launch's check fetches only the rest (`sapphire_patch`'s "Staging, and
//! resuming"). Before it fetches a block the download asks the disk for room to stage what's left and then to
//! install the release ([`Installation::room`]), so a release the disk can't hold installed is never fetched; an
//! install that finds the room gone since keeps what's staged, and the next launch's check stops at the same question.
//!
//! **A release the game never stands on** is given up: a launch says it's starting before anything reads the content
//! (`Installation::begin_launch`), and the first frame of a stood game that it stood ([`Patches::confirm_launch`]).
//! After three starts of an update with no such frame, the boot that installed it among them, the game is back on the
//! release before and waits for a later one. A start the player ends in order doesn't count
//! ([`Patches::take_back_start`]).
//!
//! # Optional groups
//!
//! A release's optional groups (M6 U13b), each voice language's pack but the base's, are the player's to fetch and
//! delete: [`Patches::groups`] says each one's size and whether the install holds it, [`Patches::fetch_group`] fetches
//! one as a [`GroupFetch`] a frame moves on (the room asked for first; a host with a newer release refused,
//! [`GroupState::NewerFirst`], until the next launch installs it), and [`Patches::start_delete`] removes one's files
//! once the stage has unmounted its packs. A fetch ends with the content the group's packs are placed over, which the
//! stage follows ([`Patches::adopt`] takes the install it ended on). The fetch's start, its install and a delete run on
//! threads of their own ([`Patches::start_delete`]), so a frame only polls. Either is durable: a kill leaves the group
//! held or not. A fetch stages apart from the boot's (`patch/group-staging/`), cleared when the patches open and before
//! each fetch, so a fetch killed, refused or left behind leaves nothing past its process, and the next starts over.
//!
//! # Where patches live
//!
//! Under the player's directory (`sapphire_platform::user_dir`), in `patch/`: `patch/installed/` is the
//! installation's root and `patch/staging/` the download's. On iOS that's Application Support, kept out of
//! iCloud and the computer's backups (`sapphire_platform::exclude_from_backup`), as Apple asks of data an app
//! can fetch again; on Android it's internal storage (`files/patch/`), which the manifest's backup rules leave
//! out, and never `files/content/`, which SDL reads before the APK's assets. Nothing is made there until a
//! check or an install needs it, so a build with no host leaves no directory.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use sapphire_assets::manifest::PublicKey;
pub use sapphire_patch::Group;
use sapphire_patch::{
    DISK_RESERVE, Download, DownloadError, GroupOutcome, HttpTransport, InUse, InstallError, InstallOutcome,
    Installation, Outcome, Phase, Progress, Request, Retries, Roots, Staging, Timeouts, Watch,
};
use sapphire_platform::{ContentFs, Host, Os, OsSteps};
use sapphire_time::Stopwatch;

use crate::LOG_TARGET;

/// Where patches live under the directory a [`PatchSetup`] names.
const INSTALLED: &str = "installed";
const STAGING: &str = "staging";
/// An optional group's download's (M6 U13b), apart from the boot's, so neither clears the other's.
const GROUP_STAGING: &str = "group-staging";
/// An empty file that says the staging holds a release whole, made once a download ends staged and removed once
/// its install ends: a launch finding it installs before anything mounts. A staging without it is a download
/// still under way, which the boot's check resumes, so a launch never assembles from half of one.
const STAGED: &str = "staged";

/// The longest the boot's check waits for the host's release before the game goes on with what it has, for this
/// launch (M5 Z3), whatever the transport is still waiting for: its manifest request is tried once
/// ([`Retries::ONCE`]), with no waits between tries. Once a release is accepted, its download keeps
/// [`Retries::default`].
const CHECK_DEADLINE: Duration = Duration::from_secs(3);

/// How a build patches: what it trusts, what it is and where it looks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchSetup {
    /// Where patches install and stage: `<dir>/installed/` and `<dir>/staging/`.
    pub dir: PathBuf,
    /// The host's URL, `https://` (or `http://` to this machine) and ending in `/`: a release laid out as
    /// `xtask release` lays it.
    /// None, and nothing is checked.
    pub host: Option<String>,
    /// The keys the build trusts (`Installation::open`'s).
    pub root_keys: Vec<PublicKey>,
    /// The app's build number: a release that needs a later one is refused.
    pub app_build: u32,
}

/// Which release the game starts on, and the means to look for the next (see the [module docs](self)).
pub struct Patches {
    setup: PatchSetup,
    shipped: ContentFs,
    /// None if the shipped content can't be read as a release: then nothing's patched or checked.
    installation: Option<Installation<ContentFs>>,
    /// Whether this launch is counted against the release of [`Self::installation`], should it never have stood.
    counted: bool,
    /// Keeps a second game from removing the files this one reads. `None` until something is installed.
    in_use: Option<InUse>,
    host: Host,
}

impl fmt::Debug for Patches {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let version = self.installation.as_ref().map(Installation::version);
        f.debug_struct("Patches")
            .field("setup", &self.setup)
            .field("version", &version)
            .finish_non_exhaustive()
    }
}

impl Patches {
    /// The content `host` shipped with and what's installed over it, as `setup` says: a release staged whole
    /// installed first. Never fails: what goes wrong is logged, and the content's what the app shipped.
    #[must_use]
    pub fn open(host: &Host, setup: PatchSetup) -> Self {
        let shipped = host.content().clone();
        let mut patches =
            Self { installation: None, counted: false, in_use: None, shipped, setup, host: host.clone() };
        patches.use_installed();
        let root = patches.setup.dir.join(INSTALLED);
        let mut installation = match Installation::open_for_build(
            patches.shipped.clone(),
            &root,
            &patches.setup.root_keys,
            patches.setup.app_build,
        ) {
            Ok(installation) => installation,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "the content isn't a release, so it's never patched");
                return patches;
            }
        };
        let staging = patches.staging();
        let staged = patches.setup.dir.join(STAGED);
        let mut installed = false;
        if staged.exists() {
            let outcome = install(&mut installation, &staging, patches.setup.app_build);
            unmark(&staged);
            match outcome {
                Ok(InstallOutcome::Installed { from, to }) => {
                    installed = true;
                    tracing::info!(target: LOG_TARGET, from, to, "installed the release an earlier launch fetched");
                }
                Ok(InstallOutcome::UpToDate { .. }) => {}
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "the staged release isn't installed; the game starts on what it has");
                }
            }
        }
        // The install counted this start.
        patches.counted = installed;
        if !installed {
            match installation.begin_launch() {
                Ok(()) => patches.counted = true,
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "this launch isn't counted against the installed release");
                }
            }
        }
        clear_group_staging(&patches.setup.dir);
        // The install may have made the root.
        patches.use_installed();
        patches.installation = Some(installation);
        patches.follow_current();
        patches
    }

    /// The device, with the current release's content: what the game reads and mounts.
    #[must_use]
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The current release's version, if the content is a release.
    #[must_use]
    pub fn version(&self) -> Option<u64> {
        self.installation.as_ref().map(Installation::version)
    }

    /// Starts looking for the next release on the build's host, if it has one: `None` if it has none, or the
    /// download couldn't start (logged).
    #[must_use]
    pub fn check(&self) -> Option<Update> {
        let url = self.setup.host.as_deref()?;
        let installation = self.installation.as_ref()?;
        let started = || -> Result<Update, String> {
            let transport = HttpTransport::new(url, Roots::Platform, Timeouts::default())
                .map_err(|error| error.to_string())?;
            let staging = self.staging();
            make_patch_dir(&self.setup.dir)?;
            let installed = installation.installed().map_err(|error| error.to_string())?;
            let request = Request {
                installed,
                staging: staging.clone(),
                now: sapphire_time::calendar_seconds(),
                app_build: self.setup.app_build,
                checking: Retries::ONCE,
                retries: Retries::default(),
                room: Some(installation.room()),
                group: None,
            };
            let root = self.setup.dir.join(INSTALLED);
            // The boot's own, to install with on the updater's thread: opening again is a read and a stat a file.
            let installation = Installation::open_for_build(
                self.shipped.clone(),
                &root,
                &self.setup.root_keys,
                self.setup.app_build,
            )
            .map_err(|error| error.to_string())?;
            let download = Download::start(request, transport).map_err(|error| error.to_string())?;
            let watch = download.watch();
            let (sender, messages) = mpsc::channel();
            let claim = Claim::default();
            let updater = Updater {
                download,
                claim: claim.clone(),
                installer: Installer {
                    installation,
                    staging,
                    staged: self.setup.dir.join(STAGED),
                    app_build: self.setup.app_build,
                    sender,
                },
            };
            // A thread that can't start drops the download, which cancels it.
            std::thread::Builder::new()
                .name("updater".to_owned())
                .spawn(move || updater.run())
                .map_err(|error| error.to_string())?;
            Ok(Update {
                state: State::Running { watch, messages },
                shown: UpdateState::Checking,
                shipped: self.shipped.clone(),
                received: 0,
                room_short: None,
                checking: Stopwatch::start(),
                deadline: CHECK_DEADLINE,
                claim,
            })
        };
        match started() {
            Ok(update) => {
                tracing::info!(target: LOG_TARGET, host = url, version = installation.version(), "checking for an update");
                Some(update)
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "no update check; the game starts on what it has");
                None
            }
        }
    }

    /// Follow the boot's content even if the disk becomes inaccessible or another process moves on.
    /// Only a matching installation can confirm this launch or change its optional groups.
    pub fn reopen(&mut self, running: &Updated) -> Result<(), String> {
        self.host = self.host.with_content(running.content.clone());
        self.installation = None;
        // The boot's install counted this launch against the release it brought.
        self.counted = true;
        self.use_installed();
        let root = self.setup.dir.join(INSTALLED);
        let installation = Installation::open_for_build(
            self.shipped.clone(),
            &root,
            &self.setup.root_keys,
            self.setup.app_build,
        )
        .map_err(|error| format!("reopening release {}: {error}", running.version))?;
        if installation.version() != running.version {
            return Err(format!(
                "running release {}, found {} installed",
                running.version,
                installation.version()
            ));
        }
        self.installation = Some(installation);
        Ok(())
    }

    /// Says a start on the release failed, or a load from it did: its packs may be damaged, so the next launch reads
    /// them through, and one that is damaged is fetched again (`Installation::suspect`).
    pub fn suspect(&self) {
        if let Some(installation) = &self.installation {
            tracing::warn!(target: LOG_TARGET, version = installation.version(), "the next launch checks the installed packs");
            installation.suspect();
        }
    }

    /// Says the launch ended in order, by the player or the OS, before its release could stand: its start isn't held
    /// against the release (`Installation::take_back_start`). Said again, or of a release that stood, it does nothing.
    pub fn take_back_start(&mut self) {
        if std::mem::take(&mut self.counted)
            && let Some(installation) = &self.installation
            && let Err(error) = installation.take_back_start()
        {
            tracing::warn!(target: LOG_TARGET, %error, "this launch stays counted against the installed release");
        }
    }

    /// Says the game launched well on its release: what earlier releases and killed installs left goes
    /// (`Installation::confirm_launch`). Call it once a stood game has shown a frame.
    pub fn confirm_launch(&mut self) {
        let Some(installation) = &mut self.installation else { return };
        match installation.confirm_launch_beside(self.in_use.as_ref()) {
            Ok(cleaned) if cleaned.removed + cleaned.left > 0 => {
                tracing::info!(target: LOG_TARGET, removed = cleaned.removed, left = cleaned.left, "earlier releases' files cleared");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "earlier releases' files stay until the next launch")
            }
        }
    }

    /// The release's optional groups (M6 U13b), a voice language's pack each, with their sizes and whether the
    /// install holds them: none if the content isn't a release.
    #[must_use]
    pub fn groups(&self) -> Vec<Group> {
        self.installation.as_ref().map(Installation::groups).unwrap_or_default()
    }

    /// Starts fetching the optional group `name` from the build's host (M6 U13b), as a [`GroupFetch`] a frame
    /// moves on: `None` if there's no host or the content isn't a release. Nothing is read here: the clear of a
    /// group's staging, the install's open and its tables, and the download's start run on the fetch's thread
    /// ([`GroupState::Checking`] meanwhile). The download asks the disk for room first, as the boot's does. A
    /// host with a newer release is refused ([`GroupState::NewerFirst`]), and so is an install another process
    /// moved to another release: the boot's check installs it, and a process keeps the release it opened.
    #[must_use]
    pub fn fetch_group(&self, name: &str) -> Option<GroupFetch> {
        let url = self.setup.host.as_deref()?;
        let version = self.installation.as_ref()?.version();
        let start = GroupStart {
            group: name.to_owned(),
            shipped: self.shipped.clone(),
            dir: self.setup.dir.clone(),
            root_keys: self.setup.root_keys.clone(),
            url: url.to_owned(),
            app_build: self.setup.app_build,
            version,
        };
        let (sender, started) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("group-fetch".to_owned()).spawn(move || {
            // Nobody's waiting if the game ended first.
            let _ = sender.send(start.run());
        });
        match spawned {
            Ok(_) => {
                tracing::info!(target: LOG_TARGET, host = url, group = name, version, "fetching an optional group");
                Some(GroupFetch {
                    group: name.to_owned(),
                    state: Fetching::Starting(started),
                    shipped: self.shipped.clone(),
                    installation: None,
                    received: 0,
                })
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, group = name, "the optional group isn't fetched");
                None
            }
        }
    }

    /// Takes the install a finished [`GroupFetch`] ended on (M6 U13b), read on its threads, so little of the
    /// disk is read here, the tables of the groups it holds: the content follows. One on another release than
    /// this process runs on is left for the next launch's. Whether it took it: only then is the fetch's content the
    /// one to follow.
    #[must_use]
    pub fn adopt(&mut self, fetch: GroupFetch) -> bool {
        let Some(installation) = fetch.installation else { return false };
        if self.version() != Some(installation.version()) {
            tracing::warn!(target: LOG_TARGET, fetched = installation.version(), running = ?self.version(), "the fetch ended on another release: it's the next launch's");
            return false;
        }
        self.use_installed();
        self.installation = Some(installation);
        self.follow_current();
        true
    }

    /// Starts deleting the optional group `name`'s files (M6 U13b), on a thread of its own, once nothing reads
    /// them: the stage unmounts its packs first, as an open file is one Windows won't delete. A frame moves it on
    /// ([`Self::finish_delete`]). `None` if the content isn't a release.
    #[must_use]
    pub fn start_delete(&self, name: &str) -> Option<GroupDelete> {
        let version = self.installation.as_ref()?.version();
        let (shipped, root, keys) =
            (self.shipped.clone(), self.setup.dir.join(INSTALLED), self.setup.root_keys.clone());
        let app_build = self.setup.app_build;
        let group = name.to_owned();
        let (sender, deleting) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("group-delete".to_owned()).spawn(move || {
            let _ = sender.send(delete_on_thread(shipped, &root, &keys, &group, version, app_build));
        });
        match spawned {
            Ok(_) => Some(GroupDelete { group: name.to_owned(), deleting }),
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, group = name, "the optional group stays");
                None
            }
        }
    }

    /// Moves `delete` on without waiting: `None` while it runs, then once how many files went, the install it
    /// ended on taken and the content following, or why the group stays.
    pub fn finish_delete(&mut self, delete: &mut GroupDelete) -> Option<Result<usize, String>> {
        let deleted = match delete.deleting.try_recv() {
            Ok(deleted) => deleted,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("the delete's thread panicked".to_owned()),
        };
        Some(deleted.and_then(|(installation, removed)| {
            if self.version() != Some(installation.version()) {
                return Err("the release changed during deletion: relaunch to refresh the group".to_owned());
            }
            tracing::info!(target: LOG_TARGET, group = %delete.group, removed, "an optional group deleted");
            self.installation = Some(installation);
            self.follow_current();
            Ok(removed)
        }))
    }

    fn staging(&self) -> PathBuf {
        self.setup.dir.join(STAGING)
    }

    /// Tells other games that this one reads what's installed, once anything is.
    fn use_installed(&mut self) {
        if self.in_use.is_some() || !runs_beside_another(Os::CURRENT) {
            return;
        }
        match InUse::take(&self.setup.dir.join(INSTALLED)) {
            Ok(in_use) => self.in_use = in_use,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "a second game could remove the release this one reads");
            }
        }
    }

    /// The content with the current release placed over what the app shipped.
    fn follow_current(&mut self) {
        let Some(installation) = &self.installation else { return };
        match content_of(&self.shipped, installation) {
            Ok(content) => {
                self.host = self.host.with_content(content);
                tracing::info!(
                    target: LOG_TARGET,
                    version = installation.version(),
                    patched = installation.is_patched(),
                    "the game's content"
                );
            }
            Err(error) => {
                self.host = self.host.with_content(self.shipped.clone());
                tracing::warn!(target: LOG_TARGET, %error, "the installed release can't be read; the game starts on what it shipped");
            }
        }
    }
}

/// The boot's update: a download, then its install, on the updater's thread, which a frame watches (see the
/// [module docs](self)).
pub struct Update {
    state: State,
    /// What a frame was last told, which holds from the download's end to the updater's next word.
    shown: UpdateState,
    shipped: ContentFs,
    /// Bytes the download received from the host.
    received: u64,
    /// [`Self::room_short`].
    room_short: Option<u64>,
    /// Started with the download: the check gives up once it reads past [`Self::deadline`].
    checking: Stopwatch,
    /// [`CHECK_DEADLINE`], or a test's.
    deadline: Duration,
    /// Who has the boot's update: the updater's install, or the boot giving up on it. Never both.
    claim: Claim,
}

impl fmt::Debug for Update {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Update")
            .field("shown", &self.shown)
            .field("received", &self.received)
            .finish_non_exhaustive()
    }
}

impl Drop for Update {
    /// A boot that ends first gives up on the update and cancels the download, as dropping it did; an install that
    /// has begun (`Claim::install` won) runs to its end, with nobody waiting, as a kill would leave it.
    fn drop(&mut self) {
        if let State::Running { watch, .. } = &self.state {
            self.claim.give_up();
            watch.cancel();
        }
    }
}

/// Who has a boot's update once its download may have staged a release (M6 K2c): the updater, to install it, or the
/// boot, giving up on it at the check's deadline or when it ends. One compare-and-swap decides, so the boot never goes
/// on with what it has while an install moves the release under it, and `Patches::confirm_launch` never clears files
/// of the release the game stands on.
#[derive(Clone, Debug, Default)]
struct Claim(Arc<AtomicU8>);

impl Claim {
    const OPEN: u8 = 0;
    const INSTALLING: u8 = 1;
    const GAVE_UP: u8 = 2;

    /// The updater's claim, before it touches the install: false if the boot gave up first.
    fn install(&self) -> bool {
        self.take(Self::INSTALLING)
    }

    /// The boot's: false if the install was claimed first, and then the boot waits on it.
    fn give_up(&self) -> bool {
        self.take(Self::GAVE_UP)
    }

    fn take(&self, to: u8) -> bool {
        self.0.compare_exchange(Self::OPEN, to, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

enum State {
    /// The updater's thread at work: the download's progress, and the updater's words.
    Running {
        watch: Watch,
        messages: mpsc::Receiver<Said>,
    },
    Done,
}

/// What the updater's thread says, in order.
enum Said {
    /// A release is staged whole, `received` bytes of it from the host this time, and its install has begun.
    Installing { received: u64 },
    /// The download ended with nothing to install: the host's release is the installed one, or it stopped short.
    NotStaged(Result<Outcome, DownloadError>),
    /// The install ended, with the installation it read and wrote.
    Installed(Box<Installation<ContentFs>>, Result<InstallOutcome, InstallError>),
}

/// The updater's thread: waits on the download, then installs what it staged at once, if it claims the install
/// before the boot gives up ([`Claim`]).
struct Updater {
    download: Download,
    claim: Claim,
    installer: Installer,
}

impl Updater {
    fn run(self) {
        let Self { download, claim, installer } = self;
        let outcome = download.join();
        installer.finish(outcome, &claim);
    }
}

/// What installs a download's release on the updater's thread.
struct Installer {
    installation: Installation<ContentFs>,
    staging: PathBuf,
    /// The [`STAGED`] marker's path.
    staged: PathBuf,
    app_build: u32,
    sender: mpsc::Sender<Said>,
}

impl Installer {
    /// Installs what the download staged once it claims the install (`claim`), unless the boot gave up on it first
    /// (past the check's deadline, or the [`Update`] dropped), even if it staged everything: then the game has gone on
    /// with what it has for this launch, nobody's listening, and the [`STAGED`] marker leaves the install to the
    /// next. Its sends go nowhere once the boot has ended: nobody's waiting.
    fn finish(self, outcome: Result<Outcome, DownloadError>, claim: &Claim) {
        let Self { mut installation, staging, staged, app_build, sender } = self;
        let staged_release = match outcome {
            Ok(Outcome::Staged(staged_release)) => staged_release,
            outcome => {
                let _ = sender.send(Said::NotStaged(outcome));
                return;
            }
        };
        tracing::info!(
            target: LOG_TARGET,
            version = staged_release.manifest.version,
            total = staged_release.total,
            received = staged_release.received,
            "an update is downloaded"
        );
        // A kill from here on leaves the next launch to install it.
        if let Err(error) = std::fs::write(&staged, []) {
            tracing::warn!(target: LOG_TARGET, %error, "a kill before the install would download the update's last check again");
        }
        if !claim.install() {
            tracing::info!(target: LOG_TARGET, "the boot went on without the update; the next launch installs it");
            return;
        }
        let _ = sender.send(Said::Installing { received: staged_release.received });
        let outcome = install(&mut installation, &staging, app_build);
        unmark(&staged);
        let _ = sender.send(Said::Installed(Box::new(installation), outcome));
    }
}

/// An update's content and the version it was mounted from.
#[derive(Clone, Debug, PartialEq)]
pub struct Updated {
    pub version: u64,
    pub(crate) content: ContentFs,
}

/// Where an [`Update`] is, as a frame asks.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    /// Asking the host for its release.
    Checking,
    /// Fetching what the release adds: how much of it is staged, 0 to 1.
    Downloading(f32),
    /// Assembling the release beside the current one.
    Installing,
    /// Over: with the content on the release it installed, or `None` if the game goes on with what it has
    /// (nothing newer, or what went wrong logged).
    Done(Option<Updated>),
}

/// The bytes a player has to free for a write of `needed` bytes on a disk with `free` of them, [`DISK_RESERVE`] left
/// over, as a download and an install ask.
const fn lacking(needed: u64, free: u64) -> u64 {
    needed.saturating_add(DISK_RESERVE).saturating_sub(free)
}

/// Only shown during fetching, once discovery has fixed the denominator.
fn fraction(progress: Progress) -> f32 {
    progress.done as f32 / progress.total.max(1) as f32
}

impl Update {
    /// Moves it on as far as it goes without waiting, and says where it is. `Done` once.
    pub fn poll(&mut self) -> UpdateState {
        let State::Running { watch, messages } = &self.state else { return UpdateState::Done(None) };
        loop {
            match messages.try_recv() {
                Ok(Said::Installing { received }) => {
                    self.received = received;
                    self.shown = UpdateState::Installing;
                }
                Ok(Said::NotStaged(outcome)) => {
                    self.received = watch.progress().received;
                    self.state = State::Done;
                    if let Err(DownloadError::NoRoom { needed, free, .. }) = outcome {
                        self.room_short = Some(lacking(needed, free));
                    }
                    return not_staged(outcome);
                }
                Ok(Said::Installed(installation, outcome)) => {
                    self.state = State::Done;
                    return self.installed(&installation, outcome);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                // Only a panic: the updater says how it ended whenever the boot still listens.
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.state = State::Done;
                    tracing::warn!(target: LOG_TARGET, "the updater's thread panicked; the game starts on what it has");
                    return UpdateState::Done(None);
                }
            }
        }
        if self.shown == UpdateState::Installing {
            return UpdateState::Installing;
        }
        let progress = watch.progress();
        self.received = progress.received;
        match progress.phase {
            Phase::Checking if self.checking.elapsed() < self.deadline => self.shown = UpdateState::Checking,
            Phase::Checking => {
                // The phase read may be stale: the release may have come and been staged since, and the updater
                // claimed its install. Then the install holds the boot until it ends, as an accepted release does.
                if !self.claim.give_up() {
                    self.shown = UpdateState::Installing;
                    return UpdateState::Installing;
                }
                let deadline = self.deadline.as_secs_f32();
                tracing::warn!(target: LOG_TARGET, deadline, "the host didn't answer the update's check in time; the game starts on what it has");
                // Cancelled, the download ends at its next read, or its timeout, and the updater with it.
                watch.cancel();
                self.state = State::Done;
                return UpdateState::Done(None);
            }
            Phase::Reading => self.shown = UpdateState::Checking,
            Phase::Fetching => self.shown = UpdateState::Downloading(fraction(progress)),
            // Stopped: the updater's next word says how, a moment from now.
            Phase::Stopped => {}
        }
        self.shown.clone()
    }

    /// Bytes observed from the host through the most recent poll, before any cancellation.
    #[must_use]
    pub const fn received(&self) -> u64 {
        self.received
    }

    /// The bytes the player has to free for the update, once it's done, if the disk had no room to download it or to
    /// install it.
    #[must_use]
    pub const fn room_short(&self) -> Option<u64> {
        self.room_short
    }

    /// An install's end: the content on the release it switched to, if it did.
    fn installed(
        &mut self,
        installation: &Installation<ContentFs>,
        outcome: Result<InstallOutcome, InstallError>,
    ) -> UpdateState {
        match outcome {
            Ok(InstallOutcome::Installed { from, to }) => match content_of(&self.shipped, installation) {
                Ok(content) => {
                    tracing::info!(target: LOG_TARGET, from, to, "the update is installed; the game stands on it");
                    UpdateState::Done(Some(Updated { version: to, content }))
                }
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "the update is installed, and starts at the next launch");
                    UpdateState::Done(None)
                }
            },
            Ok(InstallOutcome::UpToDate { .. }) => UpdateState::Done(None),
            Err(error) => {
                if let InstallError::NoRoom { needed, free, .. } = error {
                    self.room_short = Some(lacking(needed, free));
                }
                tracing::warn!(target: LOG_TARGET, %error, "the update isn't installed; the game starts on what it has");
                UpdateState::Done(None)
            }
        }
    }
}

/// A download's end with nothing to install.
fn not_staged(outcome: Result<Outcome, DownloadError>) -> UpdateState {
    match outcome {
        Ok(Outcome::UpToDate { version }) => {
            tracing::info!(target: LOG_TARGET, version, "the game is up to date");
        }
        Ok(Outcome::Staged(_)) => unreachable!("a staged release goes to its install"),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "no update; the game starts on what it has");
        }
    }
    UpdateState::Done(None)
}

/// An optional group's fetch (M6 U13b, [`Patches::fetch_group`]): its start, a download, then its install,
/// beside the current release, each on a thread, so a frame only polls. A host with a newer release is refused,
/// with nothing but its manifest fetched. Nothing here stops the game: what goes wrong is logged and said. Once
/// done, [`Patches::adopt`] takes the install it ended on.
pub struct GroupFetch {
    group: String,
    state: Fetching,
    shipped: ContentFs,
    /// The install it reads and writes: the start's thread's, taken by the installer's while it runs.
    installation: Option<Installation<ContentFs>>,
    /// Bytes received from the host.
    received: u64,
}

impl fmt::Debug for GroupFetch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupFetch")
            .field("group", &self.group)
            .field("received", &self.received)
            .finish_non_exhaustive()
    }
}

/// An optional group's delete on a thread of its own ([`Patches::start_delete`]).
pub struct GroupDelete {
    group: String,
    deleting: mpsc::Receiver<Result<(Installation<ContentFs>, usize), String>>,
}

impl fmt::Debug for GroupDelete {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupDelete").field("group", &self.group).finish_non_exhaustive()
    }
}

/// A delete's work on its thread ([`Patches::start_delete`]): the install opened afresh from `root`, refused if it
/// isn't on release `version`, the process's, and the group `group`'s files removed.
fn delete_on_thread(
    shipped: ContentFs,
    root: &Path,
    keys: &[PublicKey],
    group: &str,
    version: u64,
    app_build: u32,
) -> Result<(Installation<ContentFs>, usize), String> {
    let mut installation =
        Installation::open_for_build(shipped, root, keys, app_build).map_err(|error| error.to_string())?;
    if installation.version() != version {
        return Err(format!(
            "release {} is current, not {version}: the delete waits on the next launch",
            installation.version()
        ));
    }
    let removed = match installation.delete_group(group).map_err(|error| error.to_string())? {
        GroupOutcome::Deleted { removed, .. } => removed,
        GroupOutcome::Installed { .. } => 0,
    };
    Ok((installation, removed))
}

/// What a fetch's start needs, sent to its thread.
struct GroupStart {
    group: String,
    shipped: ContentFs,
    dir: PathBuf,
    root_keys: Vec<PublicKey>,
    url: String,
    app_build: u32,
    /// The release the process runs on.
    version: u64,
}

/// What a fetch's start gives back.
enum Started {
    /// Boxed: an install and a download are far larger than the other answers.
    Ready(Box<(Installation<ContentFs>, Download)>),
    /// The install is on release `installed`, not the one the process runs on.
    Moved {
        installed: u64,
    },
    Failed(String),
}

impl GroupStart {
    /// The staging cleared, the install opened and its tables read, and the download started: on the fetch's
    /// thread.
    fn run(self) -> Started {
        let started = || -> Result<Started, String> {
            make_patch_dir(&self.dir)?;
            clear_group_staging(&self.dir);
            let root = self.dir.join(INSTALLED);
            let installation =
                Installation::open_for_build(self.shipped, &root, &self.root_keys, self.app_build)
                    .map_err(|error| error.to_string())?;
            if installation.version() != self.version {
                return Ok(Started::Moved { installed: installation.version() });
            }
            let transport = HttpTransport::new(&self.url, Roots::Platform, Timeouts::default())
                .map_err(|error| error.to_string())?;
            let request = Request {
                installed: installation.installed().map_err(|error| error.to_string())?,
                staging: self.dir.join(GROUP_STAGING),
                now: sapphire_time::calendar_seconds(),
                app_build: self.app_build,
                checking: Retries::default(),
                retries: Retries::default(),
                room: Some(installation.room()),
                group: Some(self.group),
            };
            let download = Download::start(request, transport).map_err(|error| error.to_string())?;
            Ok(Started::Ready(Box::new((installation, download))))
        };
        started().unwrap_or_else(Started::Failed)
    }
}

/// What an installer's thread gives back: the install, and the content with the group's packs placed over it.
type Installed = (Installation<ContentFs>, Result<ContentFs, String>);

enum Fetching {
    Starting(mpsc::Receiver<Started>),
    Downloading(Download, u64),
    Installing(mpsc::Receiver<Installed>),
    Done,
}

/// Where a [`GroupFetch`] is, as a frame asks.
#[derive(Clone, Debug, PartialEq)]
pub enum GroupState {
    /// Starting, or asking the host for its release.
    Checking,
    /// Fetching the group's packs: how much is staged, 0 to 1.
    Downloading(f32),
    /// Assembling them beside the release.
    Installing,
    /// Over, once: the content with the group's packs placed over it, or why it isn't held.
    Done(Result<ContentFs, String>),
    /// Over, once: the host has a newer release, or the install is on another, which the next launch starts on,
    /// and the group of it after.
    NewerFirst,
}

impl GroupFetch {
    /// The group it fetches.
    #[must_use]
    pub fn group(&self) -> &str {
        &self.group
    }

    /// Bytes observed from the host through the most recent poll, before any cancellation.
    #[must_use]
    pub const fn received(&self) -> u64 {
        self.received
    }

    /// Moves it on as far as it goes without waiting, and says where it is. `Done` once.
    pub fn poll(&mut self) -> GroupState {
        match &self.state {
            Fetching::Starting(started) => match started.try_recv() {
                Ok(Started::Ready(ready)) => {
                    let (installation, download) = *ready;
                    self.installation = Some(installation);
                    self.state = Fetching::Downloading(download, 0);
                    GroupState::Checking
                }
                Ok(Started::Moved { installed }) => {
                    tracing::info!(target: LOG_TARGET, installed, group = %self.group, "the install is on another release: the optional group waits on the next launch");
                    self.state = Fetching::Done;
                    GroupState::NewerFirst
                }
                Ok(Started::Failed(error)) => self.failed(error),
                Err(mpsc::TryRecvError::Empty) => GroupState::Checking,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.failed("the fetch's thread panicked".to_owned())
                }
            },
            Fetching::Downloading(download, before) => {
                let progress = download.progress();
                self.received = before + progress.received;
                match progress.phase {
                    Phase::Checking | Phase::Reading => return GroupState::Checking,
                    Phase::Fetching => return GroupState::Downloading(fraction(progress)),
                    Phase::Stopped => {}
                }
                let Fetching::Downloading(download, before) =
                    std::mem::replace(&mut self.state, Fetching::Done)
                else {
                    unreachable!("matched above");
                };
                self.downloaded(download.join_with_staging(), before)
            }
            Fetching::Installing(installed) => match installed.try_recv() {
                Ok((installation, placed)) => {
                    self.installation = Some(installation);
                    self.state = Fetching::Done;
                    match placed {
                        Ok(content) => {
                            tracing::info!(target: LOG_TARGET, group = %self.group, received = self.received, "an optional group is installed");
                            GroupState::Done(Ok(content))
                        }
                        Err(error) => self.failed(error),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => GroupState::Installing,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.state = Fetching::Done;
                    self.failed("the installer's thread panicked".to_owned())
                }
            },
            Fetching::Done => GroupState::Done(Err("over".to_owned())),
        }
    }

    /// A download's end: what it staged goes to the installer's thread, which places the content too.
    fn downloaded(&mut self, outcome: Result<(Outcome, Staging), DownloadError>, before: u64) -> GroupState {
        let (staged, staging) = match outcome {
            Ok((Outcome::Staged(staged), staging))
                if staged.group.as_deref() == Some(self.group.as_str()) =>
            {
                (staged, staging)
            }
            Ok((Outcome::Staged(_), _)) => {
                return self.failed("the host staged a release, not the group".to_owned());
            }
            Ok((Outcome::UpToDate { version }, _)) => {
                return self.failed(format!("the host's release {version} has no group to fetch"));
            }
            Err(error @ DownloadError::NewerFirst { .. }) => {
                tracing::info!(target: LOG_TARGET, %error, group = %self.group, "the optional group waits on the update");
                self.state = Fetching::Done;
                return GroupState::NewerFirst;
            }
            Err(error) => return self.failed(error.to_string()),
        };
        self.received = before + staged.received;
        let mut installation = self.installation.take().expect("started once");
        let (group, shipped) = (self.group.clone(), self.shipped.clone());
        let (sender, receiver) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("installer".to_owned()).spawn(move || {
            let placed = installation
                .install_staged_group(staging, &group, &mut OsSteps)
                .map_err(|error| error.to_string())
                .and_then(|_| content_of(&shipped, &installation));
            // Nobody's waiting if the game ended first.
            let _ = sender.send((installation, placed));
        });
        match spawned {
            Ok(_) => {
                self.state = Fetching::Installing(receiver);
                GroupState::Installing
            }
            Err(error) => self.failed(error.to_string()),
        }
    }

    fn failed(&mut self, error: String) -> GroupState {
        self.state = Fetching::Done;
        tracing::warn!(target: LOG_TARGET, %error, group = %self.group, "the optional group isn't fetched");
        GroupState::Done(Err(error))
    }
}

/// The optional group that holds `locale`'s voice lines (M6 U13b): its pack's name.
#[must_use]
pub fn voice_group(locale: &str) -> String {
    sapphire_assets::voice::pack_name(locale)
}

/// Whether two of the game can run at once on `os`. A phone runs one, and iOS kills an app it suspends with a file
/// locked, so nothing is locked there while the game runs.
const fn runs_beside_another(os: Os) -> bool {
    !matches!(os, Os::Ios | Os::Android)
}

/// `shipped` with `installation`'s current release placed over it.
fn content_of(shipped: &ContentFs, installation: &Installation<ContentFs>) -> Result<ContentFs, String> {
    shipped.with_files_over(installation.files_over()).map_err(|error| error.to_string())
}

/// Installs what `staging` holds, at the calendar's time.
fn install(
    installation: &mut Installation<ContentFs>,
    staging: &Path,
    app_build: u32,
) -> Result<InstallOutcome, InstallError> {
    installation.install(staging, sapphire_time::calendar_seconds(), app_build)
}

/// Removes the [`STAGED`] marker: an install ended, so a failed one isn't tried again at every launch. The
/// next check finds the staging whole and installs from it again.
fn unmark(staged: &Path) {
    if let Err(error) = std::fs::remove_file(staged)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(target: LOG_TARGET, %error, "the next launch tries the staged release's install again");
    }
}

/// Removes what a group's fetch left staged under the patch directory `dir` (M6 U13b): one killed, refused or
/// left when the player chose another language. A fetch starts over, so nothing of a group outlives its process.
fn clear_group_staging(dir: &Path) {
    let staging = dir.join(GROUP_STAGING);
    if !staging.exists() {
        return;
    }
    // Keep the lock file in place so another process can't open a second lock.
    match Staging::open(&staging).and_then(|held| held.clear()) {
        Ok(()) => tracing::info!(target: LOG_TARGET, "cleared a group's staging"),
        Err(error) => tracing::warn!(target: LOG_TARGET, %error, "a group's staging stays"),
    }
}

/// Makes the directory patches live in, kept out of the OS's backups.
fn make_patch_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    sapphire_platform::exclude_from_backup(dir)
        .map_err(|error| format!("{} stays in backups: {error}", dir.display()))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    use sapphire_assets::manifest::{self, Manifest, ManifestSignature};
    use sapphire_time::Stopwatch;

    use super::*;

    /// A directory of the test's own, removed afterward.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("game_flow-update-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("makes the test's directory");
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The patches of an app that shipped an empty cook (an unsigned release 0), its host `url`.
    fn patches(dir: &TestDir, url: String) -> Patches {
        shipped_patches(dir, url, Vec::new())
    }

    #[test]
    fn a_failed_refresh_cannot_confirm_or_modify_the_previous_release() {
        let dir = TestDir::new("reopen");
        let mut tracker = patches(&dir, "http://127.0.0.1:9/".to_owned());
        let running = Updated { version: 1, content: tracker.host().content().clone() };
        let path = dir.0.join("content").join(manifest::FILE_NAME);
        let original = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(tracker.reopen(&running).is_err());
        tracker.confirm_launch();
        assert_eq!(tracker.version(), None);
        assert!(tracker.fetch_group("vo_ja").is_none());
        std::fs::write(&path, original).unwrap();
        assert!(tracker.reopen(&running).is_err(), "the previous version is still installed");
        assert_eq!(tracker.version(), None);
        let updated = Manifest {
            version: 1,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            files: Vec::new(),
        };
        std::fs::write(&path, updated.encode(&[]).unwrap()).unwrap();
        tracker.reopen(&running).unwrap();
        assert_eq!(tracker.version(), Some(1));
        tracker.confirm_launch();
    }

    /// A fetch that finds the install on another release than the process's: its start says so, and the row says
    /// the update comes first (M6 U13b).
    #[test]
    fn a_fetch_of_an_install_on_another_release_says_the_update_comes_first() {
        let dir = TestDir::new("moved");
        let patches = patches(&dir, "http://127.0.0.1:9/".to_owned());
        let start = GroupStart {
            group: "vo_ja".to_owned(),
            shipped: patches.shipped.clone(),
            dir: patches.setup.dir.clone(),
            root_keys: Vec::new(),
            url: "http://127.0.0.1:9/".to_owned(),
            app_build: 1,
            version: 1,
        };
        let started = start.run();
        assert!(matches!(started, Started::Moved { installed: 0 }), "the install is on release 0");
        let (sender, starting) = mpsc::channel();
        sender.send(started).expect("sends");
        let mut fetch = GroupFetch {
            group: "vo_ja".to_owned(),
            state: Fetching::Starting(starting),
            shipped: patches.shipped.clone(),
            installation: None,
            received: 0,
        };
        assert_eq!(fetch.poll(), GroupState::NewerFirst);
    }

    /// A download that staged everything after the boot gave up on it isn't installed this launch: the game has gone
    /// on with what it has, and the marker leaves the install to the next (M6 K2b). One whose updater claimed the
    /// install first is installed at once, the marker taken away, and the boot can't give up on it after (M6 K2c):
    /// both orders of the claim.
    #[test]
    fn a_staged_download_the_boot_gave_up_on_is_left_to_the_next_launch() {
        let dir = TestDir::new("given_up");
        let patches = patches(&dir, "http://127.0.0.1:9/".to_owned());
        make_patch_dir(&patches.setup.dir).expect("makes the patch directory");
        let root = patches.setup.dir.join(INSTALLED);
        let release = Manifest {
            version: 1,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            files: Vec::new(),
        };
        let staged = sapphire_patch::Staged { manifest: release, group: None, total: 0, received: 0 };
        for gave_up in [true, false] {
            let claim = Claim::default();
            if gave_up {
                assert!(claim.give_up(), "the boot gives up first");
            }
            let (sender, messages) = mpsc::channel();
            let installer = Installer {
                installation: Installation::open(patches.shipped.clone(), &root, &[]).expect("opens"),
                staging: patches.staging(),
                staged: patches.setup.dir.join(STAGED),
                app_build: 1,
                sender,
            };
            installer.finish(Ok(Outcome::Staged(staged.clone())), &claim);
            let said: Vec<Said> = messages.try_iter().collect();
            if gave_up {
                assert!(said.is_empty(), "nothing said to a boot that stopped listening, and no install");
                assert!(patches.setup.dir.join(STAGED).exists(), "the next launch installs it");
            } else {
                assert!(
                    matches!(said[..], [Said::Installing { received: 0 }, Said::Installed(..)]),
                    "installed"
                );
                assert!(!patches.setup.dir.join(STAGED).exists(), "the install ended");
                assert!(!claim.give_up(), "the boot can't give up on a claimed install");
            }
        }
    }

    /// The booted game's update (M6 K2c): a host with release 1 over the shipped release 0, its download ended well
    /// within the check's deadline, is installed by the updater as the download ends, and the boot stands on it. K2b's
    /// updater read the download's own end as a cancel (`Download::join` dropped it, and its drop cancelled), left
    /// the release to the next launch and went without a word, which the poll read as its thread's panic.
    #[test]
    fn the_boots_update_is_installed_as_its_download_ends() {
        let dir = TestDir::new("booted");
        let release = Manifest {
            version: 1,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            files: Vec::new(),
        };
        let url = serve(signed_by_the_test_key(&release));
        let mut patches = shipped_patches(&dir, url, vec![sapphire_patch::TEST_KEY]);
        let mut update = patches.check().expect("the check starts");
        // Nothing here is timed: the deadline and the bound below only keep a broken updater from hanging the test.
        update.deadline = Duration::from_secs(60);
        let stopwatch = Stopwatch::start();
        let installed = loop {
            match update.poll() {
                UpdateState::Done(installed) => break installed,
                state => assert!(stopwatch.elapsed() < Duration::from_secs(60), "still {state:?}"),
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(installed.is_some(), "the boot stands on the update");
        assert!(!update.claim.give_up(), "the updater claimed the install");
        assert!(!patches.setup.dir.join(STAGED).exists(), "the install ended");
        patches.reopen(&installed.expect("an installed release")).expect("reopens");
        assert_eq!(patches.version(), Some(1), "release 1 is installed");
    }

    #[test]
    fn what_the_player_has_to_free_counts_the_reserve() {
        assert_eq!(lacking(10, 0), DISK_RESERVE + 10);
        assert_eq!(lacking(10, DISK_RESERVE + 9), 1);
        assert_eq!(lacking(10, DISK_RESERVE + 10), 0);
        assert_eq!(lacking(10, u64::MAX), 0, "never less than nothing");
        assert_eq!(lacking(u64::MAX, 1), u64::MAX - 1, "nor past the most there is");
    }

    /// An update the disk can't hold ends with nothing to stand on, and says what the player has to free: what's left
    /// to stage and to install with the reserve over, asked before the download fetches a block, or what's left to
    /// install, asked again before the install writes.
    #[test]
    fn an_update_with_no_room_says_how_much_to_free() {
        /// A disk with `.0` bytes free.
        struct Cramped(u64);
        impl sapphire_platform::ReplaceSteps for Cramped {}
        impl sapphire_patch::InstallSteps for Cramped {
            fn free_space(&mut self, _: &Path) -> std::io::Result<u64> {
                Ok(self.0)
            }
        }

        const SIZE: u64 = 5_000_000;
        let dir = TestDir::new("no-room");
        let release = Manifest {
            version: 1,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            // Refused before anything reads it, so no such file is made.
            files: vec![manifest::ReleasedFile {
                path: "documents/ui/menus.ron".to_owned(),
                size: SIZE,
                hash: [7; 32],
                patchable: true,
            }],
        };
        let signed = signed_by_the_test_key(&release);
        let patches = shipped_patches(&dir, serve(signed.clone()), vec![sapphire_patch::TEST_KEY]);
        let ended = |outcome: Said| {
            let (download, mut update, sender) = checking(&patches, "staging-unanswered");
            update.deadline = Duration::from_secs(60);
            assert_eq!(update.room_short(), None);
            sender.send(outcome).expect("sends");
            assert_eq!(update.poll(), UpdateState::Done(None), "the game goes on with what it has");
            download.cancel();
            assert!(download.join().is_err(), "cancelled");
            update.room_short()
        };

        let installation = patches.installation.as_ref().expect("a release");
        let request = Request {
            installed: installation.installed().expect("reads"),
            staging: patches.staging(),
            now: 0,
            app_build: 1,
            checking: Retries::ONCE,
            retries: Retries::ONCE,
            room: Some(installation.room().with_free_space(|_| Ok(DISK_RESERVE + SIZE))),
            group: None,
        };
        let url = patches.setup.host.as_deref().expect("a host");
        let transport = HttpTransport::new(url, Roots::Platform, Timeouts::default()).expect("a transport");
        let refused = Download::start(request, transport).expect("starts").join();
        assert!(matches!(refused, Err(DownloadError::NoRoom { .. })), "{refused:?}");
        assert_eq!(ended(Said::NotStaged(refused)), Some(SIZE), "room to stage it, and none to install it");

        std::fs::write(Staging::open(&patches.staging()).expect("opens").manifest_path(), signed)
            .expect("stages the manifest");
        let root = patches.setup.dir.join(INSTALLED);
        let mut installation =
            Installation::open(patches.shipped.clone(), &root, &[sapphire_patch::TEST_KEY]).expect("opens");
        let refused = installation.install_with(&patches.staging(), 0, 1, &mut Cramped(DISK_RESERVE + 1));
        assert!(matches!(refused, Err(InstallError::NoRoom { .. })), "{refused:?}");
        assert_eq!(ended(Said::Installed(Box::new(installation), refused)), Some(SIZE - 1));

        // Any other end lacks no room.
        assert_eq!(ended(Said::NotStaged(Err(DownloadError::Cancelled))), None);
        assert_eq!(ended(Said::NotStaged(Ok(Outcome::UpToDate { version: 0 }))), None);
    }

    /// A patch whose pack rotted in its header or tables, at its size still: a stage can't mount it, which ended every
    /// launch, so the launch stands on what the app shipped.
    #[test]
    fn a_launch_over_a_rotted_patch_stands_on_what_the_app_shipped() {
        use sapphire_assets::AssetKind;
        use sapphire_assets::manifest::ReleasedPack;
        use sapphire_assets::pack::{Codec, HEADER_LEN, PackAsset, PackHeader, write_pack};
        use sapphire_stage::Content;
        use sapphire_stage::content::{CHARACTER, SKY};

        // A pack a stage mounts: it holds the character it starts loading, whose bytes nothing here reads.
        let shared = |byte: u8| {
            let mesh = PackAsset::encode(CHARACTER, AssetKind::Mesh, Codec::Lz4, &[byte; 64], vec![], 3);
            write_pack(vec![mesh.expect("encodes")]).expect("a pack")
        };
        let release = |version, pack: &[u8]| Manifest {
            version,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: vec![ReleasedPack {
                name: "shared".to_owned(),
                size: pack.len() as u64,
                header_hash: PackHeader::read(pack).expect("its header").hash(),
                group: None,
            }],
            files: Vec::new(),
        };
        let (shipped, patched) = (shared(1), shared(2));
        for at in [None, Some(0), Some(HEADER_LEN)] {
            let dir = TestDir::new(&format!("rotted-{at:?}"));
            let (content, root) = (dir.0.join("content"), dir.0.join("patch").join(INSTALLED));
            std::fs::create_dir_all(root.join("packs")).expect("makes the root");
            std::fs::create_dir_all(&content).expect("makes the content");
            std::fs::write(content.join("shared.spack"), &shipped).expect("ships the pack");
            let manifest = release(0, &shipped).encode(&[]).expect("encodes");
            std::fs::write(content.join(manifest::FILE_NAME), manifest).expect("ships the manifest");
            let next = release(1, &patched);
            let mut bytes = patched.clone();
            if let Some(at) = at {
                bytes[at] ^= 1;
            }
            let pack = root.join(sapphire_patch::pack_path(&next.packs[0].header_hash));
            std::fs::write(pack, bytes).expect("installs the pack");
            std::fs::write(root.join(manifest::FILE_NAME), signed_by_the_test_key(&next))
                .expect("installs the manifest");

            let setup = PatchSetup {
                dir: dir.0.join("patch"),
                host: None,
                root_keys: vec![sapphire_patch::TEST_KEY],
                app_build: 1,
            };
            let mut patches = Patches::open(&Host::with_content_at(&content), setup);
            if let Err(error) = Content::new(patches.host(), CHARACTER, SKY) {
                panic!("the launch ends, a byte wrong at {at:?}: {error}");
            }
            assert_eq!(patches.version(), Some(u64::from(at.is_none())), "a byte wrong at {at:?}");
            patches.confirm_launch();
        }
    }

    #[test]
    fn a_phone_locks_nothing_while_the_game_runs() {
        assert!(!runs_beside_another(Os::Ios) && !runs_beside_another(Os::Android));
        assert!([Os::Windows, Os::MacOs, Os::Linux].into_iter().all(runs_beside_another));
    }

    /// A game opens a zone's pack when it goes there, so one still running on the release before needs that release's
    /// files after a second game has stood on a newer one. The first launch confirmed once it has ended clears them.
    #[test]
    fn a_second_game_leaves_the_release_a_running_one_reads() {
        use sapphire_assets::AssetKind;
        use sapphire_assets::manifest::ReleasedPack;
        use sapphire_assets::pack::{Codec, PackAsset, PackHeader, write_pack};
        use sapphire_stage::content::CHARACTER;

        let dir = TestDir::new("two-games");
        let setup = shipped_patches(&dir, "http://127.0.0.1:9/".to_owned(), vec![sapphire_patch::TEST_KEY])
            .setup
            .clone();
        let root = setup.dir.join(INSTALLED);
        std::fs::create_dir_all(root.join("packs")).expect("makes the root");
        // What an install of `version` leaves: its pack beside the others, and the manifest in the last one's place.
        let install = |version: u8| {
            let mesh = PackAsset::encode(CHARACTER, AssetKind::Mesh, Codec::Lz4, &[version; 64], vec![], 3);
            let pack = write_pack(vec![mesh.expect("encodes")]).expect("a pack");
            let header_hash = PackHeader::read(&pack).expect("its header").hash();
            let release = Manifest {
                version: u64::from(version),
                expires: u64::MAX,
                min_app_build: 0,
                cook: "desktop".to_owned(),
                successor_keys: Vec::new(),
                packs: vec![ReleasedPack {
                    name: "zone_far".to_owned(),
                    size: pack.len() as u64,
                    header_hash,
                    group: None,
                }],
                files: Vec::new(),
            };
            let path = root.join(sapphire_patch::pack_path(&header_hash));
            std::fs::write(&path, pack).expect("installs the pack");
            std::fs::write(root.join(manifest::FILE_NAME), signed_by_the_test_key(&release))
                .expect("installs the manifest");
            path
        };
        let launch = || Patches::open(&Host::with_content_at(&dir.0.join("content")), setup.clone());

        let earlier = install(1);
        let mut running = launch();
        assert_eq!(running.version(), Some(1));
        running.confirm_launch();
        install(2);
        let mut second = launch();
        assert_eq!(second.version(), Some(2));
        second.confirm_launch();
        let zone = running.host().content().read("zone_far.spack");
        assert!(zone.is_ok(), "the running game's next zone: {zone:?}");

        drop((running, second));
        launch().confirm_launch();
        assert!(!earlier.exists(), "nobody reads the earlier release any more");
    }

    /// A boot that installed a release and lost its device reopens on it before any game has stood. That confirms
    /// nothing, however often it's done: what the release before left stays until a stood game has shown a frame.
    #[test]
    fn reopening_on_an_update_confirms_nothing() {
        let dir = TestDir::new("unconfirmed");
        let release = Manifest {
            version: 1,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            files: Vec::new(),
        };
        let url = serve(signed_by_the_test_key(&release));
        let mut patches = shipped_patches(&dir, url, vec![sapphire_patch::TEST_KEY]);
        let packs = patches.setup.dir.join(INSTALLED).join("packs");
        std::fs::create_dir_all(&packs).expect("makes the packs' directory");
        let earlier = packs.join("earlier.spack");
        std::fs::write(&earlier, b"the release before's").expect("writes");
        let mut update = patches.check().expect("the check starts");
        update.deadline = Duration::from_secs(60);
        let stopwatch = Stopwatch::start();
        let running = loop {
            match update.poll() {
                UpdateState::Done(installed) => break installed.expect("an installed release"),
                state => assert!(stopwatch.elapsed() < Duration::from_secs(60), "still {state:?}"),
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        for _ in 0..2 {
            patches.reopen(&running).expect("reopens");
            assert_eq!(patches.version(), Some(1));
            assert!(earlier.exists(), "nothing has stood on the update yet");
        }
        let killed = Patches::open(&Host::with_content_at(&dir.0.join("content")), patches.setup.clone());
        assert_eq!(killed.version(), Some(1), "a launch killed before it stood was on the update");
        assert!(earlier.exists(), "and confirmed nothing either");
        drop(killed);
        patches.confirm_launch();
        assert!(!earlier.exists(), "a stood game's frame confirms it");
    }

    /// An update whose launches all end before the game stands is given up at the third after the one that installed
    /// it, which counts once, whether the check installed it or a release an earlier launch staged was. The check then
    /// has nothing new.
    #[test]
    fn an_update_the_game_never_stands_on_is_given_up() {
        let release = Manifest {
            version: 1,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            files: Vec::new(),
        };
        let signed = signed_by_the_test_key(&release);
        let url = serve(signed.clone());
        for staged in [false, true] {
            let dir = TestDir::new(&format!("never-stands-{staged}"));
            let mut patches = shipped_patches(&dir, url.clone(), vec![sapphire_patch::TEST_KEY]);
            if staged {
                make_patch_dir(&patches.setup.dir).expect("makes the patch directory");
                std::fs::create_dir_all(patches.staging()).expect("makes the staging");
                std::fs::write(patches.staging().join(manifest::FILE_NAME), &signed)
                    .expect("stages the release");
                std::fs::write(patches.setup.dir.join(STAGED), []).expect("marks it staged");
            } else {
                let mut update = patches.check().expect("the check starts");
                update.deadline = Duration::from_secs(60);
                let stopwatch = Stopwatch::start();
                while !matches!(update.poll(), UpdateState::Done(Some(_))) {
                    assert!(stopwatch.elapsed() < Duration::from_secs(60), "never installed");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let launch = || {
                Patches::open(&Host::with_content_at(&dir.0.join("content")), patches.setup.clone()).version()
            };
            // The launch that installs what was staged is itself a start.
            let starts = if staged { 3 } else { 2 };
            for start in 0..starts {
                assert_eq!(launch(), Some(1), "start {start}, staged {staged}");
            }
            assert_eq!(launch(), Some(0), "the shipped release is back, staged {staged}");
            patches = Patches::open(&Host::with_content_at(&dir.0.join("content")), patches.setup.clone());
            let mut update = patches.check().expect("the check starts");
            update.deadline = Duration::from_secs(60);
            until_done(&mut update, Stopwatch::start(), Duration::from_secs(60));
        }
    }

    /// Launches the player ends before the title give no update up, the one that installed it among them, whether the
    /// check brought it or an earlier launch staged it; those that crash still do.
    #[test]
    fn launches_ended_in_order_dont_give_an_update_up() {
        let release = Manifest {
            version: 1,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            files: Vec::new(),
        };
        let signed = signed_by_the_test_key(&release);
        let url = serve(signed.clone());
        for staged in [false, true] {
            let dir = TestDir::new(&format!("ended-in-order-{staged}"));
            let mut patches = shipped_patches(&dir, url.clone(), vec![sapphire_patch::TEST_KEY]);
            let setup = patches.setup.clone();
            let launch = || Patches::open(&Host::with_content_at(&dir.0.join("content")), setup.clone());
            if staged {
                make_patch_dir(&setup.dir).expect("makes the patch directory");
                std::fs::create_dir_all(patches.staging()).expect("makes the staging");
                std::fs::write(patches.staging().join(manifest::FILE_NAME), &signed)
                    .expect("stages the release");
                std::fs::write(setup.dir.join(STAGED), []).expect("marks it staged");
                patches = launch();
            } else {
                let mut update = patches.check().expect("the check starts");
                update.deadline = Duration::from_secs(60);
                let stopwatch = Stopwatch::start();
                let running = loop {
                    match update.poll() {
                        UpdateState::Done(installed) => break installed.expect("an installed release"),
                        state => assert!(stopwatch.elapsed() < Duration::from_secs(60), "still {state:?}"),
                    }
                    std::thread::sleep(Duration::from_millis(5));
                };
                patches.reopen(&running).expect("reopens");
            }
            assert_eq!(patches.version(), Some(1));
            for start in 0..5 {
                // Said twice, as a phone that ends the app and then quits it does.
                patches.take_back_start();
                patches.take_back_start();
                patches = launch();
                assert_eq!(patches.version(), Some(1), "start {start}, staged {staged}");
            }
            for _ in 0..2 {
                patches = launch();
                assert_eq!(patches.version(), Some(1), "staged {staged}");
            }
            assert_eq!(launch().version(), Some(0), "three that crashed, staged {staged}");
        }
    }

    /// The boot's poll past the check's deadline, its download still checking as it last read (M6 K2c): it gives up
    /// on an update nobody claimed, and then the updater can't install it; one whose updater claimed the install
    /// first holds the boot on that install until the updater's word, and never gives up on it.
    #[test]
    fn a_boot_past_its_deadline_waits_on_an_install_the_updater_claimed() {
        let dir = TestDir::new("claimed");
        let patches = patches(&dir, "http://127.0.0.1:9/".to_owned());
        make_patch_dir(&patches.setup.dir).expect("makes the patch directory");
        for claimed in [false, true] {
            let (download, mut update, sender) = checking(&patches, &format!("staging-{claimed}"));
            let claim = update.claim.clone();
            if claimed {
                assert!(claim.install(), "the updater claims the install first");
                assert_eq!(update.poll(), UpdateState::Installing, "the boot waits on the install");
                assert_eq!(update.poll(), UpdateState::Installing, "and goes on waiting");
                assert!(!download.watch().is_cancelled(), "a claimed install's download isn't cancelled");
                let installation =
                    Installation::open(patches.shipped.clone(), &patches.setup.dir.join(INSTALLED), &[])
                        .expect("opens");
                let up_to_date = Ok(InstallOutcome::UpToDate { version: 0 });
                sender.send(Said::Installed(Box::new(installation), up_to_date)).expect("sends");
                assert_eq!(update.poll(), UpdateState::Done(None), "the install's end ends the boot's wait");
            } else {
                assert_eq!(update.poll(), UpdateState::Done(None), "the boot gives up");
                assert!(download.watch().is_cancelled(), "and cancels the download");
                assert!(!claim.install(), "the updater can't install after");
            }
            download.cancel();
            assert!(download.join().is_err(), "cancelled, or a host that never answered");
        }
    }

    /// A boot that ends while its update runs gives it up (M6 K2c): the download is cancelled and the updater can't
    /// claim the install after. One whose install was claimed first leaves it to run to its end.
    #[test]
    fn dropping_a_running_update_gives_it_up() {
        let dir = TestDir::new("dropped-update");
        let patches = patches(&dir, "http://127.0.0.1:9/".to_owned());
        make_patch_dir(&patches.setup.dir).expect("makes the patch directory");
        for claimed in [false, true] {
            let (download, update, _sender) = checking(&patches, &format!("staging-{claimed}"));
            let claim = update.claim.clone();
            if claimed {
                assert!(claim.install(), "the updater claims the install first");
            }
            drop(update);
            assert!(download.watch().is_cancelled(), "the download is cancelled");
            assert!(!claim.install(), "and the install is the updater's only if it claimed it first");
            assert!(!claim.give_up(), "either way the claim is taken");
            download.cancel();
            assert!(download.join().is_err(), "cancelled");
        }
    }

    /// An update past its check's deadline from its first poll, its download still checking a host that never
    /// answers, staging under `staging` in the patch directory: the download, the update and its updater's sender.
    fn checking(patches: &Patches, staging: &str) -> (Download, Update, mpsc::Sender<Said>) {
        let installed = patches.installation.as_ref().expect("a release").installed().expect("reads");
        let request = Request {
            installed,
            staging: patches.setup.dir.join(staging),
            now: 0,
            app_build: 1,
            checking: Retries::ONCE,
            retries: Retries::ONCE,
            room: None,
            group: None,
        };
        let download = Download::start(request, Unanswered).expect("starts");
        let (sender, messages) = mpsc::channel();
        let update = Update {
            state: State::Running { watch: download.watch(), messages },
            shown: UpdateState::Checking,
            shipped: patches.shipped.clone(),
            received: 0,
            room_short: None,
            checking: Stopwatch::start(),
            deadline: Duration::ZERO,
            claim: Claim::default(),
        };
        (download, update, sender)
    }

    /// A host that never answers, until its download is cancelled: the download stays checking.
    struct Unanswered;

    impl sapphire_patch::Transport for Unanswered {
        fn get(
            &mut self,
            _: &str,
            _: Option<std::ops::Range<u64>>,
            body: &mut sapphire_patch::Body<'_>,
        ) -> Result<(), sapphire_patch::FetchError> {
            loop {
                // Fails once the download is cancelled.
                body.write(&[])?;
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// The patches of an app that shipped an empty cook (an unsigned release 0) and trusts `root_keys`, its host
    /// `url`.
    fn shipped_patches(dir: &TestDir, url: String, root_keys: Vec<PublicKey>) -> Patches {
        let content = dir.0.join("content");
        std::fs::create_dir_all(&content).expect("makes the content");
        let shipped = Manifest {
            version: 0,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys: Vec::new(),
            packs: Vec::new(),
            files: Vec::new(),
        };
        std::fs::write(content.join(manifest::FILE_NAME), shipped.encode(&[]).expect("encodes"))
            .expect("writes the shipped manifest");
        let setup = PatchSetup { dir: dir.0.join("patch"), host: Some(url), root_keys, app_build: 1 };
        Patches::open(&Host::with_content_at(&content), setup)
    }

    /// `release`, signed by the test key ([`sapphire_patch::TEST_KEY`], from the seed of 32 `0x50`s).
    fn signed_by_the_test_key(release: &Manifest) -> Vec<u8> {
        use ed25519_dalek::{Signer, SigningKey};
        let key = SigningKey::from_bytes(&[0x50; 32]);
        let body = release.body().expect("a valid manifest");
        let signature =
            ManifestSignature { key: sapphire_patch::TEST_KEY, signature: key.sign(&body).to_bytes() };
        release.encode(&[signature]).expect("encodes")
    }

    /// A host on this machine that answers every GET with `manifest`, a connection each, for as long as the test
    /// runs: a release with no packs or files is its manifest alone. Its URL.
    fn serve(manifest: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let (mut asked, mut buffer) = (Vec::new(), [0; 1024]);
                while !asked.windows(4).any(|end| end == b"\r\n\r\n") {
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => asked.extend_from_slice(&buffer[..read]),
                    }
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    manifest.len()
                );
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&manifest));
            }
        });
        format!("http://127.0.0.1:{port}/")
    }

    /// A fetch's install is taken only by a process on its release, and a delete runs only on the process's
    /// release (M6 U13b): either is the next launch's otherwise.
    #[test]
    fn a_fetch_or_a_delete_of_another_release_is_refused() {
        let dir = TestDir::new("refused");
        let mut patches = patches(&dir, "http://127.0.0.1:9/".to_owned());
        let root = patches.setup.dir.join(INSTALLED);
        let fetched = |patches: &Patches| GroupFetch {
            group: "vo_ja".to_owned(),
            state: Fetching::Done,
            shipped: patches.shipped.clone(),
            installation: Some(Installation::open(patches.shipped.clone(), &root, &[]).expect("opens")),
            received: 0,
        };
        assert!(patches.adopt(fetched(&patches)), "a fetch of the process's release is taken");
        let running = patches.installation.take();
        assert!(!patches.adopt(fetched(&patches)), "a process on no release takes none");
        patches.installation = running;
        let refused = delete_on_thread(patches.shipped.clone(), &root, &[], "vo_ja", 1, 1).err();
        assert!(
            refused.as_deref().is_some_and(|error| error.starts_with("release 0 is current, not 1")),
            "{refused:?}"
        );
    }

    /// The boot's check of a host at `url`, over an app that shipped an empty cook (an unsigned release 0).
    fn check(dir: &TestDir, url: String) -> Update {
        patches(dir, url).check().expect("the check starts")
    }

    /// Polls `update` until it's done, as a boot does a frame at a time, and says how long it took since
    /// `started`, before the check began: at most `most`, past which the check never ended.
    fn until_done(update: &mut Update, stopwatch: Stopwatch, most: Duration) -> Duration {
        loop {
            match update.poll() {
                UpdateState::Done(content) => {
                    assert!(content.is_none(), "nothing to install");
                    return stopwatch.elapsed();
                }
                state => assert!(stopwatch.elapsed() < most, "still {state:?} after {most:?}"),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_check_first_polled_after_stopping_reports_the_bytes_even_on_refusal() {
        let dir = TestDir::new("received");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut update = check(&dir, format!("http://{}/", listener.local_addr().unwrap()));
        listener.set_nonblocking(true).unwrap();
        let started = Stopwatch::start();
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(started.elapsed() < Duration::from_secs(10));
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("{error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\noops").unwrap();
        drop(socket);
        let State::Running { watch, .. } = &update.state else { panic!("the check started") };
        while watch.progress().phase != Phase::Stopped {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        // The updater may still have to send its final message after the download stops.
        until_done(&mut update, started, Duration::from_secs(10));
        assert_eq!(update.received(), 4);
    }

    /// What a group's fetch left staged is gone once the patcher opens (M6 U13b).
    #[test]
    fn opening_the_patches_clears_a_groups_staging() {
        let dir = TestDir::new("group-staging");
        let left = dir.0.join("patch").join(GROUP_STAGING).join("blocks");
        std::fs::create_dir_all(&left).expect("makes the staging");
        std::fs::write(left.join("half"), [7; 64]).expect("leaves a block");
        let staging = dir.0.join("patch").join(GROUP_STAGING);
        let held = Staging::open(&staging).unwrap();
        let open = || patches(&dir, "http://127.0.0.1:9/".to_owned());
        drop(open());
        assert!(left.join("half").exists());
        assert!(matches!(Staging::open(&staging), Err(sapphire_patch::StagingError::Busy { .. })));
        drop(held);
        drop(open());
        assert!(!left.join("half").exists());
        assert!(Staging::open(&staging).is_ok());
    }

    /// No host at the address: the check tries once and the game goes on at once, not after the download's
    /// retries (about 7.5 s of waits) or the deadline (M5 Z3).
    #[test]
    fn a_check_of_a_closed_port_ends_at_once() {
        let dir = TestDir::new("closed");
        let port =
            TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("its address").port();
        let stopwatch = Stopwatch::start();
        let mut update = check(&dir, format!("http://127.0.0.1:{port}/"));
        // Far past what the test allows, so only the refused connection can end it.
        update.deadline = Duration::from_secs(60);
        let took = until_done(&mut update, stopwatch, Duration::from_secs(30));
        // A refusal is a few milliseconds; the bound is wide for a CI runner that stalls threads.
        assert!(took < Duration::from_secs(5), "{took:?}");
    }

    /// A host that takes the connection and never answers: the check gives up at its deadline, whatever the
    /// transport is waiting for (its response timeout is 20 s), and the game goes on (M5 Z3).
    #[test]
    fn a_check_of_a_silent_host_ends_at_its_deadline() {
        let dir = TestDir::new("silent");
        // Listening, so the OS completes the connection, and never accepting or answering.
        let silent = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = silent.local_addr().expect("its address").port();
        let stopwatch = Stopwatch::start();
        let mut update = check(&dir, format!("http://127.0.0.1:{port}/"));
        let took = until_done(&mut update, stopwatch, Duration::from_secs(30));
        assert!(took >= CHECK_DEADLINE, "not before its deadline: {took:?}");
        // The deadline and a poll; far under the transport's own 20 s.
        assert!(took < Duration::from_secs(15), "{took:?}");
        drop(silent);
    }
}
