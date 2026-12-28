//! [`Session`]: what a playtest build keeps as someone plays (the crate's docs have the format).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bevy_reflect::TypePath;
use sapphire_core::thermal::ThermalReading;
use sapphire_gameplay::replay::{Replay, Trail, is_valid_name};
use sapphire_reflect::Versioned;
use serde::Serialize;

use crate::document::{Build, Device, Dropped, Ending, KeptRun, Mark, SessionDocument, SettingsKept};
use crate::frames::{FRAMES_HEADER, OpenSecond};
use crate::writer::{Content, Disk, RunKept, Writer, WriterStats};
use crate::{
    DOCUMENT_FILE, FRAMES_FILE, KEEP_EVERY, LOG_TARGET, MAX_LABEL, MAX_MARKS, MAX_RUNS, MAX_SECONDS,
    MAX_SESSIONS, MAX_SETTINGS, MAX_TRIPS, RUNS_DIR,
};

/// What a session says of where it was kept, as it begins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub build: Build,
    pub device: Device,
    /// The device's calendar, in seconds since 1970, UTC, if it has one: what the session's named by.
    pub began: Option<u64>,
}

/// One session, from the app's start to its quit: see the crate's docs.
///
/// **Calls:** [`Self::frame`] once a frame; [`Self::run_ended`] for each run as it ends; [`Self::mark`],
/// [`Self::settings`] and [`Self::left_foreground`] as they happen; and whenever [`Self::wants_keep`],
/// [`Self::keep`] with the run standing as far as it's got. [`Self::flush`] keeps and waits, for an app that
/// may not come back; [`Self::end`] for a quit.
pub struct Session {
    dir: PathBuf,
    document: SessionDocument,
    /// `frames.csv` so far: its header and each keep's rows, which only grows, and the rows since the last keep.
    pieces: Vec<Arc<str>>,
    open_rows: String,
    rows: u32,
    second: OpenSecond,
    /// The session's clock: its frames' times summed.
    clock: Duration,
    /// The standing run's number, its tick as of the last frame and when it first had one.
    run: u32,
    tick: u64,
    run_began: Option<f64>,
    since_keep: Duration,
    /// Something happened that the next keep shouldn't wait for.
    asked: bool,
    writer: Writer,
}

impl Session {
    /// Begins a session in a directory of its own under `sessions`, which is made if it isn't there, removing
    /// the oldest past [`MAX_SESSIONS`]. Nothing's written until the first [`Self::keep`].
    pub fn begin(sessions: &Path, about: About, disk: Arc<dyn Disk>) -> io::Result<Self> {
        fs::create_dir_all(sessions)?;
        let dir = allocate(sessions, about.began)?;
        tracing::info!(target: LOG_TARGET, dir = %dir.display(), "a playtest session begins");
        let About { build, device, began } = about;
        Ok(Self {
            dir,
            document: SessionDocument {
                build,
                device,
                crash_capture: None,
                began,
                seconds: 0.0,
                ended: None,
                runs: Vec::new(),
                marks: Vec::new(),
                settings: Vec::new(),
                trips: Vec::new(),
                dropped: Dropped::default(),
                frames: Some(0),
            },
            pieces: Vec::new(),
            open_rows: format!("{FRAMES_HEADER}\n"),
            rows: 0,
            second: OpenSecond::default(),
            clock: Duration::ZERO,
            run: 1,
            tick: 0,
            run_began: None,
            since_keep: Duration::ZERO,
            asked: true,
            writer: Writer::new(disk),
        })
    }

    /// Its directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// What `session.ron` holds as of the last keep, with whatever's happened since.
    #[must_use]
    pub fn document(&self) -> &SessionDocument {
        &self.document
    }

    /// Records the crash capture available at launch, once, before the first keep.
    pub fn crash_capture_at_launch(&mut self, capture: &str) {
        if self.pieces.is_empty() && self.document.crash_capture.is_none() {
            self.document.crash_capture = Some(capture.to_owned());
        }
    }

    /// The standing run's number.
    #[must_use]
    pub fn run(&self) -> u32 {
        self.run
    }

    #[must_use]
    pub fn stats(&self) -> WriterStats {
        self.writer.stats()
    }

    /// A frame that took `frame`, against the tier's interval `budget`, with the OS's `heat` at its end and the
    /// standing run at `tick`. Past [`MAX_SECONDS`] the session ends, and keeps once more.
    pub fn frame(&mut self, frame: Duration, budget: Duration, heat: ThermalReading, tick: u64) {
        self.frame_standing_for(frame, frame, budget, heat, tick);
    }

    /// [`Self::frame`], for a frame that stands for `stands` of play however long it took: a capture's, which
    /// draws a tick a frame, so the session's clock keeps to the run's ticks rather than to how fast this
    /// machine draws (M4 F3). `frame` is what `frames.csv` holds the frame to.
    pub fn frame_standing_for(
        &mut self,
        stands: Duration,
        frame: Duration,
        budget: Duration,
        heat: ThermalReading,
        tick: u64,
    ) {
        // An event can queue settings before the matching document. Its keep will poll instead.
        // Keep draining a full session too, without changing the snapshot it took at the limit.
        if !self.asked {
            self.writer.advance();
        }
        if self.document.ended.is_some() {
            return;
        }
        self.clock += stands;
        self.since_keep += stands;
        self.tick = tick;
        if tick > 0 && self.run_began.is_none() {
            self.run_began = Some(self.at());
        }
        if let Some(row) = self.second.add((stands, frame), budget, heat, self.at(), (self.run, tick))
            && self.rows < MAX_SECONDS
        {
            row.write(&mut self.open_rows);
            self.rows += 1;
        }
        if self.clock >= Duration::from_secs(MAX_SECONDS.into()) {
            tracing::warn!(target: LOG_TARGET, seconds = MAX_SECONDS, "the session is as long as one may be: it keeps nothing more");
            self.document.ended = Some(Ending::Full { at: self.at() });
            self.asked = true;
        }
    }

    /// The standing run ended with `replay` and `trail`: it's kept as it ended, at once, and the next run has the
    /// next number. A run with neither ticks nor commands leaves its number to the next.
    pub fn run_ended(&mut self, replay: Replay, trail: Trail) {
        if self.document.ended.is_some() || (replay.ticks() == 0 && replay.commands().is_empty()) {
            return;
        }
        // A keep, with the document that names the run's last ticks: a run's record waiting to be written may be
        // overtaken only by one whose document overtakes the one waiting with it, or the document on the disk
        // could name ticks no record ends at. So nothing is sent between the record and the document (M4 F4).
        if !self.check_ticks(&replay, &trail) {
            return;
        }
        self.keep_run(replay, trail, true);
        self.run += 1;
        self.tick = 0;
        self.run_began = None;
        self.keep(None);
    }

    /// The player marked this moment from the pause: the standing run's tick, with `label` if they gave one,
    /// trimmed and cut to [`MAX_LABEL`] characters.
    pub fn mark(&mut self, label: Option<&str>) {
        if self.document.ended.is_some() {
            return;
        }
        if self.document.marks.len() >= MAX_MARKS {
            self.document.dropped.marks += 1;
            return;
        }
        let label = label.map(clean_label).filter(|label| !label.is_empty());
        tracing::info!(target: LOG_TARGET, run = self.run, tick = self.tick, ?label, "marked");
        self.document.marks.push(Mark { run: self.run, tick: self.tick, at: self.at(), label });
        self.asked = true;
    }

    /// The player's settings, at the start and after each change, as the game keeps them.
    pub fn settings<T: Versioned + Serialize + TypePath>(&mut self, settings: &T) {
        if self.document.ended.is_some() {
            return;
        }
        if self.document.settings.len() >= MAX_SETTINGS {
            self.document.dropped.settings += 1;
            return;
        }
        let text = match sapphire_serialize::to_ron(settings) {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "the settings can't be kept");
                return;
            }
        };
        let file = format!("settings-{}.ron", self.document.settings.len());
        self.writer.write(self.dir.join(&file), Content::Text(text));
        self.document.settings.push(SettingsKept { file, at: self.at(), run: self.run, tick: self.tick });
        self.asked = true;
    }

    /// The app is leaving the foreground, and may never come back: [`Self::flush`] next.
    pub fn left_foreground(&mut self) {
        if self.document.ended.is_some() {
            return;
        }
        if self.document.trips.len() >= MAX_TRIPS {
            self.document.dropped.trips += 1;
        } else {
            self.document.trips.push(self.at());
        }
        self.asked = true;
    }

    /// Whether to [`Self::keep`] now: something happened, or [`KEEP_EVERY`] has passed since the last.
    #[must_use]
    pub fn wants_keep(&self) -> bool {
        self.asked || (self.document.ended.is_none() && self.since_keep >= KEEP_EVERY)
    }

    /// Writes what's changed since the last keep on a job, the run standing as far as it's got (`standing`, its
    /// file and its checksums) among it: only its new ticks, and only the new rows of frames. Also hears how
    /// the last keep went.
    ///
    /// The writer hears and sends only once the document is asked for, after every record it names (M4 F4): a
    /// batch sent between [`Self::run_ended`]'s record and its document carried the record with the document
    /// before, naming ticks that record had overtaken.
    pub fn keep(&mut self, standing: Option<(Replay, Trail)>) {
        // Reaching the limit requests exactly one last snapshot. Later flushes may only drain it.
        if self.document.ended.is_some() && !self.asked {
            return;
        }
        if let Some((replay, trail)) = standing {
            if !self.check_ticks(&replay, &trail) {
                return;
            }
            self.keep_run(replay, trail, false);
        }
        self.document.seconds = self.at();
        if !self.open_rows.is_empty() {
            self.pieces.push(Arc::from(std::mem::take(&mut self.open_rows)));
        }
        self.document.frames = Some(self.rows);
        // The writer puts the document after the frames, whose rows it counts, and the runs, whose ticks it does.
        self.writer.write(self.dir.join(FRAMES_FILE), Content::Pieces(self.pieces.clone()));
        self.writer.write(self.dir.join(DOCUMENT_FILE), Content::Document(Box::new(self.document.clone())));
        self.asked = false;
        self.since_keep = Duration::ZERO;
        self.writer.poll();
    }

    /// [`Self::keep`], and waits for every write: for an app the OS may end where it's going.
    pub fn flush(&mut self, standing: Option<(Replay, Trail)>) {
        self.keep(standing);
        self.writer.finish();
    }

    /// Ends the session as the app quits, keeping the run standing if one is and waiting for every write.
    pub fn end(mut self, standing: Option<(Replay, Trail)>) -> WriterStats {
        if self.document.ended.is_none() {
            self.document.ended = Some(Ending::Quit { at: self.at() });
            self.asked = true;
        }
        self.flush(standing);
        let stats = self.writer.stats();
        tracing::info!(
            target: LOG_TARGET,
            dir = %self.dir.display(),
            runs = self.document.runs.len(),
            marks = self.document.marks.len(),
            seconds = self.document.seconds,
            ?stats,
            "the playtest session ends"
        );
        stats
    }

    /// The session's clock, in seconds to the millisecond.
    fn at(&self) -> f64 {
        self.clock.as_millis() as f64 / 1e3
    }

    /// A run record must have exactly one checksum per tick. Refuse a bad pair before the
    /// session names it, and leave the previous keep intact for a later corrected submission.
    fn check_ticks(&mut self, replay: &Replay, trail: &Trail) -> bool {
        if replay.ticks() != trail.ticks() {
            self.writer.rejected_run(replay.ticks(), trail.ticks());
            return false;
        }
        true
    }

    /// Keeps the standing run's file and checksums in its journal as far as `replay` and `trail` go, if they've
    /// moved since the last keep, and says so in the document.
    fn keep_run(&mut self, replay: Replay, trail: Trail, ended: bool) {
        let ticks = replay.ticks();
        let commands = replay.reached().commands;
        if ticks == 0 && commands == 0 {
            return;
        }
        let number = self.run;
        let index = match self.document.runs.iter().position(|run| run.number == number) {
            Some(index) => index,
            None if self.document.runs.len() >= MAX_RUNS => {
                if ended {
                    self.document.dropped.runs += 1;
                }
                return;
            }
            None => {
                let scenario = replay.scenario().to_owned();
                let named = format!("{scenario}-{number}");
                let name = if is_valid_name(&named) { named } else { format!("run-{number}") };
                self.document.runs.push(KeptRun {
                    number,
                    file: format!("{RUNS_DIR}/{number}/{name}.sreplay"),
                    journal: Some(format!("{RUNS_DIR}/{number}/{name}.journal")),
                    scenario,
                    began: self.run_began.unwrap_or_else(|| self.at()),
                    ticks: 0,
                    commands: None,
                    checksum: String::new(),
                    ended: false,
                });
                self.document.runs.len() - 1
            }
        };
        let kept = &mut self.document.runs[index];
        // A dialogue choice can change a held run without another simulation step.
        if kept.ticks == ticks && kept.commands == Some(commands) && kept.ended == ended {
            return;
        }
        kept.ticks = ticks;
        kept.commands = Some(commands);
        kept.ended = ended;
        kept.checksum = format!("{:016x}", trail.end());
        let journal = self.dir.join(kept.journal.as_deref().expect("this session's runs each have one"));
        self.writer.write(journal, Content::Run(Box::new(RunKept { replay, trail, ended })));
    }
}

/// A label as a mark keeps it: on one line, trimmed, and at most [`MAX_LABEL`] characters.
fn clean_label(label: &str) -> String {
    let single: String =
        label.chars().map(|character| if character.is_control() { ' ' } else { character }).collect();
    single.trim().chars().take(MAX_LABEL).collect::<String>().trim_end().to_owned()
}

/// A session's name by the calendar's `seconds` since 1970, in UTC: `2026-11-10-210433`, which sorts in time.
#[must_use]
pub fn session_name(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let in_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}-{:02}{:02}{:02}", in_day / 3600, in_day / 60 % 60, in_day % 60)
}

/// The proleptic Gregorian date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The increasing number in a session's name. Old calendar names have none, so order those
/// by calendar first, then by their optional numeric suffix. Ignore non-session directories.
fn order(name: &str) -> Option<(u64, &str, u64)> {
    if let Some(number) = name.strip_prefix("session-") {
        return Some((number.parse().ok()?, "", 0));
    }
    let mut parts = name.split('-');
    for width in [4, 2, 2, 6] {
        let field = parts.next()?;
        let fits = field.len() == width || (width == 4 && field.len() > 4);
        if !fits || !field.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
    }
    let Some(suffix) = parts.next() else { return Some((0, name, 0)) };
    if parts.next().is_some() {
        return None;
    }
    if let Some(number) = suffix.strip_prefix('s') {
        return Some((number.parse().ok()?, "", 0));
    }
    Some((0, name.rsplit_once('-')?.0, suffix.parse().ok()?))
}

/// The files copied off a device keep the directory's name. Never reuse a gap after rollover,
/// even when the clock stops or goes backwards. The newest directory carries the high water mark.
fn allocate(sessions: &Path, began: Option<u64>) -> io::Result<PathBuf> {
    let mut last = 0;
    for entry in fs::read_dir(sessions)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Some((seq, _, _)) = entry.file_name().to_str().and_then(order)
        {
            last = last.max(seq.max(1));
        }
    }
    let base = began.map(session_name);
    let dir = loop {
        last = last.checked_add(1).ok_or_else(|| io::Error::other("no playtest session numbers left"))?;
        let name = match &base {
            Some(stamp) if last == 1 => stamp.clone(),
            Some(stamp) => format!("{stamp}-s{last}"),
            None => format!("session-{last}"),
        };
        let dir = sessions.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    // Count again after claiming the directory: another launch may have claimed one too.
    if let Err(error) = prune(sessions) {
        let _ = fs::remove_dir(&dir);
        return Err(error);
    }
    Ok(dir)
}

fn prune(sessions: &Path) -> io::Result<()> {
    let mut kept = Vec::new();
    for entry in fs::read_dir(sessions)? {
        let entry = entry?;
        let name = entry.file_name();
        if entry.file_type()?.is_dir()
            && let Some((seq, stamp, suffix)) = name.to_str().and_then(order)
        {
            kept.push((seq, stamp.to_owned(), suffix, entry.path()));
        }
    }
    kept.sort_unstable();
    let surplus = kept.len().saturating_sub(MAX_SESSIONS);
    for (_, _, _, old) in &kept[..surplus] {
        tracing::info!(target: LOG_TARGET, dir = %old.display(), "the oldest session goes, to keep {MAX_SESSIONS}");
        // One that won't go, as Windows keeps a folder with a file open, is tried again by the next launch. It's no
        // reason to keep nothing of this one.
        if let Err(error) = fs::remove_dir_all(old)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(target: LOG_TARGET, dir = %old.display(), %error, "an old session wasn't removed");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::io::{Seek, SeekFrom, Write};
    use std::sync::{Condvar, Mutex};

    use sapphire_gameplay::replay::{ARCHITECTURE, Recording, SCENARIOS, find_script};

    use super::*;
    use crate::Kept;

    #[test]
    fn a_session_is_named_by_the_utc_calendar() {
        assert_eq!(session_name(0), "1970-01-01-000000");
        assert_eq!(session_name(1_794_344_673), "2026-11-10-210433");
        assert_eq!(session_name(951_868_799), "2000-02-29-235959");
    }

    #[test]
    fn rollover_keeps_the_latest_launches_even_with_an_unreliable_clock() {
        let sessions = scratch("rollover");
        for clock in [None, Some(0), Some(100)] {
            let mut made = Vec::new();
            for i in 0..40 {
                let began = clock.map(|start: u64| start.saturating_sub(i));
                let session = Session::begin(&sessions, About { began, ..about() }, Held::new(None)).unwrap();
                assert!(!made.contains(&session.dir().to_owned()), "an archive name was reused");
                made.push(session.dir().to_owned());
            }
            assert!(made[..40 - MAX_SESSIONS].iter().all(|path| !path.exists()));
            assert!(made[40 - MAX_SESSIONS..].iter().all(|path| path.exists()));
            fs::remove_dir_all(&sessions).unwrap();
        }
    }

    /// One old session that can't be removed (on Windows, a file of it open in another program) is no reason to keep
    /// nothing of this play.
    #[cfg(unix)]
    #[test]
    fn an_old_session_that_stays_costs_no_new_one() {
        use std::os::unix::fs::PermissionsExt as _;

        let sessions = scratch("stuck");
        for second in 0..MAX_SESSIONS as u64 + 1 {
            fs::create_dir_all(sessions.join(session_name(second))).unwrap();
        }
        let stuck = sessions.join(session_name(0));
        fs::write(stuck.join("notes.txt"), b"open elsewhere").unwrap();
        fs::set_permissions(&stuck, fs::Permissions::from_mode(0o500)).unwrap();

        let begun = Session::begin(&sessions, About { began: Some(100), ..about() }, Held::new(None));

        fs::set_permissions(&stuck, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(begun.expect("begins").dir().is_dir());
        assert!(!sessions.join(session_name(1)).exists(), "the next oldest still goes");
        fs::remove_dir_all(&sessions).unwrap();
    }

    #[test]
    fn simultaneous_launches_claim_different_directories() {
        let sessions = scratch("simultaneous");
        fs::create_dir_all(&sessions).unwrap();
        // A file winning the first candidate after selection must also be left intact.
        fs::write(sessions.join("session-1"), b"reserved").unwrap();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let begin = || {
                start.wait();
                Session::begin(&sessions, about(), Held::new(None)).unwrap().dir().to_owned()
            };
            let other = scope.spawn(begin);
            let first = begin();
            let second = other.join().unwrap();
            assert_ne!(first, second);
            assert!(first.is_dir() && second.is_dir());
        });
        assert_eq!(fs::read(sessions.join("session-1")).unwrap(), b"reserved");
        fs::remove_dir_all(sessions).unwrap();
    }

    #[test]
    fn a_label_is_one_short_line() {
        assert_eq!(clean_label("  felt\nlate  "), "felt late");
        assert_eq!(clean_label(&"a".repeat(100)).chars().count(), MAX_LABEL);
        assert_eq!(clean_label(&"é".repeat(100)).chars().count(), MAX_LABEL, "characters, not bytes");
    }

    /// A frame of 100 ms, so each tick adds a tenth of a row of frames.
    const FRAME: Duration = Duration::from_millis(100);

    #[derive(Default)]
    struct HeldState {
        held: bool,
        /// Writes begun so far, the one that died among them.
        writes: usize,
        /// Documents written whole.
        documents: usize,
        /// The write the process dies at, counting from 0.
        dies_at: Option<usize>,
        dead: bool,
    }

    /// The disk as `durable_replace` and `durable_append` write it, without their flushes, which a test can hold
    /// so that a batch stays in flight, and where the process dies as a given write begins: nothing from then
    /// on reaches it.
    struct Held {
        state: Mutex<HeldState>,
        opened: Condvar,
    }

    impl Held {
        fn new(dies_at: Option<usize>) -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(HeldState { dies_at, ..HeldState::default() }),
                opened: Condvar::new(),
            })
        }

        fn hold(&self, held: bool) {
            self.state.lock().unwrap().held = held;
            self.opened.notify_all();
        }

        fn writes(&self) -> usize {
            self.state.lock().unwrap().writes
        }

        fn documents(&self) -> usize {
            self.state.lock().unwrap().documents
        }

        fn dead(&self) -> bool {
            self.state.lock().unwrap().dead
        }

        /// Waits while the disk is held, then says whether this write goes ahead.
        fn fate(&self, path: &Path) -> io::Result<()> {
            let mut state = self.opened.wait_while(self.state.lock().unwrap(), |state| state.held).unwrap();
            state.dead |= state.dies_at == Some(state.writes);
            state.writes += 1;
            if state.dead {
                return Err(io::Error::other("the process died"));
            }
            state.documents += usize::from(path.ends_with(DOCUMENT_FILE));
            Ok(())
        }
    }

    impl Disk for Held {
        fn replace(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.fate(path)?;
            let temp = path.with_added_extension("tmp");
            fs::write(&temp, bytes)?;
            fs::rename(&temp, path)
        }

        fn append(&self, path: &Path, at: u64, bytes: &[u8]) -> io::Result<()> {
            self.fate(path)?;
            let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
            if file.metadata()?.len() < at {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "shorter than its writer thinks"));
            }
            file.set_len(at)?;
            file.seek(SeekFrom::Start(at))?;
            file.write_all(bytes)
        }
    }

    /// A directory of its own under the temp directory, empty.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sapphire-playtest-unit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn about() -> About {
        let device = Device { architecture: ARCHITECTURE.into(), ..Device::default() };
        About { device, ..About::default() }
    }

    /// `ticks` more of a scripted run, the session told each frame.
    fn play(recording: &mut Recording, session: &mut Session, ticks: u32) {
        let mut source = find_script("melee-play").unwrap();
        for _ in 0..ticks {
            recording.step(&mut source).unwrap();
            session.frame(FRAME, FRAME, ThermalReading::default(), recording.simulation().tick());
        }
    }

    fn so_far(recording: &Recording) -> (Replay, Trail) {
        (recording.so_far(), recording.trail().clone())
    }

    fn new_run() -> Recording {
        let scenario = &SCENARIOS[0];
        Recording::new(scenario, scenario.config).unwrap()
    }

    #[derive(Serialize, TypePath)]
    #[type_path = "sapphire::test"]
    struct Settings {
        volume: u32,
    }
    impl Versioned for Settings {
        const VERSION: u32 = 1;
    }

    #[test]
    fn an_incomplete_checksum_trail_leaves_the_last_keep_until_corrected() {
        let sessions = scratch("short-trail");
        let mut session = Session::begin(&sessions, about(), Held::new(None)).unwrap();
        let mut recording = new_run();
        play(&mut recording, &mut session, 3);
        session.flush(Some(so_far(&recording)));
        let short = recording.trail().clone();
        play(&mut recording, &mut session, 1);
        session.flush(Some((recording.so_far(), short.clone())));
        session.run_ended(recording.so_far(), short);
        assert_eq!(session.stats().failed, 2);
        assert_eq!(session.run(), 1);
        assert_eq!(session.document().runs[0].ticks, 3);
        let ticks = |s: &Session| Kept::read(s.dir()).unwrap().runs[0].as_ref().unwrap().replay.ticks();
        assert_eq!(ticks(&session), 3);
        session.flush(Some(so_far(&recording)));
        assert_eq!(ticks(&session), 4);
        fs::remove_dir_all(sessions).unwrap();
    }

    #[test]
    fn a_lost_job_retries_the_settings_before_publishing_the_document() {
        struct Once {
            disk: Arc<Held>,
            fail: std::sync::atomic::AtomicBool,
        }
        impl Disk for Once {
            fn replace(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
                if path.ends_with("settings-0.ron")
                    && self.fail.swap(false, std::sync::atomic::Ordering::Relaxed)
                {
                    panic!("lost settings job");
                }
                self.disk.replace(path, bytes)
            }

            fn append(&self, path: &Path, at: u64, bytes: &[u8]) -> io::Result<()> {
                self.disk.append(path, at, bytes)
            }
        }
        let disk = Arc::new(Once { disk: Held::new(None), fail: true.into() });
        let sessions = scratch("lost-settings");
        let mut session = Session::begin(&sessions, about(), disk).unwrap();
        session.settings(&Settings { volume: 40 });
        session.flush(None);
        assert_eq!(session.stats().failed, 1);
        let kept = Kept::read(session.dir()).unwrap();
        let path = session.dir().join(&kept.document.settings[0].file);
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            sapphire_serialize::to_ron(&Settings { volume: 40 }).unwrap()
        );
        fs::remove_dir_all(sessions).unwrap();
    }

    #[test]
    fn an_ordinary_frame_sends_the_keep_queued_behind_a_slow_write() {
        let sessions = scratch("queued");
        let disk = Held::new(None);
        let mut session = Session::begin(&sessions, about(), disk.clone()).unwrap();
        let mut recording = new_run();
        play(&mut recording, &mut session, 1);
        disk.hold(true);
        session.keep(Some(so_far(&recording)));
        play(&mut recording, &mut session, 3);
        session.mark(Some("late"));
        session.settings(&Settings { volume: 40 });
        session.keep(Some(so_far(&recording)));
        assert_eq!(session.stats().committed_ms, None);
        disk.hold(false);

        // Zero time passes on the session clock. Only ordinary frames can hear and send the keeps.
        for _ in 0..5000 {
            session.frame(Duration::ZERO, FRAME, ThermalReading::default(), 4);
            assert!(!session.wants_keep());
            if session.stats().batches >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(session.stats().batches, 2);
        assert_eq!(session.stats().committed_ms, Some(400));
        let kept = Kept::read(session.dir()).unwrap();
        assert_eq!(kept.document.marks[0].tick, 4);
        assert!(session.dir().join(&kept.document.settings[0].file).exists());
        assert_eq!(kept.runs[0].as_ref().unwrap().replay.ticks(), 4);
        fs::remove_dir_all(sessions).unwrap();
    }

    #[test]
    fn a_full_session_drains_its_last_keep_without_taking_later_runs() {
        let sessions = scratch("full");
        let disk = Held::new(None);
        let mut session = Session::begin(&sessions, about(), disk.clone()).unwrap();
        let dir = session.dir().to_owned();
        let mut recording = new_run();
        play(&mut recording, &mut session, 2);
        disk.hold(true);
        session.keep(Some(so_far(&recording)));
        play(&mut recording, &mut session, 2);
        session.mark(None);
        session.frame(Duration::from_secs(MAX_SECONDS.into()), FRAME, ThermalReading::default(), 4);
        assert!(session.wants_keep());
        session.keep(Some(so_far(&recording)));
        let frozen = session.document().clone();
        play(&mut recording, &mut session, 6);
        let (replay, trail) = so_far(&recording);
        session.run_ended(replay, trail);
        session.mark(None);
        session.left_foreground();
        disk.hold(false);
        session.flush(Some(so_far(&recording)));
        let mut second = new_run();
        play(&mut second, &mut session, 2);
        session.end(Some(so_far(&second)));
        let kept = Kept::read(&dir).unwrap();
        assert_eq!(kept.document, frozen);
        assert_eq!(kept.runs[0].as_ref().unwrap().replay.ticks(), 4);
        assert_eq!(disk.documents(), 2);
        fs::remove_dir_all(sessions).unwrap();
    }

    /// Plays a run of 90 ticks into a session under `sessions` on `disk`: a keep at tick 30 held in flight
    /// while one at tick 60 waits behind it; then, once the first is written and heard and before anything
    /// else is sent, the run's end at tick 90; then a flush. Gives the session's directory.
    fn keep_then_end(sessions: &Path, disk: &Arc<Held>) -> PathBuf {
        let mut session = Session::begin(sessions, about(), disk.clone()).unwrap();
        let dir = session.dir().to_owned();
        let mut recording = new_run();
        play(&mut recording, &mut session, 30);
        disk.hold(true);
        // In flight, held at its first write.
        session.keep(Some(so_far(&recording)));
        play(&mut recording, &mut session, 30);
        // Waits behind it: the run's record at tick 60, and the document naming it.
        session.keep(Some(so_far(&recording)));
        play(&mut recording, &mut session, 30);
        disk.hold(false);
        // The first keep is written and heard, and nothing more is sent: the next send is the run's end's.
        session.writer.wait_in_flight();
        let (replay, trail) = so_far(&recording);
        session.run_ended(replay, trail);
        session.flush(None);
        dir
    }

    /// M4 F4. A run's end asks for its record, then for the document that names it. A batch sent between the
    /// two carried that record with the document waiting from the keep before, which named the record the end
    /// overtook; a kill before the next batch left that document on the disk, naming ticks the run's journal
    /// skips past. `keep_kill` met it as a session reached its four hours (run 206, tick 500: the last keep
    /// came 200 ticks before the run's end). This forces that order and kills the process at each write in
    /// turn: every session left must read as one of its keeps.
    #[test]
    fn a_kill_after_a_runs_end_leaves_a_document_its_journal_reaches() {
        let sessions = scratch("run-end");
        let whole = Held::new(None);
        keep_then_end(&sessions, &whole);
        fs::remove_dir_all(&sessions).unwrap();
        let writes = whole.writes();
        let mut read = 0;
        for dies_at in 0..writes {
            let disk = Held::new(Some(dies_at));
            let dir = keep_then_end(&sessions, &disk);
            let what = format!("killed at write {dies_at} of {writes}");
            assert!(disk.dead(), "{what}");
            if dir.join(DOCUMENT_FILE).exists() {
                let kept = Kept::read(&dir).unwrap();
                let run = &kept.document.runs[0];
                assert!(
                    matches!((run.ticks, run.ended), (30, false) | (60, false) | (90, true)),
                    "{what}: the document names a keep's ticks, not {} {}",
                    run.ticks,
                    run.ended
                );
                for (run, files) in kept.document.runs.iter().zip(&kept.runs) {
                    let files =
                        files.as_ref().unwrap_or_else(|error| panic!("{what}: run {}: {error}", run.number));
                    assert_eq!(files.replay.ticks(), run.ticks, "{what}");
                }
                read += 1;
            }
            fs::remove_dir_all(&sessions).unwrap();
        }
        assert!(read + 3 >= writes, "only the first keep's writes leave nothing: {read} of {writes} read");
    }

    /// M4 F4. A run's record that overtakes one waiting takes the waiting document, which named the record
    /// overtaken, with it: that document waits for the next, however the writer's sends fall.
    #[test]
    fn a_record_overtaking_another_takes_the_document_waiting_with_it() {
        let sessions = scratch("overtaken");
        let disk = Held::new(None);
        // Its document is the one written; it writes nothing itself.
        let mut session = Session::begin(&sessions, about(), disk.clone()).unwrap();
        let journal = session.dir().join("runs/1/melee-1.journal");
        let document = session.dir().join(DOCUMENT_FILE);
        let mut writer = Writer::new(disk.clone());
        let mut recording = new_run();
        let run = |recording: &Recording, ended| {
            let (replay, trail) = so_far(recording);
            Content::Run(Box::new(RunKept { replay, trail, ended }))
        };

        play(&mut recording, &mut session, 30);
        writer.write(journal.clone(), run(&recording, false));
        writer.write(document.clone(), Content::Document(Box::new(session.document().clone())));
        play(&mut recording, &mut session, 30);
        writer.write(journal.clone(), run(&recording, true));
        writer.finish();
        assert_eq!(disk.documents(), 0, "the document waiting named the record overtaken");
        assert_eq!(writer.stats().overtaken, 2);

        writer.write(document, Content::Document(Box::new(session.document().clone())));
        writer.finish();
        assert_eq!((disk.documents(), writer.stats().failed), (1, 0));
        fs::remove_dir_all(&sessions).unwrap();
    }
}
