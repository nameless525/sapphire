//! The player's voice language as the install has it (M6 U13b): a language whose pack the install lacks is fetched
//! from the build's host once its Voice pack row is pressed (the confirm, and the retry), its lines added to the
//! mixer once it's held, and its pack deleted from the settings, the stage letting go of it first. The settings
//! show which of these it is, with its size ([`VoicePack`]). A frame only polls: the fetch, its install and the
//! delete run on the patcher's threads; a language's mount and its lines' loads go through the asset server's
//! asynchronous path, their decode on the warm-up pool ([`DeviceAudio::begin_voice_language`]), and the base speaks
//! until they join. What a frame still does is copy the resident lines out, once, with no wait, and hand the
//! decoded ones to the mixer.

use game_flow::show::GameShow;
use game_flow::update::{Group, GroupDelete, GroupFetch, GroupState, Patches, voice_group};
use game_ui::menus::VoicePack;
use sapphire_stage::Stage;
use sapphire_stage::audio::{DeviceAudio, VoiceLoad};
use sapphire_stage::content::BASE_VOICE_LANGUAGE;

use crate::LOG_TARGET;

/// The voice language the player chose, and what the install and the mixer have of it.
#[derive(Debug, Default)]
pub(crate) struct VoiceFollow {
    /// The chosen language: the base's until a game stands.
    language: String,
    /// Whether the mixer may lack its lines: added at the next frame if the install holds its pack, or once
    /// [`Self::fetch`] has fetched it.
    wanted: bool,
    /// Its pack on its way from the build's host, a frame at a time.
    fetch: Option<GroupFetch>,
    /// The language at the start of a delete, which can outlast a change of selection.
    deleting: Option<(String, GroupDelete)>,
    /// Its lines on their way to the mixer: loading, then decoding.
    load: Option<VoiceLoad>,
    /// Whether the player pressed its row to fetch it, since it was chosen.
    confirmed: bool,
    /// What the settings show of it.
    pack: VoicePack,
}

impl Polled {
    /// Whether the fetch is over: its outcome is taken whatever language is chosen, so none parks.
    fn ended(self) -> bool {
        matches!(self, Self::Fetched { .. } | Self::Failed | Self::NewerFirst)
    }
}

/// Where a fetch is, as [`decide`] reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Polled {
    /// No fetch.
    Idle,
    /// Starting, checking, or assembling: nothing new to show.
    Busy,
    Downloading(f32),
    /// Done and held: `ours` if it was the chosen language's group.
    Fetched {
        ours: bool,
    },
    Failed,
    NewerFirst,
}

/// What a frame does for the chosen language the mixer may lack ([`VoiceFollow::follow`]'s decision, apart from
/// its effects).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Nothing this frame.
    Wait,
    /// Not held and not asked for: it waits on a press of its row, and the frames stop asking.
    Rest,
    /// The press: a fetch starts.
    Fetch,
    /// Show the fetch's progress.
    Progress(VoicePack),
    /// The fetch failed: the row reads the install again, and a press retries.
    Failed,
    /// The host or the install has a newer release: the row says the update comes first.
    UpdateFirst,
    /// A fetch is over: its install taken, and, if it was this language's group, its lines read.
    Fetched { ours: bool },
    /// Held or built in: its lines are read.
    Add,
}

/// The frame's step for a language whose pack is `pack`, of an install that's a release if `patched`, with its
/// fetch `polled` and its row pressed if `confirmed`. A fetch that's over is taken first, whatever's chosen.
fn decide(pack: VoicePack, patched: bool, polled: Polled, confirmed: bool) -> Step {
    match polled {
        Polled::Fetched { ours } => return Step::Fetched { ours },
        Polled::Failed => return Step::Failed,
        Polled::NewerFirst => return Step::UpdateFirst,
        _ => {}
    }
    if !patched || matches!(pack, VoicePack::BuiltIn | VoicePack::Held { .. }) {
        return Step::Add;
    }
    match polled {
        Polled::Idle if !confirmed => Step::Rest,
        Polled::Idle => Step::Fetch,
        Polled::Downloading(fraction) => {
            Step::Progress(VoicePack::Fetching { percent: (fraction * 100.0) as u32 })
        }
        // Starting, checking or assembling: nothing new to show.
        _ => Step::Wait,
    }
}

/// A delete's order: the stage lets go of the pack, its lines out of the mixer and it unmounted, before its files
/// go, since an open file is one Windows won't delete. `delete` runs only once `unmount` has.
fn delete_in_order<E>(unmount: impl FnOnce() -> Result<(), E>, delete: impl FnOnce()) -> Result<(), E> {
    unmount()?;
    delete();
    Ok(())
}

/// Whether a frame takes its step for the chosen language: when its lines are wanted, or a fetch is over, whatever
/// language is chosen, so none parks.
fn takes(wanted: bool, polled: Polled) -> bool {
    wanted || polled.ended()
}

/// A stand's take of a load begun on a stage that's gone (a lost device): dropped, its handles being the old
/// server's, and whether the lines are to be read again on the new one.
fn restarts<L>(load: &mut Option<L>) -> bool {
    load.take().is_some()
}

/// Whether a fetch that ended reads its lines: only the chosen language's, and only once its install was taken.
fn reads_fetched(ours: bool, adopted: bool) -> bool {
    ours && adopted
}

/// A delete of `language`: a load of it on its way dropped first, then the stage let go (`unmount`), then the files'
/// delete started (`start`), only once the unmount has. The delete under way, or none if its thread couldn't start.
fn delete_language<L: Loading, E>(
    load: &mut Option<L>,
    language: &str,
    unmount: impl FnOnce() -> Result<(), E>,
    start: impl FnOnce() -> Option<GroupDelete>,
) -> Result<Option<GroupDelete>, E> {
    cancel_load(load, language);
    let mut started = None;
    delete_in_order(unmount, || started = start())?;
    Ok(started)
}

/// A load of `language`'s lines on its way, as a delete sees it.
trait Loading {
    fn language(&self) -> &str;
}

impl Loading for VoiceLoad {
    fn language(&self) -> &str {
        self.locale()
    }
}

/// A delete's first step: a load of `language` on its way is dropped, so lines read or decoding before the delete
/// never join the mixer after it. Its pool's send to the dropped receiver is ignored.
fn cancel_load<L: Loading>(load: &mut Option<L>, language: &str) {
    if load.as_ref().is_some_and(|load| load.language() == language) {
        *load = None;
    }
}

impl VoiceFollow {
    /// A game stood with `language` chosen: what the install has of it is read, and nothing is fetched, so a
    /// language deleted before speaks in the base until its row is pressed.
    pub(crate) fn stood(&mut self, language: &str, patches: Option<&Patches>) {
        self.pack = self.pack_shown(patches, language);
        language.clone_into(&mut self.language);
        self.wanted = restarts(&mut self.load);
        self.confirmed = false;
    }

    /// The language whose pack the stage may mount beside the base's: the chosen one if the install holds it, as
    /// its layout says, else the base's.
    pub(crate) fn mounted(&self) -> &str {
        match self.pack {
            VoicePack::BuiltIn | VoicePack::Held { .. } => &self.language,
            _ => BASE_VOICE_LANGUAGE,
        }
    }

    /// The player chose `language`: what the install has of it is read again, and a language the mixer lacks
    /// is added if the install holds it; one it lacks waits on a press of its row. A fetch of another language
    /// goes on: its pack is the player's to delete once held.
    pub(crate) fn choose(&mut self, language: &str, patches: Option<&Patches>, audio: Option<&DeviceAudio>) {
        self.pack = self.pack_shown(patches, language);
        language.clone_into(&mut self.language);
        self.confirmed = false;
        self.wanted =
            language != BASE_VOICE_LANGUAGE && audio.is_none_or(|audio| !audio.voice_route().has(language));
    }

    /// What the row shows of `language`, about to be the chosen one: its pack as the install has it, or its fetch
    /// where one is on, which a check or an install polls no progress of. Every setting's change asks.
    fn pack_shown(&self, patches: Option<&Patches>, language: &str) -> VoicePack {
        let pack = pack_of(patches, language);
        let fetched = self.fetch.as_ref().is_some_and(|fetch| fetch.group() == voice_group(language));
        match pack {
            VoicePack::Download { .. } if fetched => match self.pack {
                shown @ VoicePack::Fetching { .. } if self.language == language => shown,
                _ => VoicePack::Fetching { percent: 0 },
            },
            pack => pack,
        }
    }

    /// A frame's share: a fetch, a delete and a decode polled, a language held read into the mixer, the settings
    /// shown what's so. Allocates nothing on a frame with nothing to do.
    pub(crate) fn follow(
        &mut self,
        patches: Option<&mut Patches>,
        audio: &mut DeviceAudio,
        stage: &mut Stage<GameShow>,
    ) {
        let mut patches = patches;
        if stage.show.take_delete_voices() && self.deleting.is_none() {
            self.delete(patches.as_deref(), audio, stage);
        }
        self.follow_delete(patches.as_deref_mut(), stage);
        if stage.show.take_fetch_voices() && matches!(self.pack, VoicePack::Download { .. }) {
            self.wanted = true;
            self.confirmed = true;
        }
        if self.moves_on() {
            // Polled whatever's wanted, so a fetch the player chose away from still installs.
            let (polled, placed) = if patches.is_some() { self.poll_fetch() } else { (Polled::Idle, None) };
            if takes(self.wanted, polled) {
                self.add(patches, polled, placed, audio, stage);
            }
        }
        self.follow_load(audio, stage);
        stage.show.set_voice_pack(self.pack);
    }

    /// Whether a fetch's outcome and a language's lines may be taken this frame: not while its lines are on their
    /// way, nor while a delete runs, whose end says what's held.
    fn moves_on(&self) -> bool {
        self.load.is_none() && self.deleting.is_none()
    }

    /// The fetch polled, as [`decide`] reads it, and the content a finished one placed.
    fn poll_fetch(&mut self) -> (Polled, Option<sapphire_platform::ContentFs>) {
        let Some(fetch) = &mut self.fetch else { return (Polled::Idle, None) };
        match fetch.poll() {
            GroupState::Checking | GroupState::Installing => (Polled::Busy, None),
            GroupState::Downloading(fraction) => (Polled::Downloading(fraction), None),
            GroupState::Done(Ok(content)) => {
                let ours = fetch.group() == voice_group(&self.language);
                (Polled::Fetched { ours }, Some(content))
            }
            GroupState::Done(Err(_)) => (Polled::Failed, None),
            GroupState::NewerFirst => (Polled::NewerFirst, None),
        }
    }

    /// The chosen language's lines into the mixer once the install holds them, fetching its pack first, and a fetch
    /// that's over taken.
    fn add(
        &mut self,
        patches: Option<&mut Patches>,
        polled: Polled,
        placed: Option<sapphire_platform::ContentFs>,
        audio: &mut DeviceAudio,
        stage: &mut Stage<GameShow>,
    ) {
        let patched = patches.is_some();
        let held = matches!(self.pack, VoicePack::BuiltIn | VoicePack::Held { .. });
        match decide(self.pack, patched, polled, self.confirmed) {
            Step::Wait => {}
            Step::Rest => self.wanted = false,
            Step::Fetch => {
                self.confirmed = false;
                self.fetch = patches.and_then(|patches| patches.fetch_group(&voice_group(&self.language)));
                if self.fetch.is_none() {
                    // No host (logged): the base language speaks.
                    self.wanted = false;
                } else {
                    self.pack = VoicePack::Fetching { percent: 0 };
                }
            }
            Step::Progress(pack) => self.pack = pack,
            Step::Failed => {
                self.fetch = None;
                self.wanted = false;
                self.pack = pack_of(patches.as_deref(), &self.language);
            }
            Step::UpdateFirst => {
                self.fetch = None;
                self.wanted = false;
                if !held {
                    self.pack = VoicePack::UpdateFirst;
                }
            }
            Step::Fetched { ours } => {
                let mut adopted = false;
                if let (Some(patches), Some(fetch)) = (patches, self.fetch.take()) {
                    // A fetch that ended on another release is the next launch's: its content isn't followed.
                    adopted = patches.adopt(fetch);
                    if let (true, Some(placed)) = (adopted, &placed) {
                        stage.content.follow_content(placed);
                    }
                    self.pack = pack_of(Some(patches), &self.language);
                }
                // Another language's, chosen before: this one's waits on its row.
                if reads_fetched(ours, adopted) {
                    self.read_lines(audio, stage);
                }
            }
            Step::Add => self.read_lines(audio, stage),
        }
    }

    /// Starts the chosen language's lines on their way: its pack mounted and its lines loaded through the asset
    /// server's asynchronous path, then decoded on the warm-up pool. Nothing is read on the frame.
    fn read_lines(&mut self, audio: &mut DeviceAudio, stage: &mut Stage<GameShow>) {
        self.wanted = false;
        let Stage { show, content, .. } = stage;
        let Some(cues) = show.shown.fight.show.cue_show() else { return };
        self.load = audio.begin_voice_language(&self.language, &cues.sounds_to_load(), content);
    }

    /// A load polled: its lines handed to the mixer once they're resident and decoded.
    fn follow_load(&mut self, audio: &mut DeviceAudio, stage: &mut Stage<GameShow>) {
        let Some(load) = &mut self.load else { return };
        let Stage { content, renderer, gpu, .. } = stage;
        let Some(added) = audio.finish_voice_language(load, content, renderer, gpu) else { return };
        let language = load.locale().to_owned();
        self.load = None;
        match added {
            Ok(added) => {
                tracing::info!(target: LOG_TARGET, %language, added, "the chosen voice language's lines");
                if language == self.language {
                    audio.set_voice_language(&language);
                }
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, %language, "the base language speaks");
            }
        }
    }

    /// The chosen language's pack deleted: a load of it on its way dropped, its lines out of the mixer and its pack
    /// unmounted first, on the frame, then its files, on the patcher's thread. It stays chosen, so the next line is
    /// the base's; pressing its row again fetches it again.
    fn delete(&mut self, patches: Option<&Patches>, audio: &mut DeviceAudio, stage: &mut Stage<GameShow>) {
        let Some(patches) = patches else { return };
        let language = self.language.clone();
        let content = &mut stage.content;
        let unmount = || audio.remove_voice_language(&language, content).map(|_| ());
        let start = || patches.start_delete(&voice_group(&language));
        match delete_language(&mut self.load, &language, unmount, start) {
            Ok(started) => self.deleting_or_back(language, started),
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, %language, "the voice language's pack stays")
            }
        }
    }

    /// After the unmount: the delete runs on its thread, or, if its thread couldn't start (logged), the pack stays
    /// held, so its lines and its mount come back at the next frame and the row reads Held still.
    fn deleting_or_back(&mut self, language: String, deleting: Option<GroupDelete>) {
        self.wanted = deleting.is_none() && matches!(self.pack, VoicePack::Held { .. });
        self.deleting = deleting.map(|task| (language, task));
    }

    /// Report the result for the requested language and refresh the row for the current selection.
    fn poll_delete(&mut self, patches: &mut Patches) -> Option<(String, Result<usize, String>)> {
        let (_, task) = self.deleting.as_mut()?;
        let result = patches.finish_delete(task)?;
        let (language, _) = self.deleting.take()?;
        self.pack = pack_of(Some(patches), &self.language);
        if self.language == language {
            // A pack that stays is still held. Put its lines back on the next frame.
            self.wanted = matches!(self.pack, VoicePack::Held { .. });
            self.confirmed = false;
        }
        Some((language, result))
    }

    /// A delete polled: once its files are gone, or it failed, the content follows and the row reads the install.
    fn follow_delete(&mut self, patches: Option<&mut Patches>, stage: &mut Stage<GameShow>) {
        let Some(patches) = patches else { return };
        let Some((language, deleted)) = self.poll_delete(patches) else { return };
        match deleted {
            Ok(removed) => {
                tracing::info!(target: LOG_TARGET, %language, removed, "the voice language's pack deleted")
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, %language, "the voice language's pack stays")
            }
        }
        stage.content.follow_content(patches.host().content());
    }
}

/// What the install has of `language`'s pack: built in where nothing's patched, or it's required.
fn pack_of(patches: Option<&Patches>, language: &str) -> VoicePack {
    let Some(patches) = patches else { return VoicePack::BuiltIn };
    let group = voice_group(language);
    patches.groups().iter().find(|listed| listed.name == group).map_or(VoicePack::BuiltIn, pack_of_group)
}

/// What the settings show of an optional group: built in only if the app shipped it and it's in place, since a
/// shipped group whose patched copy is lost would mount the app's stale one; one shipped and not held is to
/// download, as any other.
fn pack_of_group(group: &Group) -> VoicePack {
    let megabytes = VoicePack::megabytes(group.size);
    match (group.shipped, group.held) {
        (true, true) => VoicePack::BuiltIn,
        (false, true) => VoicePack::Held { megabytes },
        (_, false) => VoicePack::Download { megabytes },
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use ed25519_dalek::{Signer, SigningKey};
    use game_flow::update::PatchSetup;
    use sapphire_assets::manifest::{self, Manifest, ManifestSignature, ReleasedPack};
    use sapphire_assets::pack;
    use sapphire_platform::Host;
    use sapphire_time::Stopwatch;

    use super::*;

    /// The seed of `sapphire_patch::TEST_KEY`, as the lane signs with it.
    const TEST_SEED: [u8; 32] = [0x50; 32];

    /// A directory of the test's own, removed afterward.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A release whose Japanese pack is an optional group of 48 MB.
    fn release(version: u64, successor_keys: Vec<[u8; 32]>) -> Manifest {
        let group = voice_group("ja");
        Manifest {
            version,
            expires: u64::MAX,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            successor_keys,
            packs: vec![ReleasedPack {
                name: group.clone(),
                size: 47_300_001,
                header_hash: [7; 32],
                group: Some(group),
            }],
            files: Vec::new(),
        }
    }

    /// An install of an unsigned release 0 without its Japanese pack, trusting `root_keys`, its host `host`.
    fn without_japanese(name: &str, host: Option<String>, root_keys: Vec<[u8; 32]>) -> (TestDir, Patches) {
        shipping(name, &release(0, Vec::new()), host, root_keys)
    }

    /// An install of `shipped`, unsigned and with none of its packs in place.
    fn shipping(
        name: &str,
        shipped: &Manifest,
        host: Option<String>,
        root_keys: Vec<[u8; 32]>,
    ) -> (TestDir, Patches) {
        let dir = TestDir(std::env::temp_dir().join(format!("game_app-voice-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        let content = dir.0.join("content");
        std::fs::create_dir_all(&content).expect("makes the content");
        std::fs::write(content.join(manifest::FILE_NAME), shipped.encode(&[]).expect("encodes"))
            .expect("writes the shipped manifest");
        let setup = PatchSetup { dir: dir.0.join("patch"), host, root_keys, app_build: 1 };
        let patches = Patches::open(&Host::with_content_at(&content), setup);
        (dir, patches)
    }

    /// A language the install lacks waits on its row: chosen, it's to download and the stage mounts the base's;
    /// the base's is built in.
    #[test]
    fn a_language_the_install_lacks_is_to_download_and_the_base_speaks() {
        let (_dir, patches) = without_japanese("lacks", None, Vec::new());
        let mut voice = VoiceFollow::default();
        voice.stood("ja", Some(&patches));
        assert_eq!(voice.pack, VoicePack::Download { megabytes: 48 });
        assert_eq!(voice.mounted(), BASE_VOICE_LANGUAGE, "the stage mounts the base's");
        assert!(!voice.wanted, "a stand fetches nothing");
        voice.choose(BASE_VOICE_LANGUAGE, Some(&patches), None);
        assert_eq!((voice.pack, voice.mounted(), voice.wanted), (VoicePack::BuiltIn, "en", false));
    }

    #[test]
    fn a_choice_before_audio_opens_tracks_the_pack_without_confirming_a_download() {
        let mut voice = VoiceFollow::default();
        voice.stood(BASE_VOICE_LANGUAGE, None);
        voice.choose("ja", None, None);
        assert_eq!(voice.mounted(), "ja");
        assert!(voice.wanted);
        assert_eq!(decide(voice.pack, false, Polled::Idle, voice.confirmed), Step::Add);
        let (_dir, patches) = without_japanese("delayed", None, Vec::new());
        voice.choose("ja", Some(&patches), None);
        assert_eq!(voice.mounted(), BASE_VOICE_LANGUAGE);
        assert_eq!(decide(voice.pack, true, Polled::Idle, voice.confirmed), Step::Rest);
    }

    /// With no release, nothing's patched: every language is built in, and the chosen one's mounts.
    #[test]
    fn with_no_install_every_language_is_built_in() {
        let mut voice = VoiceFollow::default();
        voice.stood("ja", None);
        assert_eq!((voice.pack, voice.mounted()), (VoicePack::BuiltIn, "ja"));
    }

    /// Built in only shipped and in place: a shipped group whose patched copy is lost is to download, and the
    /// stage mounts the base's for it, never the app's stale copy.
    #[test]
    fn a_shipped_group_not_held_is_to_download() {
        let group = |shipped, held| Group { name: voice_group("ja"), size: 47_300_001, held, shipped };
        assert_eq!(pack_of_group(&group(true, true)), VoicePack::BuiltIn);
        assert_eq!(pack_of_group(&group(false, true)), VoicePack::Held { megabytes: 48 });
        assert_eq!(pack_of_group(&group(true, false)), VoicePack::Download { megabytes: 48 });
        assert_eq!(pack_of_group(&group(false, false)), VoicePack::Download { megabytes: 48 });
        let voice = VoiceFollow {
            language: "ja".to_owned(),
            pack: pack_of_group(&group(true, false)),
            ..VoiceFollow::default()
        };
        assert_eq!(voice.mounted(), BASE_VOICE_LANGUAGE);
    }

    const DOWNLOAD: VoicePack = VoicePack::Download { megabytes: 48 };

    /// A choose waits on a press of the row (the confirm), a press fetches, and after a failure the next press
    /// fetches again.
    #[test]
    fn a_language_is_fetched_only_once_its_row_is_pressed() {
        assert_eq!(decide(DOWNLOAD, true, Polled::Idle, false), Step::Rest, "a choose with no press waits");
        assert_eq!(decide(DOWNLOAD, true, Polled::Idle, true), Step::Fetch, "a press fetches");
        assert_eq!(decide(DOWNLOAD, true, Polled::Failed, false), Step::Failed);
        assert_eq!(decide(DOWNLOAD, true, Polled::Idle, true), Step::Fetch, "the next press retries");
    }

    /// A fetch's progress reaches the row.
    #[test]
    fn a_fetch_shows_its_progress() {
        assert_eq!(
            decide(DOWNLOAD, true, Polled::Downloading(0.4), false),
            Step::Progress(VoicePack::Fetching { percent: 40 })
        );
        assert_eq!(decide(DOWNLOAD, true, Polled::Busy, false), Step::Wait, "nothing new while it starts");
    }

    /// A host or an install on a newer release: the row says the update comes first.
    #[test]
    fn a_newer_release_says_the_update_comes_first() {
        assert_eq!(decide(DOWNLOAD, true, Polled::NewerFirst, false), Step::UpdateFirst);
    }

    /// A pack held or built in is read, as is any with nothing patched; another language's fetch adds nothing of
    /// this one's.
    #[test]
    fn a_held_language_is_read_and_another_ones_fetch_adds_nothing() {
        assert_eq!(
            decide(DOWNLOAD, true, Polled::Fetched { ours: false }, false),
            Step::Fetched { ours: false },
            "another language's"
        );
        assert_eq!(decide(VoicePack::Held { megabytes: 48 }, true, Polled::Idle, false), Step::Add);
        assert_eq!(decide(VoicePack::BuiltIn, true, Polled::Idle, false), Step::Add);
        assert_eq!(decide(DOWNLOAD, false, Polled::Idle, false), Step::Add, "nothing's patched");
    }

    /// A fetch the player chose away from mid-way is taken all the same, never parked: the base chosen, its outcome
    /// is the frame's step, as it is for a held language.
    #[test]
    fn a_fetch_chosen_away_from_still_ends() {
        let held = VoicePack::Held { megabytes: 48 };
        for pack in [VoicePack::BuiltIn, held] {
            assert_eq!(
                decide(pack, true, Polled::Fetched { ours: false }, false),
                Step::Fetched { ours: false }
            );
            assert_eq!(decide(pack, true, Polled::Failed, false), Step::Failed);
            assert_eq!(decide(pack, true, Polled::NewerFirst, false), Step::UpdateFirst);
            assert!(
                Polled::Fetched { ours: false }.ended()
                    && Polled::Failed.ended()
                    && Polled::NewerFirst.ended()
            );
            assert!(!Polled::Downloading(0.5).ended() && !Polled::Busy.ended() && !Polled::Idle.ended());
        }
    }

    /// A load as a delete sees it, with no stage.
    struct Pending(&'static str);

    impl Loading for Pending {
        fn language(&self) -> &str {
            self.0
        }
    }

    /// A delete while the language's lines are on their way: the load is dropped first, so they never join after
    /// it; another language's goes on.
    #[test]
    fn a_delete_drops_its_languages_load_on_its_way() {
        let mut load = Some(Pending("ja"));
        cancel_load(&mut load, "fr");
        assert!(load.is_some(), "another language's goes on");
        cancel_load(&mut load, "ja");
        assert!(load.is_none(), "the deleted language's is dropped");
    }

    /// The frame's gate: a fetch that's over is taken whether or not this language is wanted; one on its way waits.
    #[test]
    fn a_frame_takes_a_fetch_that_ended_whatever_is_wanted() {
        assert!(takes(false, Polled::Fetched { ours: false }), "chosen away from, it still ends");
        assert!(takes(false, Polled::Failed) && takes(false, Polled::NewerFirst));
        assert!(!takes(false, Polled::Downloading(0.5)) && !takes(false, Polled::Idle));
        assert!(takes(true, Polled::Idle), "wanted lines are read");
        assert!(reads_fetched(true, true));
        assert!(!reads_fetched(true, false), "a fetch whose install wasn't taken reads nothing");
        assert!(!reads_fetched(false, true), "another language's reads nothing of this one's");
    }

    /// The game's delete: its language's load dropped before the unmount, the delete started only after it, and
    /// nothing started or dropped of another language's if the unmount is refused.
    #[test]
    fn a_delete_drops_the_load_then_unmounts_then_starts() {
        let (_dir, patches) = without_japanese("delete-order", None, Vec::new());
        let order = std::cell::RefCell::new(Vec::new());
        let mut load = Some(Pending("ja"));
        let started = delete_language(
            &mut load,
            "ja",
            || {
                order.borrow_mut().push("unmount");
                Ok::<_, ()>(())
            },
            || {
                order.borrow_mut().push("start");
                patches.start_delete(&voice_group("ja"))
            },
        );
        assert!(load.is_none(), "the load went first");
        assert_eq!(order.take(), ["unmount", "start"]);
        assert!(started.is_ok_and(|started| started.is_some()), "the delete runs");
        let refused = delete_language(&mut load, "ja", || Err("mounted"), || panic!("nothing starts"));
        assert_eq!(refused.err(), Some("mounted"));
    }

    /// A stand after a lost device: a load begun on the stage that's gone starts again on the new one.
    #[test]
    fn a_stand_starts_again_a_load_the_lost_stage_had() {
        let mut lost = Some(Pending("ja"));
        assert!(restarts(&mut lost), "the lost stage's load starts again");
        assert!(lost.is_none(), "its old handles go");
        assert!(!restarts(&mut None::<Pending>), "a first stand reads nothing");
        let (_dir, patches) = without_japanese("restood", None, Vec::new());
        let mut voice = VoiceFollow::default();
        voice.stood("ja", Some(&patches));
        assert!(!voice.wanted, "with no load, a stand reads nothing");
    }

    /// Every setting's change chooses the voice language again. While its pack's fetch is still being checked, the
    /// row goes on showing the fetch rather than asking for it again, as it does after a lost device.
    #[test]
    fn a_choose_while_its_pack_is_fetched_goes_on_showing_the_fetch() {
        // A host that takes the connection and never answers.
        let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
        let host = format!("http://{}", listener.local_addr().expect("bound"));
        let (_dir, patches) = without_japanese("fetching", Some(host), Vec::new());
        let mut voice = VoiceFollow::default();
        voice.stood("ja", Some(&patches));
        let fetching = VoicePack::Fetching { percent: 40 };
        voice.fetch = patches.fetch_group(&voice_group("ja"));
        assert!(voice.fetch.is_some(), "the fetch starts");
        voice.pack = fetching;
        voice.choose("ja", Some(&patches), None);
        assert_eq!(voice.pack, fetching, "another setting changed");
        voice.stood("ja", Some(&patches));
        assert_eq!(voice.pack, fetching, "a new device");
        assert_eq!(voice.mounted(), BASE_VOICE_LANGUAGE);
        voice.choose(BASE_VOICE_LANGUAGE, Some(&patches), None);
        assert_eq!(voice.pack, VoicePack::BuiltIn, "another language's row isn't the fetch's");
        voice.choose("ja", Some(&patches), None);
        assert!(matches!(voice.pack, VoicePack::Fetching { .. }), "chosen again: {:?}", voice.pack);
    }

    /// A choose while a delete runs: nothing of the language is read, nor a fetch taken, until the delete says what's
    /// held.
    #[test]
    fn nothing_is_read_while_a_delete_runs() {
        let (_dir, patches) = without_japanese("deleting", None, Vec::new());
        let mut voice = VoiceFollow::default();
        voice.stood("ja", Some(&patches));
        voice.wanted = true;
        assert!(voice.moves_on(), "nothing on its way");
        voice.deleting_or_back("ja".to_owned(), patches.start_delete(&voice_group("ja")));
        assert!(voice.deleting.is_some(), "the delete's thread started");
        assert!(!voice.moves_on(), "a delete running holds the reads back");
    }

    #[test]
    fn a_completed_delete_names_the_requested_language_and_shows_the_selected_one() {
        // A pack that mounts, since only one that would is held.
        let bytes = pack::write_pack(Vec::new()).expect("an empty pack");
        let mut shipped = release(0, Vec::new());
        shipped.packs[0].size = bytes.len() as u64;
        shipped.packs[0].header_hash = pack::PackHeader::read(&bytes).expect("its header").hash();
        for fail in [false, true] {
            let (dir, mut patches) = shipping("delete-choice", &shipped, None, Vec::new());
            let pack = &shipped.packs[0];
            let path = dir.0.join("patch/installed").join(sapphire_patch::pack_path(&pack.header_hash));
            std::fs::create_dir_all(path.parent().expect("folder")).expect("packs");
            std::fs::write(&path, &bytes).expect("pack");
            let mut voice = VoiceFollow::default();
            voice.stood("ja", Some(&patches));
            assert!(matches!(voice.pack, VoicePack::Held { .. }));
            if fail {
                std::fs::remove_file(&path).expect("replace");
                std::fs::create_dir(&path).expect("a directory can't be unlinked as a pack");
            }
            let target = voice.language.clone();
            let task = patches.start_delete(&voice_group(&target));
            assert!(task.is_some());
            voice.deleting_or_back(target, task);
            voice.choose("en", Some(&patches), None);
            let waited = Stopwatch::start();
            let (language, result) = loop {
                if let Some(done) = voice.poll_delete(&mut patches) {
                    break done;
                }
                assert!(waited.elapsed() < Duration::from_secs(30), "still deleting");
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(language, "ja");
            if fail {
                assert!(result.is_err());
            } else {
                assert_eq!(result, Ok(1));
                assert!(!path.exists());
            }
            assert_eq!((voice.mounted(), voice.pack, voice.wanted), ("en", VoicePack::BuiltIn, false));
            assert!(voice.moves_on());
        }
    }

    /// A delete whose thread can't start puts the lines and the mount back: the row reads Held, and the next frame
    /// reads its lines again.
    #[test]
    fn a_delete_that_cant_start_puts_the_language_back() {
        let held = VoicePack::Held { megabytes: 48 };
        let mut voice = VoiceFollow { language: "ja".to_owned(), pack: held, ..VoiceFollow::default() };
        voice.deleting_or_back("ja".to_owned(), None);
        assert_eq!((voice.pack, voice.wanted, voice.deleting.is_none()), (held, true, true));
        assert_eq!(voice.mounted(), "ja");
    }

    /// The delete lets the stage go first, and deletes nothing if it can't.
    #[test]
    fn a_delete_unmounts_before_the_files_go() {
        let order = std::cell::RefCell::new(Vec::new());
        let unmounted = delete_in_order(
            || {
                order.borrow_mut().push("unmount");
                Ok::<_, ()>(())
            },
            || order.borrow_mut().push("delete"),
        );
        assert_eq!((unmounted, order.take()), (Ok(()), vec!["unmount", "delete"]));
        let refused = delete_in_order(|| Err("mounted"), || order.borrow_mut().push("delete"));
        assert_eq!((refused, order.take()), (Err("mounted"), Vec::<&str>::new()));
    }

    /// A host with a newer release than the one the game runs on: the fetch is refused with nothing but the
    /// manifest asked for, nothing staged, and the row says the update comes first.
    #[test]
    fn a_fetch_of_a_newer_host_is_refused_and_says_the_update_comes_first() {
        let key = SigningKey::from_bytes(&TEST_SEED);
        let public = key.verifying_key().to_bytes();
        let newer = release(1, vec![public]);
        let body = newer.body().expect("a body");
        let signed = newer
            .encode(&[ManifestSignature { key: public, signature: key.sign(&body).to_bytes() }])
            .expect("encodes");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let asked = Arc::new(AtomicUsize::new(0));
        let served = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                served.fetch_add(1, Ordering::SeqCst);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    signed.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&signed);
            }
        });
        let (dir, patches) = without_japanese(
            "newer",
            Some(format!("http://127.0.0.1:{port}/")),
            vec![sapphire_patch::TEST_KEY],
        );
        let mut fetch = patches.fetch_group(&voice_group("ja")).expect("the fetch starts");
        let stopwatch = Stopwatch::start();
        let state = loop {
            match fetch.poll() {
                GroupState::Checking | GroupState::Downloading(_) | GroupState::Installing => {
                    assert!(stopwatch.elapsed() < Duration::from_secs(30), "still fetching");
                    std::thread::sleep(Duration::from_millis(5));
                }
                done => break done,
            }
        };
        assert_eq!(state, GroupState::NewerFirst);
        assert_eq!(asked.load(Ordering::SeqCst), 1, "the manifest alone");
        let staging = dir.0.join("patch/group-staging");
        // Its lock at most.
        let staged = std::fs::read_dir(&staging).ok().map(|entries| {
            entries.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file())).count()
        });
        assert!(staged.is_none_or(|files| files <= 1), "nothing staged: {staged:?}");
        assert_eq!(
            decide(VoicePack::Download { megabytes: 48 }, true, Polled::NewerFirst, false),
            Step::UpdateFirst
        );
    }
}
