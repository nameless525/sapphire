//! What a cue costs the allocator. Cues come from gameplay every frame, so this is measured rather
//! than assumed, with the counting allocator every app installs (spec R6; `sapphire_core::alloc`).
//! One test, since the counts are of this thread and a harness thread of its own keeps them honest.
//! Music's phase changes (M3 A1) are held to none, once a score plays, in the same test; its transitions, stingers
//! and intensity (M6 U9) to none through the mock, and to their starts' own through kira.

use sapphire_assets::AssetId;
use sapphire_assets::cue::{
    Attenuation, AttenuationCurve, Bus, Cue, CueNode, CurvePoint, HitstopResponse, Limit, LimitRule,
    RandomNode, SwitchCase, SwitchNode,
};
use sapphire_assets::mix::{Mix, VoiceGroup};
use sapphire_assets::mouth::MouthCurve;
use sapphire_assets::score::{Boundary, Intensity, Phase, Score, Segment, Stem, Transition};
use sapphire_assets::sound::DecodedSound;
use sapphire_audio::{
    AudioBackend, AudioFrame, AudioSystem, BusId, CueRequest, CueRng, CueTarget, Emitter, EmitterId,
    FrameParameters, KiraBackend, Listener, MAX_VOICES, MockBackend, MockCall, MusicRequest, OfflineOutput,
    PAUSE_SNAPSHOT, ParameterValue, Room, RoomShape, Rooms, SURFACE, VoiceCaps, VoiceParams, VoiceSlot,
    VoiceStart,
};
use sapphire_core::Name;
use sapphire_core::alloc::{EngineAllocator, PER_THREAD_COUNTS, count_in_scope, engine_allocator};
use sapphire_math::Vec3;

#[global_allocator]
static GLOBAL: EngineAllocator = engine_allocator();

const RATE: u32 = 48_000;
const GAME_FRAME: usize = RATE as usize / 60;
const SOUND: AssetId = AssetId::from_text("4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c");
const CUE: AssetId = AssetId::from_text("11111111-2222-4333-8444-555555555555");
const ACTOR: EmitterId = EmitterId(1);

/// What a voice may take on the calling thread as it starts (M6 U1): its three command buffers, the
/// state its handle reads and the box kira carries it in. kira's own static sound took 11. A rise means a
/// cost crept in; see the numbers this test prints with `--nocapture`.
const PLAY_ALLOCATIONS: u64 = 5;

fn sound() -> DecodedSound {
    DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.25; RATE as usize / 30] }
}

fn cue() -> Cue {
    Cue {
        play: CueNode::one_of(vec![SOUND]),
        volume_db: [-3.0, 0.0],
        pitch: [0.9, 1.1],
        attenuation: Some(Attenuation { near: 1.0, far: 20.0, curve: AttenuationCurve::Linear }),
        bus: Bus::Sfx,
        hitstop: HitstopResponse::Ignore,
        ..Cue::default()
    }
}

fn frame<'a>(emitters: &'a [Emitter], cues: &'a [CueRequest]) -> AudioFrame<'a> {
    AudioFrame { emitters, cues, ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default()) }
}

#[test]
fn what_a_cue_allocates_on_the_calling_thread() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let emitters = [Emitter::new(ACTOR, Vec3::new(1.0, 0.0, 0.0), false)];
    let requests = [CueRequest::new(CUE, CueTarget::On(ACTOR))];
    let mut rng = CueRng::new(1);

    // The system's own work, with a backend that does none: nothing at all, voices or no voices.
    let mut system = AudioSystem::new(MockBackend::new());
    system.add_sound(SOUND, &sound());
    system.add_cue(CUE, cue());
    system.backend_mut().reserve_calls(4096);
    system.update(&frame(&emitters, &requests), &mut rng);
    let ((), system_alone) = count_in_scope(|| {
        for _ in 0..16 {
            system.update(&frame(&emitters, &requests), &mut rng);
            system.update(&frame(&emitters, &[]), &mut rng);
        }
    });
    assert_eq!(system_alone.allocations, 0, "AudioSystem::update allocated on its own account");

    // A positive oracle for the same movement measured on kira below: a non-spatial cue would
    // make movement a no-op and accidentally omit the parameter-command path from the gate.
    let moved = [Emitter { position: Vec3::new(-1.0, 0.0, 0.0), ..emitters[0] }];
    system.backend_mut().take_calls();
    system.update(&frame(&moved, &[]), &mut rng);
    let calls = system.backend_mut().take_calls();
    assert_eq!(calls.len(), system.stats().voices as usize);
    assert!(calls.iter().all(|call| matches!(call, MockCall::SetVoice { params, .. } if params.pan == -1.0)));

    // On kira: warmed by a few plays, so its free lists and ours are at their working size.
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.add_sound(SOUND, &sound());
    system.add_cue(CUE, cue());
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    let mut mix = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>| {
        system.backend_mut().output_mut().render_into(&mut buffer);
    };
    for _ in 0..8 {
        system.update(&frame(&emitters, &requests), &mut rng);
        for _ in 0..4 {
            mix(&mut system);
            system.update(&frame(&emitters, &[]), &mut rng);
        }
    }

    // A warmed play.
    let ((), play) = count_in_scope(|| system.update(&frame(&emitters, &requests), &mut rng));
    // A frame with a voice live and moving, and no cue.
    let ((), moving) = count_in_scope(|| system.update(&frame(&moved, &[]), &mut rng));
    // What the audio callback does, with that voice playing.
    let ((), mixing) = count_in_scope(|| mix(&mut system));
    // And for a device that takes integers.
    let mut integers = vec![0_i16; GAME_FRAME * 2];
    let ((), converting) = count_in_scope(|| system.backend_mut().output_mut().render_samples(&mut integers));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!("warmed play: {} allocations, {} bytes", play.allocations, play.bytes);
        println!("a frame with a voice moving: {} allocations", moving.allocations);
        println!("a block of the mix: {} allocations", mixing.allocations);
    }
    assert!(play.allocations <= PLAY_ALLOCATIONS, "a warmed play allocated {} times", play.allocations);
    assert_eq!(moving.allocations, 0, "moving a voice allocated");
    assert_eq!(mixing.allocations, 0, "the mix allocated, which the audio callback must never do");
    assert_eq!(converting.allocations, 0, "converting the mix allocated, on the audio callback");

    a_tree_starts_as_a_list_does(play.allocations);
    curves_follow_with_no_allocation(play.allocations);
    every_voice_filtering_mixes_with_no_allocation();
    music_changes_phase_with_no_allocation(false);
    music_changes_phase_with_no_allocation(true);
    music_moves_segments_with_no_allocation();
    the_mix_moves_with_no_allocation();
    voice_limits_place_with_no_allocation();
    rooms_cross_with_no_allocation(2);
    rooms_cross_with_no_allocation(1);
    the_master_limits_with_no_allocation();
    occlusion_moves_with_no_allocation();
    streams_play_loop_and_close_with_no_allocation();
}

/// Streams (M6 U8a): half the pool's rings looping, at pitches that step over frames, and a few played once
/// through, then half stopped, all mixed as the audio-IO worker refills their rings between blocks: the mix
/// allocates nothing, with streams open, refilling, going round their loops and ending. What the worker allocates
/// is lewton's, on its own thread, which this prints: each packet's samples.
fn streams_play_loop_and_close_with_no_allocation() {
    use std::sync::Arc;

    use sapphire_assets::sound::{Sound, VorbisPackets};
    use sapphire_audio::MAX_STREAMS;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../content/third_party/kenney_impact_sounds/Audio/impactBell_heavy_001.ogg");
    let vorbis = std::fs::read(path).unwrap();
    let sound = Arc::new(Sound::from_vorbis(vorbis.clone()).unwrap());
    let mut backend = KiraBackend::<OfflineOutput>::new(RATE).unwrap();
    backend.add_streamed_sound(SOUND, Arc::clone(&sound));
    let streams = MAX_STREAMS as u32 / 2;
    for n in 0..streams + 4 {
        let params = VoiceParams { gain_db: -24.0, pitch: 0.8 + 0.03 * n as f32, ..VoiceParams::NEUTRAL };
        let start = VoiceStart { looped: n < streams, ..VoiceStart::once(params, false) };
        backend.start_voice(VoiceSlot(n), SOUND, BusId::category(Bus::Sfx), start).unwrap();
    }
    let mut buffer = vec![0.0; 1_024 * 2];
    let mut mixing = 0;
    // About four times round the sound.
    for block in 0..4 * sound.frames as usize / 1_024 {
        if block == 40 {
            for n in 0..streams / 2 {
                backend.stop_voice(VoiceSlot(n), sapphire_audio::STOP_FADE);
            }
        }
        assert!(backend.settle_streams());
        let ((), mixed) = count_in_scope(|| backend.output_mut().render_into(&mut buffer));
        mixing += mixed.allocations;
    }
    assert!(backend.settle_streams());
    let stats = backend.streams();
    assert_eq!(stats.underruns, 0);
    assert_eq!(stats.open, streams - streams / 2, "the stopped and the played out gave their rings back");
    assert_eq!(mixing, 0, "the mix allocated with streams playing, which the audio callback must never do");

    // The worker's own: decoding the file a packet at a time, as it does. The first packet at open
    // reads the headers and builds the codebooks. A loop in this stream keeps them at the seam.
    let mut packets = VorbisPackets::new(vorbis.as_slice());
    let (first, opening) = count_in_scope(|| packets.next_packet().unwrap().expect("a packet").len());
    let mut samples = 0;
    let ((), decoding) = count_in_scope(|| {
        while let Some(packet) = packets.next_packet().unwrap() {
            samples += packet.len();
        }
    });
    assert_eq!(first + samples, sound.frames as usize * sound.channels as usize);
    let seconds = (samples / sound.channels as usize) as f64 / f64::from(sound.sample_rate);
    let mut looping = VorbisPackets::new(vorbis.as_slice());
    looping.next_packet().unwrap().expect("a packet");
    let (repeated, seam) = count_in_scope(|| {
        looping.rewind().unwrap();
        looping.next_packet().unwrap().expect("a packet").len()
    });
    assert_eq!(repeated, first);
    assert!(seam.allocations < opening.allocations, "a loop reuses the setup");
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "the audio-IO worker: {} allocations, {} KiB, to open a stream; then {:.0} allocations, {:.0} KiB, a \
             second of audio decoded",
            opening.allocations,
            opening.bytes / 1024,
            decoding.allocations as f64 / seconds,
            decoding.bytes as f64 / seconds / 1024.0
        );
        println!(
            "the same first packet after rewind: {} allocations, {} KiB",
            seam.allocations,
            seam.bytes / 1024
        );
    }
}

/// Occlusion (M6 U6) moving through the real mixer and the shipped mix's curve: 24 voices on 24 emitters, each
/// flipping between open and closed every few frames, so every voice's low-pass and gain glide all the while.
/// Once warmed, its frames and its mixing allocate nothing.
fn occlusion_moves_with_no_allocation() {
    let mix = Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap();
    assert!(mix.occlusion.is_some(), "the shipped mix occludes");
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.set_mix(&mix).unwrap();
    system.add_sound(SOUND, &sound());
    system.add_cue(CUE, Cue { looped: true, ..cue() });
    let mut emitters: Vec<Emitter> = (0..24)
        .map(|n| Emitter::new(EmitterId(100 + n), Vec3::new(n as f32 - 12.0, 0.0, -4.0), false))
        .collect();
    let requests: Vec<CueRequest> =
        emitters.iter().map(|emitter| CueRequest::new(CUE, CueTarget::On(emitter.id))).collect();
    let mut rng = CueRng::new(1);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    system.update(&frame(&emitters, &requests), &mut rng);
    let mut round =
        |system: &mut AudioSystem<KiraBackend<OfflineOutput>>, emitters: &mut [Emitter], rng: &mut CueRng| {
            for n in 0..90_usize {
                for (place, emitter) in emitters.iter_mut().enumerate() {
                    emitter.occlusion = if ((n + place) / 7).is_multiple_of(2) { 1.0 } else { 0.0 };
                }
                system.update(&frame(emitters, &[]), rng);
                system.backend_mut().output_mut().render_into(&mut buffer);
            }
        };
    round(&mut system, &mut emitters, &mut rng);
    let ((), moving) = count_in_scope(|| round(&mut system, &mut emitters, &mut rng));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!("90 frames of 24 voices' occlusion moving: {} allocations", moving.allocations);
    }
    assert_eq!(system.stats().voices, 24, "they play");
    let gliding = (0..24)
        .filter_map(|n| system.heard_occlusion(EmitterId(100 + n)))
        .any(|heard| heard > 0.0 && heard < 1.0);
    assert!(gliding, "the voices glide between open and closed");
    assert!(buffer.iter().any(|sample| *sample != 0.0), "it's heard");
    assert_eq!(moving.allocations, 0, "occlusion's moves allocated");
}

/// The master (M6 U10) working its hardest: every voice at full scale on one bus, far over the limiter's ceiling,
/// through Night's dynamic range, switching profile and range as it plays. Its stages were made with the mixer, so
/// limiting, compressing and the switches allocate nothing.
fn the_master_limits_with_no_allocation() {
    use sapphire_assets::mix::OutputProfile;
    use sapphire_audio::DynamicRange;

    let mix = Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap();
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.set_mix(&mix).unwrap();
    let loud = DecodedSound { sample_rate: RATE, channels: 1, samples: vec![1.0; RATE as usize * 4] };
    system.add_sound(SOUND, &loud);
    system.add_cue(CUE, Cue { volume_db: [0.0, 0.0], pitch: [1.0, 1.0], attenuation: None, ..cue() });
    let requests = [CueRequest::new(CUE, CueTarget::Flat)];
    let mut rng = CueRng::new(1);
    for _ in 0..16 {
        system.update(&frame(&[], &requests), &mut rng);
    }
    system.set_dynamic_range(DynamicRange::Night);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    system.backend_mut().output_mut().render_into(&mut buffer);
    let ((), limiting) = count_in_scope(|| {
        for n in 0..60 {
            if n % 20 == 10 {
                let profile = if n == 10 { OutputProfile::Portable } else { OutputProfile::Home };
                system.set_output_profile(profile);
                system.set_dynamic_range(DynamicRange::ALL[n / 20]);
            }
            system.update(&frame(&[], &[]), &mut rng);
            system.backend_mut().output_mut().render_into(&mut buffer);
        }
    });
    let ceiling = 10_f32.powf(sapphire_audio::LIMITER_CEILING_DB / 20.0);
    let peak = buffer.iter().fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    assert!(peak > 0.0 && peak <= ceiling, "16 voices at full scale, limited to {peak}");
    assert_eq!(limiting.allocations, 0, "the master limited, compressed or switched with an allocation");
}

/// A version 3 cue's start (M6 U4a), walking a switch on the surface to a random node keeping clear of its last
/// pick on grass and to a sequence by default, allocates nothing of the system's own, and through kira no more
/// than a version 2 list's start, `list`; a layer of two takes two voices' worth.
fn a_tree_starts_as_a_list_does(list: u64) {
    let other = AssetId::from_text("4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5d");
    let tree = Cue {
        play: CueNode::Switch(SwitchNode {
            on: "surface".to_owned(),
            cases: vec![
                SwitchCase { when: "stone".to_owned(), play: CueNode::Sequence(vec![CueNode::Sound(SOUND)]) },
                SwitchCase {
                    when: "grass".to_owned(),
                    play: CueNode::Random(RandomNode {
                        of: vec![CueNode::Sound(SOUND), CueNode::Sound(other)],
                        weights: vec![2, 1],
                        avoid_repeat: 1,
                    }),
                },
            ],
            default: "stone".to_owned(),
        }),
        ..cue()
    };
    let layered = Cue { play: CueNode::Layer(vec![CueNode::Sound(SOUND), CueNode::Sound(other)]), ..cue() };
    let layer = AssetId::from_text("11111111-2222-4333-8444-555555555556");
    let emitters = [Emitter::new(ACTOR, Vec3::new(1.0, 0.0, 0.0), false)];
    let grass = SURFACE_CASE;
    let requests = [CueRequest::new(CUE, CueTarget::On(ACTOR)).with(SURFACE, ParameterValue::Case(grass))];
    let stone = [CueRequest::new(CUE, CueTarget::On(ACTOR))];
    let layers = [CueRequest::new(layer, CueTarget::On(ACTOR))];
    let mut rng = CueRng::new(5);

    let mut system = AudioSystem::new(MockBackend::new());
    for id in [SOUND, other] {
        system.add_sound(id, &sound());
    }
    system.add_cue(CUE, tree.clone());
    system.add_cue(layer, layered.clone());
    system.backend_mut().reserve_calls(4096);
    system.update(&frame(&emitters, &requests), &mut rng);
    let ((), alone) = count_in_scope(|| {
        for _ in 0..16 {
            system.update(&frame(&emitters, &requests), &mut rng);
            system.update(&frame(&emitters, &stone), &mut rng);
            system.update(&frame(&emitters, &layers), &mut rng);
            system.update(&frame(&emitters, &[]), &mut rng);
        }
    });
    assert_eq!(alone.allocations, 0, "a tree's starts allocated on the system's own account");

    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    for id in [SOUND, other] {
        system.add_sound(id, &sound());
    }
    system.add_cue(CUE, tree);
    system.add_cue(layer, layered);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    for round in 0..9 {
        let asked: &[CueRequest] = [&requests[..], &stone, &layers][round % 3];
        system.update(&frame(&emitters, asked), &mut rng);
        for _ in 0..4 {
            system.backend_mut().output_mut().render_into(&mut buffer);
            system.update(&frame(&emitters, &[]), &mut rng);
        }
    }
    let ((), start) = count_in_scope(|| system.update(&frame(&emitters, &requests), &mut rng));
    let ((), default) = count_in_scope(|| system.update(&frame(&emitters, &stone), &mut rng));
    let ((), two) = count_in_scope(|| system.update(&frame(&emitters, &layers), &mut rng));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "a tree's warmed start: {} allocations on grass, {} by default; a layer of two: {}",
            start.allocations, default.allocations, two.allocations
        );
    }
    assert!(start.allocations <= list, "a tree's start took {}, a list's {list}", start.allocations);
    assert!(default.allocations <= list, "its default's took {}, a list's {list}", default.allocations);
    assert!(two.allocations <= 2 * list, "a layer of two took {}", two.allocations);
}

/// Live parameters (M6 U4b): the test rain bed (a looped blend of two loops under four curves) on 24 emitters, each
/// emitter's `wind` and the frame's `rain` and `indoors` moving every frame, so every voice follows its curves and
/// its blend's share all the while. Following allocates nothing, through the mock or kira, and a warmed start of the
/// bed takes no more than its two sounds' worth of a list's start, `list` each.
fn curves_follow_with_no_allocation(list: u64) {
    let bed = Cue::from_document(include_str!("../testdata/rain_bed.cue.ron")).unwrap();
    let bed_id = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b0");
    let sounds = bed.sounds();
    assert_eq!(sounds.len(), 2);
    let mut emitters: Vec<Emitter> = (0..24)
        .map(|n| Emitter::new(EmitterId(100 + n), Vec3::new(n as f32 - 12.0, 0.0, -4.0), false))
        .collect();
    let requests: Vec<CueRequest> =
        emitters.iter().map(|emitter| CueRequest::new(bed_id, CueTarget::On(emitter.id))).collect();
    /// The `n`th frame: each emitter's `wind`, and the frame's `rain` and `indoors`, on their own waves.
    fn follow<B: AudioBackend>(
        system: &mut AudioSystem<B>,
        emitters: &mut [Emitter],
        rng: &mut CueRng,
        n: usize,
    ) {
        for (place, emitter) in emitters.iter_mut().enumerate() {
            emitter.parameters.set(Name::new("wind"), ParameterValue::Number(((n + place) % 20) as f32));
        }
        let wave = |period: usize| (n % period) as f32 / period as f32;
        let weather = FrameParameters::NONE
            .with(Name::new("rain"), ParameterValue::Number(wave(37)))
            .with(Name::new("indoors"), ParameterValue::Number(wave(23)));
        system.update(&AudioFrame { parameters: weather, ..frame(emitters, &[]) }, rng);
    }

    let mut system = AudioSystem::new(MockBackend::new());
    for &sound in &sounds {
        system.add_sound(sound, &sound_of_seconds(2.0));
    }
    system.add_cue(bed_id, bed.clone());
    system.backend_mut().reserve_calls(1 << 16);
    let mut rng = CueRng::new(3);
    system.update(&frame(&emitters, &requests), &mut rng);
    for n in 0..30 {
        follow(&mut system, &mut emitters, &mut rng, n);
    }
    let ((), alone) = count_in_scope(|| {
        for n in 30..120 {
            follow(&mut system, &mut emitters, &mut rng, n);
        }
    });
    assert_eq!(system.stats().voices_following, 48, "every loop follows");
    assert_eq!(alone.allocations, 0, "following curves allocated on the system's own account");

    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    for &sound in &sounds {
        system.add_sound(sound, &sound_of_seconds(2.0));
    }
    system.add_cue(bed_id, bed);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    let mut rng = CueRng::new(3);
    system.update(&frame(&emitters, &requests), &mut rng);
    for n in 0..30 {
        follow(&mut system, &mut emitters, &mut rng, n);
        system.backend_mut().output_mut().render_into(&mut buffer);
    }
    let ((), moving) = count_in_scope(|| {
        for n in 30..120 {
            follow(&mut system, &mut emitters, &mut rng, n);
            system.backend_mut().output_mut().render_into(&mut buffer);
        }
    });
    // One more bed on an emitter of its own, warmed by the rest, once one has gone.
    system.update(&frame(&emitters[1..], &[]), &mut rng);
    for _ in 0..4 {
        system.backend_mut().output_mut().render_into(&mut buffer);
        system.update(&frame(&emitters[1..], &[]), &mut rng);
    }
    let ((), start) = count_in_scope(|| system.update(&frame(&emitters, &requests[..1]), &mut rng));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "90 frames of 48 voices following curves and blends: {} allocations; a warmed start of the bed's two \
             loops: {}",
            moving.allocations, start.allocations
        );
    }
    assert_eq!(system.stats().voices_following, 48, "every loop follows");
    assert!(buffer.iter().any(|sample| *sample != 0.0), "it's heard");
    assert_eq!(moving.allocations, 0, "following curves allocated");
    assert!(
        start.allocations <= 2 * list,
        "the bed's start took {}, two of a list's {}",
        start.allocations,
        2 * list
    );
}

/// A steady quarter of full scale, `seconds` long.
fn sound_of_seconds(seconds: f32) -> DecodedSound {
    DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.25; (RATE as f32 * seconds) as usize] }
}

/// The case `grass` of [`SURFACE`].
const SURFACE_CASE: Name = Name::new("grass");

/// The room's reverb (M6 U5) on `slots` reverbs, through the real mixer and the shipped mix: 24 voices on an
/// emitter walking with the listener from a street into a shelter and out again, each sending, so the room
/// changes twice a round and every voice's send moves. Once warmed, its frames and its mixing allocate nothing.
fn rooms_cross_with_no_allocation(slots: u8) {
    let mix = Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap();
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.set_mix(&mix).unwrap();
    system.set_reverb_slots(slots);
    system.add_sound(SOUND, &DecodedSound { samples: vec![0.25; RATE as usize * 4], ..sound() });
    system.add_cue(CUE, Cue { looped: true, ..cue() });
    let rooms = [
        Room {
            position: Vec3::ZERO,
            shape: RoomShape::Box { half_extents: Vec3::splat(50.0) },
            priority: 0,
            reverb: Name::new("street"),
            outdoor: true,
            fade: 0.5,
        },
        Room {
            position: Vec3::new(0.0, 0.0, -10.0),
            shape: RoomShape::Sphere { radius: 4.0 },
            priority: 1,
            reverb: Name::new("shelter"),
            outdoor: false,
            fade: 0.3,
        },
    ];
    let mut rng = CueRng::new(1);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    let mut round = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>, rng: &mut CueRng| {
        for n in 0..90 {
            let at = Vec3::new(0.0, 0.0, if (30..60).contains(&n) { -10.0 } else { 0.0 });
            let walker = [Emitter::new(ACTOR, at, false)];
            let listener = Listener { position: at, ..Listener::default() };
            let rooms = Rooms { rooms: &rooms, origin: Vec3::ZERO };
            system.update(&AudioFrame { listener, rooms, ..frame(&walker, &[]) }, rng);
            system.backend_mut().output_mut().render_into(&mut buffer);
        }
    };
    let walker = [Emitter::new(ACTOR, Vec3::ZERO, false)];
    let requests = [CueRequest::new(CUE, CueTarget::On(ACTOR))];
    for _ in 0..24 {
        system.update(&frame(&walker, &requests), &mut rng);
    }
    round(&mut system, &mut rng);
    let changes = system.stats().room_changes;
    let ((), crossing) = count_in_scope(|| round(&mut system, &mut rng));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "90 frames into a shelter and out on {slots} reverb(s), 24 voices: {} allocations",
            crossing.allocations
        );
    }
    assert_eq!(system.stats().voices, 24, "they play");
    assert_eq!(system.stats().room_changes - changes, 2, "in and out");
    assert!(buffer.iter().any(|sample| *sample != 0.0), "it's heard");
    assert_eq!(crossing.allocations, 0, "a room's change, a send or the reverbs allocated");
}

/// A frame of the shipped mix: the world's clock at `scale`, paused or not, and what a mix desk reads of it (M6
/// U12b): each bus's meter, read by the update, what's playing and its counts.
fn mix_frame(
    system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
    scale: f32,
    paused: bool,
    rng: &mut CueRng,
    buffer: &mut [f32],
) {
    let snapshots: &[Name] = if paused { &[PAUSE_SNAPSHOT] } else { &[] };
    system.update(&AudioFrame { world_time_scale: scale, snapshots, ..frame(&[], &[]) }, rng);
    system.backend_mut().output_mut().render_into(buffer);
    let heard = system.playing().filter(|voice| voice.real).count();
    assert!(heard as u32 <= system.voice_counts().real.iter().sum::<u32>());
    assert!(system.bus_levels().all(|level| level.is_some()));
}

/// The mix (M6 U2) with everything it does moving at once, through the real mixer: the shipped mix's slow
/// motion in and out, its pause on and off, and a voice line ducking the music and the effects by its mouth
/// curve. Once warmed, its frames and its mixing allocate nothing, nor does reading the desk's meters and voices (M6
/// U12b); starting the line is a cue's own cost.
fn the_mix_moves_with_no_allocation() {
    let mix = Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap();
    let line: AssetId = "5c0e0000-0000-4000-8000-0000000000b0".parse().unwrap();
    let samples =
        (0..RATE as usize * 4).map(|n| 0.25 * (n as f32 * 0.03).sin() * (n as f32 * 1e-4).sin()).collect();
    let voiced = DecodedSound { sample_rate: RATE, channels: 1, samples };
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.set_mix(&mix).unwrap();
    system.add_sound(line, &voiced);
    system.add_mouth(line, MouthCurve::analyze(&voiced));
    system.add_cue(
        line,
        Cue { play: CueNode::one_of(vec![line]), bus: Bus::Voice, attenuation: None, ..cue() },
    );
    let requests = [CueRequest::new(line, CueTarget::Flat)];
    let mut rng = CueRng::new(1);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    let mut round = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>, rng: &mut CueRng| {
        for n in 0..90 {
            let scale = if (20..50).contains(&n) { 0.2 } else { 1.0 };
            mix_frame(system, scale, (55..75).contains(&n), rng, &mut buffer);
        }
    };
    system.update(&frame(&[], &requests), &mut rng);
    round(&mut system, &mut rng);
    system.update(&frame(&[], &requests), &mut rng);
    let ((), moving) = count_in_scope(|| round(&mut system, &mut rng));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!("90 frames of the mix moving: {} allocations", moving.allocations);
    }
    assert!(system.stats().voices > 0, "the line still speaks");
    assert_eq!(moving.allocations, 0, "a snapshot, a pause or a duck allocated");
}

/// The engine voice (M6 U1) with all it can do at once: every slot playing, each through its own closed
/// low-pass, a pitch and a pan, a stereo sound and a mono one, and parameters moving between blocks.
fn every_voice_filtering_mixes_with_no_allocation() {
    let mut backend = KiraBackend::<OfflineOutput>::new(RATE).unwrap();
    let stereo: AssetId = "4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5d".parse().unwrap();
    backend.add_sound(SOUND, &DecodedSound { samples: vec![0.25; RATE as usize], ..sound() });
    backend.add_sound(
        stereo,
        &DecodedSound { sample_rate: RATE, channels: 2, samples: vec![0.25; 2 * RATE as usize] },
    );
    let params = |n: u32| VoiceParams {
        gain_db: -6.0,
        pan: 0.5,
        pitch: 0.9 + 0.01 * n as f32,
        low_pass_hz: 800.0,
        send_db: -12.0,
    };
    for n in 0..MAX_VOICES as u32 {
        let sound = if n % 2 == 0 { SOUND } else { stereo };
        backend
            .start_voice(VoiceSlot(n), sound, BusId::category(Bus::Sfx), VoiceStart::once(params(n), false))
            .unwrap();
    }
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    backend.output_mut().render_into(&mut buffer);
    let ((), mixing) = count_in_scope(|| {
        for round in 0..8 {
            for n in 0..MAX_VOICES as u32 {
                backend.set_voice(
                    VoiceSlot(n),
                    VoiceParams { low_pass_hz: 400.0 + 100.0 * round as f32, ..params(n) },
                );
            }
            backend.output_mut().render_into(&mut buffer);
        }
    });
    assert!(buffer.iter().any(|sample| *sample != 0.0), "they play");
    assert_eq!(mixing.allocations, 0, "every voice filtering, moved and mixed, allocated");
}

const SCORE: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-000000000001");

/// Four stems of a bar at 120 beats a minute, each in its own phase, so every change fades two: decoded, and
/// streamed as the game holds a score's stems (M6 U8b), the ward's own four, their rings filled before each frame.
fn music_changes_phase_with_no_allocation(streamed: bool) {
    let stems: Vec<AssetId> =
        (0..4).map(|n| format!("5c0e0000-0000-4000-8000-0000000000a{n}").parse().unwrap()).collect();
    let score = Score {
        tempo_bpm: 120.0,
        beats_per_bar: 4,
        segments: vec![Segment {
            name: "main".to_owned(),
            bars: 1,
            stems: stems
                .iter()
                .enumerate()
                .map(|(n, &sound)| Stem { name: format!("s{n}"), sound, intensity: Vec::new() })
                .collect(),
        }],
        phases: (0..4)
            .map(|n| Phase { name: format!("p{n}"), segment: "main".to_owned(), play: vec![format!("s{n}")] })
            .collect(),
        transitions: Vec::new(),
        intensity: None,
        fade_beats: 1.0,
        volume_db: 0.0,
    };
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    let stem = DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.1; 2 * RATE as usize] };
    let music = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/audio/generated/music");
    for (&id, name) in stems.iter().zip(["pad", "pulse", "drums", "bells"]) {
        if streamed {
            let vorbis = std::fs::read(music.join(format!("lantern_{name}.ogg"))).unwrap();
            let sound = sapphire_assets::sound::Sound::from_vorbis(vorbis).unwrap();
            system.add_streamed_sound(id, std::sync::Arc::new(sound));
        } else {
            system.add_sound(id, &stem);
        }
    }
    system.add_score(SCORE, score);
    let mut rng = CueRng::new(1);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    let phases = ["p0", "p1", "p2", "p3"];
    let mut frame_at = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>, phase: &str| {
        let music = Some(MusicRequest { score: SCORE, phase, instead: None });
        system.update(&AudioFrame { music, ..frame(&[], &[]) }, &mut rng);
        assert_eq!(system.backend_mut().settle_streams(), streamed);
        system.backend_mut().output_mut().render_into(&mut buffer);
    };
    // Started, and round every phase twice: warm.
    for phase in phases.iter().cycle().take(8) {
        for _ in 0..30 {
            frame_at(&mut system, phase);
        }
    }
    let ((), changing) = count_in_scope(|| {
        for phase in phases.iter().cycle().take(8) {
            for _ in 0..30 {
                frame_at(&mut system, phase);
            }
        }
    });
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "eight phase changes and 240 frames of music (streamed {streamed}): {} allocations",
            changing.allocations
        );
    }
    let stats = system.stats();
    assert_eq!(stats.music_phase_changes, 15);
    assert_eq!(changing.allocations, 0, "a phase change or the music's mix allocated");
    assert_eq!((stats.streams.open, stats.streams.underruns), (if streamed { 4 } else { 0 }, 0));
}

/// Two segments of two decoded stems each (M6 U9), every stem following the intensity, moving on the beat each way
/// with a stinger; the stinger's cue is the plain cue's sound on the music bus.
fn moving_score() -> (Score, [AssetId; 4], AssetId) {
    let id = |n: usize| -> AssetId { format!("5c0e0000-0000-4000-8000-0000000003{n:02x}").parse().unwrap() };
    let sounds = [id(0), id(1), id(2), id(3)];
    let stinger = id(0x20);
    let follows = vec![CurvePoint { at: 0.0, value: -12.0 }, CurvePoint { at: 1.0, value: 0.0 }];
    let segment = |k: usize| Segment {
        name: format!("g{k}"),
        bars: 1,
        stems: (0..2)
            .map(|n| Stem { name: format!("s{n}"), sound: sounds[2 * k + n], intensity: follows.clone() })
            .collect(),
    };
    let phase = |k: usize| Phase {
        name: format!("p{k}"),
        segment: format!("g{k}"),
        play: vec!["s0".to_owned(), "s1".to_owned()],
    };
    let transition = |from: usize, to: usize| Transition {
        from: format!("g{from}"),
        to: format!("g{to}"),
        on: Boundary::Beat,
        stinger: Some(stinger),
        fade_beats: Some(1.0),
    };
    let score = Score {
        tempo_bpm: 120.0,
        beats_per_bar: 4,
        segments: vec![segment(0), segment(1)],
        phases: vec![phase(0), phase(1)],
        transitions: vec![transition(0, 1), transition(1, 0)],
        intensity: Some(Intensity { on: "intensity".to_owned(), default: 0.5 }),
        fade_beats: 1.0,
        volume_db: 0.0,
    };
    (score, sounds, stinger)
}

/// A game frame asking `phase` of the score, the intensity at `intensity`.
fn moving_frame(phase: &str, intensity: f32) -> AudioFrame<'_> {
    AudioFrame {
        music: Some(MusicRequest { score: SCORE, phase, instead: None }),
        parameters: FrameParameters::NONE.with(Name::new("intensity"), ParameterValue::Number(intensity)),
        ..frame(&[], &[])
    }
}

/// Music's transitions, stingers and intensity (M6 U9), round both segments eight times with the intensity moving
/// every frame. Through the mock, the system's own moving, its stingers and its following allocate nothing; through
/// kira, the intensity moving allocates nothing, and a transition's only allocations are its stems' starts and its
/// stinger's, as a cue's are.
fn music_moves_segments_with_no_allocation() {
    let (score, sounds, stinger) = moving_score();
    let stem = DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.1; 2 * RATE as usize] };
    // Three beats a phase: a transition lands within the next beat and fades one.
    let wave = |frame: usize| (frame % 47) as f32 / 46.0;
    let rounds = |frames: std::ops::Range<usize>| {
        frames.map(move |frame| (["p0", "p1"][(frame / 90) % 2], wave(frame)))
    };

    let mut system = AudioSystem::new(MockBackend::new());
    ready_moving(&mut system, &score, sounds, stinger, &stem);
    system.backend_mut().reserve_calls(1 << 16);
    let mut rng = CueRng::new(1);
    let mut beats = 0.0;
    let mut mock_frame = |system: &mut AudioSystem<MockBackend>, phase: &str, intensity: f32| {
        system.update(&moving_frame(phase, intensity), &mut rng);
        system.backend_mut().set_music_beats(Some(beats));
        beats += 1.0 / 30.0;
    };
    for (phase, intensity) in rounds(0..360) {
        mock_frame(&mut system, phase, intensity);
    }
    let mut moving = 0;
    for (n, (phase, intensity)) in rounds(360..1800).enumerate() {
        let ((), counts) = count_in_scope(|| mock_frame(&mut system, phase, intensity));
        moving += counts.allocations;
        // Each stinger plays out before the next. Outside the count: the mock writes it down in a set.
        if n % 90 == 89 {
            for slot in 0..2 * MAX_VOICES as u32 {
                system.backend_mut().finish(VoiceSlot(slot));
            }
        }
    }
    let stats = system.stats();
    assert_eq!((stats.music_transitions, stats.music_stingers_refused), (19, 0), "{stats:?}");
    assert_eq!(stats.music_stingers, 19);
    assert_eq!(moving, 0, "moving between segments, a stinger or the intensity allocated");

    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    ready_moving(&mut system, &score, sounds, stinger, &stem);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    let mut kira_frame =
        |system: &mut AudioSystem<KiraBackend<OfflineOutput>>, phase: &str, intensity: f32| {
            system.update(&moving_frame(phase, intensity), &mut rng);
            system.backend_mut().output_mut().render_into(&mut buffer);
        };
    for (phase, intensity) in rounds(0..360) {
        kira_frame(&mut system, phase, intensity);
    }
    let before = system.stats();
    let ((), following) = count_in_scope(|| {
        for (_, intensity) in rounds(360..450) {
            kira_frame(&mut system, "p1", intensity);
        }
    });
    let ((), transitions) = count_in_scope(|| {
        for (phase, intensity) in rounds(450..1800) {
            kira_frame(&mut system, phase, intensity);
        }
    });
    let after = system.stats();
    let moved = after.music_transitions - before.music_transitions;
    let stung = after.music_stingers - before.music_stingers;
    let starts = 2 * moved + stung;
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "the intensity moving 90 frames: {} allocations; {moved} transitions and {stung} stingers through kira: {} \
             allocations for {starts} starts",
            following.allocations, transitions.allocations
        );
    }
    assert!(moved > 10 && stung == moved, "{moved} transitions, {stung} stingers");
    assert_eq!(following.allocations, 0, "the intensity moving allocated");
    assert!(
        transitions.allocations <= starts * PLAY_ALLOCATIONS,
        "{} allocations for {starts} starts",
        transitions.allocations
    );
}

/// Loads [`music_moves_segments_with_no_allocation`]'s stems, stinger and score.
fn ready_moving<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    score: &Score,
    sounds: [AssetId; 4],
    stinger: AssetId,
    stem: &DecodedSound,
) {
    for sound in sounds {
        system.add_sound(sound, stem);
    }
    system.add_sound(SOUND, &sound());
    system.add_cue(stinger, Cue { bus: Bus::Music, attenuation: None, ..cue() });
    system.add_score(SCORE, score.clone());
}

/// Voice limits (M6 U3) under a storm: 200 requests a frame against a group's limit, the tier's caps and the
/// room for live voices, loops going virtual and coming back as slots free. Through the mock the system's own
/// placing allocates nothing; through the real mixer, the only allocations are each start's own.
fn voice_limits_place_with_no_allocation() {
    let step: AssetId = "5c0e0000-0000-4000-8000-0000000000c0".parse().unwrap();
    let roar: AssetId = "5c0e0000-0000-4000-8000-0000000000c1".parse().unwrap();
    let hum: AssetId = "5c0e0000-0000-4000-8000-0000000000c2".parse().unwrap();
    let long = DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.1; 3 * RATE as usize] };
    let mut mix = Mix::plain();
    let steps = Limit { max: 6, rule: LimitRule::StopOldest };
    mix.groups.push(VoiceGroup { name: "steps".to_owned(), limit: steps });
    let cues = [
        (step, Cue { priority: 40, group: Some("steps".to_owned()), ..cue() }),
        (roar, Cue { play: CueNode::one_of(vec![roar]), priority: 200, ..cue() }),
        (hum, Cue { play: CueNode::one_of(vec![hum]), priority: 10, looped: true, ..cue() }),
    ];
    let emitters: Vec<Emitter> =
        (0..24).map(|n| Emitter::new(EmitterId(100 + n), Vec3::new(n as f32, 0.0, 0.0), false)).collect();
    let hums: Vec<CueRequest> =
        emitters.iter().map(|emitter| CueRequest::new(hum, CueTarget::On(emitter.id))).collect();
    let mut storm: Vec<CueRequest> = (0..199)
        .map(|n| CueRequest::new(step, CueTarget::At(Vec3::new(0.0, 0.0, -((n % 20) as f32)))))
        .collect();
    storm.push(CueRequest::new(roar, CueTarget::Flat));
    let mut rng = CueRng::new(1);

    let mut system = AudioSystem::new(MockBackend::new());
    ready(&mut system, &mix, &cues, &long);
    system.backend_mut().reserve_calls(1 << 16);
    system.update(&frame(&emitters, &hums), &mut rng);
    system.update(&frame(&emitters, &storm), &mut rng);
    let mut placing = 0;
    for round in 0..20 {
        let ((), counts) = count_in_scope(|| {
            let cues: &[CueRequest] = if round % 2 == 0 { &storm } else { &[] };
            system.update(&frame(&emitters, cues), &mut rng);
        });
        placing += counts.allocations;
        // Every third frame, all that sounds plays out, so what waits comes back. Outside the count: the mock
        // writes it down in a set.
        if round % 3 == 2 {
            for slot in 0..2 * MAX_VOICES as u32 {
                system.backend_mut().finish(VoiceSlot(slot));
            }
        }
    }
    let stats = system.stats();
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "20 frames of a 200-request storm: {placing} allocations; {} stolen, {} virtualized, {} revived",
            stats.voices_stolen, stats.voices_virtualized, stats.voices_revived
        );
    }
    assert!(stats.voices_stolen > 0 && stats.voices_virtualized > 0 && stats.voices_revived > 0, "{stats:?}");
    assert_eq!(placing, 0, "placing voices against their limits allocated");

    // Through kira: warmed, then the same storm and churn, every allocation a start's.
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    ready(&mut system, &mix, &cues, &long);
    let mut buffer = vec![0.0; GAME_FRAME * 2];
    let mut churn = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>, rng: &mut CueRng| {
        system.update(&frame(&emitters, &hums), rng);
        for round in 0..20 {
            let cues: &[CueRequest] = if round % 5 == 0 { &storm } else { &[] };
            system.update(&frame(&emitters, cues), rng);
            system.backend_mut().output_mut().render_into(&mut buffer);
        }
    };
    churn(&mut system, &mut rng);
    let before = system.stats();
    let ((), churning) = count_in_scope(|| churn(&mut system, &mut rng));
    let after = system.stats();
    let starts = (after.cues_played - before.cues_played) + (after.voices_revived - before.voices_revived);
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!("the storm through kira: {} allocations for {starts} starts", churning.allocations);
    }
    assert!(starts > 0);
    assert!(
        churning.allocations <= starts * PLAY_ALLOCATIONS,
        "{} allocations for {starts} starts",
        churning.allocations
    );
}

/// Loads [`voice_limits_place_with_no_allocation`]'s mix, caps, sounds and cues.
fn ready<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    mix: &Mix,
    cues: &[(AssetId, Cue)],
    long: &DecodedSound,
) {
    system.set_mix(mix).unwrap();
    system.set_voice_caps(VoiceCaps { real: 8, virtual_voices: 32 });
    system.add_sound(SOUND, &sound());
    for (id, cue) in cues {
        if cue.sounds()[0] != SOUND {
            system.add_sound(cue.sounds()[0], long);
        }
        system.add_cue(*id, cue.clone());
    }
}
