//! What a game saves of a run (M3 G1): which zone it's in, B4's [`ZoneStart`] there (its latest checkpoint
//! and the encounters it has cleared), Q2's story flags and the look each playable kind wears (M6 W19). Never a fight in progress (m3-plan §3): a run
//! continued from it starts at that checkpoint with those encounters cleared and those flags set, as a new
//! run, and its file says so ([`RunStart`]).
//!
//! It lives in a [`ProgressStore`], apart from the settings, and a [`Kept`](crate::kept::Kept) writes it
//! off the frame. [`Progress::after`] says when a run has moved on enough to write it again: a checkpoint
//! reached, an encounter cleared or a flag changed.

use std::path::Path;

use bevy_reflect::TypePath;
use sapphire_core::Name;
use sapphire_gameplay::replay::RunStart;
use sapphire_gameplay::{EncounterPhase, FlagValues, Flags, SimZone, ZoneStart};
use sapphire_reflect::{Decoder, VersionError, Versioned, decode_versioned};
use sapphire_save::ProgressStore;
use sapphire_serialize::AssetId;
use serde::{Deserialize, Serialize};

use crate::LOG_TARGET;

/// A run's place in the game, as a save holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypePath)]
#[serde(deny_unknown_fields)]
#[type_path = "sapphire::game"]
pub struct Progress {
    /// The zone the run is in, by its document's ID.
    pub zone: AssetId,
    /// Where in it a run continued starts.
    pub start: ZoneStart,
    /// The story so far, including flags a newer registry no longer names, which stay in the file.
    #[serde(deserialize_with = "sorted_flags")]
    pub flags: FlagValues,
    /// The look each playable kind wears (M6 W19), by the kind's ID and its variant's, a kind once, sorted by
    /// kind: a kind not here wears its own. A save read back is put in that order, the first of a kind listed
    /// twice kept, so a hand-edited one (`--progress`, `tests/saves/`) finds every kind it lists. Presentation
    /// only, read by no step, so a run's checksum is the same whatever its kinds wear.
    #[serde(default, deserialize_with = "sorted_looks")]
    pub looks: Vec<(AssetId, AssetId)>,
}

/// The frame checks flags by binary search. Keep equal hashes in their original order for replay.
fn sorted_flags<'de, D: serde::Deserializer<'de>>(data: D) -> Result<FlagValues, D::Error> {
    let mut values = FlagValues::deserialize(data)?;
    values.flags.sort_by_key(|&(hash, _)| hash);
    Ok(values)
}

/// A save's `looks` as [`Progress::look`] finds them: sorted by kind, a kind once (the first listed).
fn sorted_looks<'de, D: serde::Deserializer<'de>>(data: D) -> Result<Vec<(AssetId, AssetId)>, D::Error> {
    let mut looks = Vec::<(AssetId, AssetId)>::deserialize(data)?;
    looks.sort_by_key(|&(kind, _)| kind);
    looks.dedup_by_key(|&mut (kind, _)| kind);
    Ok(looks)
}

impl Versioned for Progress {
    /// 1: M3 G1. 2: M6 W19, `looks`; a version 1 save reads with every kind in its own look.
    const VERSION: u32 = 2;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        decode_versioned::<v1::Progress, D>(version, data).map(Into::into)
    }
}

/// The save as M3 G1 wrote it, before a kind could wear another look.
mod v1 {
    use sapphire_gameplay::{FlagValues, ZoneStart};
    use sapphire_reflect::Versioned;
    use sapphire_serialize::AssetId;
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Progress {
        zone: AssetId,
        start: ZoneStart,
        #[serde(deserialize_with = "super::sorted_flags")]
        flags: FlagValues,
    }

    impl Versioned for Progress {
        const VERSION: u32 = 1;
    }

    impl From<Progress> for super::Progress {
        fn from(Progress { zone, start, flags }: Progress) -> Self {
            Self { zone, start, flags, looks: Vec::new() }
        }
    }
}

impl Progress {
    /// A new game's, in `zone`: from where it starts, with nothing cleared and no flag set.
    #[must_use]
    pub fn new_game(zone: AssetId) -> Self {
        Self { zone, start: ZoneStart::default(), flags: FlagValues::default(), looks: Vec::new() }
    }

    /// The look the playable kind `kind` wears: its variant's ID, or `None` for its own.
    #[must_use]
    pub fn look(&self, kind: AssetId) -> Option<AssetId> {
        let at = self.looks.binary_search_by_key(&kind, |&(kind, _)| kind).ok()?;
        Some(self.looks[at].1)
    }

    /// The same progress with the playable kind `kind` wearing `look` (`None`: its own), if that's news.
    #[must_use]
    pub fn wearing(&self, kind: AssetId, look: Option<AssetId>) -> Option<Self> {
        if self.look(kind) == look {
            return None;
        }
        let mut looks = self.looks.clone();
        looks.retain(|&(worn_by, _)| worn_by != kind);
        looks.extend(look.map(|look| (kind, look)));
        looks.sort_unstable_by_key(|&(kind, _)| kind);
        Some(Self { looks, ..self.clone() })
    }

    /// What a run continued from it starts from, if it's a save of `zone`, the flow's: a save of another
    /// zone can't be continued here, and the log says why. Of its flags, those `registered` still names; the
    /// log counts the rest, which the save keeps.
    #[must_use]
    pub fn run_start(&self, zone: AssetId, registered: &[Name]) -> Option<RunStart> {
        if self.zone != zone {
            tracing::warn!(
                target: LOG_TARGET,
                saved = %self.zone,
                flow = %zone,
                "the save is of another zone than the flow's, so there's nothing to continue"
            );
            return None;
        }
        let starting = self.flags.starting(registered);
        if !starting.ignored.is_empty() {
            let ignored = starting.ignored.len();
            tracing::warn!(target: LOG_TARGET, ignored, "the save has flags the registry no longer names");
        }
        Some(RunStart { zone: Some(self.start.clone()), flags: starting.flags })
    }

    /// Whether a run in its zone, `zone`, has moved on from this with `flags`: a checkpoint reached, an
    /// encounter cleared or a flag changed. What a frame asks, so it allocates nothing; [`Self::after`] then
    /// says what to write.
    #[must_use]
    pub fn moved_on(&self, zone: &SimZone, flags: &Flags) -> bool {
        let checkpoint = zone.latest_checkpoint().and_then(|id| zone.checkpoint_name(id));
        self.moved_on_at(zone, flags, checkpoint)
    }

    pub(crate) fn moved_on_at(&self, zone: &SimZone, flags: &Flags, checkpoint: Option<&str>) -> bool {
        if checkpoint != self.start.checkpoint.as_deref() {
            return true;
        }
        let mut cleared = 0;
        for encounter in
            zone.encounters().iter().filter(|encounter| encounter.phase() == EncounterPhase::Cleared)
        {
            if self.start.cleared.binary_search(&encounter.id()).is_err() {
                return true;
            }
            cleared += 1;
        }
        if cleared != self.start.cleared.len() {
            return true;
        }
        // A flag the save holds and this run hasn't set stays in the save: only what's set can move it on.
        flags.iter().any(|(name, value)| {
            let held = self.flags.flags.binary_search_by_key(&name.as_u64(), |&(hash, _)| hash);
            held.map_or(true, |at| self.flags.flags[at].1 != value)
        })
    }

    /// The progress a run in its zone has made, if that's moved on from this: `start` and `flags` are what the
    /// run holds now (`Simulation::zone_start` and `Simulation::flags`). `None` for nothing new, which writes
    /// nothing.
    #[must_use]
    pub fn after(&self, start: &ZoneStart, flags: &Flags) -> Option<Self> {
        let values = flags.values(Some(&self.flags));
        (self.start != *start || self.flags != values).then(|| Self {
            zone: self.zone,
            start: start.clone(),
            flags: values,
            looks: self.looks.clone(),
        })
    }
}

/// The game's save, `progress` in `dir`, written by `write`, which a game makes durable.
pub fn progress_store(dir: &Path, write: fn(&Path, &[u8]) -> std::io::Result<()>) -> ProgressStore<Progress> {
    ProgressStore::new(dir, "progress", write)
}

/// The save `store` holds, if it holds one it can read: a damaged or newer one is logged and left alone,
/// and the title offers no continue.
#[must_use]
pub fn load(store: &ProgressStore<Progress>) -> Option<Progress> {
    match store.load() {
        Ok(Some(loaded)) => {
            if loaded.fell_back() {
                tracing::warn!(target: LOG_TARGET, "the newest save didn't read, so the one before it did");
            }
            Some(loaded.value)
        }
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "the save didn't read, so there's nothing to continue");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WARD: AssetId = AssetId::from_text("0b1c2d3e-4f50-4617-8a9b-acbdcedf0f10");
    const COURT: AssetId = AssetId::from_text("1c2d3e4f-5061-4728-9bac-bdcedf0f1021");
    const HEROINE: AssetId = AssetId::from_text("2d3e4f50-6172-4839-8acb-cedf0f102132");
    const DUSK: AssetId = AssetId::from_text("3e4f5061-7283-494a-8bdc-df0f10213243");

    fn reached(checkpoint: &str, cleared: &[AssetId]) -> ZoneStart {
        ZoneStart { checkpoint: Some(checkpoint.to_owned()), cleared: cleared.to_vec() }
    }

    #[test]
    fn a_new_game_starts_where_the_zone_does_and_moves_on_as_the_run_does() {
        let none = Flags::default();
        let new = Progress::new_game(WARD);
        let fresh = RunStart { zone: Some(ZoneStart::default()), flags: Vec::new() };
        assert_eq!(new.run_start(WARD, &[]), Some(fresh));
        assert_eq!(new.after(&ZoneStart::default(), &none), None, "nothing new, nothing written");
        let market = new.after(&reached("market", &[]), &none).expect("a checkpoint reached");
        assert_eq!(market.start.checkpoint.as_deref(), Some("market"));
        let cleared = market.after(&reached("market", &[COURT]), &none).expect("an encounter cleared");
        assert_eq!(cleared.start.cleared, [COURT]);
        assert_eq!(cleared.run_start(COURT, &[]), None, "another zone's save continues nothing here");
    }

    #[test]
    fn a_flag_moves_the_save_on_and_starts_a_continued_run() {
        let answered = Name::new("ward_gate_answered");
        let mut flags = Flags::default();
        let new = Progress::new_game(WARD);
        assert!(flags.set(answered, 2));
        let set = new.after(&ZoneStart::default(), &flags).expect("a flag changed");
        assert_eq!(set.after(&ZoneStart::default(), &flags), None);
        let start = set.run_start(WARD, &[answered]).expect("the flow's zone");
        assert_eq!(start.flags, [(answered, 2)]);
        let start = set.run_start(WARD, &[]).expect("the flow's zone");
        assert!(start.flags.is_empty(), "a flag the registry dropped starts nothing");
    }

    #[test]
    fn a_continued_run_does_not_rewrite_an_unsorted_save() {
        use sapphire_gameplay::replay::{LiveMoves, Recording, SCENARIOS, find_scenario};

        let scenario = find_scenario(&SCENARIOS, "cart-yard").unwrap();
        let names = [Name::new("one"), Name::new("two")];
        let retired = Name::new("retired").as_u64();
        let mut saved = Progress::new_game(WARD);
        saved.flags.flags = vec![(names[0].as_u64(), 2), (names[1].as_u64(), 3), (retired, 4)];
        saved.flags.flags.sort_by_key(|&(hash, _)| std::cmp::Reverse(hash));
        let bytes = sapphire_serialize::to_save(&saved).unwrap();
        let read: Progress = sapphire_serialize::from_save(&bytes).unwrap();
        let start = read.run_start(WARD, &names).unwrap();
        let recording =
            Recording::starting_from(scenario, scenario.config, &LiveMoves::default(), &start, |_, _, _| {
                Ok(())
            })
            .unwrap();
        let sim = recording.simulation();
        let zone = sim.zone().unwrap();
        let start = sim.zone_start().unwrap();
        assert!(!read.moved_on(zone, sim.flags()));
        assert_eq!(read.after(&start, sim.flags()), None);
        let mut changed = sim.flags().clone();
        assert!(changed.set(names[0], 5));
        assert!(read.moved_on(zone, &changed));
        let next = read.after(&start, &changed).unwrap();
        assert!(next.flags.flags.contains(&(retired, 4)));
        assert!(!next.moved_on(zone, &changed));
    }

    #[test]
    fn a_save_comes_back_from_its_store_as_it_went() {
        let dir = std::env::temp_dir().join(format!("game_flow-progress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory of its own");
        let store = progress_store(&dir, |path, bytes| std::fs::write(path, bytes));
        assert_eq!(load(&store), None, "nothing saved yet");
        let flags = FlagValues { flags: vec![(Name::new("ward_gate_answered").as_u64(), 1)] };
        let progress = Progress { zone: WARD, start: reached("court", &[COURT]), flags, looks: Vec::new() };
        let progress = progress.wearing(HEROINE, Some(DUSK)).expect("a look chosen");
        store.write(&store.snapshot(&progress).expect("snapshots")).expect("writes");
        let loaded = load(&store);
        std::fs::remove_dir_all(&dir).expect("cleans up");
        assert_eq!(loaded, Some(progress));
    }

    #[test]
    fn a_kind_wears_one_look_and_its_own_by_default() {
        let new = Progress::new_game(WARD);
        assert_eq!(new.look(HEROINE), None, "her own");
        let dusk = new.wearing(HEROINE, Some(DUSK)).expect("news");
        assert_eq!(dusk.look(HEROINE), Some(DUSK));
        assert_eq!(dusk.wearing(HEROINE, Some(DUSK)), None, "nothing new, nothing written");
        let own = dusk.wearing(HEROINE, None).expect("back to her own");
        assert_eq!(own, new);
        let moved = dusk.after(&reached("market", &[]), &Flags::default()).expect("a checkpoint");
        assert_eq!(moved.look(HEROINE), Some(DUSK), "a run moving on keeps the look");
    }

    /// A slot in version 1's layout, read by this build with every kind in its own look. The slot is written here
    /// by a stand-in for version 1's `Progress` (its three fields, through today's store), so it holds the upgrade,
    /// not version 1's bytes as a version 1 build wrote them: nothing pins those (M6 W19).
    #[test]
    fn an_old_save_loads_with_every_kind_in_its_own_look() {
        #[derive(Serialize, Deserialize, TypePath)]
        #[type_path = "sapphire::game"]
        #[type_name = "Progress"]
        struct Old {
            zone: AssetId,
            start: ZoneStart,
            flags: FlagValues,
        }
        impl Versioned for Old {
            const VERSION: u32 = 1;
        }
        let dir = std::env::temp_dir().join(format!("game_flow-old-progress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory of its own");
        let old = ProgressStore::<Old>::new(&dir, "progress", |path, bytes| std::fs::write(path, bytes));
        let saved = Old {
            zone: WARD,
            start: reached("court", &[COURT]),
            flags: FlagValues { flags: vec![(7, 3), (2, 1), (7, 2)] },
        };
        old.write(&old.snapshot(&saved).expect("snapshots")).expect("writes");
        let store = progress_store(&dir, |path, bytes| std::fs::write(path, bytes));
        let loaded = store.load().expect("reads").expect("a save");
        std::fs::remove_dir_all(&dir).expect("cleans up");
        assert_eq!(loaded.upgraded_from, Some(1));
        let flags = FlagValues { flags: vec![(2, 1), (7, 3), (7, 2)] };
        let expected = Progress { zone: WARD, start: reached("court", &[COURT]), flags, looks: Vec::new() };
        assert_eq!(loaded.value, expected);
        assert_eq!(loaded.value.look(HEROINE), None, "the heroine in her own look");
    }

    /// A version 2 save edited by hand, its looks out of order and a kind listed twice, reads in the order
    /// [`Progress::look`] finds them by, the first of the kind kept (M6 W19).
    #[test]
    fn a_hand_edited_save_finds_every_kind_it_lists() {
        const ASTER: AssetId = AssetId::from_text("0a506172-8394-4a5b-8ced-f0f102132435");
        const NIGHT: AssetId = AssetId::from_text("50617283-94a5-4b6c-9dfe-0f1021324354");
        assert!(ASTER < HEROINE, "out of order as listed below");
        let text = format!(
            "(type: \"sapphire::game::Progress\", version: 2, data: (zone: \"{WARD}\", \
             start: (checkpoint: None, cleared: []), flags: (flags: []), \
             looks: [(\"{HEROINE}\", \"{DUSK}\"), (\"{ASTER}\", \"{NIGHT}\"), (\"{HEROINE}\", \"{NIGHT}\")]))"
        );
        let progress: Progress = sapphire_serialize::from_ron(&text).expect("reads");
        assert_eq!(progress.looks, [(ASTER, NIGHT), (HEROINE, DUSK)]);
        assert_eq!(progress.look(HEROINE), Some(DUSK));
        assert_eq!(progress.look(ASTER), Some(NIGHT));
    }

    /// The version 1 saves the repository holds (`tests/saves/`, RON, which `game-ward-checkpoint` continues),
    /// read by this build as the sandbox's `--progress` reads them: every kind in its own look (M6 W19).
    #[test]
    fn the_committed_version_1_saves_load_with_every_kind_in_its_own_look() {
        let saves = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/saves");
        for name in ["ward-court.progress.ron", "ward-gate.progress.ron"] {
            let text = std::fs::read_to_string(saves.join(name)).expect("a committed save");
            assert!(text.contains("version: 1,"), "{name} is a version 1 save");
            let progress: Progress =
                sapphire_serialize::from_ron(&text).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(progress.looks.is_empty(), "{name}: every kind in its own look");
            assert_eq!(progress.look(HEROINE), None, "{name}");
        }
    }
}
