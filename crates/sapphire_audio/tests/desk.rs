//! The mix desk's figures (M6 U12b): each bus's meter through the real mixer with no device, a snapshot moving its
//! buses' levels by its own numbers, and what's playing as the voice caps keep it.

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, Cue, CueNode, HitstopResponse, SILENCE_DB};
use sapphire_assets::mix::{Mix, OutputProfile};
use sapphire_assets::sound::DecodedSound;
use sapphire_audio::{
    AudioFrame, AudioSystem, BusLevel, CueRequest, CueRng, CueTarget, Emitter, EmitterId, KiraBackend,
    Listener, MockBackend, OfflineOutput, PAUSE_SNAPSHOT, VoiceCaps,
};
use sapphire_core::Name;
use sapphire_math::Vec3;

const RATE: u32 = 48_000;
const GAME_FRAME: usize = RATE as usize / 60;
const FRAME_SECONDS: f32 = 1.0 / 60.0;
const MUSIC_SOUND: AssetId = AssetId::from_text("5a6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c");
const MUSIC_CUE: AssetId = AssetId::from_text("21111111-2222-4333-8444-555555555555");
const SFX_SOUND: AssetId = AssetId::from_text("5a6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5d");
const SFX_CUE: AssetId = AssetId::from_text("21111111-2222-4333-8444-555555555556");

fn shipped() -> Mix {
    Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap()
}

/// `seconds` of a sine at `hz`, a quarter of full scale.
fn tone(hz: f32, seconds: f32) -> DecodedSound {
    let frames = (seconds * RATE as f32) as usize;
    let samples = (0..frames)
        .map(|frame| 0.25 * (std::f32::consts::TAU * hz * frame as f32 / RATE as f32).sin())
        .collect();
    DecodedSound { sample_rate: RATE, channels: 1, samples }
}

fn cue_on(bus: Bus, sound: AssetId) -> Cue {
    Cue {
        play: CueNode::one_of(vec![sound]),
        volume_db: [0.0, 0.0],
        pitch: [1.0, 1.0],
        attenuation: None,
        bus,
        hitstop: HitstopResponse::Ignore,
        ..Cue::default()
    }
}

fn rms_db(samples: &[f32]) -> f32 {
    let rms = (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt();
    20.0 * rms.max(1e-9).log10()
}

/// The shipped mix's mixer with a 200 Hz tone on the music bus and a 300 Hz one on the effects bus, both started.
fn two_tones() -> (AudioSystem<KiraBackend<OfflineOutput>>, CueRng) {
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.set_mix(&shipped()).unwrap();
    system.add_sound(MUSIC_SOUND, &tone(200.0, 10.0));
    system.add_sound(SFX_SOUND, &tone(300.0, 10.0));
    system.add_cue(MUSIC_CUE, cue_on(Bus::Music, MUSIC_SOUND));
    system.add_cue(SFX_CUE, cue_on(Bus::Sfx, SFX_SOUND));
    let mut rng = CueRng::new(1);
    let play = [CueRequest::new(MUSIC_CUE, CueTarget::Flat), CueRequest::new(SFX_CUE, CueTarget::Flat)];
    system
        .update(&AudioFrame { cues: &play, ..AudioFrame::new(FRAME_SECONDS, Listener::default()) }, &mut rng);
    (system, rng)
}

/// `frames` game frames asking for `snapshots`, each its sixtieth of a second of the mix: the samples, both
/// channels.
fn run(
    system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
    rng: &mut CueRng,
    snapshots: &[Name],
    frames: usize,
) -> Vec<f32> {
    let mut out = Vec::new();
    for _ in 0..frames {
        out.extend(system.backend_mut().output_mut().render(GAME_FRAME));
        system.update(&AudioFrame { snapshots, ..AudioFrame::new(FRAME_SECONDS, Listener::default()) }, rng);
    }
    out
}

/// The emitter [`run_at`] keeps in front of the listener.
const IN_FRONT: [Emitter; 1] = [Emitter::new(EmitterId(1), Vec3::new(0.0, 0.0, -1.0), false)];

/// `frames` game frames with the world's clock at `scale` and an emitter [`IN_FRONT`], each its sixtieth of a second
/// of the mix: the samples, both channels.
fn run_at(
    system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
    rng: &mut CueRng,
    scale: f32,
    frames: usize,
) -> Vec<f32> {
    let mut out = Vec::new();
    for _ in 0..frames {
        out.extend(system.backend_mut().output_mut().render(GAME_FRAME));
        let frame = AudioFrame {
            emitters: &IN_FRONT,
            world_time_scale: scale,
            ..AudioFrame::new(FRAME_SECONDS, Listener::default())
        };
        system.update(&frame, rng);
    }
    out
}

fn level(system: &AudioSystem<KiraBackend<OfflineOutput>>, bus: Bus) -> BusLevel {
    system.bus_level(bus.index()).expect("kira's buses are metered")
}

/// A bus's meter reads its tone as the mix renders it: the music bus alone, its RMS within 0.1 dB of what reaches
/// the output, the `Home` profile's gain taken off; its peak a quarter-scale sine's crest over that. Every bus the mix
/// has is metered, and a bus nothing plays on is silent.
#[test]
fn a_meter_reads_a_tone_as_the_mix_renders_it() {
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    let mix = shipped();
    system.set_mix(&mix).unwrap();
    system.add_sound(MUSIC_SOUND, &tone(200.0, 10.0));
    system.add_cue(MUSIC_CUE, cue_on(Bus::Music, MUSIC_SOUND));
    let mut rng = CueRng::new(1);
    let play = [CueRequest::new(MUSIC_CUE, CueTarget::Flat)];
    system
        .update(&AudioFrame { cues: &play, ..AudioFrame::new(FRAME_SECONDS, Listener::default()) }, &mut rng);
    let out = run(&mut system, &mut rng, &[], 60);
    let home_db = mix.profiles[mix.profile(OutputProfile::Home)].volume_db;
    // The last half second, settled: the meter's mean is ten of its time constants old.
    let heard = rms_db(&out[out.len() - RATE as usize..]) - home_db;
    let music = level(&system, Bus::Music);
    assert!((music.rms_db - heard).abs() < 0.1, "{music:?} against {heard} dB rendered");
    assert!((music.peak_db - music.rms_db - 20.0 * 2_f32.sqrt().log10()).abs() < 0.1, "{music:?}");
    assert_eq!(system.bus_levels().len(), mix.buses.len());
    for bus in [Bus::Sfx, Bus::Ambience, Bus::Ui, Bus::Voice] {
        assert_eq!(level(&system, bus), BusLevel::SILENT, "{bus:?}");
    }
}

/// The pause snapshot, toggled on and off by name, moves its buses' levels by its own numbers: the music 6 dB down
/// (its 2 kHz low-pass all but leaves a 200 Hz tone), and the effects bus paused, silent; and back.
#[test]
fn a_snapshot_toggled_moves_its_buses_by_its_offsets() {
    let (mut system, mut rng) = two_tones();
    run(&mut system, &mut rng, &[], 60);
    let (music, sfx) = (level(&system, Bus::Music), level(&system, Bus::Sfx));
    assert!(sfx.rms_db > SILENCE_DB + 30.0, "{sfx:?}");
    let paused = [PAUSE_SNAPSHOT];
    run(&mut system, &mut rng, &paused, 60);
    let held = level(&system, Bus::Music);
    assert!((held.rms_db - music.rms_db + 6.0).abs() < 0.2, "{held:?} from {music:?}");
    assert_eq!(level(&system, Bus::Sfx), BusLevel::SILENT);
    // Two seconds back: ten of the pause's release time constants, so what's left of it is under 0.01 dB.
    run(&mut system, &mut rng, &[], 120);
    let back = (level(&system, Bus::Music), level(&system, Bus::Sfx));
    assert!((back.0.rms_db - music.rms_db).abs() < 0.05, "{back:?} from {music:?}");
    assert!((back.1.rms_db - sfx.rms_db).abs() < 0.05, "{back:?} from {sfx:?}");
}

/// What the meter says a snapshot did is what the output does: with the music alone, `pause` takes the rendered
/// output 6 dB down (its 2 kHz low-pass all but leaves a 200 Hz tone), and the music bus's meter moves by what was
/// rendered, so the gain the system adds to its reading is the gain kira applied.
#[test]
fn a_snapshot_moves_the_rendered_output_as_its_meter_reads() {
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.set_mix(&shipped()).unwrap();
    system.add_sound(MUSIC_SOUND, &tone(200.0, 10.0));
    system.add_cue(MUSIC_CUE, cue_on(Bus::Music, MUSIC_SOUND));
    let mut rng = CueRng::new(1);
    let play = [CueRequest::new(MUSIC_CUE, CueTarget::Flat)];
    system
        .update(&AudioFrame { cues: &play, ..AudioFrame::new(FRAME_SECONDS, Listener::default()) }, &mut rng);
    // The last half second of each second rendered (both channels), the snapshot's attack long settled.
    let last = |out: &[f32]| rms_db(&out[out.len() - RATE as usize..]);
    let open = last(&run(&mut system, &mut rng, &[], 60));
    let metered = level(&system, Bus::Music);
    let held = last(&run(&mut system, &mut rng, &[PAUSE_SNAPSHOT], 60));
    let moved = level(&system, Bus::Music).rms_db - metered.rms_db;
    let heard = held - open;
    assert!((heard + 6.0).abs() < 0.2, "{heard} dB rendered");
    assert!((moved - heard).abs() < 0.1, "{moved} dB metered against {heard} dB rendered");
}

/// The level of `samples`' steps (each sample less the one before it on its channel), in decibels: how bright they
/// play, the top of the band counting most.
fn steps_db(samples: &[f32]) -> f32 {
    let steps: Vec<f32> = samples.windows(3).map(|three| three[2] - three[0]).collect();
    rms_db(&steps)
}

/// The shipped `slow_motion`, its world clock slowed to 0.2 and back, leaves the effects as they were (M6 U12b): a
/// bright loop at 24 kHz, half the mixer's rate, plays as bright again once it's out, within 0.15 dB over one whole
/// time round. Bent at 0.75, the voice's playhead leaves its frames for a fraction between them, where reading by a
/// straight line from one frame to the next dulled this loop's top by 1.02 dB from then on; read through
/// four, a fraction plays as its frames do.
#[test]
fn slow_motion_toggled_leaves_the_effects_as_they_were() {
    const BRIGHT: AssetId = AssetId::from_text("5a6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5e");
    const HALF: u32 = RATE / 2;
    // A second of noise at 24 kHz, a fixed generator's, a little softened toward the top as drums are.
    let mut seed = 0x2545_f491_u32;
    let mut soft = 0.0_f32;
    let samples = (0..HALF)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let white = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            soft += (white - soft) * 0.5;
            0.25 * soft
        })
        .collect();
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    system.set_mix(&shipped()).unwrap();
    system.add_sound(BRIGHT, &DecodedSound { sample_rate: HALF, channels: 1, samples });
    system.add_cue(SFX_CUE, Cue { looped: true, ..cue_on(Bus::Sfx, BRIGHT) });
    let mut rng = CueRng::new(1);
    // A loop plays only on an emitter: one with nothing to attenuate it, in front.
    let play = [CueRequest::new(SFX_CUE, CueTarget::On(EmitterId(1)))];
    let frame = AudioFrame {
        emitters: &IN_FRONT,
        cues: &play,
        ..AudioFrame::new(FRAME_SECONDS, Listener::default())
    };
    system.update(&frame, &mut rng);
    assert_eq!(system.stats().voices, 1);
    // A second each: one whole time round the loop, wherever it starts.
    let before = steps_db(&run_at(&mut system, &mut rng, 1.0, 60));
    run_at(&mut system, &mut rng, 0.2, 30);
    let slowed = steps_db(&run_at(&mut system, &mut rng, 0.2, 60));
    assert!(slowed < before - 6.0, "{before} dB, then {slowed} dB slowed");
    // Two seconds out: eight of its release's time constants, its weight gone.
    run_at(&mut system, &mut rng, 1.0, 120);
    let back = steps_db(&run_at(&mut system, &mut rng, 1.0, 60));
    assert!((back - before).abs() < 0.15, "{before} dB, then {back} dB back");
}

/// A mixer with no meters (the mock) reads none.
#[test]
fn the_mock_has_no_meters() {
    let mut system = AudioSystem::new(MockBackend::new());
    system.update(&AudioFrame::new(FRAME_SECONDS, Listener::default()), &mut CueRng::new(1));
    assert!(system.bus_levels().all(|level| level.is_none()));
}

/// A storm of 200 requests, half of a cue ranked above the other's, under a Mobile-Low tier's caps: what's playing
/// lists the voices U3 keeps, the higher cue's real first and the rest virtual up to the cap, and its counts are
/// the stats'. That listing them allocates nothing is `allocations.rs`'s.
#[test]
fn whats_playing_lists_a_storms_kept_voices() {
    const HIGH: AssetId = AssetId::from_text("31111111-2222-4333-8444-555555555555");
    const LOW: AssetId = AssetId::from_text("31111111-2222-4333-8444-555555555556");
    let mut system = AudioSystem::new(MockBackend::new());
    system.add_sound(SFX_SOUND, &tone(300.0, 4.0));
    system.add_cue(HIGH, Cue { priority: 200, ..cue_on(Bus::Sfx, SFX_SOUND) });
    system.add_cue(LOW, Cue { priority: 10, ..cue_on(Bus::Ambience, SFX_SOUND) });
    let caps = VoiceCaps { real: 24, virtual_voices: 128 };
    system.set_voice_caps(caps);
    let emitter = [Emitter::new(EmitterId(1), Vec3::new(0.0, 0.0, -1.0), false)];
    let storm: Vec<CueRequest> = (0..200)
        .map(|at| CueRequest::new(if at % 2 == 0 { LOW } else { HIGH }, CueTarget::On(EmitterId(1))))
        .collect();
    let frame = AudioFrame {
        emitters: &emitter,
        cues: &storm,
        ..AudioFrame::new(FRAME_SECONDS, Listener::default())
    };
    system.update(&frame, &mut CueRng::new(7));

    let stats = system.stats();
    let counts = system.voice_counts();
    let playing: Vec<_> = system.playing().collect();
    assert_eq!(playing.iter().filter(|voice| voice.real).count(), usize::from(caps.real));
    assert_eq!(playing.iter().filter(|voice| !voice.real).count(), usize::from(caps.virtual_voices));
    assert!(
        playing.iter().filter(|voice| voice.real).all(|voice| voice.cue == HIGH && voice.priority == 200)
    );
    // The higher cue's other 76 wait virtual, and the lower's first 52 asked after them.
    let waiting_high = playing.iter().filter(|voice| !voice.real && voice.cue == HIGH).count();
    assert_eq!(waiting_high, 100 - usize::from(caps.real));
    assert!(playing.iter().all(|voice| voice.occlusion.is_none() && !voice.following && !voice.looped));

    assert_eq!(counts.real.iter().sum::<u32>() + counts.ending, stats.voices);
    assert_eq!(counts.virtual_voices.iter().sum::<u32>(), stats.virtual_voices);
    assert_eq!(counts.real[Bus::Sfx.index()], u32::from(caps.real));
    assert_eq!(counts.virtual_voices[Bus::Ambience.index()], u32::from(caps.virtual_voices) - 76);
}
