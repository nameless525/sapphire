//! Occlusion through the real mixer (M6 U6): an emitter flipping from open to closed and back, as a ray's answer
//! does, closes and opens its voice by the shipped mix's curve with no click. What the curve gives and how the
//! attack and release move are tested against the mock, in `system.rs`.

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, Cue, CueNode};
use sapphire_assets::mix::Mix;
use sapphire_assets::sound::DecodedSound;
use sapphire_audio::{
    AudioFrame, AudioSystem, CueRequest, CueRng, CueTarget, Emitter, EmitterId, KiraBackend, Listener,
    OfflineOutput, Rooms,
};
use sapphire_math::Vec3;

const RATE: u32 = 48_000;
/// A frame of the game at 60 fps, in audio frames.
const GAME_FRAME: usize = RATE as usize / 60;

const HUM: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000e6");
const BEHIND: EmitterId = EmitterId(1);

/// Frames open, then closed, then open again.
const CLOSES_AT: usize = 60;
const OPENS_AT: usize = 120;
const FRAMES: usize = 180;

fn shipped() -> Mix {
    Mix::from_document(include_str!("../../../content/audio/game.mix.ron")).unwrap()
}

/// A rising sweep, 200 Hz to 2 kHz, for this long, a quarter of full scale, some of it above the closed cutoff:
/// it loops with no seam of its own.
fn sweep(seconds: f32) -> DecodedSound {
    let length = seconds * RATE as f32;
    let samples = (0..length as usize)
        .map(|frame| {
            let time = frame as f32 / RATE as f32;
            let phase = 200.0 * time + 1_800.0 * time * time / (2.0 * seconds);
            0.25 * (std::f32::consts::TAU * phase).sin()
        })
        .collect();
    DecodedSound { sample_rate: RATE, channels: 1, samples }
}

fn largest_step(samples: &[f32]) -> f32 {
    samples.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max)
}

fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
}

/// The hum looping on an emitter 4 m ahead for [`FRAMES`] frames, its occlusion `closed(frame)`: the left side.
fn play(closed: impl Fn(usize) -> f32) -> Vec<f32> {
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer"));
    system.set_mix(&shipped()).unwrap();
    system.add_sound(HUM, &sweep(0.5));
    system.add_cue(
        HUM,
        Cue {
            play: CueNode::one_of(vec![HUM]),
            bus: Bus::Sfx,
            volume_db: [-6.0, -6.0],
            looped: true,
            ..Cue::default()
        },
    );
    let mut rng = CueRng::new(1);
    let hum = [CueRequest::new(HUM, CueTarget::On(BEHIND))];
    let mut out = Vec::new();
    for frame in 0..FRAMES {
        let behind =
            [Emitter { occlusion: closed(frame), ..Emitter::new(BEHIND, Vec3::new(0.0, 0.0, -4.0), false) }];
        let audio = AudioFrame {
            dt: GAME_FRAME as f32 / RATE as f32,
            listener: Listener::default(),
            world_time_scale: 1.0,
            snapshots: &[],
            emitters: &behind,
            cues: if frame == 0 { &hum } else { &[] },
            lines: &[],
            speech: None,
            music: None,
            rooms: Rooms::NONE,
        };
        system.update(&audio, &mut rng);
        let stereo = system.backend_mut().output_mut().render(GAME_FRAME);
        out.extend(stereo.as_chunks::<2>().0.iter().map(|frame| frame[0]));
    }
    out
}

/// A ray flipping to closed and back glides by the curve's attack and release: the largest sample-to-sample step
/// across either change is no larger than the hum's own standing open, while a switch with no glide, the open
/// render cut straight to the closed one, steps further. Wholly closed, it's the curve's gain down, a little more
/// for its low-pass, as a voice closed throughout is.
#[test]
fn a_ray_flipping_closes_and_opens_with_no_click() {
    let curve = shipped().occlusion.expect("the shipped mix occludes");
    let flips = play(|frame| if (CLOSES_AT..OPENS_AT).contains(&frame) { 1.0 } else { 0.0 });
    let open = play(|_| 0.0);
    let closed = play(|_| 1.0);
    let frames = |from: usize, to: usize| from * GAME_FRAME..to * GAME_FRAME;

    let standing = largest_step(&open[frames(10, FRAMES)]);
    let closing = largest_step(&flips[frames(CLOSES_AT - 1, CLOSES_AT + 20)]);
    let opening = largest_step(&flips[frames(OPENS_AT - 1, OPENS_AT + 30)]);
    // The cut at the hum's crest in the frame it closes, where a switch is loudest.
    let cut = frames(CLOSES_AT, CLOSES_AT + 1)
        .max_by(|&a, &b| open[a].abs().total_cmp(&open[b].abs()))
        .expect("a frame has samples");
    let spliced: Vec<f32> = open[cut - 64..cut].iter().chain(&closed[cut..cut + 64]).copied().collect();
    let switched = largest_step(&spliced);
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "largest step: closing {closing:.4}, opening {opening:.4}, the hum open {standing:.4}, a switch with no \
             glide {switched:.4}"
        );
    }
    assert!(closing <= standing * 1.01, "closing stepped {closing}, the hum alone {standing}");
    assert!(opening <= standing * 1.01, "opening stepped {opening}, the hum alone {standing}");
    assert!(switched > standing, "the measure sees a switch: {switched} against {standing}");

    // Past the attack, it's as closed as a voice that was never open: the curve's gain down, and some more for
    // its low-pass taking the sweep's top above the closed cutoff (on this sweep 2.7 dB, kira's filter being
    // two-pole), so the filter is in.
    let attack_frames = (curve.attack * 60.0).ceil() as usize + 1;
    let held = frames(CLOSES_AT + attack_frames, OPENS_AT);
    let reached = 20.0 * (loudness(&flips[held.clone()]) / loudness(&closed[held.clone()])).log10();
    assert!(reached.abs() < 0.1, "closed, {reached:.2} dB off a voice closed throughout");
    let down = 20.0 * (loudness(&flips[held.clone()]) / loudness(&open[held])).log10();
    assert!(
        (curve.closed_db - 4.0..=curve.closed_db - 0.5).contains(&down),
        "closed, the hum is {down:.2} dB down, the curve {} dB",
        curve.closed_db
    );
    // And open again past the release, as loud as it was.
    let release_frames = (curve.release * 60.0).ceil() as usize + 1;
    let after = frames(OPENS_AT + release_frames, FRAMES);
    let back = 20.0 * (loudness(&flips[after.clone()]) / loudness(&open[after])).log10();
    assert!(back.abs() < 0.1, "open again, {back:.2} dB off");
}
