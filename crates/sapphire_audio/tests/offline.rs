//! The real mixer, rendered with no device: what the backend is asked for really happens to the
//! samples. `AudioSystem`'s own decisions are tested against the mock, next to it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cpal::Sample;
use sapphire_assets::AssetId;
use sapphire_assets::cue::{Attenuation, AttenuationCurve, Bus, Cue, CueNode, HitstopResponse};
use sapphire_assets::mix::{Mix, OutputProfile};
use sapphire_assets::score::Score;
use sapphire_assets::sound::{DecodedSound, Sound, decode_vorbis};
use sapphire_audio::{
    AudioBackend, AudioFrame, AudioSystem, BusId, BusParams, CueRequest, CueRng, CueTarget, DeviceState,
    Holding, KiraBackend, Listener, MAX_STREAMS, OfflineOutput, RING_SAMPLES, STOP_FADE, SoundUse, SoundUses,
    UsedBy, VoiceParams, VoiceSlot, VoiceStart,
};
use sapphire_math::Vec3;

const RATE: u32 = 48_000;
/// A frame of the game at 60 fps, in audio frames.
const GAME_FRAME: usize = RATE as usize / 60;
const SOUND: AssetId = AssetId::from_text("4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c");
const CUE: AssetId = AssetId::from_text("11111111-2222-4333-8444-555555555555");
const NEUTRAL: VoiceParams = VoiceParams::NEUTRAL;

/// Sine tones at these frequencies, summed at a quarter of full scale each, for this long.
fn tones(hz: &[f32], seconds: f32) -> DecodedSound {
    let frames = (seconds * RATE as f32) as usize;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / RATE as f32;
            hz.iter().map(|hz| 0.25 * (std::f32::consts::TAU * hz * time).sin()).sum()
        })
        .collect();
    DecodedSound { sample_rate: RATE, channels: 1, samples }
}

/// The left channel of interleaved stereo.
fn left(stereo: &[f32]) -> Vec<f32> {
    stereo.as_chunks::<2>().0.iter().map(|frame| frame[0]).collect()
}

fn right(stereo: &[f32]) -> Vec<f32> {
    stereo.as_chunks::<2>().0.iter().map(|frame| frame[1]).collect()
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

fn db(ratio: f32) -> f32 {
    20.0 * ratio.max(1e-9).log10()
}

/// How much of `hz` is in `samples`: Goertzel's filter, as an amplitude.
fn energy_at(samples: &[f32], hz: f32) -> f32 {
    let coefficient = 2.0 * (std::f32::consts::TAU * hz / RATE as f32).cos();
    let (mut previous, mut before) = (0.0f32, 0.0f32);
    for &sample in samples {
        let next = sample + coefficient * previous - before;
        before = previous;
        previous = next;
    }
    let power = previous * previous + before * before - coefficient * previous * before;
    2.0 * power.max(0.0).sqrt() / samples.len() as f32
}

/// The frequency of a steady tone, by its rising zero crossings.
fn frequency_of(samples: &[f32]) -> f32 {
    let rising = samples.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
    rising as f32 * RATE as f32 / samples.len() as f32
}

/// The game's mix, as shipped: its `slow_motion` filters the world's buses. `Home`'s normalization (M6 U10), a
/// gain on the whole mix that `tests/loudness.rs` in sapphire_cues measures, is taken off, so a sound plays here
/// as authored.
fn shipped() -> Mix {
    let mut mix = Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap();
    let home = mix.profile(OutputProfile::Home);
    mix.profiles[home].volume_db = 0.0;
    mix
}

fn mixer(sound: &DecodedSound) -> KiraBackend<OfflineOutput> {
    let mut backend = KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer");
    backend.set_mix(&shipped()).expect("room for the shipped mix");
    backend.add_sound(SOUND, sound);
    backend
}

const SFX: BusId = BusId::category(Bus::Sfx);
const UI: BusId = BusId::category(Bus::Ui);

fn start(backend: &mut KiraBackend<OfflineOutput>, params: VoiceParams) {
    backend.start_voice(VoiceSlot(0), SOUND, SFX, VoiceStart::once(params, false)).expect("a voice");
}

/// `seconds` of output, as interleaved stereo.
fn render(backend: &mut KiraBackend<OfflineOutput>, seconds: f32) -> Vec<f32> {
    backend.output_mut().render((seconds * RATE as f32) as usize)
}

#[test]
fn a_low_pass_really_takes_out_the_high_frequencies() {
    const LOW: f32 = 300.0;
    const HIGH: f32 = 8_000.0;
    let sound = tones(&[LOW, HIGH], 1.0);
    let heard = |low_pass: BusParams| {
        let mut backend = mixer(&sound);
        backend.set_bus(SFX, low_pass);
        start(&mut backend, NEUTRAL);
        // Past the filter's move.
        let _settle = render(&mut backend, 0.1);
        let out = left(&render(&mut backend, 0.5));
        (energy_at(&out, LOW), energy_at(&out, HIGH))
    };
    let (open_low, open_high) = heard(BusParams::OPEN);
    assert!((db(open_low / 0.25)).abs() < 1.0, "the open mix is the sound as authored: {open_low}");
    assert!((db(open_high / 0.25)).abs() < 1.0, "the open mix is the sound as authored: {open_high}");

    let (low, high) = heard(BusParams { low_pass_hz: 900.0 });
    let high_drop = db(open_high / high);
    let low_drop = db(open_low / low);
    assert!(high_drop > 30.0, "8 kHz only fell {high_drop} dB under a 900 Hz low-pass");
    assert!(low_drop < 3.0, "300 Hz fell {low_drop} dB under a 900 Hz low-pass");
}

#[test]
fn only_the_buses_a_snapshot_filters_have_a_low_pass() {
    let sound = tones(&[8_000.0], 0.6);
    let mut backend = mixer(&sound);
    backend.set_bus(UI, BusParams { low_pass_hz: 300.0 });
    backend.start_voice(VoiceSlot(0), SOUND, UI, VoiceStart::once(NEUTRAL, false)).unwrap();
    let _settle = render(&mut backend, 0.1);
    let out = left(&render(&mut backend, 0.3));
    assert!(db(energy_at(&out, 8_000.0) / 0.25).abs() < 1.0);
}

#[test]
fn a_pitch_change_really_moves_a_tone() {
    let sound = tones(&[1_000.0], 2.0);
    for pitch in [1.0, 1.5, 0.75, 0.5] {
        let mut backend = mixer(&sound);
        start(&mut backend, VoiceParams { pitch, ..NEUTRAL });
        let _settle = render(&mut backend, 0.05);
        let out = left(&render(&mut backend, 0.5));
        let expected = 1_000.0 * pitch;
        let measured = frequency_of(&out);
        assert!((measured - expected).abs() < 5.0, "pitch {pitch}: {measured} Hz");
        assert!(energy_at(&out, expected) > 0.2, "pitch {pitch}: the tone is at {expected} Hz");
        if pitch != 1.0 {
            assert!(energy_at(&out, 1_000.0) < 0.01, "pitch {pitch}: and no longer at 1 kHz");
        }
    }
}

#[test]
fn a_change_of_pitch_on_a_live_voice_arrives() {
    let sound = tones(&[1_000.0], 2.0);
    let mut backend = mixer(&sound);
    start(&mut backend, NEUTRAL);
    let _before = render(&mut backend, 0.1);
    backend.set_voice(VoiceSlot(0), VoiceParams { pitch: 0.75, ..NEUTRAL });
    let _tween = render(&mut backend, 0.1);
    let out = left(&render(&mut backend, 0.3));
    assert!((frequency_of(&out) - 750.0).abs() < 5.0);
}

#[test]
fn gain_and_pan_really_reach_the_channels() {
    let sound = tones(&[1_000.0], 1.0);
    let heard = |params: VoiceParams| {
        let mut backend = mixer(&sound);
        start(&mut backend, params);
        let out = render(&mut backend, 0.3);
        (rms(&left(&out)), rms(&right(&out)))
    };
    let (centre_left, centre_right) = heard(NEUTRAL);
    assert!((centre_left - centre_right).abs() < 1e-4);
    // -30 dB is -30 dB.
    let (quiet_left, _) = heard(VoiceParams { gain_db: -30.0, ..NEUTRAL });
    assert!((db(quiet_left / centre_left) + 30.0).abs() < 0.5, "{}", db(quiet_left / centre_left));
    // -60 dB is silence.
    let (silent_left, _) = heard(VoiceParams { gain_db: -60.0, ..NEUTRAL });
    assert!(silent_left < 1e-6, "{silent_left}");
    // Hard right is all in the right channel.
    let (panned_left, panned_right) = heard(VoiceParams { pan: 1.0, ..NEUTRAL });
    assert!(panned_right > centre_right, "{panned_right} against {centre_right}");
    assert!(panned_left < panned_right * 0.01, "{panned_left} against {panned_right}");
}

#[test]
fn mono_puts_a_hard_pan_in_both_ears_and_stereo_takes_it_back() {
    let sound = tones(&[1_000.0], 2.0);
    let mut backend = mixer(&sound);
    start(&mut backend, VoiceParams { pan: 1.0, ..NEUTRAL });
    let stereo = render(&mut backend, 0.1);
    assert!(rms(&left(&stereo)) < rms(&right(&stereo)) * 0.01, "panned hard right");
    backend.set_mono(true);
    // Past the fold's ease, every frame is the same in both ears: half the hard pan's in each.
    let _easing = render(&mut backend, 0.05);
    let mono = render(&mut backend, 0.2);
    let (mono_left, mono_right) = (left(&mono), right(&mono));
    assert!(mono_left.iter().zip(&mono_right).all(|(left, right)| (left - right).abs() < 1e-6));
    let share = rms(&mono_left) / rms(&right(&stereo));
    assert!((share - 0.5).abs() < 0.02, "{share}");
    backend.set_mono(false);
    let _easing = render(&mut backend, 0.05);
    let back = render(&mut backend, 0.2);
    assert!(rms(&left(&back)) < rms(&right(&back)) * 0.01, "panned hard right again");
}

/// A tone whose samples miss zero: 1 kHz at 48 kHz lands on it twice a cycle, and would read as
/// silence in [`sounding`].
const QUIET_FREE_TONE: f32 = 997.0;

/// Non-silent frames in interleaved stereo.
fn sounding(stereo: &[f32]) -> usize {
    stereo.as_chunks::<2>().0.iter().filter(|frame| frame[0].abs() + frame[1].abs() > 1e-4).count()
}

#[test]
fn a_frozen_voice_stops_and_goes_on_from_where_it_was() {
    const LENGTH: f32 = 0.4;
    let sound = tones(&[QUIET_FREE_TONE], LENGTH);
    let mut backend = mixer(&sound);
    start(&mut backend, NEUTRAL);
    let mut heard = sounding(&render(&mut backend, 0.1));
    backend.freeze_voice(VoiceSlot(0), true);
    heard += sounding(&render(&mut backend, 0.02));
    // Well after the fade: silence for as long as it lasts, and the sound keeps its place.
    assert_eq!(sounding(&render(&mut backend, 1.0)), 0);
    assert!(!backend.voice_finished(VoiceSlot(0)));
    backend.freeze_voice(VoiceSlot(0), false);
    heard += sounding(&render(&mut backend, 1.0));
    assert!(backend.voice_finished(VoiceSlot(0)));
    // All of it was heard, give or take the fades.
    let expected = (LENGTH * RATE as f32) as i64;
    assert!((heard as i64 - expected).abs() < 400, "{heard} of {expected} frames");
}

/// Ended, a voice is silent within a moment, and gets there without a click.
#[test]
fn a_stopped_voice_ends_at_once_and_smoothly() {
    let sound = tones(&[QUIET_FREE_TONE], 1.0);
    let mut backend = mixer(&sound);
    start(&mut backend, NEUTRAL);
    let before = left(&render(&mut backend, 0.1));
    backend.stop_voice(VoiceSlot(0), STOP_FADE);
    let after = left(&render(&mut backend, 0.05));
    let largest_step =
        |samples: &[f32]| samples.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max);
    assert!(
        largest_step(&after) <= largest_step(&before) * 1.5,
        "a click: {} against the tone's {}",
        largest_step(&after),
        largest_step(&before)
    );
    let settled = (0.015 * RATE as f32) as usize;
    assert!(after[settled..].iter().all(|sample| sample.abs() < 1e-4), "still sounding after 15 ms");
    assert!(backend.voice_finished(VoiceSlot(0)));
}

/// A frozen voice ends too, and thawing what's left of it brings nothing back.
#[test]
fn a_frozen_voice_ends_when_stopped() {
    let sound = tones(&[QUIET_FREE_TONE], 1.0);
    let mut backend = mixer(&sound);
    backend.start_voice(VoiceSlot(0), SOUND, SFX, VoiceStart::once(NEUTRAL, true)).expect("a voice");
    assert_eq!(sounding(&render(&mut backend, 0.05)), 0);
    backend.stop_voice(VoiceSlot(0), STOP_FADE);
    assert_eq!(sounding(&render(&mut backend, 0.05)), 0);
    assert!(backend.voice_finished(VoiceSlot(0)));
}

#[test]
fn a_voice_started_frozen_waits() {
    let sound = tones(&[1_000.0], 0.1);
    let mut backend = mixer(&sound);
    backend.start_voice(VoiceSlot(0), SOUND, SFX, VoiceStart::once(NEUTRAL, true)).unwrap();
    assert_eq!(sounding(&render(&mut backend, 0.3)), 0);
    backend.freeze_voice(VoiceSlot(0), false);
    assert!(sounding(&render(&mut backend, 0.3)) > 4_000);
    assert!(backend.voice_finished(VoiceSlot(0)));
}

/// A device that doesn't take `f32` hears the same mix, in its own samples, and suspended its own silence.
#[test]
fn a_device_of_integers_hears_the_same_mix() {
    let sound = tones(&[QUIET_FREE_TONE], 0.5);
    let (mut floats, mut integers) = (mixer(&sound), mixer(&sound));
    start(&mut floats, NEUTRAL);
    start(&mut integers, NEUTRAL);
    let heard = render(&mut floats, 0.25);
    let mut samples = vec![0_u16; heard.len()];
    integers.output_mut().render_samples(&mut samples);
    assert!(sounding(&heard) > 0);
    for (float, integer) in heard.iter().zip(&samples) {
        assert_eq!(*integer, u16::from_sample(*float), "{float}");
    }
    let status = integers.status();
    assert_eq!(status.frames, heard.len() as u64 / 2);
    assert_eq!(status.callbacks, floats.status().callbacks);

    integers.suspend();
    integers.output_mut().render_samples(&mut samples);
    assert!(samples.iter().all(|&sample| sample == u16::EQUILIBRIUM), "an unsigned sample's middle");
    assert_eq!(integers.status().frames, status.frames, "the mixer doesn't move");
}

#[test]
fn suspending_keeps_every_voice_where_it_was() {
    const LENGTH: f32 = 0.4;
    let sound = tones(&[QUIET_FREE_TONE], LENGTH);
    let mut backend = mixer(&sound);
    start(&mut backend, NEUTRAL);
    let mut heard = sounding(&render(&mut backend, 0.2));
    backend.suspend();
    assert_eq!(backend.status().state, DeviceState::Suspended);
    assert_eq!(sounding(&render(&mut backend, 2.0)), 0);
    assert!(!backend.voice_finished(VoiceSlot(0)));
    backend.resume();
    assert_eq!(backend.status().state, DeviceState::Running);
    heard += sounding(&render(&mut backend, 0.5));
    assert!(backend.voice_finished(VoiceSlot(0)));
    let expected = (LENGTH * RATE as f32) as i64;
    assert!((heard as i64 - expected).abs() < 400, "{heard} of {expected} frames");
}

#[test]
fn a_cooked_sound_plays_at_its_own_rate_in_a_mix_of_another() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../content/third_party/kenney_impact_sounds/Audio/impactMetal_heavy_000.ogg");
    let source = Sound::from_vorbis(std::fs::read(path).expect("the sample")).unwrap();
    let cooked = source.to_cooked().unwrap();
    let sound = Sound::read(&cooked).unwrap().decode().unwrap();
    let seconds = sound.frames() as f32 / sound.sample_rate as f32;
    let mut backend = mixer(&sound);
    start(&mut backend, NEUTRAL);
    let out = render(&mut backend, seconds + 0.5);
    let frames_expected = seconds * RATE as f32;
    let last_sounding =
        out.as_chunks::<2>().0.iter().rposition(|frame| frame[0] != 0.0 || frame[1] != 0.0).unwrap();
    assert!(
        (last_sounding as f32 - frames_expected).abs() < 2_048.0,
        "{last_sounding} frames, {frames_expected} expected"
    );
    assert!(rms(&left(&out)) > 0.001, "it is heard");
    assert!(backend.voice_finished(VoiceSlot(0)));
}

#[test]
fn stereo_sounds_stay_stereo() {
    let samples = (0..RATE as usize / 2).flat_map(|_| [0.5, -0.25]).collect();
    let sound = DecodedSound { sample_rate: RATE, channels: 2, samples };
    let mut backend = mixer(&sound);
    start(&mut backend, NEUTRAL);
    let out = render(&mut backend, 0.25);
    let last = out.as_chunks::<2>().0[GAME_FRAME];
    assert!((last[0] - 0.5).abs() < 0.01 && (last[1] + 0.25).abs() < 0.01, "{last:?}");
}

/// A voice's own low-pass (M6 U1), on a bus with none, closed on a live voice.
#[test]
fn a_voices_own_low_pass_takes_out_the_high_frequencies() {
    const LOW: f32 = 300.0;
    const HIGH: f32 = 8_000.0;
    let sound = tones(&[LOW, HIGH], 1.0);
    let mut backend = mixer(&sound);
    backend.start_voice(VoiceSlot(0), SOUND, UI, VoiceStart::once(NEUTRAL, false)).unwrap();
    let _settle = render(&mut backend, 0.05);
    let open = left(&render(&mut backend, 0.2));
    assert!(db(energy_at(&open, HIGH) / 0.25).abs() < 1.0, "open, the sound as authored");
    backend.set_voice(VoiceSlot(0), VoiceParams { low_pass_hz: 500.0, ..NEUTRAL });
    let _tween = render(&mut backend, 0.1);
    let closed = left(&render(&mut backend, 0.3));
    // One pole at 500 Hz: about 24 dB down at 8 kHz, and a little over 1 at 300 Hz.
    let high_drop = db(energy_at(&open, HIGH) / energy_at(&closed, HIGH));
    let low_drop = db(energy_at(&open, LOW) / energy_at(&closed, LOW));
    assert!(high_drop > 20.0, "8 kHz only fell {high_drop} dB under a 500 Hz low-pass");
    assert!(low_drop < 2.0, "300 Hz fell {low_drop} dB under a 500 Hz low-pass");
}

/// Every file under `folder` whose name ends with `suffix`, sorted.
fn files_under(folder: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("a folder of the tree") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.to_string_lossy().ends_with(suffix) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Every sound the shipped cue documents (the game's and each voice language's) and scores play, by its file:
/// each cue's tree and each score's stems, found by the sounds' sidecars' IDs. The set the M6 U1 note's
/// numbers are of (fixed after its review: they were of a hand-kept list of 20). Each with how the game uses it
/// (M6 U8b), by [`SoundUses`] and [`UsedBy::of_cue`], the stage's rule without zones (`sapphire_stage::audio::sound_uses_of`), for tests below the stage: a cue the shipped table names is an
/// effect's, a voice line's too, and so is one no voice line says.
fn shipped_sounds(content: &Path) -> Vec<(PathBuf, SoundUse)> {
    let read = |path: &Path| std::fs::read_to_string(path).expect("reads");
    let id_of = |sidecar: &Path| -> AssetId {
        let text = read(sidecar);
        let id = text.split("id: \"").nth(1).and_then(|rest| rest.split('"').next()).expect("a sidecar's ID");
        id.parse().expect("an ID")
    };
    let by_id: std::collections::HashMap<AssetId, PathBuf> = files_under(content, ".ogg.meta")
        .into_iter()
        .map(|sidecar| (id_of(&sidecar), sidecar.with_extension("")))
        .collect();
    let mut line_cues = std::collections::HashSet::new();
    for lines in files_under(content, ".voice.ron") {
        let lines = sapphire_assets::voice::VoiceLines::from_document(&read(&lines)).expect("shipped lines");
        line_cues.extend(lines.lines.iter().map(|line| line.cue));
    }
    // The shipped cue table, which `sapphire_cues` compiles in: the cues it names, as the game reads them
    // (`sound_cues`).
    let table = read(&content.join("../crates/sapphire_cues/default_cues.ron"));
    let tables: std::collections::HashSet<AssetId> = sapphire_assets::cue_table::CueTable::from_ron(&table)
        .expect("the shipped table")
        .sound_cues()
        .into_iter()
        .collect();
    let mut users = Vec::new();
    for path in files_under(content, ".cue.ron") {
        let cue =
            Cue::from_document(&read(&path)).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let id = id_of(&path.with_extension("ron.meta"));
        // The game plays a cue through a table or a voice line: one no line says is a table's.
        let in_a_table = tables.contains(&id) || !line_cues.contains(&id);
        users.push((UsedBy::of_cue(in_a_table), cue.sounds()));
    }
    for score in files_under(content, ".score.ron") {
        let score = Score::from_document(&read(&score)).expect("a shipped score");
        users.push((UsedBy::Score, score.sounds().collect()));
    }
    let played: std::collections::BTreeSet<AssetId> =
        users.iter().flat_map(|(_, sounds)| sounds.clone()).collect();
    let uses = SoundUses::of(users);
    played
        .iter()
        .map(|&id| {
            (
                by_id.get(&id).unwrap_or_else(|| panic!("{id} has no sound's sidecar")).clone(),
                uses.of_sound(id),
            )
        })
        .collect()
}

/// Decoded PCM (M6 U1): the sounds the shipped cues, score and voice lines play, held in their authored
/// channels, take at most half of what kira's two `f32`s a frame took, by the backend's own counter.
#[test]
fn the_shipped_sounds_take_half_the_memory_or_less() {
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
    let sounds = shipped_sounds(&content);
    let mut backend = KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer");
    let mut as_kira_frames = 0_u64;
    for (n, (path, _)) in sounds.iter().enumerate() {
        let vorbis = std::fs::read(path).expect("the sound is in the tree");
        let sound = decode_vorbis(&vorbis).expect("it decodes");
        as_kira_frames += sound.frames() as u64 * 8;
        backend.add_sound(format!("5c0e0000-0000-4000-8000-{n:012x}").parse().unwrap(), &sound);
    }
    let held = backend.decoded_bytes();
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        let count = sounds.len();
        println!(
            "the shipped sounds: {count} of them, {held} bytes decoded, {as_kira_frames} as kira's frames"
        );
    }
    assert!(sounds.len() > 40, "{} sounds: the walk missed the shipped cues", sounds.len());
    assert!(held * 2 <= as_kira_frames, "{held} bytes against {as_kira_frames}");
    // Replacing a sound counts it once, and removing it takes it away.
    let first: AssetId = "5c0e0000-0000-4000-8000-000000000000".parse().unwrap();
    let again = decode_vorbis(&std::fs::read(&sounds[0].0).unwrap()).unwrap();
    backend.add_sound(first, &again);
    assert_eq!(backend.decoded_bytes(), held);
    backend.remove_sound(first);
    assert!(backend.decoded_bytes() < held);
}

/// Decoded PCM held as the game holds it (M6 U8b, `Holding::of`): the shipped stems and the voice lines' longer
/// takes streamed, the rest decoded, against every one decoded. The streams' rings are decoded audio the mixer
/// holds, a fixed 1.5 MiB, so the saving is what the streamed sounds would take whole less that; it prints both.
#[test]
fn the_shipped_sounds_held_as_the_game_holds_them() {
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
    let sounds = shipped_sounds(&content);
    let mut whole = KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer");
    let mut held = KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer");
    let mut streamed = Vec::new();
    for (n, (path, used)) in sounds.iter().enumerate() {
        let id: AssetId = format!("5c0e0000-0000-4000-8000-{n:012x}").parse().unwrap();
        let sound =
            Sound::from_vorbis(std::fs::read(path).expect("the sound is in the tree")).expect("cooks");
        let decoded = sound.decode().expect("it decodes");
        whole.add_sound(id, &decoded);
        let holding = Holding::of(&sound, *used);
        if holding.streams() {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            streamed.push((name, *used, sound.frames, decoded.frames()));
            held.add_streamed_sound(id, Arc::new(sound));
        } else {
            held.add_sound(id, &decoded);
        }
    }
    let (before, after) = (whole.decoded_bytes(), held.decoded_bytes());
    let (rings, encoded) = (held.streams().ring_bytes, held.streams().encoded_bytes);
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "the shipped sounds held as the game holds them: {} of {} streamed, {after} bytes decoded (the rings' \
             {rings} among them) against {before} all decoded, and the streamed sounds' {encoded} cooked bytes the \
             mixer holds, its one copy (the asset server lets its own go); streamed: {streamed:?}",
            streamed.len(),
            sounds.len()
        );
    }
    assert!(encoded > 0, "the mixer holds the streamed sounds' cooked bytes");
    let stems = sounds.iter().filter(|(_, used)| matches!(used, SoundUse::Loop { .. })).count();
    assert!(stems >= 5 && streamed.len() > stems, "the ward's stems and some lines stream: {streamed:?}");
    assert!(after < before, "{after} bytes held against {before} decoded");
    assert_eq!(rings, (MAX_STREAMS * RING_SAMPLES * 4) as u64);
}

/// The whole path, frame by frame, as a game drives it.
mod through_the_system {
    use super::*;

    fn system(sound: &DecodedSound, cue: Cue) -> AudioSystem<KiraBackend<OfflineOutput>> {
        let mut backend = KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer");
        backend.add_sound(SOUND, sound);
        let mut system = AudioSystem::new(backend);
        system.set_mix(&shipped()).unwrap();
        system.add_cue(CUE, cue);
        system
    }

    fn cue() -> Cue {
        Cue {
            play: CueNode::one_of(vec![SOUND]),
            volume_db: [0.0, 0.0],
            pitch: [1.0, 1.0],
            attenuation: None,
            bus: Bus::Sfx,
            hitstop: HitstopResponse::Ignore,
            ..Cue::default()
        }
    }

    /// Runs `frames` game frames at this time scale, the first starting a voice at `target`.
    fn run(
        system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
        target: Option<CueTarget>,
        time_scale: f32,
        frames: usize,
    ) -> Vec<f32> {
        let mut rng = CueRng::new(1);
        let mut out = Vec::new();
        for frame in 0..frames {
            let request = target.filter(|_| frame == 0).map(|target| CueRequest::new(CUE, target));
            let cues: &[CueRequest] = request.as_slice();
            system.update(
                &AudioFrame {
                    world_time_scale: time_scale,
                    cues,
                    ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default())
                },
                &mut rng,
            );
            out.extend(system.backend_mut().output_mut().render(GAME_FRAME));
        }
        out
    }

    #[test]
    fn slow_motion_really_bends_and_darkens_the_world() {
        // The shipped mix's `slow_motion`.
        let (floor_scale, floor_pitch) = (0.2, 0.75);
        let (low, high) = (500.0, 8_000.0);
        let sound = tones(&[low, high], 3.0);
        let mut normal = system(&sound, cue());
        let at_speed = left(&run(&mut normal, Some(CueTarget::Flat), 1.0, 30));
        let tail = |out: &[f32]| out[out.len() - GAME_FRAME * 12..].to_vec();
        let at_speed = tail(&at_speed);
        assert!(energy_at(&at_speed, high) > 0.2);

        let mut slowed = system(&sound, cue());
        let dodge = tail(&left(&run(&mut slowed, Some(CueTarget::Flat), floor_scale, 30)));
        // Both tones go down by the floor's pitch, and the upper one nearly away.
        let (low_there, high_there) = (low * floor_pitch, high * floor_pitch);
        assert!(energy_at(&dodge, low_there) > 0.15, "{}", energy_at(&dodge, low_there));
        assert!(energy_at(&dodge, low) < 0.02, "{}", energy_at(&dodge, low));
        let drop = db(energy_at(&at_speed, high) / energy_at(&dodge, high_there));
        assert!(drop > 30.0, "only {drop} dB down");

        // And when the world speeds up again, it all comes back.
        let back = tail(&left(&run(&mut slowed, None, 1.0, 120)));
        assert!(energy_at(&back, low) > 0.2, "{}", energy_at(&back, low));
    }

    #[test]
    fn distance_and_side_reach_the_output() {
        let placed = Cue {
            attenuation: Some(Attenuation { near: 1.0, far: 21.0, curve: AttenuationCurve::Linear }),
            ..cue()
        };
        let sound = tones(&[1_000.0], 1.0);
        let heard = |position: Vec3| {
            let mut system = system(&sound, placed.clone());
            let out = run(&mut system, Some(CueTarget::At(position)), 1.0, 20);
            (rms(&left(&out)), rms(&right(&out)))
        };
        let (near_left, near_right) = heard(Vec3::new(0.0, 0.0, -1.0));
        let (far_left, _) = heard(Vec3::new(0.0, 0.0, -11.0));
        assert!((db(far_left / near_left) + 30.0).abs() < 1.0, "{}", db(far_left / near_left));
        assert!((near_left - near_right).abs() < 1e-4);
        let (side_left, side_right) = heard(Vec3::new(5.0, 0.0, 0.0));
        assert!(side_right > side_left * 10.0, "{side_left} against {side_right}");
    }

    /// A document can't say this any more, but code can make one. One sample that isn't a number stays in
    /// a bus's filter for good, even with the filter out of the mix, so it has to stay out of the mixer.
    #[test]
    fn a_cue_with_no_near_radius_leaves_the_mix_alive() {
        let placed = Cue {
            attenuation: Some(Attenuation { near: 0.0, far: 30.0, curve: AttenuationCurve::Inverse }),
            ..cue()
        };
        let sound = tones(&[1_000.0], 0.2);
        let mut system = system(&sound, placed);
        let out = run(&mut system, Some(CueTarget::At(Vec3::new(0.0, 0.0, -5.0))), 1.0, 30);
        assert!(out.iter().all(|sample| sample.is_finite()), "it reached the device as NaN");

        // And what plays next on the same bus is heard.
        system.add_cue(CUE, cue());
        let out = run(&mut system, Some(CueTarget::Flat), 1.0, 6);
        assert!(out.iter().all(|sample| sample.is_finite()), "the bus never recovered");
        assert!(rms(&left(&out)) > 0.05, "{}", rms(&left(&out)));
    }

    /// Through the system, as a fight starting over asks it: the old voice is gone from the samples
    /// and the slots, and what plays next plays.
    #[test]
    fn stopped_voices_leave_the_mix_and_free_their_slots() {
        let sound = tones(&[1_000.0], 1.0);
        let mut system = system(&sound, cue());
        let out = run(&mut system, Some(CueTarget::Flat), 1.0, 6);
        assert!(rms(&left(&out)) > 0.05, "{}", rms(&left(&out)));
        assert_eq!(system.stats().voices, 1);

        system.stop_voices();
        let _gone = run(&mut system, None, 1.0, 2);
        let out = run(&mut system, None, 1.0, 6);
        assert_eq!(sounding(&out), 0);
        assert_eq!(system.stats().voices, 0);

        let out = run(&mut system, Some(CueTarget::Flat), 1.0, 6);
        assert!(rms(&left(&out)) > 0.05, "{}", rms(&left(&out)));
        assert_eq!(system.stats().cues_played, 2);
    }

    #[test]
    fn saved_mutes_cover_the_first_sample_even_after_an_idle_open() {
        use sapphire_audio::{DynamicRange, Volumes};
        let sound = tones(&[400.0], 1.0);
        for idle in [0, 9600] {
            for range in [DynamicRange::Wide, DynamicRange::Standard, DynamicRange::Night] {
                for volumes in
                    [Volumes { all: 0.0, ..Volumes::FULL }, Volumes { music: 0.0, ..Volumes::FULL }]
                {
                    let mut system = system(&sound, Cue { bus: Bus::Music, ..cue() });
                    system.set_dynamic_range(range);
                    system.backend_mut().output_mut().render(idle);
                    system.set_volumes(volumes);
                    let out = run(&mut system, Some(CueTarget::Flat), 1.0, 12);
                    assert!(out.iter().all(|&sample| sample == 0.0), "{range:?}: {volumes:?}");
                    system.set_volumes(Volumes::FULL);
                    let resumed = run(&mut system, None, 1.0, 12);
                    assert!(rms(&resumed) > 0.01);
                }
            }
        }
    }

    #[test]
    fn a_mute_set_while_paused_is_silent_from_the_first_resumed_block() {
        let sound = tones(&[400.0], 2.0);
        for bus in [Bus::Sfx, Bus::Ambience] {
            let mut system = system(&sound, Cue { bus, ..cue() });
            assert!(rms(&run(&mut system, Some(CueTarget::Flat), 1.0, 6)) > 0.01);
            let mut rng = CueRng::new(1);
            let pause = [sapphire_core::Name::new("pause")];
            let frame = AudioFrame { snapshots: &pause, ..AudioFrame::new(1.0 / 60.0, Listener::default()) };
            for n in 0..60 {
                if n == 30 {
                    system.set_bus_volume(bus, 0.0);
                }
                system.update(&frame, &mut rng);
                system.backend_mut().output_mut().render(GAME_FRAME);
            }
            let resumed = run(&mut system, None, 1.0, 6);
            assert!(resumed.iter().all(|sample| sample.abs() < 1e-6), "{bus:?}");
        }
    }

    /// A cue on the music bus (M4 A8) takes the player's volume once: the bus carries it for the score's stems
    /// (`follow_bus_gains`), so the voice itself mustn't take it too. At a music volume of a half, and every
    /// sound's a half, it's 12 dB down, not 24.
    #[test]
    fn a_cue_on_the_music_bus_takes_the_players_volume_once() {
        use sapphire_audio::Volumes;

        let sound = tones(&[1_000.0], 1.0);
        let heard = |bus: Bus, volumes: Volumes| {
            let mut system = system(&sound, Cue { bus, ..cue() });
            system.set_volumes(volumes);
            let out = left(&run(&mut system, Some(CueTarget::Flat), 1.0, 30));
            // Past the bus's fade to its volume.
            rms(&out[out.len() - GAME_FRAME * 12..])
        };
        let half = Volumes { all: 0.5, music: 0.5, ..Volumes::FULL };
        for bus in [Bus::Music, Bus::Sfx] {
            let full = heard(bus, Volumes::FULL);
            assert!(full > 0.05, "{bus:?}: {full}");
            let down = db(heard(bus, half) / full);
            let wanted = if bus == Bus::Music { -12.04 } else { -6.02 };
            assert!((down - wanted).abs() < 0.5, "{bus:?}: {down} dB, not {wanted}");
        }
    }

    #[test]
    fn played_out_voices_free_their_slots_as_the_mixer_runs() {
        let sound = tones(&[1_000.0], 0.05);
        let mut system = system(&sound, cue());
        run(&mut system, Some(CueTarget::Flat), 1.0, 10);
        assert_eq!(system.stats().voices, 0);
        assert_eq!(system.stats().cues_played, 1);
    }
}

/// Streamed sounds (M6 U8a): a cooked file played through a ring the audio-IO worker fills, against the same file
/// decoded whole. An offline render runs far faster than real time, so it renders a block shorter than a ring at a
/// time and lets the worker fill every ring between (`KiraBackend::settle_streams`), as a device's pace would.
mod streams {
    use std::time::Duration;

    use sapphire_audio::StartError;

    use super::*;

    /// Stereo at 44.1 kHz, so it resamples into the 48 kHz mix even at its own pitch.
    const BELL: &str = "third_party/kenney_impact_sounds/Audio/impactBell_heavy_001.ogg";
    /// A stem of the placeholder score: mono at 24 kHz, 8 s.
    const PULSE: &str = "audio/generated/music/lantern_pulse.ogg";
    /// A block of the render: well inside a stereo ring at any pitch here.
    const BLOCK: usize = 2_048;

    fn cooked(path: &str) -> Arc<Sound> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content").join(path);
        Arc::new(Sound::from_vorbis(std::fs::read(path).expect("the sample")).expect("it cooks"))
    }

    fn bits(samples: &[f32]) -> Vec<u32> {
        samples.iter().map(|sample| sample.to_bits()).collect()
    }

    /// `frames` frames a block at a time, the worker filling every ring before each.
    fn render_streamed(backend: &mut KiraBackend<OfflineOutput>, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for block in (0..frames).step_by(BLOCK) {
            assert!(backend.settle_streams(), "the worker fills every ring");
            out.extend(backend.output_mut().render(BLOCK.min(frames - block)));
        }
        out
    }

    /// The same blocks, with no worker to wait for.
    fn render_whole(backend: &mut KiraBackend<OfflineOutput>, frames: usize) -> Vec<f32> {
        (0..frames)
            .step_by(BLOCK)
            .flat_map(|block| backend.output_mut().render(BLOCK.min(frames - block)))
            .collect()
    }

    fn mixer_of(mix: &Mix) -> KiraBackend<OfflineOutput> {
        let mut backend = KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer");
        backend.set_mix(mix).expect("room for the mix");
        backend
    }

    /// A streamed sound plays what the whole sound does, sample for sample, through the shipped mix: at its own
    /// pitch and another, from its start and from part way in, once through and round its loop several times, a
    /// ring's worth many times over. Each sound is within full scale, so held whole it's on the 16-bit grid a
    /// stream's samples are (one past full scale is held as decoded, and streamed differs by under half a step).
    #[test]
    fn a_streamed_sound_plays_the_whole_sounds_samples() {
        for path in [BELL, PULSE] {
            let sound = cooked(path);
            let decoded = sound.decode().unwrap();
            assert!(decoded.samples.iter().all(|sample| sample.abs() <= 1.0), "{path} is within full scale");
            let seconds = f64::from(sound.frames) / f64::from(sound.sample_rate);
            for (pitch, from_seconds, looped) in [
                (1.0, 0.0, false),
                (1.37, 0.0, false),
                (1.0, seconds * 0.4, false),
                (1.0, 0.0, true),
                (0.83, seconds * 0.6, true),
                (1.37, seconds * 0.25, true),
            ] {
                let start = VoiceStart {
                    params: VoiceParams { pitch, gain_db: -6.0, ..NEUTRAL },
                    frozen: false,
                    from_seconds,
                    looped,
                    fade_in: Duration::ZERO,
                    on_beat: None,
                };
                let rounds = if looped { 3.5 } else { 1.2 };
                let frames = (f64::from(RATE) * seconds * rounds / f64::from(pitch)) as usize;
                let case = format!("{path} at pitch {pitch}, from {from_seconds:.2} s, looped {looped}");

                let mut whole = mixer_of(&shipped());
                whole.add_sound(SOUND, &decoded);
                whole.start_voice(VoiceSlot(0), SOUND, SFX, start).unwrap();
                let expected = render_whole(&mut whole, frames);

                let mut streamed = mixer_of(&shipped());
                streamed.add_streamed_sound(SOUND, Arc::clone(&sound));
                streamed.start_voice(VoiceSlot(0), SOUND, SFX, start).unwrap();
                let heard = render_streamed(&mut streamed, frames);

                assert!(heard.iter().any(|sample| *sample != 0.0), "{case}: it plays");
                assert!(bits(&heard) == bits(&expected), "{case}: not the whole sound's samples");
                assert!(streamed.settle_streams());
                let stats = streamed.streams();
                assert_eq!(stats.underruns, 0, "{case}");
                // Played out, it gave its ring back; looping, it holds it.
                assert_eq!(stats.open, u32::from(looped), "{case}");
            }
        }
    }

    /// With the worker held, a stream's voice plays its ring out, then silence a buffer at a time, counting each,
    /// and goes on from where it stopped once the worker fills its ring again: the whole sound's samples with a
    /// gap of whole buffers in them. Through the plain mix, quiet enough that nothing but delay is between the
    /// voice and the output.
    #[test]
    fn a_starved_stream_plays_silence_counts_it_and_goes_on_where_it_was() {
        /// kira's buffer, which a voice sits out whole.
        const BUFFER: usize = 128;
        let sound = cooked(BELL);
        let quiet = VoiceParams { gain_db: -12.0, ..NEUTRAL };
        let start = VoiceStart { looped: true, ..VoiceStart::once(quiet, false) };
        let frames = RATE as usize * 2;

        let mut whole = mixer_of(&Mix::plain());
        whole.add_sound(SOUND, &sound.decode().unwrap());
        whole.start_voice(VoiceSlot(0), SOUND, SFX, start).unwrap();
        let expected = render_whole(&mut whole, frames);

        let mut streamed = mixer_of(&Mix::plain());
        streamed.add_streamed_sound(SOUND, Arc::clone(&sound));
        streamed.start_voice(VoiceSlot(0), SOUND, SFX, start).unwrap();
        let mut heard = render_streamed(&mut streamed, 2 * BLOCK);
        streamed.hold_streams(true);
        assert!(!streamed.settle_streams(), "a held worker settles nothing");
        // More than its ring holds.
        heard.extend(render_whole(&mut streamed, RING_SAMPLES + 4 * BLOCK));
        let underruns = streamed.streams().underruns as usize;
        assert!(underruns >= 4 * BLOCK / BUFFER, "{underruns} buffers sat out");
        streamed.hold_streams(false);
        heard.extend(render_streamed(&mut streamed, frames - heard.len() / 2));
        assert_eq!(streamed.streams().underruns as usize, underruns, "and none once it's filled");

        let gap = underruns * BUFFER * 2;
        let (heard, expected) = (bits(&heard), bits(&expected));
        let first =
            heard.iter().zip(&expected).position(|(heard, expected)| heard != expected).expect("a gap");
        assert!(heard[first..first + gap].iter().all(|&sample| f32::from_bits(sample) == 0.0), "silence");
        let after = heard.len() - first - gap;
        assert!(heard[first + gap..] == expected[first..first + after], "on from where it stopped");
        // Its ring played out first: at the hold it held at least a full ring less the second block's frames (the
        // worker may have topped it up since), and played it down to a buffer's need, so the gap is after that
        // many frames' play and before a full ring's, give or take a buffer and the mix's delay.
        let step = f64::from(sound.sample_rate) / f64::from(RATE);
        let ring = RING_SAMPLES / sound.channels as usize;
        let held = ring - (BLOCK as f64 * step).ceil() as usize;
        let at_least = 2 * BLOCK + (held as f64 / step) as usize - 3 * BUFFER;
        let at_most = 2 * BLOCK + (ring as f64 / step) as usize + BLOCK;
        assert!((2 * at_least..2 * at_most).contains(&first), "the gap at sample {first}");
    }

    /// The pool's most streams, every one looping at its own pitch, play with no underrun as the worker runs
    /// freely; one more is refused as a full mixer is; stopped, they give their rings back. The rings are made
    /// with the first streamed sound and counted as decoded audio the mixer holds.
    #[test]
    fn the_pools_most_streams_play_without_underrun_and_one_more_is_refused() {
        let mut backend = mixer_of(&shipped());
        assert_eq!(backend.streams().rings, 0, "no streamed sound, no rings and no worker");
        backend.add_streamed_sound(SOUND, cooked(BELL));
        let stats = backend.streams();
        let ring_bytes = (MAX_STREAMS * RING_SAMPLES * 4) as u64;
        assert_eq!((stats.rings as usize, stats.open, stats.ring_bytes), (MAX_STREAMS, 0, ring_bytes));
        assert_eq!(backend.decoded_bytes(), ring_bytes, "the rings are decoded audio the mixer holds");
        for n in 0..MAX_STREAMS as u32 {
            let params = VoiceParams { gain_db: -30.0, pitch: 0.9 + 0.02 * n as f32, ..NEUTRAL };
            let start = VoiceStart { looped: true, ..VoiceStart::once(params, false) };
            backend.start_voice(VoiceSlot(n), SOUND, SFX, start).unwrap();
        }
        let one_more = VoiceStart::once(NEUTRAL, false);
        assert_eq!(
            backend.start_voice(VoiceSlot(MAX_STREAMS as u32), SOUND, SFX, one_more),
            Err(StartError::MixerFull)
        );
        let heard = render_streamed(&mut backend, RATE as usize * 3);
        assert!(heard.iter().any(|sample| *sample != 0.0));
        let stats = backend.streams();
        assert_eq!((stats.open as usize, stats.underruns), (MAX_STREAMS, 0));
        assert!(stats.audio_nanos > 0 && stats.decode_nanos > 0, "{stats:?}");
        #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
        {
            println!(
                "{MAX_STREAMS} streams: the worker's passes took {:.3}% of the audio they wrote (a debug build under \
                 load, settled every block, with no wake or park: relative only, and not kira's idle figure)",
                stats.decode_load() * 100.0
            );
        }

        for n in 0..MAX_STREAMS as u32 {
            backend.stop_voice(VoiceSlot(n), STOP_FADE);
        }
        let _fading = render_streamed(&mut backend, BLOCK);
        assert!(backend.settle_streams());
        assert_eq!(backend.streams().open, 0, "stopped, they gave their rings back");
        backend.start_voice(VoiceSlot(0), SOUND, SFX, VoiceStart::once(NEUTRAL, false)).unwrap();
        assert_eq!(backend.streams().open, 1, "and a ring opens again");
    }

    /// Through the system: a cue on a streamed sound plays it, and the streams' counters reach the stats, its rings
    /// the only decoded audio the mixer holds.
    #[test]
    fn a_cue_plays_a_streamed_sound_through_the_system() {
        let mut system = AudioSystem::new(mixer_of(&shipped()));
        let bell = cooked(BELL);
        let encoded = bell.vorbis.len() as u64;
        system.add_streamed_sound(SOUND, bell);
        system.add_cue(
            CUE,
            Cue {
                play: CueNode::one_of(vec![SOUND]),
                attenuation: None,
                bus: Bus::Sfx,
                hitstop: HitstopResponse::Ignore,
                ..Cue::default()
            },
        );
        let mut rng = CueRng::new(1);
        let requests = [CueRequest::new(CUE, CueTarget::Flat)];
        let mut heard = Vec::new();
        for frame in 0..30 {
            let cues: &[CueRequest] = if frame == 0 { &requests } else { &[] };
            system.update(
                &AudioFrame { cues, ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default()) },
                &mut rng,
            );
            assert!(system.backend_mut().settle_streams());
            heard.extend(system.backend_mut().output_mut().render(GAME_FRAME));
        }
        assert!(rms(&left(&heard)) > 0.001, "it plays");
        let stats = system.stats();
        assert_eq!((stats.cues_played, stats.streams.underruns), (1, 0));
        assert_eq!(stats.decoded_bytes, stats.streams.ring_bytes, "nothing decoded whole");
        assert_eq!(stats.streams.encoded_bytes, encoded, "and the cooked file held, counted beside it");
    }
}
