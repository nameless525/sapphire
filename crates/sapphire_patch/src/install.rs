//! Installing a staged release, and which release an app starts on (see the [crate docs](crate)).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sapphire_assets::manifest::{self, Manifest, ManifestError, PublicKey, ReleasedFile, ReleasedPack};
use sapphire_assets::pack::{self, Block, HEADER_LEN, PackHeader, Toc};
use sapphire_platform::{
    ContentFs, ContentReader, ContentSource, OsSteps, ReplaceSteps, durable_replace_with,
};

use crate::download::{Room, table};
use crate::plan::{Installed, InstalledError};
use crate::staging::{Staging, StagingError};
use crate::trial::{GIVEN_UP, GivenUp, STARTS, TRIAL, Trial};
use crate::{file_path, pack_path};

/// The content an app ships with, read-only: a directory on the desktop and in an iOS bundle, the APK's
/// assets on Android. Paths are from the content's root, `/`-separated: `release.smanifest`, `shared.spack`,
/// `documents/game.flow.ron`.
pub trait Shipped {
    /// A shipped file opened for reads at offsets.
    type File: ShippedFile;

    /// The whole file at `path`.
    fn read(&self, path: &str) -> io::Result<Vec<u8>>;

    /// Opens the file at `path` for reads at offsets. An install reads a pack's blocks one by one and opens each
    /// pack once for them: opening one for each block was a third of a 1 GiB pack's install (M5 M7).
    fn open(&self, path: &str) -> io::Result<Self::File>;

    /// Where the file at `path` is a plain file on the device's filesystem, if it is, for an install to clone a
    /// part from (M6 K2b): none by default, and none for an APK's assets, which are only read.
    fn local_path(&self, path: &str) -> Option<PathBuf> {
        let _ = path;
        None
    }
}

/// A file of the content an app shipped, open for reads at offsets ([`Shipped::open`]).
pub trait ShippedFile {
    /// `len` bytes from `offset`: fewer only where the file ends.
    fn read_at(&mut self, offset: u64, len: usize) -> io::Result<Vec<u8>>;

    /// Whether this file is exactly `size` bytes. Readers without length
    /// metadata need only probe the last expected byte and the one after it.
    fn has_size(&mut self, size: u64) -> io::Result<bool> {
        let offset = size.saturating_sub(1);
        Ok(self.read_at(offset, 2)?.len() as u64 == size - offset)
    }
}

/// An app's own content, as the platform reads it: its bundle's directory, or its APK's assets.
impl Shipped for ContentFs {
    type File = ContentReader;

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        ContentFs::read(self, path).map_err(io::Error::other)
    }

    fn open(&self, path: &str) -> io::Result<ContentReader> {
        self.open_reader(path).map_err(io::Error::other)
    }

    fn local_path(&self, path: &str) -> Option<PathBuf> {
        ContentFs::local_path(self, path)
    }
}

impl ShippedFile for ContentReader {
    fn has_size(&mut self, size: u64) -> io::Result<bool> {
        Ok(self.len() == size)
    }

    fn read_at(&mut self, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let len = len.min(usize::try_from(self.len().saturating_sub(offset)).unwrap_or(usize::MAX));
        let mut bytes = vec![0; len];
        self.read_exact_at(offset, &mut bytes)?;
        Ok(bytes)
    }
}

/// A plain file, as a shipped directory's.
impl ShippedFile for File {
    fn read_at(&mut self, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        read_at(self, offset, len)
    }
}

/// Where a pack or a file of the current release is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    /// In the content the app shipped with, under its own name: `<name>.spack`, or its path.
    Shipped,
    /// Installed by a patch, at this path: `<root>/packs/<header hash>.spack` or `<root>/files/<blake3>`.
    Patched(PathBuf),
}

/// The steps an install takes on the disk, so a test can fail or stop any one of them: [`ReplaceSteps`]'
/// for every file it writes (each pack and file is written beside its place, flushed and renamed into it, and
/// the manifest goes through [`durable_replace_with`]), removing a file, and cloning one.
pub trait InstallSteps: ReplaceSteps {
    fn remove(&mut self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    /// Makes `to`, which doesn't exist, a copy of `from` sharing its blocks on the disk
    /// ([`sapphire_platform::clone_file`]): a pack's new part starts as a clone of the current one, and only what
    /// differs is written over it (M6 K2b). [`io::ErrorKind::Unsupported`] where the disk can't clone, and the part
    /// is assembled whole instead ([`ReplaceSteps::write_temp`]'s writes alone).
    fn clone_file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        sapphire_platform::clone_file(from, to)
    }

    /// Bytes free on the volume holding `dir`, which exists ([`sapphire_platform::free_space`]).
    fn free_space(&mut self, dir: &Path) -> io::Result<u64> {
        sapphire_platform::free_space(dir)
    }

    /// Moves a release's part or file to the disk for the manifest's flush to make lasting
    /// ([`sapphire_platform::sync_for_commit`], M6 K2d): a release's install flushes each part and file so, then
    /// its directories ([`Self::sync_part_dir`]), and the new manifest's own full flush
    /// ([`ReplaceSteps::sync_temp`]) persists them all before its rename. A group's install has no manifest to
    /// commit, so its parts take the full flush.
    fn sync_part(&mut self, part: &File) -> io::Result<()> {
        sapphire_platform::sync_for_commit(part)
    }

    /// [`Self::sync_part`] for a directory a release's parts and files were renamed into
    /// ([`sapphire_platform::sync_dir_for_commit`]).
    fn sync_part_dir(&mut self, dir: &Path) -> io::Result<()> {
        sapphire_platform::sync_dir_for_commit(dir)
    }

    /// Whether `a` and `b`, which exist, are on one device ([`sapphire_platform::same_device`]): a release's install
    /// asks it of its `packs` and `files` directories and its root, and where either is on another device, or it
    /// can't tell, takes the full flushes, since the manifest's persists only what's on its own (M6 K2d).
    fn same_device(&mut self, a: &Path, b: &Path) -> io::Result<bool> {
        sapphire_platform::same_device(a, b)
    }
}

impl InstallSteps for OsSteps {}

/// An optional group of the current release (M6 U13b), as [`Installation::groups`] lists them: what a settings
/// screen shows with no network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    /// Its packs' bytes in all, from the manifest: what fetching it moves at most, and what it holds on the disk.
    pub size: u64,
    /// Whether the install holds it whole: every pack of it in place at its size, its header and tables whole.
    pub held: bool,
    /// Whether the app shipped it, so it can't be deleted.
    pub shipped: bool,
}

/// An optional group fetched and installed beside the current release, or deleted (M6 U13b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupOutcome {
    /// Every pack of the group is in place: `written` bytes were assembled, none if it was held already.
    Installed { group: String, written: u64 },
    /// Every pack of the group installed under the root is removed: `removed` files.
    Deleted { group: String, removed: usize },
}

/// An install that went well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    /// The staged release is the current one: nothing was installed, and the staging is cleared.
    UpToDate { version: u64 },
    /// The staged release is current now. The release before it stays on the disk until
    /// [`Installation::confirm_launch`].
    Installed { from: u64, to: u64 },
}

/// Why an install didn't happen, or an installation can't be opened. Until the new manifest is in place, a
/// failed install leaves the current release as it was.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("the content the app shipped with has no readable {}: {source}", manifest::FILE_NAME)]
    ShippedUnreadable {
        #[source]
        source: io::Error,
    },
    #[error("the content the app shipped with has a broken {}: {source}", manifest::FILE_NAME)]
    ShippedManifest {
        #[source]
        source: ManifestError,
    },
    #[error("{} is held by another installer", dir.display())]
    Busy { dir: PathBuf },
    #[error("cannot refresh the installed release: {0}")]
    Refresh(String),
    #[error("release {current} is current, not {expected}: the delete waits on the next launch")]
    ReleaseChanged { expected: u64, current: u64 },
    /// A pack or a file of the installed patch can't be read. The patch's manifest was, so its version is known.
    #[error("{} of release {version} can't be read: {source}", path.display())]
    Unreadable {
        version: u64,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Staging(#[from] StagingError),
    #[error("nothing is staged to install")]
    NothingStaged,
    #[error("the current release has no optional group {group}")]
    NoSuchGroup { group: String },
    #[error("the staged group {group} is of release {staged}, and the current release is {current}")]
    GroupOfAnotherRelease { group: String, staged: u64, current: u64 },
    #[error("the group {group} came with the app, so it can't be deleted")]
    GroupShipped { group: String },
    #[error(
        "every pack of the group {group} is a file another pack the install keeps is too, so it stays held"
    )]
    GroupShared { group: String },
    #[error("the staged release is refused: {0}")]
    Refused(ManifestError),
    #[error("release {version} was given up: it never stood here, so only a later one is installed")]
    GivenUp { version: u64 },
    #[error(
        "release {version} changes {path}, which the simulation reads, so only an app build may change it"
    )]
    NotPatchable { version: u64, path: String },
    #[error(transparent)]
    Installed(#[from] InstalledError),
    #[error("nothing staged or installed holds {what}: download the release again")]
    Unavailable { what: String },
    #[error("pack {pack} doesn't verify whole once assembled")]
    NotWhole { pack: String },
    #[error(
        "release {version} needs {needed} bytes more on the disk, and {free} are free with {} kept for the device",
        DISK_RESERVE
    )]
    NoRoom { version: u64, needed: u64, free: u64 },
    #[error(
        "the group {group} needs {needed} bytes more on the disk, and {free} are free with {} kept for the device",
        DISK_RESERVE
    )]
    NoRoomForGroup { group: String, needed: u64, free: u64 },
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// What [`Installation::confirm_launch`] removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cleaned {
    /// Files of earlier releases, and leftovers of killed installs, removed.
    pub removed: usize,
    /// Those that couldn't be: held open by another process, say. The next confirmed launch tries again.
    pub left: usize,
}

/// Bytes an install leaves free on the disk it writes to, so a patch never fills a device: past this it's
/// refused ([`InstallError::NoRoom`]) and the app goes on with what it has.
pub const DISK_RESERVE: u64 = 64 << 20;

const LOCK: &str = "lock";
/// Locked shared by every process that reads the installed files ([`InUse`]).
const IN_USE: &str = "in-use";
const PART: &str = "part";
const PACKS: &str = "packs";
const FILES: &str = "files";
/// An empty file that asks the next launch to read the installed packs through ([`Installation::suspect`]).
const SUSPECT: &str = "suspect";

/// Says this process reads what's installed under a root, for as long as it's kept. A game opens packs as it needs
/// them, so while another one has this, a confirmed launch removes nothing ([`Installation::confirm_launch_beside`]).
/// Taken before the [`Installation`] opens. The OS lets go of a killed process's.
#[derive(Debug)]
pub struct InUse(File);

impl InUse {
    /// `None` where there's no `root`, so nothing's installed: it makes no directory.
    pub fn take(root: &Path) -> io::Result<Option<Self>> {
        // NFS takes a shared lock only on a file that's open to read, an exclusive one only on one open to write.
        let mut options = OpenOptions::new();
        let file = match options.create(true).truncate(false).read(true).write(true).open(root.join(IN_USE)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            file => file?,
        };
        file.lock_shared()?;
        Ok(Some(Self(file)))
    }

    /// Whether no other process has one. Asked under the root's lock: a process that takes one during it opens the
    /// release current then, whose files a cleaning keeps, and nobody else is asking.
    fn is_alone(&self) -> io::Result<bool> {
        // Not every OS turns a shared lock into an exclusive one, or keeps the shared one if it can't.
        self.0.unlock()?;
        let alone = match self.0.try_lock() {
            Ok(()) => self.0.unlock().map(|()| true),
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(error)) => Err(error),
        };
        self.0.lock_shared()?;
        alone
    }
}

/// The manifest and its exact signed bytes, selected together even if another
/// installer replaces the release pointer before the first mount.
#[derive(Debug)]
struct Patch {
    manifest: Manifest,
    signed: Arc<[u8]>,
}

/// An app's content: what it shipped with, and the patches installed over it in a directory of its own (see
/// the [crate docs](crate) for the layout and the guarantees).
#[derive(Debug)]
pub struct Installation<S> {
    shipped: S,
    /// The keys this build trusts, compiled into it (m4-plan §3 "What's signed").
    root_keys: Vec<PublicKey>,
    app_build: u32,
    /// What the app shipped and where the root keeps the rest.
    layout: Layout,
    /// The installed patch's release, if it's the current one.
    patch: Option<Patch>,
    /// The patch's release the app opened, if any: what this process may have mounted, which a release it
    /// installs since doesn't change.
    opened: Option<Manifest>,
}

impl<S: Shipped> Installation<S> {
    /// Opens the content `shipped` holds and the patches installed under `root`, which needn't exist yet, in a
    /// build that trusts `root_keys`. The current release is the installed patch's, if `root` has one and it's
    /// whole, usable and signed by a key the build trusts, else the shipped one (see [`Self::current`]).
    ///
    /// **Keys** (M4 P4): a build compiles in the keys it trusts. A shipped release that names no keys for its
    /// successor, a cook's own unsigned one, takes `root_keys` as those, so the build's keys may sign the first
    /// patch of an unsigned package. A patch starts only if a key in `root_keys`, or one the shipped release
    /// names, signed it (`verify_strict`): one signed only by a key a later patch rotated to starts nothing until
    /// an app build trusts that key, so a release that rotates is signed by the old key and the new while builds
    /// move ([`Manifest`]'s "Keys"). Neither a download over this install nor [`Self::install`] takes one that
    /// would start nothing, so the patch the app runs on stays.
    ///
    /// This unversioned entry point is for tools inspecting any release. Apps
    /// should use [`Self::open_for_build`] to enforce the release's build floor.
    pub fn open(shipped: S, root: &Path, root_keys: &[PublicKey]) -> Result<Self, InstallError> {
        Self::open_for_build(shipped, root, root_keys, u32::MAX)
    }

    /// As [`Self::open`], selecting only patches this app build can run.
    /// A rolled-back app leaves a newer build's patch intact on disk.
    pub fn open_for_build(
        shipped: S,
        root: &Path,
        root_keys: &[PublicKey],
        app_build: u32,
    ) -> Result<Self, InstallError> {
        let bytes =
            shipped.read(manifest::FILE_NAME).map_err(|source| InstallError::ShippedUnreadable { source })?;
        let mut shipped_release =
            Manifest::read(&bytes).map_err(|source| InstallError::ShippedManifest { source })?;
        if shipped_release.successor_keys.is_empty() {
            shipped_release.successor_keys = root_keys.to_vec();
        }
        // An optional group the app may or may not carry (M6 U13b): only one it does is where it shipped.
        let shipped_optional = shipped_release
            .packs
            .iter()
            .filter(|pack| pack.is_optional())
            .filter(|pack| {
                shipped
                    .open(&pack::file_name(&pack.name))
                    .and_then(|mut file| file.has_size(pack.size))
                    .unwrap_or(false)
            })
            .map(|pack| pack.name.clone())
            .collect();
        let layout = Layout { shipped_release, shipped_optional, root: root.to_owned() };
        let mut installation =
            Self { shipped, root_keys: root_keys.to_vec(), app_build, layout, patch: None, opened: None };
        installation.patch =
            installation.launch_patch().filter(|patch| patch.manifest.min_app_build <= app_build);
        installation.opened = installation.patch.as_ref().map(|patch| patch.manifest.clone());
        Ok(installation)
    }

    /// The directory patches install into.
    pub fn root(&self) -> &Path {
        &self.layout.root
    }

    /// The current release: the installed patch's if it's newer than the shipped release, of the same cook,
    /// leaves what the simulation reads as the app shipped it, and has every required pack and file it installed
    /// at its size, each pack's header and tables and each file as the release names them; else the shipped release.
    /// So an app updated past a patch starts on its own release, and a patch that lost a file, or whose pack
    /// couldn't mount, starts nothing of its own and is installed again. An optional group the install doesn't hold
    /// never fails a release (M6 U13b).
    pub fn current(&self) -> &Manifest {
        self.patch.as_ref().map_or(&self.layout.shipped_release, |patch| &patch.manifest)
    }

    /// The current release's optional groups (M6 U13b), in name order: each one's size from the manifest, so they
    /// show with no network, whether the install holds it, and whether the app shipped it.
    pub fn groups(&self) -> Vec<Group> {
        let current = self.current();
        current
            .groups()
            .into_iter()
            .map(|group| {
                let shipped = self.layout.ships_group(current, &group.name);
                let held = self.layout.holds(current, &group.name);
                Group { name: group.name, size: group.size, held, shipped }
            })
            .collect()
    }

    /// Whether the install holds the current release's optional group `name` whole: false for one the release
    /// hasn't.
    pub fn holds(&self, name: &str) -> bool {
        self.layout.holds(self.current(), name)
    }

    /// The optional groups of the current release the install holds.
    fn held_groups(&self) -> Vec<String> {
        self.layout.held_groups(self.current())
    }

    /// The current release's version.
    pub fn version(&self) -> u64 {
        self.current().version
    }

    /// Whether the current release is a patch's rather than the shipped one.
    pub fn is_patched(&self) -> bool {
        self.patch.is_some()
    }

    /// Where the current release's pack called `name` is, if it has one.
    pub fn pack(&self, name: &str) -> Option<Location> {
        self.current().pack(name).map(|pack| self.pack_location(pack))
    }

    /// Where the current release's file at `path` is, if it has one.
    pub fn file(&self, path: &str) -> Option<Location> {
        self.current().file(path).map(|file| self.file_location(file))
    }

    /// What the current release placed over the shipped content, by content path: each pack installed under
    /// the root (`<name>.spack`), each file (its path), and the verified manifest snapshot (`release.smanifest`) if the
    /// current release is a patch's; of an optional group, only one the install holds (M6 U13b), so a group
    /// fetched over the shipped release is placed over it too. What `ContentFs::with_files_over` takes, so the
    /// patch's packs mount over the shipped ones.
    pub fn files_over(&self) -> Vec<(String, ContentSource)> {
        let current = self.current();
        let held = self.held_groups();
        let packs = current
            .packs
            .iter()
            .filter(|pack| pack.group.as_ref().is_none_or(|group| held.contains(group)))
            .map(|pack| (pack::file_name(&pack.name), self.pack_location(pack)));
        let files = current.files.iter().map(|file| (file.path.clone(), self.file_location(file)));
        let mut over: Vec<(String, ContentSource)> = packs
            .chain(files)
            .filter_map(|(path, location)| match location {
                Location::Patched(file) => Some((path, ContentSource::File(file))),
                Location::Shipped => None,
            })
            .collect();
        if let Some(patch) = &self.patch {
            over.push((manifest::FILE_NAME.to_owned(), ContentSource::Snapshot(patch.signed.clone())));
        }
        over
    }

    /// Bytes an install of `next` would write beside the current release: each of its required packs and files,
    /// and each pack of an optional group the install holds now, not shipped and not under the root already.
    pub fn bytes_to_install(&self, next: &Manifest) -> u64 {
        self.layout.bytes_to_install(next, &self.held_groups())
    }

    /// Bytes fetching the current release's optional group `name` would write (M6 U13b): each of its packs not in
    /// place already. None for a group the release hasn't.
    pub fn group_bytes_to_install(&self, name: &str) -> Option<u64> {
        let current = self.current();
        current.group(name)?;
        Some(self.layout.group_bytes_to_install(current, name))
    }

    /// The room a download over this installation asks the disk for before it fetches a block
    /// ([`Request::room`](crate::Request::room)): what's left to stage and what the install of the release
    /// it accepted will write ([`Self::bytes_to_install`]), or of the group it fetches
    /// ([`Self::group_bytes_to_install`]), with [`DISK_RESERVE`] over, as the install asks.
    pub fn room(&self) -> Room {
        Room::new(self.layout.clone(), self.held_groups())
    }

    /// The current release as a download plans over it (`Request::installed`): the tables of every required pack
    /// and of each pack of an optional group the install holds, read where it is.
    pub fn installed(&self) -> Result<Installed, InstalledError> {
        let mut readers = PackReaders::default();
        Installed::read(self.current().clone(), self.held_groups(), |pack, offset, len| {
            readers.read_at(self, &self.pack_location(pack), pack, offset, len)
        })
        .map(|installed| installed.started_by(self.trusted()).passing_over(self.given_up()))
    }

    /// Installs the release a download staged in `staging`, at `now` (seconds since the Unix epoch) in app
    /// build `app_build` (see the [crate docs](crate)).
    pub fn install(
        &mut self,
        staging: &Path,
        now: u64,
        app_build: u32,
    ) -> Result<InstallOutcome, InstallError> {
        self.install_with(staging, now, app_build, &mut OsSteps)
    }

    /// [`Self::install`], through `steps`, so a test can fail or stop it at any step.
    pub fn install_with(
        &mut self,
        staging: &Path,
        now: u64,
        app_build: u32,
        steps: &mut impl InstallSteps,
    ) -> Result<InstallOutcome, InstallError> {
        let staging = Staging::open(staging)?;
        let _lock = self.lock()?;
        // A patch that can't be read starts nothing, so this handle stands on what the app shipped: the same release
        // or a later one may replace it, or storage that goes on failing would refuse every install.
        let unreadable = match self.refresh() {
            Err(InstallError::Unreadable { version, path, source }) if self.patch.is_none() => {
                tracing::warn!(target: "sapphire::patch", version, path = %path.display(), %source, "the installed patch can't be read; a release as new replaces it");
                Some(version)
            }
            refreshed => {
                refreshed?;
                None
            }
        };
        let signed = staging.manifest()?.ok_or(InstallError::NothingStaged)?;
        let from = self.version();
        let next = match self.current().accept_successor(&signed, now, app_build.min(self.app_build)) {
            Ok(next) => next,
            Err(ManifestError::NotNewer { installed, offered }) if offered == installed => {
                clear(&staging, steps);
                return Ok(InstallOutcome::UpToDate { version: installed });
            }
            Err(error) => return Err(InstallError::Refused(error)),
        };
        if let Some(installed) = unreadable.filter(|&version| next.version < version) {
            return Err(InstallError::Refused(ManifestError::NotNewer { installed, offered: next.version }));
        }
        // The current patch may name a key this build doesn't trust: a release only that key signed would start
        // nothing, and its commit would lose the patch.
        Manifest::verify(&signed, &self.trusted()).map_err(InstallError::Refused)?;
        if self.given_up().is_some_and(|given_up| next.version <= given_up) {
            return Err(InstallError::GivenUp { version: next.version });
        }
        if let Some(path) = self.current().unpatchable_change(&next) {
            return Err(InstallError::NotPatchable { version: next.version, path: path.to_owned() });
        }
        let installed = self.installed()?;
        let needed = self.bytes_to_install(&next);
        let budget = Budget { version: next.version, group: None, needed, written: 0 };
        budget.check(self.root(), steps)?;
        tracing::info!(target: "sapphire::patch", from, to = next.version, needed, "installing a release");

        // An optional group goes along only if the install holds it (M6 U13b): one it doesn't is fetched whole when
        // it's chosen, from whatever release is current then.
        let held = self.held_groups();
        // The manifest's full flush persists only what's on its own device (M6 K2d): a `packs` or `files` directory
        // put on another (a mount or a link) takes the full flushes, as a group's install does.
        let root = self.root().to_owned();
        let committed = [PACKS, FILES].iter().all(|sub| {
            let dir = root.join(sub);
            steps.same_device(&dir, &root).unwrap_or_else(|error| {
                let (dir, root) = (dir.display(), root.display());
                tracing::warn!(target: "sapphire::patch", dir = %dir, root = %root, %error,
                    "can't tell whether a directory is on the manifest's device; this install takes the full flushes");
                false
            })
        });
        let mut assembler = Assembler {
            installation: self,
            installed: &installed,
            staging: &staging,
            budget,
            readers: PackReaders::default(),
            clones: true,
            committed,
        };
        for pack in
            next.packs.iter().filter(|pack| pack.group.as_ref().is_none_or(|group| held.contains(group)))
        {
            assembler.pack(pack, steps)?;
        }
        for pack in
            next.packs.iter().filter(|pack| pack.group.as_ref().is_some_and(|group| !held.contains(group)))
        {
            assembler.unheld(pack, steps)?;
        }
        for file in &next.files {
            assembler.file(file, steps)?;
        }
        for sub in [PACKS, FILES] {
            let dir = self.root().join(sub);
            let synced = if committed { steps.sync_part_dir(&dir) } else { steps.sync_dir(&dir) };
            synced.map_err(|source| InstallError::Io { path: dir, source })?;
        }

        // Before the switch, so the release is never current without it.
        self.put_on_trial(&signed, committed, steps)?;

        // The one step that switches releases: everything it names is in place and whole, and its flush persists
        // what the parts' flushes left in the drive's cache before its rename (M6 K2d).
        let pointer = self.root().join(manifest::FILE_NAME);
        let committed = durable_replace_with(&pointer, &signed, steps);
        // The rename may have happened even if a step after it failed: read back what's current.
        let refreshed = self.read_patch().and_then(|disk| self.stand_on(disk));
        committed.map_err(|source| InstallError::Io { path: pointer, source })?;
        refreshed?;
        tracing::info!(target: "sapphire::patch", from, to = self.version(), "release installed");
        clear(&staging, steps);
        Ok(InstallOutcome::Installed { from, to: self.version() })
    }

    /// Installs the optional group a group's download staged in `staging` beside the current release (M6 U13b).
    pub fn install_group(&mut self, staging: &Path, group: &str) -> Result<GroupOutcome, InstallError> {
        self.install_group_with(staging, group, &mut OsSteps)
    }

    /// [`Self::install_group`], through `steps`. The staged manifest must be the current release, signed as it
    /// was installed: a group's packs are the current release's, named by their header hashes in it. Each pack is
    /// assembled as a release's is (beside its place, checked block by block, verified whole and renamed), after
    /// a room check of the whole group, so a kill leaves the group held or not: it's held once its last pack is
    /// in place, and a pack in place before that is checked whole and kept by the next try. The staging is
    /// cleared after.
    pub fn install_group_with(
        &mut self,
        staging: &Path,
        group: &str,
        steps: &mut impl InstallSteps,
    ) -> Result<GroupOutcome, InstallError> {
        self.install_staged_group(Staging::open(staging)?, group, steps)
    }

    /// As [`Self::install_group_with`], keeping the download's staging lock
    /// from [`crate::Download::join_with_staging`] until installation ends.
    pub fn install_staged_group(
        &mut self,
        staging: Staging,
        group: &str,
        steps: &mut impl InstallSteps,
    ) -> Result<GroupOutcome, InstallError> {
        let _lock = self.lock()?;
        self.refresh()?;
        let signed = staging.manifest()?.ok_or(InstallError::NothingStaged)?;
        // Only what it was staged for: the packs come from the current release's own manifest, by its hashes.
        let staged = Manifest::read(&signed).map_err(InstallError::Refused)?;
        let current = self.current();
        if staged.version != current.version || !staged.group_packs(group).eq(current.group_packs(group)) {
            return Err(InstallError::GroupOfAnotherRelease {
                group: group.to_owned(),
                staged: staged.version,
                current: current.version,
            });
        }
        if current.group(group).is_none() {
            return Err(InstallError::NoSuchGroup { group: group.to_owned() });
        }
        if self.holds(group) {
            clear(&staging, steps);
            return Ok(GroupOutcome::Installed { group: group.to_owned(), written: 0 });
        }
        let needed = self.layout.group_bytes_to_install(current, group);
        let packs = self.root().join(PACKS);
        let budget = Budget { version: current.version, group: Some(group), needed, written: 0 };
        budget.check(self.root(), steps)?;
        tracing::info!(target: "sapphire::patch", group, version = current.version, needed, "installing a group");
        let installed = self.installed()?;
        let mut assembler = Assembler {
            installation: self,
            installed: &installed,
            staging: &staging,
            budget,
            readers: PackReaders::default(),
            clones: true,
            committed: false,
        };
        for pack in current.group_packs(group) {
            assembler.pack(pack, steps)?;
        }
        steps.sync_dir(&packs).map_err(|source| InstallError::Io { path: packs, source })?;
        tracing::info!(target: "sapphire::patch", group, "group installed");
        clear(&staging, steps);
        Ok(GroupOutcome::Installed { group: group.to_owned(), written: assembler.budget.written })
    }

    /// Deletes the current release's optional group `name` (M6 U13b): each of its packs installed under the root
    /// is removed, in name order, and the directory flushed after the first, from when the group isn't held, and
    /// again at the end; so a kill mid-delete leaves it held or gone, and what's left is removed by the next delete
    /// or confirmed launch. The caller unmounts its packs first: a mounted pack is an open file, which Windows
    /// won't remove. A group the app shipped can't be deleted, nor one whose every file a pack the install keeps shares,
    /// which would stay held ([`InstallError::GroupShared`]); and a required pack is no group's.
    /// A release change since this handle selected the group defers the delete until the next launch.
    pub fn delete_group(&mut self, name: &str) -> Result<GroupOutcome, InstallError> {
        self.delete_group_with(name, &mut OsSteps)
    }

    /// [`Self::delete_group`], through `steps`.
    pub fn delete_group_with(
        &mut self,
        name: &str,
        steps: &mut impl InstallSteps,
    ) -> Result<GroupOutcome, InstallError> {
        let expected = self.version();
        let _lock = self.lock()?;
        self.refresh()?;
        if self.version() != expected {
            return Err(InstallError::ReleaseChanged { expected, current: self.version() });
        }
        let current = self.current();
        if current.group(name).is_none() {
            return Err(InstallError::NoSuchGroup { group: name.to_owned() });
        }
        if self.layout.ships_group(current, name) {
            return Err(InstallError::GroupShipped { group: name.to_owned() });
        }
        let mut paths = Vec::new();
        for pack in current.group_packs(name) {
            if let Location::Patched(path) = self.layout.pack_location(pack) {
                paths.push(path);
            }
        }
        // A file another pack the install keeps names too stays: two packs of one header hash are one file.
        let kept = self.kept_paths_but(Some(name));
        if !paths.is_empty() && paths.iter().all(|path| kept.contains(path)) {
            return Err(InstallError::GroupShared { group: name.to_owned() });
        }
        let packs = self.root().join(PACKS);
        let mut removed = 0;
        for path in paths.iter().filter(|path| !kept.contains(*path)) {
            match steps.remove(path) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(source) => return Err(InstallError::Io { path: path.clone(), source }),
            }
            if removed == 1 {
                steps.sync_dir(&packs).map_err(|source| InstallError::Io { path: packs.clone(), source })?;
            }
        }
        steps.sync_dir(&packs).map_err(|source| InstallError::Io { path: packs, source })?;
        tracing::info!(target: "sapphire::patch", group = name, removed, "group deleted");
        Ok(GroupOutcome::Deleted { group: name.to_owned(), removed })
    }

    /// The files under the root the install keeps: every required pack and file, and each pack of a group it
    /// holds, of the current release and of the one the app opened.
    fn kept_paths(&self) -> HashSet<PathBuf> {
        self.kept_paths_but(None)
    }

    /// [`Self::kept_paths`], but for the packs of the group `but` names: what a delete of it must leave.
    fn kept_paths_but(&self, but: Option<&str>) -> HashSet<PathBuf> {
        let mut keep = HashSet::new();
        for release in [Some(self.current()), self.opened.as_ref()].into_iter().flatten() {
            let held = self.layout.held_groups(release);
            let packs = release
                .packs
                .iter()
                .filter(|pack| pack.group.as_deref() != but || but.is_none())
                .filter(|pack| pack.group.as_ref().is_none_or(|group| held.contains(group)))
                .map(|pack| self.pack_location(pack));
            let files = release.files.iter().map(|file| self.file_location(file));
            keep.extend(packs.chain(files).filter_map(|location| match location {
                Location::Patched(path) => Some(path),
                Location::Shipped => None,
            }));
        }
        keep
    }

    /// Says a load or an install found bytes of the current release that aren't what it names, or a start on it
    /// failed: the next launch reads the installed packs through ([`Self::begin_launch`]), since a launch's own look
    /// at them stops at their tables. It removes nothing itself: this process may still mount them.
    pub fn suspect(&self) {
        let root = self.root();
        if !root.join(PACKS).exists() {
            return;
        }
        if let Err(error) = fs::write(root.join(SUSPECT), []) {
            tracing::warn!(target: "sapphire::patch", root = %root.display(), %error, "the next launch won't check the installed packs");
        }
    }

    /// Reads the current release's installed packs through and removes those that aren't whole, for
    /// [`Self::suspect`], then sees what's current without them: a release short of a pack is none, so the app
    /// starts on what it shipped and the next check installs it again, and a group short of one isn't held. One whose
    /// bytes the storage lost ([`sapphire_platform::is_media_error`]) goes as well; any other failed read says nothing
    /// of what it holds, so it stays.
    ///
    /// The marker goes first: a player who ends a long check, or storage that hangs in it, mustn't meet it again at
    /// every launch. What's damaged still fails the load that reads it, which asks for the next one.
    fn remove_damaged(&mut self, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        let _lock = self.lock()?;
        let marker = self.root().join(SUSPECT);
        steps.remove(&marker).map_err(io_error(&marker))?;
        for pack in &self.current().packs {
            let Location::Patched(path) = self.pack_location(pack) else { continue };
            let whole = match verify_pack(&path, pack, None) {
                Err(error) if sapphire_platform::is_media_error(&error) => Ok(false),
                read => read,
            };
            match whole {
                Ok(true) => {}
                Ok(false) => {
                    tracing::warn!(target: "sapphire::patch", pack = pack.name, "an installed pack is damaged; it goes");
                    if let Err(error) = steps.remove(&path) {
                        tracing::warn!(target: "sapphire::patch", pack = pack.name, %error, "the damaged pack stays");
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(target: "sapphire::patch", pack = pack.name, %error, "an installed pack can't be read");
                }
            }
        }
        self.patch = self.launch_patch().filter(|patch| patch.manifest.min_app_build <= self.app_build);
        self.opened = self.patch.as_ref().map(|patch| patch.manifest.clone());
        Ok(())
    }

    /// Says a launch is about to start on the current release, before anything reads its content. One that hasn't
    /// stood yet ([`Self::confirm_launch`]) has this start counted. After `STARTS` that none stood from, it's given
    /// up: the last patch that stood is current again, or the shipped release if there's none, or it's no longer
    /// usable, and only a later release than the one given up is taken from then on. An error leaves the current
    /// release as it was. Not called by a launch that installed the release itself, which is its first start.
    ///
    /// First it removes what's damaged, if anything said something is ([`Self::suspect`]), and goes back to the last
    /// patch that stood if the one on trial isn't usable, by that or since the last launch. That one isn't given up:
    /// an update brings it again.
    pub fn begin_launch(&mut self) -> Result<(), InstallError> {
        self.begin_launch_with(&mut OsSteps)
    }

    /// [`Self::begin_launch`], through `steps`.
    pub fn begin_launch_with(&mut self, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        // One that can't end mustn't keep the start from being counted.
        if self.root().join(SUSPECT).exists()
            && let Err(error) = self.remove_damaged(steps)
        {
            tracing::warn!(target: "sapphire::patch", %error, "the installed packs aren't checked");
        }
        if self.patch.is_none() && self.root().join(manifest::FILE_NAME).exists() {
            self.go_back(steps)?;
        }
        // A release that has stood costs a launch this one look.
        let Some(path) = self.trial_path().filter(|path| path.exists()) else { return Ok(()) };
        let _lock = self.lock()?;
        let Some(mut trial) = Trial::read(&path).map_err(io_error(&path))? else { return Ok(()) };
        // Another process moved on since this one opened: its launch is the one counted.
        let disk = self.read_patch()?;
        if disk.as_ref().map(|patch| &patch.signed) != self.patch.as_ref().map(|patch| &patch.signed) {
            return Ok(());
        }
        if trial.app_build != self.app_build {
            (trial.app_build, trial.starts) = (self.app_build, 0);
        }
        if trial.starts < STARTS {
            trial.starts += 1;
            return durable_replace_with(&path, &trial.encode(), steps).map_err(io_error(&path));
        }

        let previous = self.last_stood();
        let given_up = GivenUp { version: self.version(), app_build: self.app_build };
        // First, so a kill between the two never offers the release again: the next launch gives it up again.
        let marker = self.root().join(GIVEN_UP);
        durable_replace_with(&marker, &given_up.encode(), steps).map_err(io_error(&marker))?;
        let pointer = self.root().join(manifest::FILE_NAME);
        match &previous {
            Some(patch) => durable_replace_with(&pointer, &patch.signed, steps),
            None => steps.remove(&pointer).and_then(|()| steps.sync_dir(self.root())),
        }
        .map_err(io_error(&pointer))?;
        self.patch = previous;
        self.opened = self.patch.as_ref().map(|patch| patch.manifest.clone());
        tracing::warn!(
            target: "sapphire::patch",
            given_up = given_up.version,
            version = self.version(),
            "a release never stood, so the one before it is back"
        );
        Ok(())
    }

    /// Takes back the start this launch counted ([`Self::begin_launch`], or its install of the release): it ended in
    /// order before the release could stand, which says nothing against it. Only for a launch that counted one, once.
    /// A kill before it's written leaves the start counted. Nothing to do for a release that stood.
    pub fn take_back_start(&self) -> Result<(), InstallError> {
        self.take_back_start_with(&mut OsSteps)
    }

    /// [`Self::take_back_start`], through `steps`.
    pub fn take_back_start_with(&self, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        let Some(path) = self.trial_path().filter(|path| path.exists()) else { return Ok(()) };
        let _lock = self.lock()?;
        let trial = Trial::read(&path).map_err(io_error(&path))?;
        let Some(trial) = trial.filter(|trial| trial.app_build == self.app_build && trial.starts > 0) else {
            return Ok(());
        };
        let trial = Trial { starts: trial.starts - 1, ..trial };
        durable_replace_with(&path, &trial.encode(), steps).map_err(io_error(&path))
    }

    /// Stands on the last patch that stood, if the installed one is damaged and hadn't stood yet. The shipped release,
    /// which a damaged patch leaves otherwise, would clear that patch at its first good frame.
    fn go_back(&mut self, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        let _lock = self.lock()?;
        let damaged = match self.read_patch() {
            Err(InstallError::Refresh(_)) => true,
            Err(InstallError::Unreadable { source, .. }) => sapphire_platform::is_media_error(&source),
            // Whole, for a later app build, or not readable just now: it stays.
            _ => false,
        };
        let Some(patch) = damaged.then(|| self.last_stood()).flatten() else { return Ok(()) };
        let signed = patch.signed.clone();
        tracing::warn!(
            target: "sapphire::patch",
            version = patch.manifest.version,
            "the installed patch is damaged and never stood, so the one before it is back"
        );
        self.opened = Some(patch.manifest.clone());
        self.patch = Some(patch);
        // This launch stands on it even if that can't be written: then its good frame clears nothing, as the disk names
        // another, and the next launch does this again.
        let pointer = self.root().join(manifest::FILE_NAME);
        if let Err(error) = durable_replace_with(&pointer, &signed, steps) {
            tracing::warn!(target: "sapphire::patch", path = %pointer.display(), %error, "the next launch goes back again");
        }
        Ok(())
    }

    /// The last patch that stood, as the trials in the root name it, if it's still usable: a release that comes in over
    /// one on trial takes the name from there, and one that stands ends them all, or is named by the one on the disk.
    fn last_stood(&self) -> Option<Patch> {
        let entries = fs::read_dir(self.root()).ok()?.flatten().map(|entry| entry.path());
        let trials = entries.filter(|path| path.extension().is_some_and(|extension| extension == TRIAL));
        trials
            .filter_map(|path| Trial::read(&path).ok().flatten())
            .filter(|trial| !trial.previous.is_empty())
            .filter_map(|trial| match self.check_patch(&trial.previous) {
                Ok(patch) => Some(patch),
                // One that can't be read may be whole, but the shipped release starts for sure.
                Err(why) => {
                    tracing::warn!(target: "sapphire::patch", %why, "the release that stood before isn't usable");
                    None
                }
            })
            .filter(|patch| patch.manifest.min_app_build <= self.app_build)
            .max_by_key(|patch| patch.manifest.version)
    }

    /// The version this app build gave up, if it did: neither it nor an earlier one is taken again.
    fn given_up(&self) -> Option<u64> {
        let given_up = GivenUp::read(self.root()).unwrap_or_else(|error| {
            let root = self.root().display();
            tracing::warn!(target: "sapphire::patch", root = %root, %error, "can't tell which release was given up");
            None
        })?;
        (given_up.app_build == self.app_build).then_some(given_up.version)
    }

    /// Where the installed patch's trial is kept while it hasn't stood.
    fn trial_path(&self) -> Option<PathBuf> {
        self.patch.as_ref().map(|patch| Trial::path(self.root(), &patch.signed))
    }

    /// Puts the release `signed` names on trial, beside the last one that stood, its first start this launch's. Its
    /// flush is the parts': the manifest's persists it, unless they aren't `committed` by it.
    fn put_on_trial(
        &self,
        signed: &[u8],
        committed: bool,
        steps: &mut impl InstallSteps,
    ) -> Result<(), InstallError> {
        let previous = match (&self.patch, self.trial_path()) {
            (Some(patch), Some(path)) => match Trial::read(&path) {
                // The current one hasn't stood either.
                Ok(Some(trial)) => trial.previous,
                Ok(None) => patch.signed.to_vec(),
                // The shipped release is behind the new one, rather than no update coming in.
                Err(error) => {
                    tracing::warn!(target: "sapphire::patch", path = %path.display(), %error, "a trial can't be read");
                    Vec::new()
                }
            },
            // The installed one is damaged or can't be read, if there is one: what stood before it still did.
            _ => self.last_stood().map_or_else(Vec::new, |patch| patch.signed.to_vec()),
        };
        let trial = Trial { app_build: self.app_build, starts: 1, previous };
        let path = Trial::path(self.root(), signed);
        let partial = PartialFile(path.with_added_extension(PART));
        let part = &partial.0;
        let mut file = File::create(part).map_err(io_error(part))?;
        steps.write_temp(&mut file, &trial.encode()).map_err(io_error(part))?;
        if committed { steps.sync_part(&file) } else { steps.sync_temp(&file) }.map_err(io_error(part))?;
        drop(file);
        steps.rename(part, &path).map_err(io_error(&path))?;
        if committed { steps.sync_part_dir(self.root()) } else { steps.sync_dir(self.root()) }
            .map_err(io_error(self.root()))
    }

    /// Ends the current patch's trial: it stood. Flushed, since a power cut that undid it would leave the starts
    /// counted.
    fn end_trial(&self) {
        let Some(path) = self.trial_path().filter(|path| path.exists()) else { return };
        let ended = fs::remove_file(&path).and_then(|()| OsSteps.sync_dir(self.root()));
        let Err(error) = ended else { return };
        tracing::warn!(target: "sapphire::patch", path = %path.display(), %error, "a trial's end isn't on the disk");
        // One that can't be removed, held open by another process, say, mustn't go on counting.
        if let Ok(Some(trial)) = Trial::read(&path) {
            let _ = durable_replace_with(&path, &Trial { starts: 0, ..trial }.encode(), &mut OsSteps);
        }
    }

    /// Names this patch, which just stood, as the one behind `disk`, if that's on trial: it came in while this one was
    /// too, so what its trial names is older.
    fn stand_behind(&self, disk: &Patch) {
        let Some(stood) = &self.patch else { return };
        let path = Trial::path(self.root(), &disk.signed);
        let Ok(Some(trial)) = Trial::read(&path) else { return };
        let as_new =
            Manifest::read(&trial.previous).is_ok_and(|previous| previous.version >= stood.manifest.version);
        // Another process may have cleared its files since.
        if as_new || self.check_patch(&stood.signed).is_err() {
            return;
        }
        let trial = Trial { previous: stood.signed.to_vec(), ..trial };
        if let Err(error) = durable_replace_with(&path, &trial.encode(), &mut OsSteps) {
            tracing::warn!(target: "sapphire::patch", path = %path.display(), %error, "a trial names an older release behind it");
        }
    }

    /// Says the app launched well on the release it opened: ends its trial ([`Self::begin_launch`]) and removes what belongs neither to that release nor
    /// to the current one (which is another if this process has installed one since), so the release before
    /// them and whatever a killed install left half made go, and an installed patch the app no longer starts
    /// on. Until then the release before stays whole, since a process that started on it may still mount its
    /// packs; a process that installs a release keeps the one it opened until the next launch confirms.
    ///
    /// Nothing is removed while the disk's current release isn't this installation's, the one its holder stands
    /// on (M6 K2c): another installation, in this process or another, put a release on the disk since this one
    /// read it, so this one's files are still read. The next launch, on the disk's release, clears them.
    pub fn confirm_launch(&mut self) -> Result<Cleaned, InstallError> {
        self.confirm_launch_beside(None)
    }

    /// [`Self::confirm_launch`] by a process that has the root [`InUse`]: while another one has too, the trial ends
    /// but nothing is removed. A later launch, alone, clears it.
    pub fn confirm_launch_beside(&mut self, in_use: Option<&InUse>) -> Result<Cleaned, InstallError> {
        if !self.root().exists() {
            return Ok(Cleaned::default());
        }
        let _lock = self.lock()?;
        self.end_trial();
        // A boot may still be using its previous view after a device loss.
        // Leave both releases intact until a launch on the new one succeeds.
        let disk = match self.read_patch() {
            // An invalid release can be retired. A failed read leaves its
            // contents unknown, so keep everything until a later launch.
            Err(InstallError::Refresh(_)) => None,
            result => result?,
        };
        if disk.as_ref().map(|patch| &patch.signed) != self.patch.as_ref().map(|patch| &patch.signed) {
            tracing::info!(
                target: "sapphire::patch",
                version = self.version(),
                on_disk = disk.as_ref().map(|patch| patch.manifest.version),
                "the launch stands on a release the disk has left; the next launch clears what it leaves"
            );
            if let Some(disk) = &disk {
                self.stand_behind(disk);
            }
            return Ok(Cleaned::default());
        }
        if let Some(in_use) = in_use
            && !in_use.is_alone().map_err(io_error(&self.root().join(IN_USE)))?
        {
            tracing::info!(
                target: "sapphire::patch",
                version = self.version(),
                "another game is running: a later launch clears what earlier releases left"
            );
            return Ok(Cleaned::default());
        }
        let mut cleaned = Cleaned::default();
        let mut remove = |path: &Path| match fs::remove_file(path) {
            Ok(()) => cleaned.removed += 1,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                let shown = path.display();
                tracing::warn!(target: "sapphire::patch", path = %shown, %error, "an earlier release's file stays");
                cleaned.left += 1;
            }
        };
        let pointer = self.root().join(manifest::FILE_NAME);
        if self.patch.is_none() {
            remove(&pointer);
        }
        // Earlier releases' trials, and what a kill left of a write beside the pointer.
        let root = self.root();
        for entry in fs::read_dir(root).map_err(io_error(root))? {
            let path = entry.map_err(io_error(root))?.path();
            if path
                .extension()
                .is_some_and(|extension| [TRIAL, PART, "tmp"].iter().any(|left| extension == *left))
            {
                remove(&path);
            }
        }
        if self.given_up().is_none_or(|given_up| given_up <= self.version()) {
            remove(&root.join(GIVEN_UP));
        }
        // A group the install holds stays with its release, over the shipped one too (M6 U13b); one only part
        // fetched or deleted goes.
        let keep = self.kept_paths();
        for sub in [PACKS, FILES] {
            let dir = self.root().join(sub);
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(source) => return Err(InstallError::Io { path: dir, source }),
            };
            for entry in entries {
                let path = entry.map_err(|source| InstallError::Io { path: dir.clone(), source })?.path();
                if !keep.contains(&path) {
                    remove(&path);
                }
            }
        }
        tracing::info!(target: "sapphire::patch", version = self.version(), ?cleaned, "launch confirmed");
        Ok(cleaned)
    }

    /// A writer must decide against the release under the lock. Falling back to
    /// shipped content on a read failure could let it overwrite a newer release.
    /// One that stands on the shipped content already takes an unusable patch as none, as
    /// [`Self::confirm_launch`] does: an app update past it, or a lost pack, mustn't refuse the patch that
    /// replaces it. One whose packs or files can't be read is [`InstallError::Unreadable`], which only an install of
    /// a release as new goes past.
    fn refresh(&mut self) -> Result<(), InstallError> {
        let disk = match self.read_patch() {
            Err(InstallError::Refresh(_)) if self.patch.is_none() => None,
            result => result?,
        };
        self.stand_on(disk)
    }

    /// Makes `disk`, just read, the current release, unless it's a newer build's.
    fn stand_on(&mut self, disk: Option<Patch>) -> Result<(), InstallError> {
        if let Some(patch) = &disk
            && patch.manifest.min_app_build > self.app_build
        {
            return Err(InstallError::Refresh(format!(
                "release {} requires app build {}",
                patch.manifest.version, patch.manifest.min_app_build
            )));
        }
        self.patch = disk;
        Ok(())
    }

    /// Reads which release is current from the disk again.
    fn launch_patch(&self) -> Option<Patch> {
        match self.read_patch() {
            Ok(patch) => patch,
            Err(why) => {
                let root = self.root().display();
                tracing::warn!(target: "sapphire::patch", root = %root, %why, "the installed patch isn't used");
                None
            }
        }
    }

    /// The installed patch's release, if there is one and it's usable (see [`Self::current`]).
    fn read_patch(&self) -> Result<Option<Patch>, InstallError> {
        let path = self.root().join(manifest::FILE_NAME);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(InstallError::Io { path, source }),
        };
        self.check_patch(&bytes).map(Some)
    }

    /// The patch whose manifest is `bytes`, if it's usable (see [`Self::current`]): an [`InstallError::Refresh`]
    /// says why it isn't, any other that it couldn't be read.
    fn check_patch(&self, bytes: &[u8]) -> Result<Patch, InstallError> {
        let shipped = &self.layout.shipped_release;
        let patch = Manifest::verify(bytes, &self.trusted()).map_err(|error| {
            InstallError::Refresh(format!("its manifest isn't one this build takes: {error}"))
        })?;
        if patch.version <= shipped.version {
            return Err(InstallError::Refresh(format!(
                "it's release {}, and the app shipped {}",
                patch.version, shipped.version
            )));
        }
        if patch.cook != shipped.cook {
            return Err(InstallError::Refresh(format!(
                "it's the {} cook, and the app's is {}",
                patch.cook, shipped.cook
            )));
        }
        if let Some(path) = shipped.unpatchable_change(&patch) {
            return Err(InstallError::Refresh(format!(
                "{path} isn't what the app shipped, and the simulation reads it"
            )));
        }
        // An optional group the install doesn't hold, or lost a file of, is only not held (M6 U13b).
        let packs = patch
            .packs
            .iter()
            .filter(|pack| !pack.is_optional())
            .map(|pack| (self.pack_location(pack), Placed::Pack(pack)));
        let files = patch.files.iter().map(|file| (self.file_location(file), Placed::File(file)));
        // The release this handle stands on was read through when it was taken: its sizes say it's still there.
        let read_before = self.patch.as_ref().is_some_and(|patch| &*patch.signed == bytes);
        for (location, placed) in packs.chain(files) {
            let Location::Patched(path) = location else { continue };
            // A failed read says nothing of what's there: only an answer retires the patch.
            let usable = if read_before { placed.is_at_size(&path) } else { placed.is_usable(&path) };
            let version = patch.version;
            let usable =
                usable.map_err(|source| InstallError::Unreadable { version, path: path.clone(), source });
            if !usable? {
                return Err(InstallError::Refresh(format!("{} is missing or damaged", path.display())));
            }
        }
        Ok(Patch { manifest: patch, signed: bytes.into() })
    }

    /// The keys a patch starts by: the build's, and those the shipped release names (see [`Self::open`]).
    fn trusted(&self) -> Vec<PublicKey> {
        self.root_keys.iter().chain(&self.layout.shipped_release.successor_keys).copied().collect()
    }

    /// Where any release keeps `pack` ([`Layout::pack_location`]).
    fn pack_location(&self, pack: &ReleasedPack) -> Location {
        self.layout.pack_location(pack)
    }

    /// Where any release keeps `file` ([`Layout::file_location`]).
    fn file_location(&self, file: &ReleasedFile) -> Location {
        self.layout.file_location(file)
    }

    /// Holds the root against another installer or a confirmed launch's cleaning, making it if it isn't there.
    fn lock(&self) -> Result<File, InstallError> {
        for sub in [PACKS, FILES] {
            let dir = self.root().join(sub);
            fs::create_dir_all(&dir).map_err(io_error(&dir))?;
        }
        let path = self.root().join(LOCK);
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io_error(&path))?;
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(InstallError::Busy { dir: self.root().to_owned() }),
            Err(TryLockError::Error(source)) => Err(InstallError::Io { path, source }),
        }
    }
}

/// A pack or a file of a release, as a launch checks the one installed at its place.
enum Placed<'a> {
    Pack(&'a ReleasedPack),
    File(&'a ReleasedFile),
}

impl Placed<'_> {
    /// Whether the one at `path` is there, at its size.
    fn is_at_size(&self, path: &Path) -> io::Result<bool> {
        let size = match self {
            Self::Pack(pack) => pack.size,
            Self::File(file) => file.size,
        };
        match fs::metadata(path) {
            Ok(metadata) => Ok(metadata.len() == size),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// [`Self::is_at_size`], and that a launch can start on it: a pack's header and tables, which its mount and the
    /// next update's check refuse if a byte of them is wrong, or a file whole: the game's documents, KiB of text.
    /// A pack's blocks aren't read, which would be the whole install at every launch: a load checks each it reads.
    fn is_usable(&self, path: &Path) -> io::Result<bool> {
        if !self.is_at_size(path)? {
            return Ok(false);
        }
        let mut file = File::open(path)?;
        match self {
            Self::Pack(pack) => Ok(read_toc(&mut file, pack)?.is_some()),
            Self::File(released) => {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                Ok(*blake3::hash(&bytes).as_bytes() == released.hash)
            }
        }
    }
}

/// What the app shipped and where an installation's root keeps the rest: where any release over it keeps each pack
/// and file, and what it holds.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    /// The release the app shipped with.
    shipped_release: Manifest,
    /// The packs of its optional groups the app carries (M6 U13b): a package may leave a group out.
    shipped_optional: HashSet<String>,
    root: PathBuf,
}

impl Layout {
    /// Where any release keeps `pack`: in the shipped content if the app shipped the same pack under the same
    /// name, else under the root by its header hash.
    pub(crate) fn pack_location(&self, pack: &ReleasedPack) -> Location {
        let shipped = self.shipped_release.pack(&pack.name) == Some(pack)
            && (!pack.is_optional() || self.shipped_optional.contains(&pack.name));
        if shipped {
            Location::Shipped
        } else {
            Location::Patched(self.root.join(pack_path(&pack.header_hash)))
        }
    }

    /// Where any release keeps `file`: as [`Self::pack_location`], by path and blake3.
    fn file_location(&self, file: &ReleasedFile) -> Location {
        if self.shipped_release.file(&file.path) == Some(file) {
            Location::Shipped
        } else {
            Location::Patched(self.root.join(file_path(&file.hash)))
        }
    }

    /// Whether the app shipped `release`'s optional group `name`: it carries a pack of each of its packs' names,
    /// of this release or one before. A patch that changes such a pack places it under the root, and the group is
    /// still the app's: never deleted, so the older copy the app carries never shows through.
    fn ships_group(&self, release: &Manifest, name: &str) -> bool {
        let mut packs = release.group_packs(name).peekable();
        packs.peek().is_some()
            && packs.all(|pack| {
                self.shipped_optional.contains(&pack.name) && self.shipped_release.pack(&pack.name).is_some()
            })
    }

    /// Whether `release`'s optional group `name` is held: it has one, and every pack of it is where the app
    /// shipped it or under the root, as a launch checks a release's required packs ([`Placed::is_usable`]). One that
    /// can't be read now is held if it's there at its size, so a read that fails for a moment doesn't lose it.
    fn holds(&self, release: &Manifest, name: &str) -> bool {
        let mut packs = release.group_packs(name).peekable();
        packs.peek().is_some()
            && packs.all(|pack| match self.pack_location(pack) {
                Location::Shipped => true,
                Location::Patched(path) => {
                    let placed = Placed::Pack(pack);
                    placed.is_usable(&path).unwrap_or_else(|_| placed.is_at_size(&path).unwrap_or(false))
                }
            })
    }

    /// The optional groups of `release` that are held.
    fn held_groups(&self, release: &Manifest) -> Vec<String> {
        release
            .groups()
            .into_iter()
            .map(|group| group.name)
            .filter(|name| self.holds(release, name))
            .collect()
    }

    /// [`Installation::bytes_to_install`]: `next`'s required packs and files, and the packs of `groups`, not in
    /// place.
    pub(crate) fn bytes_to_install(&self, next: &Manifest, groups: &[String]) -> u64 {
        let packs = next
            .packs
            .iter()
            .filter(|pack| pack.group.as_ref().is_none_or(|group| groups.contains(group)))
            .map(|pack| (self.pack_location(pack), pack.size));
        let files = next.files.iter().map(|file| (self.file_location(file), file.size));
        not_in_place(packs.chain(files))
    }

    /// [`Installation::group_bytes_to_install`]: the packs of `release`'s group `name` not in place.
    pub(crate) fn group_bytes_to_install(&self, release: &Manifest, name: &str) -> u64 {
        not_in_place(release.group_packs(name).map(|pack| (self.pack_location(pack), pack.size)))
    }
}

/// The bytes of those of `placed` not in place under the root.
fn not_in_place(placed: impl Iterator<Item = (Location, u64)>) -> u64 {
    let mut seen = HashSet::new();
    placed
        .filter_map(|(location, size)| {
            let Location::Patched(path) = location else { return None };
            (!at_size(&path, size) && seen.insert(path)).then_some(size)
        })
        .sum()
}

fn at_size(path: &Path, size: u64) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() == size)
}

/// The estimate credits complete destinations. If verification later finds
/// corruption at the expected length, reserve the replacement before writing.
struct Budget<'a> {
    version: u64,
    group: Option<&'a str>,
    needed: u64,
    written: u64,
}

impl Budget<'_> {
    fn check(&self, root: &Path, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        let packs = root.join(PACKS);
        let needed = self.needed.saturating_sub(self.written);
        let free_space = |steps: &mut dyn InstallSteps| {
            steps.free_space(&packs).map_err(|source| InstallError::Io { path: packs.clone(), source })
        };
        let mut free = free_space(steps)?;
        if needed.saturating_add(DISK_RESERVE) > free {
            // A killed writer couldn't run its cleanup. Only the installer
            // holding this root's lock may reclaim those partial files.
            for dir in [PACKS, FILES] {
                let dir = root.join(dir);
                let entries =
                    fs::read_dir(&dir).map_err(|source| InstallError::Io { path: dir.clone(), source })?;
                for entry in entries {
                    let path = entry.map_err(|source| InstallError::Io { path: dir.clone(), source })?.path();
                    if path.extension().is_some_and(|ext| ext == PART) {
                        steps.remove(&path).map_err(|source| InstallError::Io { path, source })?;
                    }
                }
            }
            free = free_space(steps)?;
        }
        if needed.saturating_add(DISK_RESERVE) > free {
            return Err(match self.group {
                Some(group) => InstallError::NoRoomForGroup { group: group.to_owned(), needed, free },
                None => InstallError::NoRoom { version: self.version, needed, free },
            });
        }
        Ok(())
    }
}

/// Copy the path only on failure, including for writes issued once per block.
fn io_error(path: &Path) -> impl FnOnce(io::Error) -> InstallError + '_ {
    move |source| InstallError::Io { path: path.to_owned(), source }
}

/// Declared before opening the file so it is closed before cleanup on error.
struct PartialFile(PathBuf);

impl Drop for PartialFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Clears what was staged once it's installed, or was already. A failure here leaves the install as it is:
/// a staging that still names the current release is cleared by the next install or download.
fn clear(staging: &Staging, steps: &mut impl InstallSteps) {
    if let Err(error) = staging.clear_with(|path| steps.remove(path)) {
        tracing::warn!(target: "sapphire::patch", %error, "the staging stays until the next install");
    }
}

/// Open packs, shipped and installed under the root, so reading a pack's blocks one by one doesn't open it each
/// time.
struct PackReaders<S: Shipped> {
    shipped: HashMap<String, S::File>,
    patched: HashMap<PathBuf, File>,
}

impl<S: Shipped> Default for PackReaders<S> {
    fn default() -> Self {
        Self { shipped: HashMap::new(), patched: HashMap::new() }
    }
}

impl<S: Shipped> PackReaders<S> {
    /// `len` bytes of `pack` from `offset`, wherever `location` says it is: fewer only where it ends.
    fn read_at(
        &mut self,
        installation: &Installation<S>,
        location: &Location,
        pack: &ReleasedPack,
        offset: u64,
        len: usize,
    ) -> io::Result<Vec<u8>> {
        match location {
            Location::Shipped => {
                let file = match self.shipped.entry(pack.name.clone()) {
                    Entry::Occupied(open) => open.into_mut(),
                    Entry::Vacant(vacant) => {
                        vacant.insert(installation.shipped.open(&pack::file_name(&pack.name))?)
                    }
                };
                file.read_at(offset, len)
            }
            Location::Patched(path) => {
                let file = match self.patched.entry(path.clone()) {
                    Entry::Occupied(open) => open.into_mut(),
                    Entry::Vacant(vacant) => vacant.insert(File::open(path)?),
                };
                read_at(file, offset, len)
            }
        }
    }
}

/// `len` bytes of `file` from `offset`: fewer only where it ends.
fn read_at(file: &mut File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::with_capacity(len);
    file.take(len as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Removes the part at `part`, if there is one: a killed install's, or a failed clone's.
fn remove_part(part: &Path) -> Result<(), InstallError> {
    match fs::remove_file(part) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            Err(InstallError::Io { path: part.to_owned(), source })
        }
        _ => Ok(()),
    }
}

/// What an install assembles a release's packs and files from: the current release's, and what's staged.
struct Assembler<'a, S: Shipped> {
    installation: &'a Installation<S>,
    installed: &'a Installed,
    staging: &'a Staging,
    budget: Budget<'a>,
    readers: PackReaders<S>,
    /// Whether a part may still be cloned: off for the rest of the install once a clone failed for a reason other
    /// than the disk's (M6 K2b), so it warns once and assembles from then on.
    clones: bool,
    /// Whether a manifest's full flush commits what's made (M6 K2d): a release's install whose parts and files are on
    /// the manifest's device, so they take [`InstallSteps::sync_part`]; not a group's, nor one whose `packs` or `files`
    /// directory is on another device, whose parts take the full flush ([`ReplaceSteps::sync_temp`]).
    committed: bool,
}

impl<S: Shipped> Assembler<'_, S> {
    /// Flushes a part or a file made for `target`: for the manifest's flush to persist if one commits it, else whole.
    ///
    /// A target the current release names takes the full flush however it's committed (M6 K2d): a pack of a group it
    /// doesn't hold, which the new release makes required as it was, say. A launch reads the current release's packs
    /// and files as held without reading a pack's blocks ([`Placed::is_usable`]), so a power cut before the manifest's
    /// flush mustn't leave one there whole in size and torn in its bytes.
    fn sync(&self, part: &File, target: &Path, steps: &mut impl InstallSteps) -> io::Result<()> {
        if self.committed && !self.named(target) { steps.sync_part(part) } else { steps.sync_temp(part) }
    }

    /// Whether a pack of the current release is at `target`, checked whole when it was installed: a required one, or
    /// one of a group the install holds.
    fn in_place(&self, target: &Path) -> bool {
        let installation = self.installation;
        installation.current().packs.iter().any(|kept| {
            self.installed.holds_pack(kept)
                && installation.pack_location(kept) == Location::Patched(target.to_owned())
        })
    }

    /// Checks a file at the place of the new release's `pack` of a group the install doesn't hold (M6 K2d), and
    /// removes it unless it's whole: a part a power cut tore before another install's commit, say, which this release
    /// would count as its group's without reading its blocks ([`Layout::holds`]). One a current pack is
    /// ([`Self::in_place`]) was checked whole at its install. There's almost never a file there, so it costs nothing.
    fn unheld(&self, pack: &ReleasedPack, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        let Location::Patched(target) = self.installation.pack_location(pack) else { return Ok(()) };
        if !target.exists() || self.in_place(&target) {
            return Ok(());
        }
        // One that can't be read goes as well: left there it would count as held, and refusing the install for it
        // would refuse every later one where the storage goes on failing.
        let whole = verify_pack(&target, pack, None).unwrap_or_else(|error| {
            tracing::warn!(target: "sapphire::patch", pack = pack.name, %error, "a pack of a group not held can't be read");
            false
        });
        if whole {
            return Ok(());
        }
        tracing::warn!(target: "sapphire::patch", pack = pack.name, "a pack of a group not held isn't whole; removed");
        steps.remove(&target).map_err(|source| InstallError::Io { path: target, source })
    }

    /// Whether any pack or file of the current release, of any group, held or not, is at `target`.
    fn named(&self, target: &Path) -> bool {
        let installation = self.installation;
        let current = installation.current();
        let at = |location: Location| location == Location::Patched(target.to_owned());
        current.packs.iter().any(|pack| at(installation.pack_location(pack)))
            || current.files.iter().any(|file| at(installation.file_location(file)))
    }

    /// Puts the new release's `pack` in place, unless it's shipped or installed already: assembled beside its
    /// place (`<hash>.spack.part`) from its tables and its blocks, flushed, verified whole, and renamed into it.
    fn pack(&mut self, pack: &ReleasedPack, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        let installation = self.installation;
        let Location::Patched(target) = installation.pack_location(pack) else { return Ok(()) };
        if self.in_place(&target) {
            return Ok(());
        }
        // A killed install's, or an earlier release's: kept if it's whole, else made again.
        if target.exists() {
            let whole = verify_pack(&target, pack, None).unwrap_or_else(|error| {
                tracing::warn!(target: "sapphire::patch", pack = pack.name, %error, "a pack in place can't be read; made again");
                false
            });
            if whole {
                return Ok(());
            }
            if at_size(&target, pack.size) {
                self.budget.needed += pack.size;
                self.budget.check(installation.root(), steps)?;
            }
        }

        let (tables, toc) = self.tables(pack)?;
        let partial = PartialFile(target.with_added_extension(PART));
        let part = &partial.0;
        // A killed install's: assembly truncates it, and a clone can't be made over it.
        remove_part(part)?;
        let cloned = match self.base(pack, &toc).filter(|_| self.clones) {
            Some(base) => match steps.clone_file(&base.path, part) {
                Ok(()) => Some(base),
                // A clone only spares writes: whatever stops it, the part is assembled whole instead.
                Err(error) => {
                    if error.kind() != io::ErrorKind::Unsupported {
                        tracing::warn!(target: "sapphire::patch", pack = pack.name, %error,
                            "a part couldn't be cloned; this install assembles its parts whole");
                        self.clones = false;
                    }
                    remove_part(part)?;
                    None
                }
            },
            None => None,
        };
        let (written, file) = match &cloned {
            Some(base) => self.write_over(part, pack, &tables, &toc, base, steps)?,
            None => self.assemble(part, pack, &tables, &toc, steps)?,
        };
        self.sync(&file, &target, steps).map_err(io_error(part))?;
        drop(file);
        tracing::debug!(
            target: "sapphire::patch",
            pack = pack.name,
            cloned = cloned.is_some(),
            written,
            size = pack.size,
            "a pack's part is written"
        );
        let kept = cloned.map(|base| base.blocks);
        if !verify_pack(part, pack, kept.as_ref()).map_err(io_error(part))? {
            // The staged blocks were checked, so a kept one is wrong.
            installation.suspect();
            return Err(InstallError::NotWhole { pack: pack.name.clone() });
        }
        steps.rename(part, &target).map_err(io_error(&target))?;
        self.budget.written += pack.size;
        Ok(())
    }

    /// Assembles `pack` whole into a new file at `part`: its tables, then each block, kept ones read from the
    /// current release's packs and fetched ones from the staging ([`Self::block`]), with the zeros between them, in
    /// runs ([`Runs`]). Returns the bytes written, all of them, and the file, for the caller to flush.
    fn assemble(
        &mut self,
        part: &Path,
        pack: &ReleasedPack,
        tables: &[u8],
        toc: &Toc,
        steps: &mut impl InstallSteps,
    ) -> Result<(u64, File), InstallError> {
        let part_error = |source| InstallError::Io { path: part.to_owned(), source };
        let mut made = File::create(part).map_err(part_error)?;
        let file = &mut made;
        let mut runs = Runs::default();
        runs.put(file, 0, tables, steps).map_err(part_error)?;
        let mut at = tables.len() as u64;
        for entry in toc.entries() {
            for block in toc.blocks(entry) {
                let padding = block.offset.checked_sub(at).filter(|padding| *padding < 16);
                let Some(padding) = padding else {
                    return Err(InstallError::NotWhole { pack: pack.name.clone() });
                };
                runs.zeros(file, at, padding, steps).map_err(part_error)?;
                let bytes = self.block(block)?;
                runs.put(file, block.offset, &bytes, steps).map_err(part_error)?;
                at = block.range().end;
            }
        }
        if at != pack.size {
            return Err(InstallError::NotWhole { pack: pack.name.clone() });
        }
        runs.write(file, steps).map_err(part_error)?;
        Ok((at, made))
    }

    /// Makes the clone of `base`'s part at `part` into `pack` (M6 K2b): writes its tables, each block `base`
    /// doesn't hold at the same offset (from the current release's packs or the staging, [`Self::block`]) and
    /// the zeros before it, and the zeros between kept blocks where `base` had a block; then cuts or extends it to
    /// its size. A block `base` holds at the same offset, by the same hash and length, is left as the clone has it.
    /// Returns the bytes written, and the file, for the caller to flush.
    ///
    /// The writes go out in runs ([`Runs`], M6 K2d), and the clone is cut first at the end of the last block it
    /// keeps, so what follows is written past its end rather than over blocks it shares: an edit that changes a
    /// block's stored length moves every block after it, and over the budget district's touched part (85.5 MB,
    /// 48.3 MB of it moved) its 1,829 writes over shared blocks took 132 ms, and its 51 runs 3 ms.
    fn write_over(
        &mut self,
        part: &Path,
        pack: &ReleasedPack,
        tables: &[u8],
        toc: &Toc,
        base: &Base,
        steps: &mut impl InstallSteps,
    ) -> Result<(u64, File), InstallError> {
        let part_error = |source| InstallError::Io { path: part.to_owned(), source };
        let mut made = OpenOptions::new().write(true).open(part).map_err(part_error)?;
        let file = &mut made;
        // Everything from the end of the last block the clone keeps on is written.
        let tail = toc
            .entries()
            .iter()
            .flat_map(|entry| toc.blocks(entry))
            .filter(|block| base.holds(block))
            .map(|block| block.range().end)
            .max();
        if let Some(tail) = tail {
            file.set_len(tail).map_err(part_error)?;
        }
        let mut runs = Runs::default();
        runs.put(file, 0, tables, steps).map_err(part_error)?;
        let mut written = tables.len() as u64;
        // Whether what lies before `at` is as `pack` has it in the clone already: the tables are written, so not
        // at first.
        let (mut at, mut kept_before) = (tables.len() as u64, false);
        for entry in toc.entries() {
            for block in toc.blocks(entry) {
                let padding = block.offset.checked_sub(at).filter(|padding| *padding < 16);
                let Some(padding) = padding else {
                    return Err(InstallError::NotWhole { pack: pack.name.clone() });
                };
                let kept = base.holds(block);
                // Between two kept blocks with nothing of `base`'s between them, `base`'s own zeros.
                let zeros_kept = kept && kept_before && base.blocks.range(at..block.offset).next().is_none();
                if !zeros_kept {
                    runs.zeros(file, at, padding, steps).map_err(part_error)?;
                    written += padding;
                }
                if !kept {
                    let bytes = self.block(block)?;
                    runs.put(file, block.offset, &bytes, steps).map_err(part_error)?;
                    written += bytes.len() as u64;
                }
                (at, kept_before) = (block.range().end, kept);
            }
        }
        if at != pack.size {
            return Err(InstallError::NotWhole { pack: pack.name.clone() });
        }
        runs.write(file, steps).map_err(part_error)?;
        file.set_len(pack.size).map_err(part_error)?;
        Ok((written, made))
    }

    /// The current release's part `pack` replaces, to clone it from (M6 K2b): its pack of the same name, required or
    /// of a group the install holds, if it's a plain file on the device and holds at least one of `toc`'s blocks at
    /// the same offset, by the same hash and length. Its blocks come from its own tables, checked against the
    /// current manifest's header hash.
    fn base(&mut self, pack: &ReleasedPack, toc: &Toc) -> Option<Base> {
        let installation = self.installation;
        let current = installation.current().pack(&pack.name)?;
        if !self.installed.holds_pack(current) {
            return None;
        }
        let location = installation.pack_location(current);
        let path = match &location {
            Location::Shipped => installation.shipped.local_path(&pack::file_name(&current.name))?,
            Location::Patched(path) => path.clone(),
        };
        // A file cut short would clone short, and its kept blocks come back as zeros nobody reads back.
        if fs::metadata(&path).ok()?.len() != current.size {
            return None;
        }
        let (_, base_toc) = self.read_tables(current, &location)?;
        let blocks: BTreeMap<u64, ([u8; 32], u32)> = base_toc
            .entries()
            .iter()
            .flat_map(|entry| base_toc.blocks(entry))
            .map(|block| (block.offset, (block.hash, block.stored_len)))
            .collect();
        let base = Base { path, blocks };
        let any_kept =
            toc.entries().iter().flat_map(|entry| toc.blocks(entry)).any(|block| base.holds(block));
        any_kept.then_some(base)
    }

    /// `held`'s tables, where `location` says it is, checked against its header hash: `None` if they can't be read
    /// or don't check.
    fn read_tables(&mut self, held: &ReleasedPack, location: &Location) -> Option<(Vec<u8>, Toc)> {
        let installation = self.installation;
        let mut read = |len: usize| self.readers.read_at(installation, location, held, 0, len).ok();
        let data_offset = read(HEADER_LEN)
            .and_then(|header| usize::try_from(PackHeader::read(&header).ok()?.data_offset).ok())?;
        let tables = read(data_offset)?;
        let toc = table(held, &tables)?;
        Some((tables, toc))
    }

    /// Puts the new release's `file` in place, unless it's shipped or installed already, as [`Self::pack`] does.
    fn file(&mut self, file: &ReleasedFile, steps: &mut impl InstallSteps) -> Result<(), InstallError> {
        let installation = self.installation;
        let Location::Patched(target) = installation.file_location(file) else { return Ok(()) };
        let whole =
            |bytes: &[u8]| bytes.len() as u64 == file.size && *blake3::hash(bytes).as_bytes() == file.hash;
        match fs::read(&target) {
            Ok(bytes) if whole(&bytes) => return Ok(()),
            Ok(bytes) if bytes.len() as u64 == file.size => {
                self.budget.needed += file.size;
                self.budget.check(installation.root(), steps)?;
            }
            Ok(_) => {}
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(target: "sapphire::patch", path = file.path, %error, "a file in place can't be read; made again");
                }
            }
        }
        let bytes = self.file_bytes(file).filter(|bytes| whole(bytes)).ok_or_else(|| {
            InstallError::Unavailable { what: format!("{} ({} bytes)", file.path, file.size) }
        })?;
        let partial = PartialFile(target.with_added_extension(PART));
        let part = &partial.0;
        let mut written = File::create(part).map_err(io_error(part))?;
        steps.write_temp(&mut written, &bytes).map_err(io_error(part))?;
        self.sync(&written, &target, steps).map_err(io_error(part))?;
        drop(written);
        if !fs::read(part).is_ok_and(|bytes| whole(&bytes)) {
            return Err(InstallError::Unavailable { what: file.path.clone() });
        }
        steps.rename(part, &target).map_err(io_error(&target))?;
        self.budget.written += file.size;
        Ok(())
    }

    /// A pack's tables, the bytes before its data: from a current pack of the same header hash, or staged.
    fn tables(&mut self, pack: &ReleasedPack) -> Result<(Vec<u8>, Toc), InstallError> {
        let installation = self.installation;
        let current = installation.current();
        let same = current.packs.iter().find(|held| {
            self.installed.holds_pack(held) && held.header_hash == pack.header_hash && held.size == pack.size
        });
        if let Some(held) = same
            && let Some(read) = self.read_tables(held, &installation.pack_location(held))
        {
            return Ok(read);
        }
        let path = self.staging.table_path(&pack.header_hash);
        let staged = self.staging.read_checked(&path, |bytes| table(pack, bytes))?;
        staged.ok_or_else(|| InstallError::Unavailable { what: format!("the tables of pack {}", pack.name) })
    }

    /// A block's stored bytes: from the current release's packs, or staged and checked against its hash.
    ///
    /// One read from the current release isn't hashed here (M6 K2d): the part's read-back hashes it where it was
    /// written ([`verify_pack`]), so a pack that lost it fails the part ([`InstallError::NotWhole`]) as a check here
    /// would have ([`InstallError::Unavailable`]: the download planned it as held, so nothing staged it). Hashing it
    /// twice was a quarter of the budget district's install, 25 ms of 48.3 MB. A staged one is hashed: one that
    /// fails goes, so the next download fetches it again.
    fn block(&mut self, block: &Block) -> Result<Vec<u8>, InstallError> {
        let hash = &block.hash;
        if let Some(kept) = self.installed.block(hash) {
            let installation = self.installation;
            let current = installation.current();
            if let Some(pack) = current.pack(&kept.pack) {
                let location = installation.pack_location(pack);
                let len = (kept.range.end - kept.range.start) as usize;
                let bytes = self.readers.read_at(installation, &location, pack, kept.range.start, len);
                if let Ok(bytes) = bytes
                    && bytes.len() == block.stored_len as usize
                {
                    return Ok(bytes);
                }
                // The download planned it as held, so nothing staged it.
                installation.suspect();
            }
        }
        let hashes_to = |bytes: &[u8]| blake3::hash(bytes).as_bytes() == hash;
        let path = self.staging.block_path(hash);
        let staged = self.staging.read_checked(&path, |bytes| hashes_to(bytes).then_some(()))?;
        staged.map(|(bytes, ())| bytes).ok_or_else(|| InstallError::Unavailable {
            what: format!("block {}", blake3::Hash::from_bytes(*hash).to_hex()),
        })
    }

    /// A file's bytes: from the current release, if it holds the same bytes anywhere, or staged.
    fn file_bytes(&self, file: &ReleasedFile) -> Option<Vec<u8>> {
        let installation = self.installation;
        let current = installation.current();
        if let Some(held) = current.files.iter().find(|held| held.hash == file.hash) {
            let bytes = match installation.file_location(held) {
                Location::Shipped => installation.shipped.read(&held.path).ok(),
                Location::Patched(path) => fs::read(path).ok(),
            };
            if bytes.is_some() {
                return bytes;
            }
        }
        fs::read(self.staging.file_path(&file.hash)).ok()
    }
}

/// The most bytes a part's writes gather before they go out ([`Runs`], M6 K2d): any size from 256 KiB to 4 MiB
/// wrote the budget district's 48.3 MB in 3 to 5 ms.
const RUN: usize = 1 << 20;

/// A part's writes gathered into runs (M6 K2d): bytes that follow the last ones go out with them, in one write of up
/// to [`RUN`] bytes (or alone, for one put longer than that: a big pack's tables), not one a block. A write into a
/// clone's shared blocks costs the filesystem a copy-on-write of its own, so a block a write was 70 µs of APFS's time.
#[derive(Default)]
struct Runs {
    /// Where the gathered bytes go.
    at: u64,
    bytes: Vec<u8>,
}

impl Runs {
    /// Gathers `bytes` for `offset`, writing what's gathered first if they don't follow it or would make it too long.
    fn put(
        &mut self,
        file: &mut File,
        offset: u64,
        bytes: &[u8],
        steps: &mut impl InstallSteps,
    ) -> io::Result<()> {
        let follows = offset == self.at + self.bytes.len() as u64;
        if !self.bytes.is_empty() && (!follows || self.bytes.len() + bytes.len() > RUN) {
            self.write(file, steps)?;
        }
        if self.bytes.is_empty() {
            self.at = offset;
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    /// Gathers `len` zeros for `offset`: a block's alignment, under 16 bytes.
    fn zeros(
        &mut self,
        file: &mut File,
        offset: u64,
        len: u64,
        steps: &mut impl InstallSteps,
    ) -> io::Result<()> {
        if len == 0 {
            return Ok(());
        }
        self.put(file, offset, &[0; 16][..len as usize], steps)
    }

    /// Writes what's gathered.
    fn write(&mut self, file: &mut File, steps: &mut impl InstallSteps) -> io::Result<()> {
        if self.bytes.is_empty() {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.at))?;
        steps.write_temp(file, &self.bytes)?;
        self.bytes.clear();
        Ok(())
    }
}

/// The current release's part a new one is cloned from (M6 K2b, [`Assembler::base`]): its file, and its blocks by
/// offset, with their hashes and stored lengths, from its own checked tables.
struct Base {
    path: PathBuf,
    blocks: BTreeMap<u64, ([u8; 32], u32)>,
}

impl Base {
    /// Whether it holds `block` where a pack puts it: at its offset, by its hash and stored length.
    fn holds(&self, block: &Block) -> bool {
        self.blocks.get(&block.offset) == Some(&(block.hash, block.stored_len))
    }
}

/// The table of contents of `file`, if it's `pack`'s: its length, its header by the hash the release names, and its
/// table by the header's hash of it.
fn read_toc(file: &mut File, pack: &ReleasedPack) -> io::Result<Option<Toc>> {
    if file.metadata()?.len() != pack.size {
        return Ok(None);
    }
    let header = read_at(file, 0, HEADER_LEN)?;
    let Some(header) = PackHeader::read(&header).ok().filter(|header| header.hash() == pack.header_hash)
    else {
        return Ok(None);
    };
    let toc_range = header.toc_range();
    let Ok(toc_len) = usize::try_from(toc_range.end - toc_range.start) else { return Ok(None) };
    let bytes = read_at(file, toc_range.start, toc_len)?;
    Ok(Toc::read(header, &bytes, pack.size).ok())
}

/// Whether the file at `path` is `pack` whole: its length and header hash, its table of contents, and every
/// block's stored bytes by their hash. Every byte a reader uses, so a pack that passes reads as the release
/// built it.
///
/// A part cloned from the current one (M6 K2b) passes `kept`, the clone's blocks by offset, and its blocks held
/// there by the same hash and length aren't read: the clone's source vouches for them, a part the app shipped or one
/// read back whole at its own install, its table checked against its release's header hash, and the clone shares
/// its very blocks on the disk. What the install wrote is read back.
fn verify_pack(
    path: &Path,
    pack: &ReleasedPack,
    kept: Option<&BTreeMap<u64, ([u8; 32], u32)>>,
) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let Some(toc) = read_toc(&mut file, pack)? else { return Ok(false) };
    // The checked table lists blocks in file order. Seek only over padding or kept blocks.
    let mut bytes = Vec::new();
    let mut at = toc.header().data_offset;
    for entry in toc.entries() {
        for block in toc.blocks(entry) {
            if kept.is_some_and(|kept| kept.get(&block.offset) == Some(&(block.hash, block.stored_len))) {
                continue;
            }
            if block.offset != at {
                file.seek(SeekFrom::Start(block.offset))?;
            }
            bytes.clear();
            file.by_ref().take(u64::from(block.stored_len)).read_to_end(&mut bytes)?;
            if bytes.len() != block.stored_len as usize || blake3::hash(&bytes).as_bytes() != &block.hash {
                return Ok(false);
            }
            at = block.range().end;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    /// A network disk refuses a shared lock on a file that isn't open to read.
    #[test]
    fn a_shared_lock_is_asked_on_a_file_open_to_read() {
        let root = std::env::temp_dir().join(format!("sapphire_patch-in-use-{}", std::process::id()));
        fs::create_dir_all(&root).expect("makes the root");
        let in_use = InUse::take(&root).expect("takes it").expect("there's a root");
        let read = (&in_use.0).read(&mut [0]);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(read.expect("reads"), 0);
    }
}
