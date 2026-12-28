//! A running app's audio over live link (M6 U12b, `dev` builds): what it reports when a tool asks, and what a pushed
//! audio pack changes in its mixer.
//!
//! - **The report** ([`LiveAudio::report`]) is built when the link asks, from what the last update left: the
//!   mixer's counters, each bus's meter by the mix's names, the pause asked for, and every voice it keeps
//!   ([`AudioSystem::playing`]), at most [`MAX_REPORTED_VOICES`]. Nothing is kept for it between asks, so a frame
//!   pays nothing for it; the reply is its one allocation.
//! - **A pushed pack** (the editor's cooked `audio.spack`, or a voice language's `vo_<locale>`) is read again by the
//!   asset server as any pushed pack is ([`Content::apply_pack`]). The mixer holds its own copies, so the app notes
//!   each held cue's, sound's and score's cooked hash before the pack lands ([`LiveAudio::note_new`]) and compares
//!   after ([`LiveAudio::reload_changed`]), each hash beside what it was of (a cue, a sound or the score). Each
//!   sound whose hash moved is read again and held by the stage's one rule ([`sound_uses_of`]) over every cue the
//!   mixer holds (a stinger an effect's, a zone's ambience cue it was given a zone's, a line's if a voice table
//!   speaks by it, an effect's otherwise) and the score, each sound by [`Holding::of`], so a new stem, line take or
//!   long bed streams; the ambience's streamed cues are counted again from what the mixer then holds. Each cue whose hash moved is added
//!   again by U4b's rule ([`AudioSystem::add_cue`]): a voice playing goes on following if the tree and curves are
//!   the same and holds what it sounds like if not, and the next start plays the new cue. A changed score is added
//!   again as U12a's hot reload adds one, swapped in place where it can be, with its stingers the mixer doesn't
//!   hold read; and when a sound read again is a stem the music holds, whose voices keep the sound they started
//!   with, the score ends as a stop ends it and the next request starts it on the new sounds (U12a's rule). What
//!   the mixer holds is noted again whenever its held generation moves (a voice language swapped for another as
//!   big, say), and what it let go is dropped. One whose server copy something else still holds (a residency in
//!   flight) would read as it was: it's left, its old hash kept, for the next push. A voice language's line table
//!   isn't read again: its cues and sounds are, by the same path.

use std::collections::HashSet;
use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_assets::score::Score;
use sapphire_assets::sound::Sound;
use sapphire_audio::{AudioBackend, AudioStats, AudioSystem, Holding, PlayingVoice, SoundUses};
use sapphire_livelink::protocol::{AudioCounters, AudioReport, BusReport, MAX_REPORTED_VOICES, VoiceReport};
use sapphire_platform::AppInitError;
use sapphire_render::Renderer;
use sapphire_rhi::GpuContext;

use super::{CueRole, Desk, DeviceAudio, Held, OfflineAudio, Playback, sound_uses_of};
use crate::LOG_TARGET;
use crate::content::Content;

/// [`sapphire_audio::PAUSE_SNAPSHOT`]'s name, as a report says it.
const PAUSE: &str = "pause";

/// What [`LiveAudio::reload_changed`] added again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioReloaded {
    pub cues: u32,
    pub sounds: u32,
    pub score: bool,
}

impl AudioReloaded {
    /// Nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A stage's audio as live link reaches it: [`DeviceAudio`] in a window, [`OfflineAudio`] offscreen.
pub trait LiveAudio {
    /// Notes the cooked hash of what the mixer holds that it hasn't noted, as the mounted packs have it now: what
    /// [`Self::reload_changed`] compares with once a pushed pack lands. Everything the first time, then only when
    /// the mixer's held generation moved (a voice language's lines added or taken out, say); otherwise it compares
    /// two numbers and allocates nothing, so it's called every frame no pack landed.
    fn note_new(&mut self, content: &Content);

    /// Adds again what a pushed pack changed since [`Self::note_new`] (see the [module docs](self)), and notes the
    /// new hashes. A sound that won't read or decode is the error, and what came before it is added.
    fn reload_changed(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<AudioReloaded, AppInitError>;

    /// The mixer as of the last update, for a tool's mix desk.
    fn report(&self) -> AudioReport;
}

impl Playback {
    fn reload<B: AudioBackend>(
        &mut self,
        system: &mut AudioSystem<B>,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<AudioReloaded, AppInitError> {
        let ambience = Ambience {
            held: &self.zone_cues.held,
            leaving: &self.zone_cues.leaving,
            streams: &mut self.ambience_streams,
        };
        reload(system, self.score, &mut self.desk, ambience, content, renderer, gpu)
    }
}

impl LiveAudio for DeviceAudio {
    fn note_new(&mut self, content: &Content) {
        note(&self.system, self.playback.score, content, &mut self.playback.desk, false);
    }

    fn reload_changed(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<AudioReloaded, AppInitError> {
        self.playback.reload(&mut self.system, content, renderer, gpu)
    }

    fn report(&self) -> AudioReport {
        report(&self.system, &self.stats(), &self.playback.desk)
    }
}

impl LiveAudio for OfflineAudio {
    fn note_new(&mut self, content: &Content) {
        note(&self.system, self.playback.score, content, &mut self.playback.desk, false);
    }

    fn reload_changed(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<AudioReloaded, AppInitError> {
        self.playback.reload(&mut self.system, content, renderer, gpu)
    }

    fn report(&self) -> AudioReport {
        report(&self.system, &self.stats(), &self.playback.desk)
    }
}

/// A zone's ambience as a reload sees it: the cues the mixer was given as a zone's, and the ambience's cues that
/// stream, counted again after.
struct Ambience<'a> {
    held: &'a [AssetId],
    /// Those of them leaving the mixer once silent (M6 line 51): a zone's still, until they've gone.
    leaving: &'a [AssetId],
    streams: &'a mut Vec<AssetId>,
}

/// What a noted hash was of: a held cue, a sound or a score, so a reload reads it again as what it was even when the
/// mixer has since let it go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Noted {
    Cue,
    Sound,
    Score,
}

/// Notes the hashes of what `system` holds: all of them again with `again`; else, once the mixer's held generation
/// moved, those it holds now (a hash noted before kept, so a push not yet compared isn't missed), those it let go
/// dropped.
fn note<B: AudioBackend>(
    system: &AudioSystem<B>,
    score: Option<AssetId>,
    content: &Content,
    desk: &mut Desk,
    again: bool,
) {
    let generation = system.held_generation();
    if !again && desk.noted_generation == Some(generation) {
        return;
    }
    desk.noted_generation = Some(generation);
    let before = std::mem::take(&mut desk.noted);
    let (cues, sounds) = system.held();
    let held = cues
        .map(|id| (id, Noted::Cue))
        .chain(sounds.map(|id| (id, Noted::Sound)))
        .chain(score.map(|id| (id, Noted::Score)));
    for (id, kind) in held {
        let kept = (!again).then(|| before.get(&id).filter(|(was, _)| *was == kind)).flatten();
        if let Some(&noted) = kept {
            desk.noted.insert(id, noted);
        } else if let Some(hash) = content.cooked_hash(id) {
            desk.noted.insert(id, (kind, hash));
        }
    }
}

fn reload<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    score: Option<AssetId>,
    desk: &mut Desk,
    ambience: Ambience<'_>,
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
) -> Result<AudioReloaded, AppInitError> {
    // What the mixer let go since it was noted (a zone's ambience leaving, M6 line 51, on the frame the pack lands)
    // isn't added again: it reads again when asked.
    note(system, score, content, desk, false);
    let mut changed: Vec<(AssetId, Noted, [u8; 32])> = desk
        .noted
        .iter()
        .filter(|&(&id, (_, hash))| content.cooked_hash(id).is_some_and(|now| now != *hash))
        .map(|(&id, &(kind, hash))| (id, kind, hash))
        .collect();
    if changed.is_empty() {
        return Ok(AudioReloaded::default());
    }
    changed.sort_unstable_by_key(|&(id, _, _)| id);
    let of = |kind: Noted| changed.iter().filter(move |(_, was, _)| *was == kind).map(|&(id, _, _)| id);
    let score_changed = of(Noted::Score).next().filter(|&id| Some(id) == score);
    let cues: Vec<AssetId> = of(Noted::Cue).collect();
    let sounds: Vec<AssetId> = of(Noted::Sound).collect();
    // The server's copies go first, so the reads take the pushed bytes: every held cue and the score, which hold
    // their sounds as dependencies, then the changed sounds. What's let go reads again when asked. One something
    // else still holds (a residency in flight) would read as it was: it's left for the next push, its old hash kept.
    let parents: Vec<AssetId> = system.held().0.chain(score).collect();
    content.let_go_audio(parents, &sounds);
    let stale: Vec<(AssetId, Noted, [u8; 32])> =
        changed.iter().copied().filter(|&(id, _, _)| content.is_resident(id)).collect();
    if !stale.is_empty() {
        tracing::warn!(
            target: LOG_TARGET,
            stale = stale.len(),
            "a pushed pack's audio still held elsewhere: added again at the next push"
        );
    }
    let fresh = |id: &AssetId| stale.iter().all(|&(was, _, _)| was != *id);
    let cues: Vec<AssetId> = cues.into_iter().filter(fresh).collect();
    let sounds: Vec<AssetId> = sounds.into_iter().filter(fresh).collect();
    let score_changed = score_changed.filter(fresh);

    let mut read: HashSet<AssetId> = system.held().1.filter(|id| !sounds.contains(id)).collect();
    let mut sounds_read = Vec::new();
    let mut cues_read = Vec::with_capacity(cues.len());
    for &id in &cues {
        let (cue, cue_sounds) = content.load_cue(id, &mut read, renderer, gpu)?;
        sounds_read.extend(cue_sounds);
        cues_read.push((id, cue));
    }
    // A changed score, and its stingers (M6 U9) the mixer doesn't hold yet, as the stage's load reads them.
    let mut stingers: Vec<AssetId>;
    let score_read = match score_changed {
        Some(id) => {
            let (new, stems) = content.load_score(id, &mut read, renderer, gpu)?;
            new.check().map_err(|error| AppInitError::msg(format!("the score {id}: {error}")))?;
            sounds_read.extend(stems);
            stingers = new.stingers().collect();
            stingers.sort_unstable();
            stingers.dedup();
            for &stinger in &stingers {
                if !system.holds_cue(stinger) && !cues.contains(&stinger) {
                    let (cue, cue_sounds) = content.load_cue(stinger, &mut read, renderer, gpu)?;
                    sounds_read.extend(cue_sounds);
                    cues_read.push((stinger, cue));
                }
            }
            Some((id, new))
        }
        None => {
            stingers = system
                .held_scores()
                .filter(|&(id, _)| Some(id) == score)
                .flat_map(|(_, s)| s.stingers())
                .collect();
            None
        }
    };
    let rest: Vec<AssetId> = sounds.iter().copied().filter(|id| !read.contains(id)).collect();
    sounds_read.extend(content.load_sounds(&rest, &mut read, renderer, gpu)?);

    // Each sound held by the stage's one rule over every cue the mixer holds (as pushed, where it was) and the
    // score: a stinger an effect's, a cue given as a zone's a zone's, a line's if a voice table speaks by it, an
    // effect's otherwise.
    let role = |id: AssetId, stingers: &[AssetId]| {
        if stingers.contains(&id) {
            CueRole::Effect
        } else if ambience.held.binary_search(&id).is_ok() || ambience.leaving.contains(&id) {
            CueRole::Ambience
        } else if system.voice_route().speaks_by(id) {
            CueRole::Line
        } else {
            CueRole::Effect
        }
    };
    let pushed = |id: AssetId| cues_read.iter().find(|(read, _)| *read == id).map(|(_, cue)| cue);
    let held = system.held_cues().filter(|&(id, _)| pushed(id).is_none());
    let cues_used =
        held.chain(cues_read.iter().map(|(id, cue)| (*id, cue))).map(|(id, cue)| (role(id, &stingers), cue));
    let scores: Vec<&Score> = match &score_read {
        Some((_, new)) => vec![new],
        None => system.held_scores().map(|(_, held)| held).collect(),
    };
    let uses = sound_uses_of(cues_used, scores);

    // A cue-only change can move an unchanged sound into or out of a shared effect.
    let old_stingers: Vec<_> = system.held_scores().flat_map(|(_, score)| score.stingers()).collect();
    let before = sound_uses_of(
        system.held_cues().map(|(id, cue)| (role(id, &old_stingers), cue)),
        system.held_scores().map(|(_, score)| score),
    );
    let mut recheck: Vec<_> = uses
        .changed_from(&before)
        .filter(|id| fresh(id) && !sounds_read.iter().any(|(sound, _)| sound == id))
        .collect();
    if !recheck.is_empty() {
        recheck.sort_unstable();
        let candidates = content.load_sounds(&recheck, &mut HashSet::new(), renderer, gpu)?;
        sounds_read.extend(candidates.into_iter().filter(|(id, sound)| {
            system.streams_sound(*id) != Some(Holding::of(sound, uses.of_sound(*id)).streams())
        }));
    }
    let restart = sounds_read.iter().any(|(id, _)| system.music_holds(*id));
    let reloaded = AudioReloaded {
        cues: cues_read.len() as u32,
        sounds: sounds_read.len() as u32,
        score: score_read.is_some() || restart,
    };
    let streamed = replace_sounds(system, &uses, sounds_read, restart)?;
    let lets_go: Vec<AssetId> = cues_read.iter().map(|(id, _)| *id).chain(score_changed).collect();
    for (id, cue) in cues_read {
        system.add_cue(id, cue);
    }
    if let Some((id, new)) = score_read {
        let added = system.add_score(id, new);
        tracing::info!(target: LOG_TARGET, score = %id, ?added, restart, "a pushed score added again");
    } else if restart {
        tracing::info!(target: LOG_TARGET, "a pushed stem the music holds: the score starts again");
    }
    // The mixer streams from its own copies, as at load: the server lets its go again.
    content.let_go_audio(lets_go, &streamed);
    // The ambience's cues that stream, as the mixer holds them now: a bed pushed long enough to stream counts toward
    // the ambience's rings, and one pushed short enough to be held whole no longer does.
    *ambience.streams = super::streaming_ambience(system, ambience.held, ambience.leaving);
    note(system, score, content, desk, true);
    for (id, kind, hash) in stale {
        desk.noted.insert(id, (kind, hash));
    }
    tracing::info!(
        target: LOG_TARGET,
        cues = reloaded.cues,
        sounds = reloaded.sounds,
        score = reloaded.score,
        "a pushed pack's audio added again"
    );
    Ok(reloaded)
}

/// Validate the entire push before stopping a stem or changing any sound or mouth curve.
fn replace_sounds<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    uses: &SoundUses,
    sounds: Vec<(AssetId, Sound)>,
    restart: bool,
) -> Result<Vec<AssetId>, AppInitError> {
    let mut prepared = Vec::with_capacity(sounds.len());
    for (id, mut sound) in sounds {
        let failed = |error| AppInitError::msg(format!("the sound {id}: {error}"));
        let mouth = sound.mouth.take();
        let held = if Holding::of(&sound, uses.of_sound(id)).streams() {
            sound.check_stream().map_err(failed)?;
            Held::Streamed(Arc::new(sound))
        } else {
            Held::Whole(sound.decode().map_err(failed)?)
        };
        prepared.push((id, held, mouth));
    }
    if restart {
        system.restart_music();
    }
    let mut streamed = Vec::new();
    for (id, held, mouth) in prepared {
        if let Some(mouth) = mouth {
            system.add_mouth(id, mouth);
        } else {
            system.remove_mouth(id);
        }
        match held {
            Held::Whole(decoded) => system.add_sound(id, &decoded),
            Held::Streamed(sound) => {
                system.add_streamed_sound(id, sound);
                streamed.push(id);
            }
        }
    }
    Ok(streamed)
}

fn report<B: AudioBackend>(system: &AudioSystem<B>, stats: &AudioStats, desk: &Desk) -> AudioReport {
    let device = stats.device;
    let counters = AudioCounters {
        voices: stats.voices,
        virtual_voices: stats.virtual_voices,
        following: stats.voices_following,
        streams: stats.streams.open,
        underruns: stats.streams.underruns,
        decoded_bytes: stats.decoded_bytes,
        cues_played: stats.cues_played,
        dropped: stats.dropped_no_output + stats.dropped_voice_limit + stats.dropped_unknown,
        stolen: stats.voices_stolen,
        virtualized: stats.voices_virtualized,
        revived: stats.voices_revived,
        rays: stats.occlusion.rays_last_frame,
        ray_budget: stats.occlusion.budget,
        update_us: stats.update.as_micros().min(u128::from(u32::MAX)) as u32,
        mix_load: device.mix_load(),
    };
    let buses = desk
        .buses
        .iter()
        .zip(system.bus_levels().chain(std::iter::repeat(None)))
        .map(|(name, level)| BusReport {
            name: name.clone(),
            peak_db: level.map(|level| level.peak_db),
            rms_db: level.map(|level| level.rms_db),
        })
        .collect();
    let voices = system.playing().take(MAX_REPORTED_VOICES).map(|voice| voice_report(&voice)).collect();
    AudioReport {
        playing: true,
        device: device.state.to_string(),
        counters,
        buses,
        snapshots: if desk.paused { vec![PAUSE.to_owned()] } else { Vec::new() },
        voices,
    }
}

fn voice_report(voice: &PlayingVoice) -> VoiceReport {
    VoiceReport {
        cue: voice.cue,
        sound: voice.sound,
        bus: voice.bus.mix_name().to_owned(),
        real: voice.real,
        priority: voice.priority,
        gain_db: voice.gain_db,
        occlusion: voice.occlusion,
        following: voice.following,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sapphire_audio::{MockBackend, UsedBy};

    #[test]
    fn a_cue_only_push_rechecks_a_shared_line_and_a_bad_last_take_preserves_it() {
        let [voice, effect] = [1, 2].map(|n| AssetId::from_bytes([n; 16]));
        let file = Sound::from_vorbis(
            include_bytes!("../../../../content/audio/generated/music/lantern_pad.ogg").to_vec(),
        )
        .unwrap();
        let line = SoundUses::of([(UsedBy::Line, [voice]), (UsedBy::Effect, [effect])]);
        let shared = SoundUses::of([(UsedBy::Line, [voice]), (UsedBy::Effect, [voice])]);
        assert_eq!(shared.changed_from(&line).collect::<Vec<_>>(), [voice]);
        assert_eq!(line.changed_from(&shared).collect::<Vec<_>>(), [voice]);
        let mut system = AudioSystem::new(MockBackend::new());
        system.add_streamed_sound(voice, Arc::new(file.clone()));
        let generation = system.held_generation();
        let voiced = file.clone().with_mouth().unwrap();
        let mut bad = file.clone();
        bad.frames += 1;
        assert!(
            replace_sounds(&mut system, &shared, vec![(voice, voiced.clone()), (effect, bad.clone())], true)
                .is_err()
        );
        assert!(replace_sounds(&mut system, &line, vec![(voice, bad)], true).is_err());
        assert_eq!(system.held_generation(), generation);
        assert_eq!(system.streams_sound(voice), Some(true));
        assert!(system.mouth(voice).is_none());
        replace_sounds(&mut system, &shared, vec![(voice, voiced)], false).unwrap();
        assert!(system.mouth(voice).is_some());
        assert_eq!(system.streams_sound(voice), Some(false));
        replace_sounds(&mut system, &line, vec![(voice, file)], false).unwrap();
        assert!(system.mouth(voice).is_none());
        assert_eq!(system.streams_sound(voice), Some(true));
    }
}
