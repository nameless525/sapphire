//! Patches (M4 P2 and P3, m4-plan §3 "What a patch moves", "What's signed" and "HTTP"): what a new release
//! lacks, fetched by hash from a static host, checked before it's kept, and resumed after a kill; then
//! installed beside the current release and switched to by one durable rename.
//!
//! # What a download does
//!
//! A [`Download`] runs on a thread of its own (`patcher`) and goes through three phases ([`Phase`]):
//!
//! 1. **Checking:** it fetches the host's `release.smanifest`, capped at the most a manifest may be and tried
//!    as [`Request::checking`] says (a boot tries it once, [`Retries::ONCE`]), and asks the installed release
//!    to take it as its successor ([`Manifest::accept_successor`]): signed by a key the installed release
//!    names, newer, unexpired at the caller's clock, for this app build and cook. One that isn't is refused
//!    before anything else is fetched. The same version as the installed one is
//!    [`Outcome::UpToDate`]. The new release must leave every file a patch may not change as it was
//!    ([`Plan::new`]).
//! 2. **Reading:** each pack the install doesn't hold by header hash is a changed pack, and its tables (the
//!    header and table of contents, the bytes before its data) come by range request, each checked against
//!    the hash the manifest names.
//! 3. **Fetching:** with room for it ([`Request::room`]), each changed file outside the packs, whole, and
//!    each block of a changed pack whose hash no installed pack holds, once per hash ([`Plan::blocks`]).
//!    Blocks that lie next to each other in one pack go in one range request of up to 1 MiB, the alignment
//!    padding between them included (at most 15 bytes a block); each block's blake3 is checked before it's
//!    written.
//!
//! So a patch moves exactly the new manifest, the changed packs' tables, the blocks whose hashes are new
//! (and the padding between neighbours), and the changed files: exit test 2's count. Every read is capped
//! at the size the manifest or a table gives, so a host can't make the patcher read or keep more.
//!
//! # A host that misbehaves
//!
//! A dropped connection, a short or long body, wrong bytes, an ignored `Range`, a stall and a body that comes
//! slower than [`Timeouts::min_rate`] each fail the request they hit ([`FetchError`]). Failed requests are
//! tried again, with a wait that doubles ([`Request::retries`]; the manifest as [`Request::checking`] says);
//! blocks that arrived whole and right before a failure are kept. An item still failing after its attempts stops the download with [`DownloadError::Host`],
//! naming it, and what was kept stays for the next run. Nothing the host sends is trusted without its hash or signature,
//! and nothing it sends can panic the patcher.
//!
//! # Staging, and resuming
//!
//! A download stages what it fetches in a directory of its own ([`Staging`], which has the layout): the
//! accepted manifest, written durably (`sapphire_platform::durable_replace`), and every table, block and
//! file under its hash. That is the whole of its state. Nothing there is trusted for being there: the
//! manifest is accepted again on every run, from the host, and each staged file is hashed before it
//! counts, so a kill at any moment, mid-write included, leaves at worst a file that's fetched again. A
//! killed or cancelled download started again fetches nothing it had already checked and written.
//!
//! # Progress and cancelling
//!
//! [`Download::progress`] reads atomics, never a lock, so a boot screen can ask every frame:
//! the phase, the bytes checked and kept so far and the bytes the download moves in all, staged ones
//! included, so a resumed download starts part way. [`Download::cancel`] stops it at its next read; a
//! stalled read ends at its timeout. Dropping a [`Download`] cancels it without waiting. A [`Watch`] asks the same of
//! a download another thread holds, one that installs what it staged the moment it stops (M6 K2b).
//!
//! # Transport
//!
//! [`Transport`] is the one thing that speaks HTTP, so another client can slot in (m4-plan §3's undo:
//! `reqwest`). [`HttpTransport`] is `ureq` 3, blocking, on `rustls` with the `ring` provider. It trusts
//! the OS's verifier everywhere but Android, where it trusts Mozilla's roots, compiled in ([`Roots`]).
//! Integrity never rests on TLS: the signed manifest and every block's hash carry it. Still, nothing goes out
//! in the clear: a host is `https://`, its redirects stay there, and plain `http://` reaches only this
//! machine, for tests and `xtask patch serve` ([`HttpTransport::new`]).
//!
//! # Installing
//!
//! An [`Installation`] is an app's content: what it shipped with ([`Shipped`]: a directory, or an APK's
//! assets), read-only, and the patches installed over it in a directory of its own, the root, laid out as a
//! host is:
//!
//! ```text
//! <root>/release.smanifest            the current release, as signed: the one name that switches releases
//! <root>/packs/<header hash>.spack    each pack the app didn't ship, by its header hash in hex
//! <root>/files/<blake3>               each file outside the packs the app didn't ship, by its blake3 in hex
//! <root>/<blake3>.trial               a release that hasn't stood yet, by its signed manifest's blake3 in hex
//! <root>/given-up                     the last release given up
//! <root>/suspect                      something installed didn't load or verify: the next launch looks
//! <root>/lock                         held while an install, a start's count or a confirmed launch's cleaning runs
//! <root>/in-use                       held shared by each running game ([`InUse`])
//! ```
//!
//! A release's pack lives where the app shipped it if the app shipped the same pack under the same name
//! ([`Location::Shipped`]), else under the root by its hash ([`Location::Patched`]); files likewise.
//!
//! [`Installation::install`] takes what a download staged. It holds the staging, so a download can't run
//! beside it, and accepts the staged manifest again as the current release's successor: nothing staged is
//! trusted for being there. Each new pack is assembled beside the current ones (`<hash>.spack.part`), from
//! its tables and blocks, each kept block read from the current release's packs and each fetched one from
//! the staging, checked by its hash as it's read; then flushed, read back whole (its length, header hash, table
//! and every block's hash), and renamed to its hash. Files go the same way. A block read from the current release
//! is hashed only at the read-back (M6 K2d), which checks the same bytes where they landed, and the writes go out
//! in runs of about a MiB, not one a block.
//!
//! **A part by clone** (M6 K2b): where the current release has a pack of the same name, a plain file on a disk that
//! clones (APFS on macOS and iOS; Btrfs, XFS or bcachefs on Linux and Android), holding some of the new part's blocks
//! at the same offsets by the same hashes, the new part starts as a copy-on-write clone of it
//! ([`InstallSteps::clone_file`]). It's cut at the end of the last block it keeps at its offset (M6 K2d), its tables,
//! the blocks that differ and the zeros between them are written, what follows the cut past its end, then it's cut or
//! grown to its size, flushed and renamed as above. Its read-back reads every hashed byte it wrote, length, header
//! hash, table and those blocks; the kept ones are vouched for by the clone's source: a part the app shipped, or one
//! read back whole at its own install, its table checked against the current release's header hash. An edit that keeps
//! each block's stored length writes those blocks alone; one that changes a block's stored length, as a texture
//! encoded again does, moves every block after it in its part, and those are written too (48.3 MB of the budget
//! district's 85.5 MB part, for one texture and its levels). Where the disk can't clone, or a
//! clone fails for any other reason (a sandbox's refusal: warned of once, and no more clones in that install), the part
//! is assembled whole as before. Once every one is in place and its directory flushed, the new manifest replaces
//! `<root>/release.smanifest` through `sapphire_platform::durable_replace`: that one rename switches releases. The
//! staging is cleared after it.
//!
//! **One full flush commits** (M6 K2d): each part, file and directory is flushed only to the disk
//! ([`InstallSteps::sync_part`], `sapphire_platform::sync_for_commit`), and the manifest's own full flush, before its
//! rename, persists them all: on macOS and iOS the parts take `fsync` and the manifest's temp `F_FULLFSYNC`, which
//! drains the drive's cache of everything `fsync`ed before it (fcntl(2)); elsewhere every flush is already the full
//! one. So a power cut that keeps the rename keeps every byte it names, as when each part took its own full flush.
//! What a power cut before the commit leaves can be torn, where each part used to be whole: the next install checks
//! any it finds whole, as it does a killed install's, and makes it again if it isn't. A part at a path the current
//! release names (a pack of a group it doesn't hold, made required unchanged) takes the full flush still, since a
//! launch doesn't read their blocks; so does every part when the `packs` or `files` directory is on another
//! device than the manifest ([`InstallSteps::same_device`]). A file at the place of a pack of a group the new release
//! has and the install doesn't hold is checked whole before the commit and removed if it isn't, so the release never
//! counts a torn one as its group's. A group's install has no manifest to commit it, so its parts keep the full flush.
//!
//! **A kill at any step** leaves exactly one whole release to start on. Before the rename, the manifest still
//! names the current release, whose packs nothing touched: the new ones are under other names, a clone's writes
//! go to the clone's own blocks, never its source's, and a part is renamed into place only once it's whole and
//! flushed. After it, it
//! names the new one, every byte of which was in place and flushed first. A killed install's leftovers are
//! checked whole before they're used, or made again. [`Installation::open`] starts on the installed patch only
//! if it's newer than what the app shipped, of the same cook, leaves what the simulation reads as the app
//! shipped it, and has every pack and file it installed at its size, with each pack's header and tables and each file
//! as the release names them; else on the shipped release. So an app update past a patch starts on its own content,
//! and so does a patch that lost a file, or one whose pack rotted where a mount would refuse it. A read that fails
//! starts the app on the shipped release too, but never retires the patch: a later launch may read it. Only an install
//! of the same release or a later one replaces it, its unreadable parts made again. Where the manifest itself can't be
//! read, its version isn't known, and nothing is installed over what may be a newer release. An optional group's pack
//! that can't be read stops no update: what one needs of it is fetched. A pack's blocks
//! aren't read at a launch: one that rotted fails the load that reads it, or the install that keeps it. Either says so
//! ([`Installation::suspect`]), and the next launch alone, however its look ends, reads the installed packs through and
//! removes a damaged one, so the release is none, as with a lost file, and is installed again.
//!
//! **The release before stays** until [`Installation::confirm_launch`], which the game calls once it has
//! launched well on the current one. A process still running on the old release may yet mount its packs, so
//! only the next launch, on the new one, removes them, and with them whatever a killed install left. It leaves them
//! too while another game runs ([`InUse`]).
//!
//! **A release that never stands** is given up. Its signature and hashes say it's what was released, not that the game
//! starts on it, and one that ends every launch would also end each before a fixed release could come in. So an
//! install puts the new release on trial, a small file written before the switch, with the last patch that stood in it,
//! and [`Installation::confirm_launch`] ends the trial. Each launch counts its start
//! ([`Installation::begin_launch`]) before anything reads the content; after three that didn't stand, the one that
//! installed it among them, the release before is current again, whole since nothing was removed, and the game starts
//! on it at once. One found damaged before it stood gives way to that release too, but isn't given up: it's installed
//! again. The one given up is noted first, so neither a download nor an install takes it, or an earlier one,
//! again; a later one is taken as ever, and so is the same one by another app build. A launch that ends in order before
//! its release stood takes its start back ([`Installation::take_back_start`]). What this can't tell apart is a crash, a
//! kill or a power cut that has nothing to do with the release: three in a row put it off until the next one. A
//! release that has stood once is never given up, and one an older build installed has no trial and counts as stood.
//!
//! **Room:** an install asks the disk first ([`InstallSteps::free_space`]) and refuses, with
//! [`InstallError::NoRoom`], a release whose new packs and files wouldn't fit with [`DISK_RESERVE`] left over.
//! A download given its installation's [`Room`] ([`Installation::room`]) asks the same before it fetches a block,
//! for what's left to stage as well, and stops with [`DownloadError::NoRoom`]: so a release that would stage but
//! not install is never fetched, and one whose install found the room gone keeps its staging, the next check
//! stopping at the same question until the disk has room.
//!
//! **What the game reads:** [`Installation::files_over`] lists the current release's patched packs and files,
//! and its manifest, by content path, for `sapphire_platform::ContentFs::with_files_over` to place over what
//! the app shipped.
//!
//! # Optional groups (M6 U13b)
//!
//! A release manifest may name packs an install can be without: an optional group, a voice language's pack
//! (`sapphire_assets::manifest::ReleasedPack::group`). An install **holds** a group when every pack of it is shipped or
//! in place under the root, checked as a launch checks a required one ([`Installation::groups`],
//! [`Installation::holds`]); nothing else records it, so
//! the disk is the one truth. A group the app carries a pack of each name of is the app's (`Group::shipped`), so it's
//! never deleted, even once a patch changes it, while its part count stays; it's built in only while held, so the app's
//! older copy never stands in for a lost patched one. What a patch fetches, its room and [`Installation::files_over`]
//! go by what's held: a held group is patched with the release, and one not held is skipped.
//!
//! [`Request::group`] asks a download for one group of the installed release: its packs alone, staged and resumed as a
//! release's are; a host with a newer release is refused ([`DownloadError::NewerFirst`], nothing but its manifest
//! fetched), since that release is the boot's to install and a process keeps the release it opened.
//! [`Installation::install_group`] assembles the staged group beside the release, the room asked first; its switch is
//! the last part's rename, the directory synced after. [`Installation::delete_group`] removes a group's packs, but for
//! any a kept pack shares, its switch the first removal, synced; a group the app shipped can't be. A kill at any step
//! of either leaves the group held or not.
//!
//! # Keys (M4 P4, m4-plan §3 "What's signed")
//!
//! A build trusts keys compiled in, its root keys, which [`Installation::open`] takes. The launch checks the
//! installed patch's signature against them and against the keys the shipped release names for its
//! successor, and starts on the shipped release if neither signed it. A shipped release with no signature
//! (a cook's, version 0) takes the root keys as the keys its first patch is signed by. [`TEST_KEY`] is a
//! key whose seed is public, which dev builds and tests trust; no shipping package may (`xtask package`
//! refuses one that does).
//!
//! # Not here
//!
//! When to check for a patch, the clock, the app build, the host and where the root and the staging live
//! are the game's (`game_flow::update`). A power cut can't be tested here: `durable_replace`'s docs say where
//! each OS's flush stops.

//!
//! [`Manifest::accept_successor`]: sapphire_assets::manifest::Manifest::accept_successor

mod download;
mod http;
mod install;
mod keys;
mod plan;
mod staging;
mod transport;
mod trial;

pub use download::{
    Download, DownloadError, Outcome, Phase, Progress, Request, Retries, Room, Staged, Watch,
};
pub use http::{HttpError, HttpTransport, Roots, Timeouts};
pub use install::{
    Cleaned, DISK_RESERVE, Group, GroupOutcome, InUse, InstallError, InstallOutcome, InstallSteps,
    Installation, Location, Shipped, ShippedFile,
};
pub use keys::TEST_KEY;
pub use plan::{Installed, InstalledBlock, InstalledError, Plan, PlanError, PlannedBlock};
pub use staging::{Staging, StagingError};
pub use transport::{Body, FetchError, Transport};

/// The host's path of a release's current manifest: `release.smanifest`, which a release writes last.
pub const MANIFEST_PATH: &str = sapphire_assets::manifest::FILE_NAME;

/// The host's path of the pack whose header hash is `header_hash`: `packs/<hash in hex>.spack`.
pub fn pack_path(header_hash: &[u8; 32]) -> String {
    format!("packs/{}.{}", hex(header_hash), sapphire_assets::pack::PACK_EXTENSION)
}

/// The host's path of the file outside the packs whose blake3 is `hash`: `files/<hash in hex>`.
pub fn file_path(hash: &[u8; 32]) -> String {
    format!("files/{}", hex(hash))
}

fn hex(hash: &[u8; 32]) -> String {
    blake3::Hash::from_bytes(*hash).to_hex().to_string()
}
