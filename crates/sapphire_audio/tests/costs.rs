//! What audio costs, for spec §3.2's budget and the plan's "As built": prints the numbers, and fails
//! on none of them, since a loaded machine would fail it. `#[ignore]`d, and only meaningful optimized:
//! `cargo test -p sapphire_audio --release --test costs -- --ignored --nocapture --test-threads=1`.
//! The room's reverbs alone (M6 U5's kill line): the same with `what_two_reverbs_cost`.
//! The master's limiter and dynamic range alone (M6 U10): the same with `what_the_master_costs`.
//! Occlusion's audio half (M6 U6): the same with `what_occlusion_costs`; its rays are timed by `sapphire_stage`'s
//! `audio::occlusion::tests::what_occlusion_rays_cost`, in its library's tests.
//! Live parameters (M6 U4b): the same with `what_curves_cost`, 48 voices following curves and blends against 48
//! following nothing.
//! Update/mix lines give the observed minimum and median pooled across all rounds; decoding gives
//! the observed minimum. These describe this instrumented workload, not stable tail estimates.
//! One immutable tone is synthesized per process; mixer construction and PCM conversion still
//! happen independently for every round, outside the timed update/mix scopes.
//! Silent: it renders into a buffer, and opens no device.

#![allow(clippy::print_stdout, reason = "printing the numbers is this test's whole job")]

use std::path::Path;
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Attenuation, AttenuationCurve, Bus, Cue, CueNode, HitstopResponse, SILENCE_DB};
use sapphire_assets::mix::Mix;
use sapphire_assets::score::{Phase, Score, Segment, Stem};
use sapphire_assets::sound::{DecodedSound, decode_vorbis};
use sapphire_audio::{
    AudioFrame, AudioSystem, BusId, CueRequest, CueRng, CueTarget, Emitter, EmitterId, FrameParameters,
    KiraBackend, Listener, MAX_VOICES, MusicRequest, OfflineOutput, Room, RoomShape, Rooms, VoiceCaps,
};
use sapphire_core::Name;
use sapphire_math::Vec3;
use sapphire_time::Stopwatch;

const RATE: u32 = 48_000;
/// A device's usual block.
const BLOCK: usize = 512;
const ROUNDS: usize = 12;
const SOUND: AssetId = AssetId::from_text("4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c");
const CUE: AssetId = AssetId::from_text("11111111-2222-4333-8444-555555555555");
const ACTOR: EmitterId = EmitterId(1);

/// Long enough to outlast a round.
fn sound() -> DecodedSound {
    let samples = (0..RATE as usize * 30).map(|frame| (frame as f32 * 0.05).sin() * 0.1).collect();
    DecodedSound { sample_rate: RATE, channels: 1, samples }
}

fn system(sound: &DecodedSound) -> AudioSystem<KiraBackend<OfflineOutput>> {
    let backend = KiraBackend::<OfflineOutput>::new(RATE).expect("a supported sample rate");
    let mut system = AudioSystem::new(backend);
    system.add_sound(SOUND, sound);
    system.add_cue(
        CUE,
        Cue {
            play: CueNode::one_of(vec![SOUND]),
            volume_db: [-12.0, -6.0],
            pitch: [0.95, 1.05],
            attenuation: Some(Attenuation { near: 1.0, far: 40.0, curve: AttenuationCurve::Inverse }),
            bus: Bus::Sfx,
            hitstop: HitstopResponse::Freeze,
            ..Cue::default()
        },
    );
    system
}

/// A frame's input, with the actor and the listener both moving, so every voice takes a command.
fn frame_at<'a>(tick: usize, emitters: &'a mut [Emitter; 1], cues: &'a [CueRequest]) -> AudioFrame<'a> {
    let angle = tick as f32 * 0.5;
    emitters[0].position = Vec3::new(angle.sin() * 6.0, 1.0, angle.cos() * 6.0);
    let listener = Listener { position: Vec3::new(0.0, 1.6, angle.cos()), ..Listener::default() };
    AudioFrame {
        world_time_scale: 0.6 + 0.4 * angle.sin(),
        emitters,
        cues,
        ..AudioFrame::new(1.0 / 60.0, listener)
    }
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e6
}

/// The fastest and the middle of `times`.
fn min_and_median(times: &mut [Duration]) -> (Duration, Duration) {
    times.sort_unstable();
    (times[0], times[times.len() / 2])
}

#[test]
#[ignore = "prints what audio costs: run it optimized, by hand"]
fn what_audio_costs() {
    let sound = sound();
    let requests = [CueRequest::new(CUE, CueTarget::On(ACTOR))];
    let start = [Emitter::new(ACTOR, Vec3::ZERO, false)];

    // A frame's update, by how many voices it moves, with the mix keeping up beside it.
    for voices in [0, 1, 8, MAX_VOICES] {
        let mut times = Vec::new();
        for _ in 0..ROUNDS {
            let mut system = system(&sound);
            let mut random = CueRng::new(7);
            let mut emitters = start;
            for _ in 0..voices {
                system.update(&frame_at(0, &mut emitters, &requests), &mut random);
            }
            let mut block = vec![0.0; BLOCK * 2];
            system.backend_mut().output_mut().render_into(&mut block);
            for tick in 1..60 {
                let timer = Stopwatch::start();
                system.update(&frame_at(tick, &mut emitters, &[]), &mut random);
                times.push(timer.elapsed());
                system.backend_mut().output_mut().render_into(&mut block);
            }
            assert_eq!(system.stats().voices as usize, voices);
        }
        let (fastest, median) = min_and_median(&mut times);
        println!(
            "update, {voices} voices moving: {:.2} us, median {:.2} us",
            micros(fastest),
            micros(median)
        );
    }

    // A frame that also starts a cue: what a hit costs the frame it lands on.
    let mut times = Vec::new();
    for _ in 0..ROUNDS {
        let mut system = system(&sound);
        let mut random = CueRng::new(7);
        let mut emitters = start;
        for tick in 0..16 {
            let timer = Stopwatch::start();
            system.update(&frame_at(tick, &mut emitters, &requests), &mut random);
            times.push(timer.elapsed());
        }
        assert_eq!(system.stats().cues_played, 16, "{:?}", system.stats());
    }
    let (fastest, median) = min_and_median(&mut times);
    println!(
        "update, starting one cue with 0..15 voices live: {:.2} us, median {:.2} us",
        micros(fastest),
        micros(median)
    );

    // The mix, on the callback, against the block's length in real time.
    let length = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE));
    for voices in [1, 8, MAX_VOICES] {
        let mut times = Vec::new();
        for _ in 0..ROUNDS {
            let mut system = system(&sound);
            let mut random = CueRng::new(7);
            let mut emitters = start;
            for _ in 0..voices {
                system.update(&frame_at(0, &mut emitters, &requests), &mut random);
            }
            let mut block = vec![0.0; BLOCK * 2];
            for tick in 1..64 {
                system.update(&frame_at(tick, &mut emitters, &[]), &mut random);
                let timer = Stopwatch::start();
                system.backend_mut().output_mut().render_into(&mut block);
                times.push(timer.elapsed());
            }
        }
        let (fastest, median) = min_and_median(&mut times);
        println!(
            "mix of {BLOCK} frames, {voices} voices: {:.1} us, median {:.1} us, {:.2}% of real time at the median",
            micros(fastest),
            micros(median),
            median.as_secs_f64() / length.as_secs_f64() * 100.0
        );
    }

    voice_against_kiras_static_sound(&sound, DECISION_VOICES);
    if MAX_VOICES != DECISION_VOICES {
        voice_against_kiras_static_sound(&sound, MAX_VOICES);
    }

    // Decoding real sounds, against their length.
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/third_party");
    for name in
        ["kenney_impact_sounds/Audio/impactMetal_heavy_000.ogg", "kenney_rpg_audio/Audio/metalPot1.ogg"]
    {
        let vorbis = std::fs::read(content.join(name)).expect("the sound is in the tree");
        let mut best = Duration::MAX;
        let mut seconds = 0.0;
        for _ in 0..ROUNDS {
            let timer = Stopwatch::start();
            let decoded = decode_vorbis(&vorbis).expect("it decodes");
            best = best.min(timer.elapsed());
            seconds = decoded.frames() as f64 / f64::from(decoded.sample_rate);
        }
        println!(
            "decode {name}: {} bytes, {seconds:.3} s of sound in minimum {:.0} us, 1/{:.0} of its length",
            vorbis.len(),
            micros(best),
            seconds / best.as_secs_f64()
        );
    }

    music_costs();
}

const DECISION_VOICES: usize = 32;

/// Compare the engine voice at U1's original load and at capacity against kira's own static sound, as
/// v0.2.0 played every voice, on the same bus track with the same parameters, the voice's low-pass open and
/// then closed. Both mixes are timed in alternate rounds, so a load that comes and goes falls on both.
fn voice_against_kiras_static_sound(sound: &DecodedSound, voices: usize) {
    use std::sync::Arc;

    use kira::effect::filter::{FilterBuilder, FilterMode};
    use kira::sound::static_sound::{StaticSoundData, StaticSoundSettings};
    use kira::track::TrackBuilder;
    use kira::{AudioManager, AudioManagerSettings, Decibels, Frame, Mix, Panning, PlaybackRate};
    use sapphire_audio::{AudioBackend, VoiceParams, VoiceSlot, VoiceStart};

    let params: Vec<_> = (0..voices)
        .map(|n| VoiceParams {
            gain_db: -9.0,
            pan: 0.3,
            pitch: 0.95 + 0.003 * n as f32,
            low_pass_hz: f32::INFINITY,
            send_db: SILENCE_DB,
        })
        .collect();
    let kira_frames: Arc<[Frame]> = sound.samples.iter().map(|&sample| Frame::from_mono(sample)).collect();
    let kiras = || {
        let mut manager = AudioManager::<OfflineOutput>::new(AudioManagerSettings {
            internal_buffer_size: 128,
            backend_settings: RATE,
            ..AudioManagerSettings::default()
        })
        .expect("a supported sample rate");
        let mut builder = TrackBuilder::new().sound_capacity(MAX_VOICES);
        builder.add_effect(FilterBuilder::new().mode(FilterMode::LowPass).cutoff(20_000.0).mix(Mix::DRY));
        let mut track = manager.add_sub_track(builder).expect("a track");
        for voice in &params {
            let data = StaticSoundData {
                sample_rate: RATE,
                frames: Arc::clone(&kira_frames),
                settings: StaticSoundSettings::new()
                    .volume(Decibels(voice.gain_db))
                    .panning(Panning(voice.pan))
                    .playback_rate(PlaybackRate(f64::from(voice.pitch))),
                slice: None,
            };
            track.play(data).expect("room for the voice");
        }
        (manager, track)
    };
    let ours = |low_pass_hz: f32| {
        let mut backend = KiraBackend::<OfflineOutput>::new(RATE).expect("a supported sample rate");
        backend.add_sound(SOUND, sound);
        for (n, &voice) in params.iter().enumerate() {
            let sfx = BusId::category(Bus::Sfx);
            backend
                .start_voice(
                    VoiceSlot(n as u32),
                    SOUND,
                    sfx,
                    VoiceStart::once(VoiceParams { low_pass_hz, ..voice }, false),
                )
                .unwrap();
        }
        backend
    };
    let mut block = vec![0.0; BLOCK * 2];
    let (mut kira_times, mut open_times, mut closed_times) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..ROUNDS {
        let (mut manager, _track) = kiras();
        let (mut open, mut closed) = (ours(f32::INFINITY), ours(2_000.0));
        for _ in 0..64 {
            let timer = Stopwatch::start();
            manager.backend_mut().render_into(&mut block);
            kira_times.push(timer.elapsed());
            let timer = Stopwatch::start();
            open.output_mut().render_into(&mut block);
            open_times.push(timer.elapsed());
            let timer = Stopwatch::start();
            closed.output_mut().render_into(&mut block);
            closed_times.push(timer.elapsed());
        }
    }
    let ratio = |ours: Duration, kiras: Duration| ours.as_secs_f64() / kiras.as_secs_f64();
    let (kira_fastest, kira) = min_and_median(&mut kira_times);
    let (open_fastest, open) = min_and_median(&mut open_times);
    let (closed_fastest, closed) = min_and_median(&mut closed_times);
    let decision = if voices == DECISION_VOICES { " (U1 threshold 1.5x)" } else { "" };
    println!(
        "mix of {BLOCK} frames, {voices} voices, four-frame interpolation, minimum and median: kira's static sound {:.1}/{:.1} us; the engine voice {:.1}/{:.1} us open ({:.2}x/{:.2}x), {:.1}/{:.1} us through its low-pass ({:.2}x/{:.2}x){decision}",
        micros(kira_fastest),
        micros(kira),
        micros(open_fastest),
        micros(open),
        ratio(open_fastest, kira_fastest),
        ratio(open, kira),
        micros(closed_fastest),
        micros(closed),
        ratio(closed_fastest, kira_fastest),
        ratio(closed, kira),
    );
}

const SCORE: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-000000000001");

/// The shipped placeholder score's four stems (24 kHz, resampled by the mixer), its phases changing
/// every frame for the update's worst, and eight voices beside it for the mix's.
fn music_costs() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/audio/generated/music");
    let names = ["pad", "pulse", "drums", "bells"];
    let mut decoding = Duration::ZERO;
    let stems: Vec<(AssetId, DecodedSound)> = names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let vorbis =
                std::fs::read(folder.join(format!("lantern_{name}.ogg"))).expect("the stem is in the tree");
            let timer = Stopwatch::start();
            let decoded = decode_vorbis(&vorbis).expect("it decodes");
            decoding += timer.elapsed();
            (format!("5c0e0000-0000-4000-8000-0000000000a{n}").parse().unwrap(), decoded)
        })
        .collect();
    println!("decode the four stems, 8 s each: {:.1} ms", decoding.as_secs_f64() * 1e3);
    let stems_of_segment = stems
        .iter()
        .zip(names)
        .map(|((id, _), name)| Stem { name: name.to_owned(), sound: *id, intensity: Vec::new() })
        .collect();
    let phase =
        |name: &str, play: Vec<String>| Phase { name: name.to_owned(), segment: "main".to_owned(), play };
    let score = Score {
        tempo_bpm: 120.0,
        beats_per_bar: 4,
        segments: vec![Segment { name: "main".to_owned(), bars: 4, stems: stems_of_segment }],
        phases: vec![
            phase("waiting", vec!["pad".to_owned()]),
            phase("running", names.iter().map(|&name| name.to_owned()).collect()),
        ],
        transitions: Vec::new(),
        intensity: None,
        fade_beats: 2.0,
        volume_db: -6.0,
    };
    let sound = sound();
    let music_system = || {
        let mut system = system(&sound);
        for (id, stem) in &stems {
            system.add_sound(*id, stem);
        }
        system.add_score(SCORE, score.clone());
        system
    };
    let requests = [CueRequest::new(CUE, CueTarget::On(ACTOR))];
    let start = [Emitter::new(ACTOR, Vec3::ZERO, false)];
    let (mut updates, mut mixes) = (Vec::new(), Vec::new());
    for _ in 0..ROUNDS {
        let mut system = music_system();
        let mut random = CueRng::new(7);
        let mut emitters = start;
        let mut block = vec![0.0; BLOCK * 2];
        for tick in 0..8 {
            let music = Some(MusicRequest { score: SCORE, phase: "waiting", instead: None });
            system.update(&AudioFrame { music, ..frame_at(tick, &mut emitters, &requests) }, &mut random);
            system.backend_mut().output_mut().render_into(&mut block);
        }
        for tick in 8..72 {
            let phase = if tick % 2 == 0 { "running" } else { "waiting" };
            let music = Some(MusicRequest { score: SCORE, phase, instead: None });
            let timer = Stopwatch::start();
            system.update(&AudioFrame { music, ..frame_at(tick, &mut emitters, &[]) }, &mut random);
            updates.push(timer.elapsed());
            let timer = Stopwatch::start();
            system.backend_mut().output_mut().render_into(&mut block);
            mixes.push(timer.elapsed());
        }
        assert_eq!(system.stats().music_phase_changes, 64);
    }
    let (fastest, median) = min_and_median(&mut updates);
    println!(
        "update, 8 voices moving and the phase changing: {:.2} us, median {:.2} us",
        micros(fastest),
        micros(median)
    );
    let length = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE));
    let (fastest, median) = min_and_median(&mut mixes);
    println!(
        "mix of {BLOCK} frames, four stems and 8 voices: {:.1} us, median {:.1} us, {:.2}% of real time at the median",
        micros(fastest),
        micros(median),
        median.as_secs_f64() / length.as_secs_f64() * 100.0
    );
}

/// Mobile-Low's real voices (M6 U3's caps), each placed and sending.
const MOBILE_LOW_VOICES: usize = 24;

/// The audio-IO worker (M6 U8a): one stream, then the pool's most, each a stem of the shipped placeholder score
/// looping on the music bus, the mix asked for a device's block at a time with the worker let fill every ring
/// between. Prints the worker's passes' time over the audio it wrote, a stream and in all, with every stream open:
/// its decoding's share of a core. That isn't kira's own streaming at about half a percent of an Apple M5 core a
/// stream, idle (spec §5.15's spike), which is mostly a thread's waking and parking: this times no wake or park,
/// passes once a block (about 94 times a second of audio, against a device's 50), and is a ratio since the worker
/// started. The figure to set beside kira's is the worker thread's CPU time in a run at a device's pace. The mix's
/// own time is `what_audio_costs`'.
#[test]
#[ignore = "prints what the audio-IO worker costs: run it optimized, by hand"]
fn what_streaming_costs() {
    use std::sync::Arc;

    use sapphire_assets::sound::Sound;
    use sapphire_audio::{AudioBackend, MAX_STREAMS, VoiceParams, VoiceSlot, VoiceStart};

    const SECONDS: usize = 30;
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/audio/generated/music");
    let stems: Vec<(AssetId, Arc<Sound>)> = ["pad", "pulse", "drums", "bells"]
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let vorbis =
                std::fs::read(folder.join(format!("lantern_{name}.ogg"))).expect("the stem is in the tree");
            let id = format!("5c0e0000-0000-4000-8000-0000000000a{n}").parse().unwrap();
            (id, Arc::new(Sound::from_vorbis(vorbis).expect("it cooks")))
        })
        .collect();
    for streams in [1, MAX_STREAMS] {
        let mut backend = KiraBackend::<OfflineOutput>::new(RATE).expect("a supported sample rate");
        for (id, sound) in &stems {
            backend.add_streamed_sound(*id, Arc::clone(sound));
        }
        for n in 0..streams {
            let params = VoiceParams { gain_db: -30.0, ..VoiceParams::NEUTRAL };
            let start = VoiceStart { looped: true, ..VoiceStart::once(params, false) };
            backend
                .start_voice(
                    VoiceSlot(n as u32),
                    stems[n % stems.len()].0,
                    BusId::category(Bus::Music),
                    start,
                )
                .unwrap();
        }
        let mut buffer = vec![0.0; BLOCK * 2];
        for _ in 0..SECONDS * RATE as usize / BLOCK {
            assert!(backend.settle_streams());
            backend.output_mut().render_into(&mut buffer);
        }
        let stats = backend.streams();
        println!(
            "{streams} streams, {SECONDS} s: the worker's passes took {:.3}% of a core a stream, {:.3}% in all; {} \
             underruns (decoding only, with no wake or park: not kira's idle figure)",
            stats.decode_load() * 100.0,
            stats.decode_load() * 100.0 * streams as f32,
            stats.underruns
        );
    }
}

/// M6 U5's measure-first row: the mix at Mobile-Low's settings, its 24 voices playing through the shipped mix in a
/// room of the shipped `shelter`, on two reverbs, on one, and with no room at all; the kill line is two reverbs
/// costing over 2% of real time. Each arm is timed in turn within a round, so a load that comes and goes falls on
/// all three. What the reverbs cost is the difference from no room.
#[test]
#[ignore = "prints what the room's reverbs cost: run it optimized, by hand"]
fn what_two_reverbs_cost() {
    let sound = sound();
    let mix = Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap();
    let shelter = [Room {
        position: Vec3::new(0.0, 1.5, 0.0),
        shape: RoomShape::Box { half_extents: Vec3::splat(20.0) },
        priority: 0,
        reverb: Name::new("shelter"),
        outdoor: false,
        fade: 0.5,
    }];
    let arm = |rooms: Rooms<'_>, slots: u8| {
        let mut system = system(&sound);
        system.set_mix(&mix).unwrap();
        system.set_voice_caps(VoiceCaps { real: MOBILE_LOW_VOICES as u16, virtual_voices: 128 });
        system.set_reverb_slots(slots);
        let mut random = CueRng::new(7);
        let mut emitters = [Emitter::new(ACTOR, Vec3::ZERO, false)];
        let requests = [CueRequest::new(CUE, CueTarget::On(ACTOR))];
        for _ in 0..MOBILE_LOW_VOICES {
            system.update(&AudioFrame { rooms, ..frame_at(0, &mut emitters, &requests) }, &mut random);
        }
        assert_eq!(system.stats().voices as usize, MOBILE_LOW_VOICES);
        (system, emitters, random)
    };
    let in_room = Rooms { rooms: &shelter, origin: Vec3::ZERO };
    let arms = [("shipping", in_room, 2), ("one reverb", in_room, 1), ("no room", Rooms::NONE, 2)];
    let mut times: [Vec<Duration>; 3] = Default::default();
    for _ in 0..ROUNDS {
        let mut systems: Vec<_> = arms.iter().map(|&(_, rooms, slots)| (arm(rooms, slots), rooms)).collect();
        let mut block = vec![0.0; BLOCK * 2];
        for tick in 1..64 {
            for (((system, emitters, random), rooms), times) in systems.iter_mut().zip(times.iter_mut()) {
                system.update(&AudioFrame { rooms: *rooms, ..frame_at(tick, emitters, &[]) }, random);
                let timer = Stopwatch::start();
                system.backend_mut().output_mut().render_into(&mut block);
                times.push(timer.elapsed());
            }
        }
        let ((system, ..), _) = &systems[0];
        assert_eq!(system.stats().room_changes, 1, "the room played from the first frame");
    }
    let length = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE));
    let share = |time: Duration| time.as_secs_f64() / length.as_secs_f64() * 100.0;
    let medians = times.each_mut().map(|times| min_and_median(times));
    for ((name, _, slots), (fastest, median)) in arms.iter().zip(medians) {
        println!(
            "Mobile-Low mix of {BLOCK} frames, {MOBILE_LOW_VOICES} voices, {slots} reverb slots, {name}: {:.1} us, median {:.1} us, {:.2}% of real time at the median",
            micros(fastest),
            micros(median),
            share(median)
        );
    }
    let (two, one, none) = (medians[0].1, medians[1].1, medians[2].1);
    println!(
        "the room's reverbs at Mobile-Low's settings, over no room at the median: two {:.2}% of real time, one {:.2}%; the kill line is 2% for two",
        share(two.saturating_sub(none)),
        share(one.saturating_sub(none)),
    );
}

/// M6 U10: the master's stages alone, a device block at a time, on a block of loud and quiet music-like sound that
/// the limiter has to work on: under each dynamic range, so `Wide` is the limiter's cost and the others add the
/// compressor's. Each round starts a fresh master over the same sound; the limiter's buffers are made with it, as
/// the mixer makes them, outside the timing.
#[test]
#[ignore = "prints what the master costs: run it optimized, by hand"]
fn what_the_master_costs() {
    use sapphire_audio::{DynamicRange, Master};

    // Two seconds of a beat over a chord, each beat's hit over full scale.
    let frames = RATE as usize * 2;
    let source: Vec<f32> = (0..frames)
        .flat_map(|n| {
            let t = n as f32 / RATE as f32;
            let chord =
                0.2 * ((t * 220.0 * std::f32::consts::TAU).sin() + (t * 277.2 * std::f32::consts::TAU).sin());
            let hit = 1.6 * (-(t % 0.5) * 30.0).exp() * (t * 90.0 * std::f32::consts::TAU).sin();
            [chord + hit, chord - 0.5 * hit]
        })
        .collect();
    let length = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE));
    for range in DynamicRange::ALL {
        let mut times = Vec::new();
        for _ in 0..ROUNDS {
            let mut master = Master::new(RATE);
            let mut samples = source.clone();
            for block in samples.chunks_mut(BLOCK * 2) {
                let timer = Stopwatch::start();
                master.process(block, range, -24.0);
                times.push(timer.elapsed());
            }
            std::hint::black_box(&samples);
        }
        let (fastest, median) = min_and_median(&mut times);
        println!(
            "master of {BLOCK} frames, {range:?}: {:.2} us, median {:.2} us, {:.3}% of real time at the median",
            micros(fastest),
            micros(median),
            median.as_secs_f64() / length.as_secs_f64() * 100.0
        );
    }
}

/// M6 U6's audio half: 24 voices on 24 emitters through the shipped mix's occlusion curve, their occlusion
/// flipping between open and closed every few frames so every voice's smoothing moves and its filter target and
/// gain are sent, against the same voices left open, whose low-pass is out of the voice. The update is timed on
/// the calling thread, which is the occlusion row's; the mix of a device block on the audio thread, the filter's
/// own cost, is printed beside it. Each round starts fresh systems; the starts are outside the timing.
#[test]
#[ignore = "prints what occlusion costs the mixer: run it optimized, by hand"]
fn what_occlusion_costs() {
    let sound = sound();
    let mix = Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap();
    assert!(mix.occlusion.is_some(), "the shipped mix occludes");
    let emitters_at = |tick: usize, moving: bool| -> [Emitter; MOBILE_LOW_VOICES] {
        std::array::from_fn(|n| {
            let occlusion = if moving && ((tick + n) / 5).is_multiple_of(2) { 1.0 } else { 0.0 };
            let position = Vec3::new(n as f32 - 12.0, 1.0, -6.0);
            Emitter { occlusion, ..Emitter::new(EmitterId(100 + n as u32), position, false) }
        })
    };
    fn frame<'a>(emitters: &'a [Emitter], cues: &'a [CueRequest]) -> AudioFrame<'a> {
        AudioFrame { emitters, cues, ..AudioFrame::new(1.0 / 60.0, Listener::default()) }
    }
    let arm = |moving: bool| {
        let mut system = system(&sound);
        system.set_mix(&mix).unwrap();
        system.set_voice_caps(VoiceCaps { real: MOBILE_LOW_VOICES as u16, virtual_voices: 128 });
        let mut random = CueRng::new(7);
        let emitters = emitters_at(0, moving);
        let requests = emitters.map(|emitter| CueRequest::new(CUE, CueTarget::On(emitter.id)));
        system.update(&frame(&emitters, &requests), &mut random);
        assert_eq!(system.stats().voices as usize, MOBILE_LOW_VOICES);
        (system, random)
    };
    let arms = [("occlusion moving", true), ("open", false)];
    let mut updates: [Vec<Duration>; 2] = Default::default();
    let mut mixes: [Vec<Duration>; 2] = Default::default();
    for _ in 0..ROUNDS {
        let mut systems = arms.map(|(_, moving)| arm(moving));
        let mut block = vec![0.0; BLOCK * 2];
        for tick in 1..64 {
            for (index, (system, random)) in systems.iter_mut().enumerate() {
                let emitters = emitters_at(tick, arms[index].1);
                let timer = Stopwatch::start();
                system.update(&frame(&emitters, &[]), random);
                updates[index].push(timer.elapsed());
                let timer = Stopwatch::start();
                system.backend_mut().output_mut().render_into(&mut block);
                mixes[index].push(timer.elapsed());
            }
        }
    }
    let length = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE));
    let share = |time: Duration| time.as_secs_f64() / length.as_secs_f64() * 100.0;
    let updates = updates.each_mut().map(|times| min_and_median(times));
    let mixes = mixes.each_mut().map(|times| min_and_median(times));
    for (((name, _), (fastest, median)), (_, mix_median)) in arms.iter().zip(updates).zip(mixes) {
        println!(
            "update of {MOBILE_LOW_VOICES} voices, {name}: {:.1} us, median {:.1} us; mix of {BLOCK} frames, median {:.1} us, {:.2}% of real time",
            micros(fastest),
            micros(median),
            micros(mix_median),
            share(mix_median)
        );
    }
    println!(
        "occlusion's audio half over open, at the median: the update {:.1} us (the row, rays and all: 50 us on the desktops, 80 on the phones), the mix {:.2}% of real time",
        micros(updates[0].1.saturating_sub(updates[1].1)),
        share(mixes[0].1.saturating_sub(mixes[1].1))
    );
}

/// M6 U4b: live parameters on the calling thread. 24 of the test rain bed (`testdata/rain_bed.cue.ron`), each a
/// looped blend of two loops with four curves, so 48 voices following, their `rain` and `indoors` moving every
/// frame so every voice's targets are worked out again and sent; against 48 plain looped voices with the same
/// frame, which follow nothing. The same voice count, so the update's difference is the curves' and blends' alone
/// (24 beds rather than 48: 48 would be 96 voices, past the real voices' cap). The mix of a block is printed
/// beside it, and differs by more than the sets' glides: the bed's low-pass curve has a cutoff whenever it's
/// indoors at all, which is almost every frame, so the beds' voices take the filtered path the plain loops skip,
/// and the difference includes 48 voices' filter. Each round starts fresh systems; the starts are outside the
/// timing. It prices following against following nothing at today's voice, not the voice's growth since U4a:
/// that's `what_audio_costs`'s "update, 64 voices moving" at U4b's base against its head (spec §5.15).
#[test]
#[ignore = "prints what live parameters cost the mixer: run it optimized, by hand"]
fn what_curves_cost() {
    const BEDS: usize = 24;
    const VOICES: usize = 2 * BEDS;
    const BED: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b0");
    const LOOP: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c0");
    let sound = sound();
    let bed = Cue::from_document(include_str!("../testdata/rain_bed.cue.ron")).unwrap();
    let emitters: [Emitter; VOICES] = std::array::from_fn(|n| {
        Emitter::new(EmitterId(200 + n as u32), Vec3::new(n as f32 - 24.0, 1.0, -6.0), false)
    });
    let weather = |tick: usize| {
        let along = (tick as f32 * 0.1).sin() * 0.5 + 0.5;
        FrameParameters::NONE
            .with(Name::new("rain"), sapphire_audio::ParameterValue::Number(along))
            .with(Name::new("indoors"), sapphire_audio::ParameterValue::Number(1.0 - along))
    };
    let arm = |curved: bool| {
        let mut system = system(&sound);
        for id in bed.sounds() {
            system.add_sound(id, &sound);
        }
        system.add_cue(BED, bed.clone());
        system.add_cue(LOOP, Cue { play: CueNode::one_of(vec![SOUND]), looped: true, ..Cue::default() });
        let mut random = CueRng::new(7);
        let requests: Vec<CueRequest> = if curved {
            emitters[..BEDS].iter().map(|emitter| CueRequest::new(BED, CueTarget::On(emitter.id))).collect()
        } else {
            emitters.iter().map(|emitter| CueRequest::new(LOOP, CueTarget::On(emitter.id))).collect()
        };
        let frame = AudioFrame {
            emitters: &emitters,
            cues: &requests,
            parameters: weather(0),
            ..AudioFrame::new(1.0 / 60.0, Listener::default())
        };
        system.update(&frame, &mut random);
        assert_eq!(system.stats().voices as usize, VOICES);
        assert_eq!(system.stats().voices_following as usize, if curved { VOICES } else { 0 });
        (system, random)
    };
    let arms = [("following curves and blends", true), ("following nothing", false)];
    let mut updates: [Vec<Duration>; 2] = Default::default();
    let mut mixes: [Vec<Duration>; 2] = Default::default();
    for _ in 0..ROUNDS {
        let mut systems = arms.map(|(_, curved)| arm(curved));
        let mut block = vec![0.0; BLOCK * 2];
        for tick in 1..64 {
            let frame = AudioFrame {
                emitters: &emitters,
                parameters: weather(tick),
                ..AudioFrame::new(1.0 / 60.0, Listener::default())
            };
            for (index, (system, random)) in systems.iter_mut().enumerate() {
                let timer = Stopwatch::start();
                system.update(&frame, random);
                updates[index].push(timer.elapsed());
                let timer = Stopwatch::start();
                system.backend_mut().output_mut().render_into(&mut block);
                mixes[index].push(timer.elapsed());
            }
        }
    }
    let length = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE));
    let share = |time: Duration| time.as_secs_f64() / length.as_secs_f64() * 100.0;
    let updates = updates.each_mut().map(|times| min_and_median(times));
    let mixes = mixes.each_mut().map(|times| min_and_median(times));
    for (((name, _), (fastest, median)), (_, mix_median)) in arms.iter().zip(updates).zip(mixes) {
        println!(
            "update of {VOICES} voices, {name}: {:.1} us, median {:.1} us; mix of {BLOCK} frames, median {:.1} us, {:.2}% of real time",
            micros(fastest),
            micros(median),
            micros(mix_median),
            share(mix_median)
        );
    }
    println!(
        "curves and blends over nothing, at the median: the update {:.1} us for {VOICES} voices, the mix {:.2}% of real time",
        micros(updates[0].1.saturating_sub(updates[1].1)),
        share(mixes[0].1.saturating_sub(mixes[1].1))
    );
}
