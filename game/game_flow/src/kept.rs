//! What the game keeps on disk, written off the frame's path: the player's settings and the save alike.
//!
//! [`Kept`] takes a snapshot on the frame, which is only bytes, and writes it on a job. One write is in
//! flight at a time, because two could land out of order and the older would win; what's asked for during a
//! write waits for it, and only the newest of those is written. [`Kept::finish`] is what a quit calls.
//!
//! Loading stays with the store: a settings file always gives settings and a save may give none, and the
//! caller says what each means.

use std::fmt;
use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_save::{LoadedSettings, ProgressStore, SettingsFile, SettingsOutcome, Snapshot};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::LOG_TARGET;

/// A file a [`Kept`] writes: it turns a value into bytes on the frame, and writes them anywhere.
pub trait Store: Clone + Send + 'static {
    type Value;
    /// For the logs: "settings", "progress".
    const WHAT: &'static str;

    /// The value as bytes, ready to go to a job.
    fn snapshot(&self, value: &Self::Value) -> Result<Snapshot<Self>, String>;

    /// Puts the bytes on disk. It can stall as long as the storage does.
    fn write(&self, snapshot: &Snapshot<Self>) -> Result<(), String>;
}

impl<T: Versioned + Serialize + DeserializeOwned + TypePath + Default + 'static> Store for SettingsFile<T> {
    type Value = T;
    const WHAT: &'static str = "settings";

    fn snapshot(&self, value: &T) -> Result<Snapshot<Self>, String> {
        SettingsFile::snapshot(self, value).map_err(|error| error.to_string())
    }

    fn write(&self, snapshot: &Snapshot<Self>) -> Result<(), String> {
        SettingsFile::write(self, snapshot).map_err(|error| error.to_string())
    }
}

impl<T: Versioned + Serialize + DeserializeOwned + TypePath + 'static> Store for ProgressStore<T> {
    type Value = T;
    const WHAT: &'static str = "progress";

    fn snapshot(&self, value: &T) -> Result<Snapshot<Self>, String> {
        ProgressStore::snapshot(self, value).map_err(|error| error.to_string())
    }

    fn write(&self, snapshot: &Snapshot<Self>) -> Result<(), String> {
        ProgressStore::write(self, snapshot).map(drop).map_err(|error| error.to_string())
    }
}

/// The player's settings file's name, in their directory.
pub const PLAYER_SETTINGS: &str = "settings";

/// M7's own directory in the player's, which M6 shares (M7 ED13). A player may go back to M6, or have both, so
/// what M6 wrote beside it stays as M6 left it.
pub const OWN_DIR: &str = "m7";

/// How often a file is tried for when the disk won't give it, and the pause between, in case something else holds it
/// for a moment. The pauses come to a tenth of a second, and each try takes its own time too, as on a slow network
/// folder. It's spent only as the game starts, or starts again on an update or after its GPU device was lost.
pub(crate) const READ_TRIES: u32 = 5;
pub(crate) const READ_PAUSE: Duration = Duration::from_millis(25);

/// What `read` gives, and again after a `pause` while it's `unread`: the disk won't give the file.
pub(crate) fn tried<L>(read: impl Fn() -> L, unread: impl Fn(&L) -> bool, mut pause: impl FnMut()) -> L {
    let mut loaded = read();
    for _ in 1..READ_TRIES {
        if !unread(&loaded) {
            break;
        }
        pause();
        loaded = read();
    }
    loaded
}

fn unread<T>(loaded: &LoadedSettings<T>) -> bool {
    matches!(loaded.outcome, SettingsOutcome::Unreadable(_))
}

impl<T: Versioned + Serialize + DeserializeOwned + TypePath + Default + 'static> Kept<SettingsFile<T>> {
    /// The player's settings, `name` in this version's own directory ([`OWN_DIR`]) under `user_dir`, kept from
    /// now on, and what they hold: a load always gives settings, the defaults for a missing file, or what of a
    /// damaged one could be read, which is logged. `replace` writes a file whole. The game keeps the player's
    /// settings this way (M4 A8), with the save's one rule of one write in flight.
    ///
    /// Until that file is there, they start from M6's, `name` in `user_dir` itself, and are written out at once,
    /// so M6's are taken over a single time. M6's file is only read, whatever state it's in: a damaged or newer one
    /// gives what can be read of it and isn't repaired. Nothing else is made or changed in `user_dir`.
    ///
    /// Either file is tried for a tenth of a second while the disk won't give it. Then this launch goes on
    /// from the defaults to its end and writes nothing by itself. Its first change, which reading the flash
    /// notice is, has the write look at the file again and lay only what this launch changed over what's
    /// there ([`SettingsFile::write`]), so the next launch has the player's settings. This version's own file is
    /// kept aside as it was. If the file still can't be read, what this launch has is written without it: this
    /// version's own is kept aside all the same, and M6's isn't taken over, then or later, which is logged. If on
    /// Windows another program only holds the file, the write fails, and the next change or the quit tries again.
    ///
    /// Call it with the job system up.
    pub fn load_settings(
        user_dir: &Path,
        name: &str,
        replace: impl Fn(&Path, &[u8]) -> io::Result<()> + Send + Sync + 'static,
    ) -> (Self, T) {
        Self::load_settings_with(user_dir, name, replace, || std::thread::sleep(READ_PAUSE))
    }

    /// [`Self::load_settings`], calling `pause` between tries at a file the disk won't give.
    fn load_settings_with(
        user_dir: &Path,
        name: &str,
        replace: impl Fn(&Path, &[u8]) -> io::Result<()> + Send + Sync + 'static,
        mut pause: impl FnMut(),
    ) -> (Self, T) {
        let dir = user_dir.join(OWN_DIR);
        // A write makes no directory. Without one it fails, and says so then.
        if let Err(error) = std::fs::create_dir_all(&dir) {
            tracing::warn!(target: LOG_TARGET, dir = %dir.display(), %error, "no directory for the settings");
        }
        let file = SettingsFile::new(&dir, name, replace);
        let own = tried(|| file.load(), unread, &mut pause);
        let mut kept = Self::new(file);
        match &own.outcome {
            SettingsOutcome::Missing => {}
            SettingsOutcome::Read => return (kept, own.value),
            SettingsOutcome::Unreadable(error) => {
                tracing::error!(target: LOG_TARGET, name, %error, "couldn't read the settings; using the defaults");
                return (kept, own.value);
            }
            outcome => {
                tracing::warn!(target: LOG_TARGET, name, ?outcome, "the settings file wasn't whole");
                return (kept, own.value);
            }
        }
        let path = user_dir.join(format!("{name}.ron"));
        let theirs = tried(|| SettingsFile::<T>::read_only(&path), unread, &mut pause);
        match &theirs.outcome {
            SettingsOutcome::Missing => {}
            SettingsOutcome::Unreadable(error) => {
                tracing::error!(target: LOG_TARGET, name, %error, "couldn't read M6's settings; using the defaults");
                kept.store.take_over_at_write(&path);
            }
            outcome => {
                tracing::info!(target: LOG_TARGET, name, ?outcome, "took over M6's settings");
                kept.create(&theirs.value);
            }
        }
        (kept, theirs.value)
    }

    /// [`Self::keep`] for the first value, which never replaces a file: another copy of the game may have
    /// written its own since this one looked.
    fn create(&mut self, value: &T) {
        self.stats.asked += 1;
        match SettingsFile::snapshot(&self.store, value) {
            Ok(snapshot) => self.start(self.stats.asked, move |store| {
                store.create(&snapshot).map(drop).map_err(|error| error.to_string())
            }),
            Err(error) => {
                self.stats.failed += 1;
                tracing::error!(target: LOG_TARGET, what = "settings", %error, "can't be written");
            }
        }
    }
}

/// What a [`Kept`] has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeptStats {
    /// Values asked to be kept.
    pub asked: u32,
    /// Writes that reached the disk.
    pub written: u32,
    /// Writes, or snapshots, that failed, each logged. What's in memory is still what the game goes on.
    pub failed: u32,
    /// Values a newer one overtook before they were written.
    pub overtaken: u32,
}

/// A store and the one write it has in flight. See the module docs.
pub struct Kept<S: Store> {
    store: S,
    written: Option<Receiver<Result<(), String>>>,
    /// Request numbers distinguish a late success from acknowledgement of the latest value.
    in_flight: u32,
    acknowledged: u32,
    /// What was asked for during a write.
    newest: Option<(u32, Snapshot<S>)>,
    stats: KeptStats,
}

impl<S: Store> fmt::Debug for Kept<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kept")
            .field("what", &S::WHAT)
            .field("in_flight", &self.written.is_some())
            .field("waiting", &self.newest.is_some())
            .field("stats", &self.stats)
            .finish()
    }
}

impl<S: Store> Kept<S> {
    #[must_use]
    pub fn new(store: S) -> Self {
        Self {
            store,
            written: None,
            newest: None,
            in_flight: 0,
            acknowledged: 0,
            stats: KeptStats::default(),
        }
    }

    #[must_use]
    pub fn store(&self) -> &S {
        &self.store
    }

    #[must_use]
    pub fn stats(&self) -> KeptStats {
        self.stats
    }

    /// Whether the last requested value still needs a successful write.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.acknowledged != self.stats.asked
    }

    /// Whether a write is in flight or waiting.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.written.is_some() || self.newest.is_some()
    }

    /// Keeps `value`, on a job once any write in flight has reported back.
    pub fn keep(&mut self, value: &S::Value) {
        self.stats.asked += 1;
        match self.store.snapshot(value) {
            Ok(snapshot) => {
                if self.newest.replace((self.stats.asked, snapshot)).is_some() {
                    self.stats.overtaken += 1;
                }
            }
            Err(error) => {
                self.stats.failed += 1;
                tracing::error!(target: LOG_TARGET, what = S::WHAT, %error, "can't be written");
            }
        }
        self.poll();
    }

    /// Once a frame: hears how a write went, and starts the next.
    pub fn poll(&mut self) {
        if let Some(written) = &self.written {
            match written.try_recv() {
                Ok(result) => self.report(result),
                Err(TryRecvError::Empty) => return,
                // The job died, and its panic has been logged.
                Err(TryRecvError::Disconnected) => self.stats.failed += 1,
            }
            self.written = None;
        }
        let Some((request, snapshot)) = self.newest.take() else { return };
        self.start(request, move |store| store.write(&snapshot));
    }

    /// Puts `write` in flight as `request`, with nothing else there.
    fn start(&mut self, request: u32, write: impl FnOnce(&S) -> Result<(), String> + Send + 'static) {
        self.in_flight = request;
        let (report, written) = mpsc::channel();
        let store = self.store.clone();
        sapphire_jobs::spawn_async(move || {
            let _ = report.send(write(&store));
        });
        self.written = Some(written);
    }

    /// Waits for what's in flight and writes what's left, here: the process is on its way out.
    pub fn finish(&mut self) {
        if let Some(written) = self.written.take() {
            match written.recv() {
                Ok(result) => self.report(result),
                Err(_) => self.stats.failed += 1,
            }
        }
        if let Some((request, snapshot)) = self.newest.take() {
            self.in_flight = request;
            let result = self.store.write(&snapshot);
            self.report(result);
        }
    }

    /// [`Self::finish`], then `value`, the latest asked for, once more if its write failed: the disk may have
    /// room again, and nothing else would try it before the process ends.
    pub fn finish_with(&mut self, value: &S::Value) {
        self.finish();
        if self.dirty() {
            self.keep(value);
            self.finish();
        }
    }

    fn report(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.stats.written += 1;
                self.acknowledged = self.in_flight;
            }
            Err(error) => {
                self.stats.failed += 1;
                tracing::error!(target: LOG_TARGET, what = S::WHAT, %error, "wasn't written");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Condvar, Mutex};

    use serde::Deserialize;

    use super::*;

    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TypePath)]
    #[type_path = "game::flow::tests"]
    struct Kept1 {
        value: u32,
    }

    impl Versioned for Kept1 {
        const VERSION: u32 = 1;
    }

    /// A directory of its own, gone with the test.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("game-flow-kept-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a directory");
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn counted(writes: &Arc<AtomicU32>) -> impl Fn(&Path, &[u8]) -> io::Result<()> + Send + Sync + 'static {
        let writes = Arc::clone(writes);
        move |path, bytes| {
            writes.fetch_add(1, Ordering::Relaxed);
            std::fs::write(path, bytes)
        }
    }

    /// Writes nothing until the test opens the gate, so what is in flight is the test's choice and not the job
    /// pool's timing: a quick pool used to finish each write before the next was asked for.
    fn held(
        writes: &Arc<AtomicU32>,
        gate: &Arc<(Mutex<bool>, Condvar)>,
    ) -> impl Fn(&Path, &[u8]) -> io::Result<()> + Send + Sync + 'static {
        let writes = Arc::clone(writes);
        let gate = Arc::clone(gate);
        move |path, bytes| {
            let (open, opened) = &*gate;
            let open = open.lock().expect("the gate's lock");
            drop(opened.wait_while(open, |open| !*open).expect("the gate's lock"));
            writes.fetch_add(1, Ordering::Relaxed);
            std::fs::write(path, bytes)
        }
    }

    /// The newest stays and an older can't follow it: a value asked for during a write waits for it, and one
    /// overtaken before its turn isn't written at all.
    #[test]
    fn what_is_asked_for_last_is_what_stays_in_settings_and_saves_alike() {
        let dir = Dir::new("newest");
        let writes = Arc::new(AtomicU32::new(0));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let mut settings = Kept::new(SettingsFile::<Kept1>::new(&dir.0, "settings", held(&writes, &gate)));
        // 10 goes to a job and is held there; 20 waits for it, and 30 overtakes 20.
        for value in [10, 20, 30] {
            settings.keep(&Kept1 { value });
        }
        assert!(settings.busy());
        *gate.0.lock().expect("the gate's lock") = true;
        gate.1.notify_all();
        settings.finish();
        let stats = settings.stats();
        assert_eq!((stats.asked, stats.written, stats.overtaken, stats.failed), (3, 2, 1, 0), "{stats:?}");
        assert_eq!(writes.load(Ordering::Relaxed), 2, "what was overtaken isn't written");
        assert!(!settings.busy());
        assert_eq!(settings.store().load().value, Kept1 { value: 30 });

        let mut progress = Kept::new(ProgressStore::<Kept1>::new(&dir.0, "progress", counted(&writes)));
        for value in [1, 2, 3, 4] {
            progress.keep(&Kept1 { value });
            progress.poll();
        }
        progress.finish();
        let loaded = progress.store().load().expect("loads").expect("a save");
        assert_eq!(loaded.value, Kept1 { value: 4 });
    }

    /// The player's settings as the game keeps them (moved from `game_app`'s own copy of this rule, M4 A8): a
    /// first launch loads the defaults, and of three asked for one after another, the last is what the next
    /// launch loads, with what was overtaken never written. `finish` is what a quit calls.
    #[test]
    fn the_players_settings_load_and_what_is_asked_for_last_is_what_stays() {
        use game_ui::menus::PlayerSettings;

        let dir = Dir::new("player");
        let writes = Arc::new(AtomicU32::new(0));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (mut kept, loaded) =
            Kept::<SettingsFile<PlayerSettings>>::load_settings(&dir.0, "settings", held(&writes, &gate));
        assert_eq!(loaded, PlayerSettings::default(), "nothing there yet");

        // 10 goes to a job and is held there; 20 waits for it, and 30 overtakes 20.
        let settings = |sound| PlayerSettings { sound, ..PlayerSettings::default() };
        for sound in [10, 20, 30] {
            kept.keep(&settings(sound));
        }
        assert!(kept.busy());
        *gate.0.lock().expect("the gate's lock") = true;
        gate.1.notify_all();
        kept.finish();
        let stats = kept.stats();
        assert_eq!((stats.asked, stats.written, stats.overtaken, stats.failed), (3, 2, 1, 0), "{stats:?}");
        assert_eq!(writes.load(Ordering::Relaxed), 2, "what was overtaken isn't written");

        let (_, loaded) =
            Kept::<SettingsFile<PlayerSettings>>::load_settings(&dir.0, "settings", |_: &Path, _: &[u8]| {
                Ok(())
            });
        assert_eq!(loaded, settings(30));
    }

    /// M6's file at a Japanese player's settings, as `m6_settings.rs` has it.
    fn m6s() -> (String, game_ui::menus::PlayerSettings) {
        use game_ui::menus::PlayerSettings;

        let text = format!(
            "(type: \"sapphire::game_ui::PlayerSettings\", version: {}, data: (language: \"ja\", sound: 70, mono: true))",
            <PlayerSettings as Versioned>::VERSION
        );
        let theirs = sapphire_serialize::from_ron(&text).expect("M6's settings");
        (text, theirs)
    }

    /// The disk won't give M6's settings at first and then does, and the player changes one: the rest are
    /// still M6's at the next launch. Held for longer than a launch waits, they're the defaults, for that launch.
    #[test]
    fn m6s_settings_held_for_a_moment_arent_lost_to_a_change() {
        use game_ui::menus::PlayerSettings;

        type Settings = Kept<SettingsFile<PlayerSettings>>;
        let write = |path: &Path, bytes: &[u8]| std::fs::write(path, bytes);
        let dir = Dir::new("m6-held");
        let path = dir.0.join("settings.ron");
        let (text, theirs) = m6s();
        // A directory where the file goes can't be read as one on any system.
        std::fs::create_dir(&path).expect("held");
        let mut pauses = 0;
        let (mut kept, held) = Settings::load_settings_with(&dir.0, "settings", write, || pauses += 1);
        assert_eq!((held, pauses, kept.stats().asked), (PlayerSettings::default(), READ_TRIES - 1, 0));
        kept.finish();

        let mut pauses = 0;
        let (mut kept, mut chosen) = Settings::load_settings_with(&dir.0, "settings", write, || {
            pauses += 1;
            std::fs::remove_dir(&path).expect("let go");
            std::fs::write(&path, &text).expect("M6's settings");
        });
        assert_eq!((&chosen, pauses), (&theirs, 1), "read as soon as it can be");
        chosen.rumble = !chosen.rumble;
        kept.keep(&chosen);
        kept.finish_with(&chosen);
        let (_, next) = Settings::load_settings(&dir.0, "settings", write);
        assert_eq!(next, PlayerSettings { rumble: !theirs.rumble, ..theirs });
        assert_eq!(std::fs::read_to_string(&path).expect("M6's settings"), text);
    }

    /// The game's own file is tried for as M6's is: held for a moment, it costs the launch nothing.
    #[test]
    fn the_games_own_settings_held_for_a_moment_are_read() {
        use game_ui::menus::PlayerSettings;

        let dir = Dir::new("own-held");
        let own = dir.0.join(OWN_DIR);
        std::fs::create_dir(&own).expect("M7's own");
        let (text, theirs) = m6s();
        let path = own.join("settings.ron");
        std::fs::create_dir(&path).expect("held");
        let mut pauses = 0;
        let (kept, loaded) = Kept::<SettingsFile<PlayerSettings>>::load_settings_with(
            &dir.0,
            "settings",
            |path: &Path, bytes: &[u8]| std::fs::write(path, bytes),
            || {
                pauses += 1;
                std::fs::remove_dir(&path).expect("let go");
                std::fs::write(&path, &text).expect("the player's settings");
            },
        );
        assert_eq!((loaded, pauses, kept.stats().asked), (theirs, 1, 0));
    }

    /// The whole way of a launch that can't read the settings, the game's own or M6's at the first start: it
    /// starts from the defaults, so it shows the flash notice, and the player reads it, which is a changed
    /// setting, and changes nothing else. The next launch has every setting they had, and the notice read.
    #[test]
    fn a_launch_that_cant_read_the_settings_loses_none() {
        use game_ui::menus::PlayerSettings;

        type Settings = Kept<SettingsFile<PlayerSettings>>;
        let write = |path: &Path, bytes: &[u8]| std::fs::write(path, bytes);
        for (name, held) in [("unread-own", "m7/settings.ron"), ("unread-m6", "settings.ron")] {
            let dir = Dir::new(name);
            std::fs::create_dir(dir.0.join(OWN_DIR)).expect("M7's own");
            if held != "settings.ron" {
                // M6's is still there beside the game's own, older, and doesn't stand in for it.
                std::fs::write(dir.0.join("settings.ron"), m6s().0.replace("70", "30"))
                    .expect("M6's settings");
            }
            let path = dir.0.join(held);
            let (text, theirs) = m6s();
            std::fs::create_dir(&path).expect("held");
            let mut pauses = 0;
            let (mut kept, mut chosen) =
                Settings::load_settings_with(&dir.0, "settings", write, || pauses += 1);
            assert_eq!((&chosen, pauses), (&PlayerSettings::default(), READ_TRIES - 1), "{name}");
            std::fs::remove_dir(&path).expect("let go");
            std::fs::write(&path, &text).expect("the player's settings");

            assert!(!chosen.flash_notice_read, "{name}: so the title shows it");
            chosen.flash_notice_read = true;
            kept.keep(&chosen);
            kept.finish_with(&chosen);
            assert_eq!((kept.stats().failed, kept.dirty()), (0, false), "{name}");

            let (_, next) = Settings::load_settings(&dir.0, "settings", write);
            assert_eq!(next, PlayerSettings { flash_notice_read: true, ..theirs }, "{name}");
            if held == "settings.ron" {
                assert_eq!(std::fs::read_to_string(&path).expect("M6's settings"), text);
            }
        }
    }

    /// The same with the settings unreadable to the end: what the player changed is kept, the game's own file
    /// goes aside whole, and M6's stays where it is.
    #[test]
    fn settings_that_can_never_be_read_keep_no_player_from_changing_them() {
        use game_ui::menus::PlayerSettings;

        type Settings = Kept<SettingsFile<PlayerSettings>>;
        let write = |path: &Path, bytes: &[u8]| std::fs::write(path, bytes);
        for (name, held, after) in [
            ("never-own", "m7/settings.ron", "m7/settings.ron.unread.1"),
            ("never-m6", "settings.ron", "settings.ron"),
        ] {
            let dir = Dir::new(name);
            std::fs::create_dir(dir.0.join(OWN_DIR)).expect("M7's own");
            std::fs::create_dir(dir.0.join(held)).expect("held");
            std::fs::write(dir.0.join(held).join("inside"), "theirs").expect("something in it");
            let (mut kept, mut chosen) = Settings::load_settings_with(&dir.0, "settings", write, || {});
            chosen.sound = 20;
            kept.keep(&chosen);
            kept.finish_with(&chosen);
            assert_eq!((kept.stats().failed, kept.dirty()), (0, false), "{name}");
            let (_, next) = Settings::load_settings(&dir.0, "settings", write);
            assert_eq!(next, chosen, "{name}");
            let inside = std::fs::read_to_string(dir.0.join(after).join("inside")).expect("still there");
            assert_eq!(inside, "theirs", "{name}");
        }
    }

    /// Two copies of the game start together. The first takes M6's settings over and changes one before the
    /// second has written what it took over, and the change stays.
    #[test]
    fn a_second_copy_doesnt_undo_a_change_by_taking_over_m6s_settings() {
        use game_ui::menus::PlayerSettings;

        let dir = Dir::new("m6-two");
        let (text, theirs) = m6s();
        std::fs::write(dir.0.join("settings.ron"), text).expect("M6's settings");
        let own = dir.0.join(OWN_DIR);
        std::fs::create_dir(&own).expect("M7's own");
        // The writer's lock, held as the first copy's write would, keeps the second's waiting.
        let lock = std::fs::File::create(own.join("settings.lock")).expect("the lock");
        lock.lock().expect("held");
        let write = |path: &Path, bytes: &[u8]| std::fs::write(path, bytes);
        let (mut second, loaded) =
            Kept::<SettingsFile<PlayerSettings>>::load_settings(&dir.0, "settings", write);
        assert_eq!(loaded, theirs);
        let changed = PlayerSettings { sound: 20, ..theirs };
        let text = sapphire_serialize::to_ron(&changed).expect("written out");
        std::fs::write(own.join("settings.ron"), text).expect("the first copy's change");
        lock.unlock().expect("let go");
        second.finish_with(&loaded);
        assert_eq!((second.stats().failed, second.dirty()), (0, false));
        assert_eq!(second.store().load().value, changed);
    }

    /// A write that fails is logged and counted, and the next one is still tried.
    #[test]
    fn a_failed_write_is_counted_and_the_next_still_goes() {
        let dir = Dir::new("failed");
        let failing = Arc::new(AtomicBool::new(true));
        let fails = Arc::clone(&failing);
        let replace = move |path: &Path, bytes: &[u8]| {
            if fails.load(Ordering::Relaxed) {
                return Err(io::Error::other("the disk is full"));
            }
            std::fs::write(path, bytes)
        };
        let mut kept = Kept::new(ProgressStore::<Kept1>::new(&dir.0, "progress", replace));
        kept.keep(&Kept1 { value: 1 });
        kept.finish();
        assert_eq!(kept.stats().failed, 1);
        assert!(kept.store().load().expect("loads").is_none(), "nothing reached the disk");

        failing.store(false, Ordering::Relaxed);
        kept.keep(&Kept1 { value: 2 });
        kept.finish();
        assert_eq!((kept.stats().failed, kept.stats().written), (1, 1));
        assert_eq!(kept.store().load().expect("loads").expect("a save").value, Kept1 { value: 2 });
    }

    /// Settings changed while the disk was full reach it at a quit once there's room, and a quit with nothing
    /// unwritten writes nothing.
    #[test]
    fn a_quit_tries_a_failed_write_of_the_latest_value_again() {
        let dir = Dir::new("late-room");
        let (full, writes) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicU32::new(0)));
        let (fails, counted) = (Arc::clone(&full), Arc::clone(&writes));
        let replace = move |path: &Path, bytes: &[u8]| {
            if fails.load(Ordering::Relaxed) {
                return Err(io::Error::other("the disk is full"));
            }
            counted.fetch_add(1, Ordering::Relaxed);
            std::fs::write(path, bytes)
        };
        let mut kept = Kept::new(SettingsFile::<Kept1>::new(&dir.0, "settings", replace));
        let chosen = Kept1 { value: 7 };
        kept.finish_with(&chosen);
        assert_eq!(kept.stats(), KeptStats::default(), "nothing was asked for");
        kept.keep(&chosen);
        kept.finish_with(&chosen);
        assert!(kept.dirty());

        full.store(false, Ordering::Relaxed);
        kept.finish_with(&chosen);
        assert!(!kept.dirty());
        assert_eq!(kept.store().load().value, chosen);
        kept.finish_with(&chosen);
        assert_eq!(writes.load(Ordering::Relaxed), 1, "it's on disk already");
    }
}
