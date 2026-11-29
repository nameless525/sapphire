//! A score's stems by phase (M3 A1): which play, and the bar a change of phase lands on.
//!
//! Every stem of a score loops from the same first frame, the silent ones at
//! [`SILENCE_DB`], so they stay in time with one another; a phase is the set that's up. A change of
//! phase fades the stems that differ on the next bar line of the music's clock, as the mixer counts
//! it, so the frame that asks only has to ask a little ahead: [`LEAD_SECONDS`].
//!
//! A request can name a phase to play in place of the one it asks for, if the score has it (M3 Z5a,
//! [`MusicRequest::instead`]): a boss's named phase, which the simulation keeps only as a [`Name`], so the
//! score's phases are matched by their names' hashes. A score without it plays the phase asked for, and
//! that's no error: a boss's phase may be named for its bar or its screen alone.

use std::collections::HashMap;
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::cue::SILENCE_DB;
use sapphire_assets::score::{MAX_STEMS, Score};
use sapphire_core::Name;

use crate::LOG_TARGET;
use crate::backend::{AudioBackend, StemStart};
use crate::voice::fnv1a;

/// How far ahead of a bar line a change must be asked to land on it. The clock a frame reads is up to
/// one device callback old, and the command lands at the next: on desktop and phone devices each is
/// 5 to 20 ms. A change asked closer to the line takes the bar after.
pub const LEAD_SECONDS: f64 = 0.05;

/// The music asked for this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicRequest<'a> {
    /// The score, added with [`AudioSystem::add_score`](crate::AudioSystem::add_score).
    pub score: AssetId,
    /// One of its phases, by name.
    pub phase: &'a str,
    /// The phase to play in place of `phase` if the score has one of this name: a boss's (M3 Z5a). Without
    /// one, `phase` plays, and nothing counts as unknown.
    pub instead: Option<Name>,
}

/// A score, with each phase's stems as a mask.
struct LoadedScore {
    score: Score,
    /// Bit `n` set: stem `n` plays in that phase.
    masks: Vec<u8>,
    /// Each phase's name, hashed, for [`MusicRequest::instead`].
    names: Vec<Name>,
}

impl LoadedScore {
    /// The phase `request` plays: its `instead`, if the score has that, or its `phase`.
    fn phase_of(&self, request: MusicRequest<'_>) -> Option<usize> {
        let instead = request.instead.and_then(|name| self.names.iter().position(|&known| known == name));
        instead.or_else(|| self.score.phase(request.phase))
    }

    fn beat_seconds(&self) -> f64 {
        60.0 / f64::from(self.score.tempo_bpm)
    }

    fn fade(&self) -> Duration {
        Duration::from_secs_f64(f64::from(self.score.fade_beats) * self.beat_seconds())
    }

    fn gain_of(&self, mask: u8, stem: usize) -> f32 {
        if mask & (1 << stem) != 0 { self.score.volume_db } else { SILENCE_DB }
    }
}

/// The score playing.
struct Playing {
    score: AssetId,
    /// Readied, and told to play on a later frame ([`AudioBackend::load_music`]).
    started: bool,
    /// The stems up, or going up at the bar.
    mask: u8,
    /// What was last asked for: the phase's name hashed and the one in its place, so a frame asking the same
    /// compares two numbers.
    asked: (u64, Option<Name>),
}

/// What `request` asks for, as [`Playing::asked`] keeps it.
fn asked(request: MusicRequest<'_>) -> (u64, Option<Name>) {
    (fnv1a(request.phase.as_bytes()), request.instead)
}

/// What [`Music::update`] did, for the stats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MusicCounts {
    pub phase_changes: u64,
    pub unknown_phases: u64,
}

/// The scores, and the one playing.
#[derive(Default)]
pub(crate) struct Music {
    scores: HashMap<AssetId, LoadedScore>,
    playing: Option<Playing>,
    /// A score that couldn't start, not tried again.
    failed: Option<AssetId>,
    pub counts: MusicCounts,
}

impl Music {
    pub fn add_score(&mut self, id: AssetId, score: Score) {
        let masks = score
            .phases
            .iter()
            .map(|phase| {
                // `Score::check` held every name to a stem.
                phase.play.iter().filter_map(|name| score.stem(name)).fold(0, |mask, stem| mask | 1 << stem)
            })
            .collect();
        let names = score.phases.iter().map(|phase| Name::new(&phase.name)).collect();
        self.scores.insert(id, LoadedScore { score, masks, names });
    }

    /// Forgets the score playing, which the mixer ended with its mix (M6 U2): the next request starts it again.
    pub fn forget_playing(&mut self) {
        self.playing = None;
        self.failed = None;
    }

    /// The sounds of the stems the score `request` asks for would start, as [`Self::update`] would start it now if
    /// the output plays (M6 U8b): none while it plays already, if it failed, or if it isn't loaded.
    pub fn starting(&self, request: Option<MusicRequest<'_>>) -> impl Iterator<Item = AssetId> + '_ {
        let score = request.map(|request| request.score).filter(|&score| {
            self.playing.as_ref().is_none_or(|playing| playing.score != score) && self.failed != Some(score)
        });
        score
            .and_then(|score| self.scores.get(&score))
            .into_iter()
            .flat_map(|loaded| loaded.score.stems.iter().map(|stem| stem.sound))
    }

    /// One frame: starts, changes or ends the music as `request` asks. `plays` says whether the output
    /// would be heard, without which nothing starts.
    pub fn update(
        &mut self,
        request: Option<MusicRequest<'_>>,
        plays: bool,
        backend: &mut impl AudioBackend,
    ) {
        let Some(request) = request else {
            if let Some(playing) = self.playing.take() {
                let fade = self.scores.get(&playing.score).map_or(Duration::ZERO, LoadedScore::fade);
                backend.stop_music(fade);
            }
            return;
        };
        match &mut self.playing {
            Some(playing) if playing.score == request.score => {
                // A streamed stem's first frames first, so the first beat comes with its sound (M6 U8b).
                if !playing.started && backend.music_ready() {
                    playing.started = true;
                    backend.play_music();
                }
                self.change_phase(request, backend);
            }
            _ if plays && self.failed != Some(request.score) => self.start(request, backend),
            _ => {}
        }
    }

    /// Readies `request`'s score at its phase, ending what played before over its own fade.
    fn start(&mut self, request: MusicRequest<'_>, backend: &mut impl AudioBackend) {
        let Some(loaded) = self.scores.get(&request.score) else {
            self.failed = Some(request.score);
            tracing::warn!(target: LOG_TARGET, score = %request.score, "no music: the score isn't loaded");
            return;
        };
        let mask = match loaded.phase_of(request) {
            Some(phase) => loaded.masks[phase],
            None => {
                self.counts.unknown_phases += 1;
                0
            }
        };
        // On the stack: past the score's own count, the rest are never read.
        let stems: [StemStart; MAX_STEMS] = std::array::from_fn(|index| {
            let stem = loaded.score.stems.get(index).unwrap_or(&loaded.score.stems[0]);
            StemStart { sound: stem.sound, gain_db: loaded.gain_of(mask, index) }
        });
        let fade = self
            .playing
            .as_ref()
            .and_then(|playing| self.scores.get(&playing.score))
            .map_or(Duration::ZERO, LoadedScore::fade);
        match backend.load_music(loaded.score.tempo_bpm, &stems[..loaded.score.stems.len()], fade) {
            Ok(()) => {
                self.playing =
                    Some(Playing { score: request.score, started: false, mask, asked: asked(request) });
            }
            Err(error) => {
                self.playing = None;
                self.failed = Some(request.score);
                tracing::warn!(target: LOG_TARGET, score = %request.score, %error, "no music");
            }
        }
    }

    /// Fades the stems `request`'s phase changes on the next bar line it can make.
    fn change_phase(&mut self, request: MusicRequest<'_>, backend: &mut impl AudioBackend) {
        let Some(playing) = &mut self.playing else { return };
        let asked = asked(request);
        if asked == playing.asked {
            return;
        }
        playing.asked = asked;
        let loaded = &self.scores[&playing.score];
        let Some(index) = loaded.phase_of(request) else {
            // The stems stay as they were.
            self.counts.unknown_phases += 1;
            return;
        };
        self.counts.phase_changes += 1;
        let mask = loaded.masks[index];
        if mask == playing.mask {
            return;
        }
        let bar = next_bar(backend.music_beats(), loaded);
        let fade = loaded.fade();
        for stem in 0..loaded.score.stems.len() {
            if (mask ^ playing.mask) & (1 << stem) != 0 {
                backend.fade_stem(stem, loaded.gain_of(mask, stem), bar, fade);
            }
        }
        playing.mask = mask;
    }
}

/// The first bar line at least [`LEAD_SECONDS`] after `beats`, in beats: the first, while the clock
/// hasn't run.
fn next_bar(beats: Option<f64>, loaded: &LoadedScore) -> u64 {
    let Some(beats) = beats else { return 0 };
    let per_bar = f64::from(loaded.score.beats_per_bar);
    let earliest = beats + LEAD_SECONDS / loaded.beat_seconds();
    ((earliest / per_bar).ceil() * per_bar) as u64
}

#[cfg(test)]
mod tests {
    use sapphire_assets::cue::{Bus, Cue, CueNode, HitstopResponse};
    use sapphire_assets::mix::{DuckFollow, DuckRule, DuckTarget, Mix};
    use sapphire_assets::score::{Phase, Stem};
    use sapphire_assets::sound::DecodedSound;
    use sapphire_assets::voice::{VoiceLine, VoiceLines};

    use super::*;
    use crate::backend::{BusId, DeviceState};
    use crate::mock::{MockBackend, MockCall};
    use crate::rng::CueRng;
    use crate::system::{AudioFrame, AudioSystem, BUS_FADE, CueTarget, LineRequest, Listener};
    use crate::voice::LineKey;

    const SCORE: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-000000000001");
    const STEMS: [AssetId; 3] = [
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a0"),
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a1"),
        AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a2"),
    ];
    const LINE_EN: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b0");
    const LINE_JA: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b1");
    const VOLUME_DB: f32 = -6.0;
    /// A beat at 120 beats a minute, and the score's fade.
    const HALF_A_SECOND: Duration = Duration::from_millis(500);

    fn score() -> Score {
        let phase = |name: &str, play: &[&str]| Phase {
            name: name.to_owned(),
            play: play.iter().map(|&stem| stem.to_owned()).collect(),
        };
        let stems = ["pad", "drums", "lead"].iter().zip(STEMS);
        Score {
            tempo_bpm: 120.0,
            beats_per_bar: 4,
            bars: 4,
            stems: stems.map(|(name, sound)| Stem { name: (*name).to_owned(), sound }).collect(),
            phases: vec![
                phase("waiting", &["pad"]),
                phase("running", &["pad", "drums", "lead"]),
                phase("cleared", &["pad", "lead"]),
            ],
            fade_beats: 1.0,
            volume_db: VOLUME_DB,
        }
    }

    /// The plain mix with the music down 10 dB, at once, while any voice line plays.
    fn ducking_mix() -> Mix {
        let mut mix = Mix::plain();
        mix.ducking.push(DuckRule {
            when: "voice".to_owned(),
            follow: DuckFollow::Presence,
            attack: 0.0,
            release: 0.0,
            duck: vec![DuckTarget { bus: "music".to_owned(), gain_db: -10.0 }],
        });
        mix
    }

    fn music_bus() -> BusId {
        BusId::category(Bus::Music)
    }

    /// The score's stems, and a line in each of two languages, each a cue of its own sound.
    fn system() -> AudioSystem<MockBackend> {
        let mut system = AudioSystem::new(MockBackend::new());
        system.set_mix(&ducking_mix()).unwrap();
        let sound = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.25; 480] };
        for id in STEMS.into_iter().chain([LINE_EN, LINE_JA]) {
            system.add_sound(id, &sound);
            let cue = Cue {
                play: CueNode::one_of(vec![id]),
                volume_db: [0.0, 0.0],
                pitch: [1.0, 1.0],
                attenuation: None,
                bus: Bus::Voice,
                hitstop: HitstopResponse::Ignore,
                ..Cue::default()
            };
            system.add_cue(id, cue);
        }
        system.add_score(SCORE, score());
        system.backend_mut().take_calls();
        system
    }

    fn update(
        system: &mut AudioSystem<MockBackend>,
        phase: Option<&str>,
        lines: &[LineRequest],
    ) -> Vec<MockCall> {
        ask(system, phase.map(|phase| MusicRequest { score: SCORE, phase, instead: None }), lines)
    }

    fn ask(
        system: &mut AudioSystem<MockBackend>,
        music: Option<MusicRequest<'_>>,
        lines: &[LineRequest],
    ) -> Vec<MockCall> {
        let frame = AudioFrame {
            lines,
            music,
            rooms: crate::Rooms::NONE,
            ..AudioFrame::new(1.0 / 60.0, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
        system.backend_mut().take_calls()
    }

    /// A boss's named phase (M3 Z5a) plays in place of the phase asked for where the score has it, by its
    /// name's hash; where it hasn't, the phase asked for plays, and nothing counts as unknown.
    #[test]
    fn a_phase_in_place_of_the_one_asked_plays_only_if_the_score_has_it() {
        let mut system = system();
        let running = |instead: Option<&str>| {
            Some(MusicRequest { score: SCORE, phase: "running", instead: instead.map(Name::intern) })
        };
        // Started at a boss's phase the score hasn't: `running`, all three.
        assert!(matches!(ask(&mut system, running(Some("enraged")), &[])[..], [MockCall::LoadMusic { .. }]));
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB, VOLUME_DB, VOLUME_DB]);
        assert_eq!(ask(&mut system, running(Some("enraged")), &[]), [MockCall::PlayMusic]);

        // One it has: `cleared`'s stems, here, standing in for a boss's, on the next bar line.
        system.backend_mut().set_music_beats(Some(1.0));
        assert_eq!(
            ask(&mut system, running(Some("cleared")), &[]),
            [MockCall::FadeStem { stem: 1, gain_db: SILENCE_DB, beat: 4, fade: HALF_A_SECOND }]
        );
        assert_eq!(ask(&mut system, running(Some("cleared")), &[]), [], "the same ask asks nothing");
        // And back to `running` when it's gone.
        assert_eq!(
            ask(&mut system, running(None), &[]),
            [MockCall::FadeStem { stem: 1, gain_db: VOLUME_DB, beat: 4, fade: HALF_A_SECOND }]
        );
        assert_eq!(system.stats().music_unknown_phases, 0);
        assert_eq!(system.stats().music_phase_changes, 2);
    }

    /// M6 U8b, after its second review: a backend with no rings (the mock, or a mixer that streams its own way) is
    /// no pool. A score of streamed stems starts on it as a decoded one does, a frame after it loads, a streamed line
    /// asked on its frame starts with it, and nothing is ended or held back for rings it hasn't got.
    #[test]
    fn a_backend_with_no_rings_starts_a_streamed_score() {
        let mut system = system();
        let cooked = std::sync::Arc::new(sapphire_assets::sound::Sound {
            sample_rate: 48_000,
            channels: 1,
            frames: 96_000,
            vorbis: vec![0],
            mouth: None,
        });
        for id in STEMS.into_iter().chain([LINE_EN]) {
            system.add_streamed_sound(id, std::sync::Arc::clone(&cooked));
        }
        system.add_voice_lines(&voice_lines("en", LINE_EN)).unwrap();
        assert!(system.set_voice_language("en"));
        system.backend_mut().take_calls();
        assert_eq!(system.stats().streams.rings, 0, "the mock has no rings");
        // A streamed line asked on the score's frame: neither waits for the other, nor for rings.
        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let calls = update(&mut system, Some("waiting"), &dodge);
        assert!(calls.contains(&MockCall::LoadMusic { tempo_bpm: 120.0, fade: Duration::ZERO }), "{calls:?}");
        assert!(
            calls.iter().any(|call| matches!(call, MockCall::StartVoice { sound: LINE_EN, .. })),
            "the line starts with the score: {calls:?}"
        );
        assert_eq!(update(&mut system, Some("waiting"), &[]), [MockCall::PlayMusic], "a frame later");
        let stats = system.stats();
        assert_eq!((stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit), (0, 0, 0));
    }

    /// M6 U8b, after its third review: the conversation's line starting on a stream is placed first, so it is ahead
    /// of the frame's other asks for a ring: asked on the same frame as a streamed line, and after it in the frame's
    /// voices, it is the one the backend starts first.
    #[test]
    fn the_conversations_streamed_line_is_placed_first() {
        let mut system = system();
        let cooked = std::sync::Arc::new(sapphire_assets::sound::Sound {
            sample_rate: 48_000,
            channels: 1,
            frames: 96_000,
            vorbis: vec![0],
            mouth: None,
        });
        for id in [LINE_EN, LINE_JA] {
            system.add_streamed_sound(id, std::sync::Arc::clone(&cooked));
        }
        let lines = vec![
            VoiceLine { key: "perfect-dodge".to_owned(), cue: LINE_EN },
            VoiceLine { key: "talk".to_owned(), cue: LINE_JA },
        ];
        system.add_voice_lines(&VoiceLines { locale: "en".to_owned(), lines }).unwrap();
        assert!(system.set_voice_language("en"));
        system.backend_mut().take_calls();
        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let talk = crate::SpeechRequest {
            line: LineKey::of("talk"),
            serial: 1,
            target: CueTarget::Flat,
            held: false,
        };
        let frame = AudioFrame {
            lines: &dodge,
            speech: Some(talk),
            ..AudioFrame::new(1.0 / 60.0, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
        let started: Vec<AssetId> = system
            .backend_mut()
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::StartVoice { sound, .. } => Some(sound),
                _ => None,
            })
            .collect();
        assert_eq!(started, [LINE_JA, LINE_EN], "the conversation's line first");
    }

    #[test]
    fn a_phase_change_fades_the_stems_it_changes_on_the_next_bar_line() {
        let mut system = system();
        let loaded = [MockCall::LoadMusic { tempo_bpm: 120.0, fade: Duration::ZERO }];
        assert_eq!(update(&mut system, Some("waiting"), &[]), loaded);
        let gains: Vec<f32> = system.backend().stems().iter().map(|stem| stem.gain_db).collect();
        assert_eq!(gains, [VOLUME_DB, SILENCE_DB, SILENCE_DB], "only the pad plays while it waits");
        assert_eq!(update(&mut system, Some("waiting"), &[]), [MockCall::PlayMusic], "a frame later");

        // Mid-bar: the next bar line is beat 8.
        system.backend_mut().set_music_beats(Some(5.3));
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [
                MockCall::FadeStem { stem: 1, gain_db: VOLUME_DB, beat: 8, fade: HALF_A_SECOND },
                MockCall::FadeStem { stem: 2, gain_db: VOLUME_DB, beat: 8, fade: HALF_A_SECOND },
            ]
        );
        // 15 ms short of a bar line can't be sure of it: the one after.
        system.backend_mut().set_music_beats(Some(7.97));
        assert_eq!(
            update(&mut system, Some("cleared"), &[]),
            [MockCall::FadeStem { stem: 1, gain_db: SILENCE_DB, beat: 12, fade: HALF_A_SECOND }]
        );
        assert_eq!(update(&mut system, Some("cleared"), &[]), [], "the same phase asks nothing");
        assert_eq!(system.stats().music_phase_changes, 2);

        // A phase the score lacks leaves the stems as they were, and counts once.
        assert_eq!(update(&mut system, Some("boss-2"), &[]), []);
        assert_eq!(update(&mut system, Some("boss-2"), &[]), []);
        assert_eq!(system.stats().music_unknown_phases, 1);
    }

    #[test]
    fn music_starts_only_where_its_heard_and_ends_with_its_fade() {
        let mut system = system();
        system.backend_mut().set_state(DeviceState::NoDevice);
        assert_eq!(update(&mut system, Some("running"), &[]), []);
        system.backend_mut().set_state(DeviceState::Running);
        assert!(matches!(update(&mut system, Some("running"), &[])[..], [MockCall::LoadMusic { .. }]));
        assert_eq!(update(&mut system, None, &[]), [MockCall::StopMusic { fade: HALF_A_SECOND }]);
        assert_eq!(update(&mut system, None, &[]), []);
    }

    #[test]
    fn a_score_that_cant_start_isnt_tried_every_frame() {
        let mut system = system();
        system.backend_mut().remove_sound(STEMS[2]);
        system.backend_mut().take_calls();
        assert_eq!(update(&mut system, Some("running"), &[]), []);
        assert_eq!(update(&mut system, Some("running"), &[]), []);
    }

    fn voice_lines(locale: &str, cue: AssetId) -> VoiceLines {
        VoiceLines {
            locale: locale.to_owned(),
            lines: vec![VoiceLine { key: "perfect-dodge".to_owned(), cue }],
        }
    }

    #[test]
    fn a_line_speaks_the_voice_language_and_the_music_goes_down_under_it() {
        let mut system = system();
        system.add_voice_lines(&voice_lines("en", LINE_EN)).unwrap();
        system.add_voice_lines(&voice_lines("ja", LINE_JA)).unwrap();
        assert!(system.set_voice_language("ja"));
        update(&mut system, Some("running"), &[]);

        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let calls = update(&mut system, Some("running"), &dodge);
        let started = calls.iter().find_map(|call| match *call {
            MockCall::StartVoice { slot, sound, bus, .. } => Some((slot, sound, bus)),
            _ => None,
        });
        let (slot, sound, bus) = started.expect("the line starts");
        assert_eq!((sound, bus), (LINE_JA, BusId::category(Bus::Voice)));
        assert!(calls.contains(&MockCall::SetBusGain { bus: music_bus(), gain_db: -10.0, fade: BUS_FADE }));
        assert_eq!(update(&mut system, Some("running"), &[]), [], "still speaking, still down");
        system.backend_mut().finish(slot);
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [MockCall::SetBusGain { bus: music_bus(), gain_db: 0.0, fade: BUS_FADE }]
        );

        let missing = [LineRequest { line: LineKey::of("not-recorded"), target: CueTarget::Flat }];
        update(&mut system, Some("running"), &missing);
        assert_eq!((system.stats().lines_asked, system.stats().lines_missing), (1, 1));
    }

    #[test]
    fn the_music_follows_the_players_volume_and_ducks_under_it() {
        let mut system = system();
        system.add_voice_lines(&voice_lines("en", LINE_EN)).unwrap();
        assert!(system.set_voice_language("en"));
        update(&mut system, Some("running"), &[]);
        assert_eq!(update(&mut system, Some("running"), &[]), [MockCall::PlayMusic]);

        // The music's own volume: every sound's is the master's (M6 U10).
        system.set_bus_volume(Bus::Music, 0.5);
        let half = 20.0 * 0.5_f32.log10();
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [MockCall::SetBusGain { bus: music_bus(), gain_db: half, fade: BUS_FADE }],
            "the music turns down with its volume"
        );
        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let calls = update(&mut system, Some("running"), &dodge);
        let slot = calls.iter().find_map(|call| match *call {
            MockCall::StartVoice { slot, .. } => Some(slot),
            _ => None,
        });
        let ducked = MockCall::SetBusGain { bus: music_bus(), gain_db: half - 10.0, fade: BUS_FADE };
        assert!(calls.contains(&ducked), "{calls:?}");

        // Off is silent, under a line or not, and never past silence.
        system.set_bus_volume(Bus::Music, 0.0);
        let calls = update(&mut system, Some("running"), &[]);
        let silent = MockCall::SetBusGain { bus: music_bus(), gain_db: SILENCE_DB, fade: BUS_FADE };
        assert!(calls.contains(&silent), "{calls:?}");
        system.set_bus_volume(Bus::Music, 1.0);
        system.backend_mut().finish(slot.expect("the line starts"));
        assert_eq!(
            update(&mut system, Some("running"), &[]),
            [MockCall::SetBusGain { bus: music_bus(), gain_db: 0.0, fade: BUS_FADE }]
        );
    }
}
