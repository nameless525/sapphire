//! Live parameters through the real mixer (M6 U4b), on the test rain bed (`testdata/rain_bed.cue.ron`): a parameter
//! swept as it plays moves the voices by their curves with no click, and the bed's blend crosses from its light
//! loop to its heavy one as `rain` rises. What each curve gives, how curves combine and the order parameters are
//! read in are tested against the mock, in `events.rs` and `system.rs`.

use sapphire_assets::AssetId;
use sapphire_assets::cue::Cue;
use sapphire_assets::sound::DecodedSound;
use sapphire_audio::{
    AudioFrame, AudioSystem, CueRequest, CueRng, CueTarget, Emitter, EmitterId, FrameParameters, KiraBackend,
    Listener, OfflineOutput, ParameterValue,
};
use sapphire_core::Name;
use sapphire_math::Vec3;

const RATE: u32 = 48_000;
/// A frame of the game at 60 fps, in audio frames.
const GAME_FRAME: usize = RATE as usize / 60;

const BED: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b0");
/// The bed's light loop and its heavy one, as its document names them.
const LIGHT: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b1");
const HEAVY: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b2");
/// Their tones, each a whole number of cycles in the loop, so they loop with no seam.
const LIGHT_HZ: f32 = 300.0;
const HEAVY_HZ: f32 = 1_200.0;
const SPOT: EmitterId = EmitterId(1);

const RAIN: Name = Name::new("rain");
const INDOORS: Name = Name::new("indoors");

const FRAMES: usize = 150;

fn bed() -> Cue {
    Cue::from_document(include_str!("../testdata/rain_bed.cue.ron")).expect("the test bed reads")
}

/// A tone of `hz`, half a second, a quarter of full scale.
fn tone(hz: f32) -> DecodedSound {
    let samples = (0..RATE as usize / 2)
        .map(|frame| 0.25 * (std::f32::consts::TAU * hz * frame as f32 / RATE as f32).sin())
        .collect();
    DecodedSound { sample_rate: RATE, channels: 1, samples }
}

fn largest_step(samples: &[f32]) -> f32 {
    samples.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max)
}

fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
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

/// The bed on an emitter a metre ahead for [`FRAMES`] frames, the frame's `rain` and `indoors` at `weather(frame)`:
/// the left side.
fn play(weather: impl Fn(usize) -> (f32, f32)) -> Vec<f32> {
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).expect("an offline mixer"));
    system.add_sound(LIGHT, &tone(LIGHT_HZ));
    system.add_sound(HEAVY, &tone(HEAVY_HZ));
    system.add_cue(BED, bed());
    let mut rng = CueRng::new(1);
    let spot = [Emitter::new(SPOT, Vec3::NEG_Z, false)];
    let start = [CueRequest::new(BED, CueTarget::On(SPOT))];
    let mut out = Vec::new();
    for frame in 0..FRAMES {
        let (rain, indoors) = weather(frame);
        let parameters = FrameParameters::NONE
            .with(RAIN, ParameterValue::Number(rain))
            .with(INDOORS, ParameterValue::Number(indoors));
        let audio = AudioFrame {
            emitters: &spot,
            cues: if frame == 0 { &start } else { &[] },
            parameters,
            ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default())
        };
        system.update(&audio, &mut rng);
        assert_eq!(system.stats().voices_following, 2, "the bed's two loops follow the weather");
        let stereo = system.backend_mut().output_mut().render(GAME_FRAME);
        out.extend(stereo.as_chunks::<2>().0.iter().map(|frame| frame[0]));
    }
    out
}

fn frames(from: usize, to: usize) -> std::ops::Range<usize> {
    from * GAME_FRAME..to * GAME_FRAME
}

/// Going indoors over three frames, and out again, glides: the largest sample-to-sample step across either sweep
/// is no larger than the bed's own standing outdoors. The measure would see a step: the same sweep spliced from
/// renders of the bed standing at each frame's value, cut where the bed is loudest (3 dB and a third of the
/// filter's way a frame, at once), steps further each way, and so does a switch, the outdoor render cut straight
/// to the indoor one. The splice is not what the mixer would do without its 30 ms tween: a voice also ramps its
/// gain, pan and filter across each 128-frame buffer, and a set lands at a buffer's start, where these tones
/// cross zero; by reading the voice's render, what the tween guards most is the low-pass's switch to open going
/// out, the one change a voice makes at once. The tweens are private to the backend, so this test can't take them
/// away. Held indoors it's as quiet as a bed that was indoors throughout: the volume curve's 9 dB down and more
/// for its low-pass at 1.2 kHz, which takes the heavy loop's top.
#[test]
fn a_swept_parameter_moves_the_voices_with_no_click() {
    const IN: usize = 50;
    const OUT: usize = 100;
    const SWEEP: usize = 3;
    let indoors = |frame: usize| {
        let along = |from: usize| (frame.saturating_sub(from) as f32 / SWEEP as f32).min(1.0);
        along(IN) - along(OUT)
    };
    let swept = play(|frame| (0.5, indoors(frame)));
    let outdoors = play(|_| (0.5, 0.0));
    let inside = play(|_| (0.5, 1.0));

    let standing = largest_step(&outdoors[frames(10, FRAMES)]);
    let going_in = largest_step(&swept[frames(IN - 1, IN + SWEEP + 5)]);
    let going_out = largest_step(&swept[frames(OUT - 1, OUT + SWEEP + 5)]);
    let cut = frames(IN, IN + 1)
        .max_by(|&a, &b| outdoors[a].abs().total_cmp(&outdoors[b].abs()))
        .expect("a frame has samples");
    let spliced: Vec<f32> = outdoors[cut - 64..cut].iter().chain(&inside[cut..cut + 64]).copied().collect();
    let switched = largest_step(&spliced);
    // The splice: each frame of the sweep the bed standing at that frame's value, cut where the bed is
    // loudest (its tones go round a whole number of times a frame, so that's the same place in every frame).
    let offset = cut - IN * GAME_FRAME;
    let unglided = |from: usize| {
        let mut spliced = Vec::new();
        for frame in from - 1..from + SWEEP + 2 {
            let value = indoors(frame);
            let at = frame * GAME_FRAME + offset;
            spliced.extend_from_slice(&play(|_| (0.5, value))[at..at + GAME_FRAME]);
        }
        largest_step(&spliced)
    };
    let (unglided_in, unglided_out) = (unglided(IN), unglided(OUT));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "largest step: going in {going_in:.4}, going out {going_out:.4}, the bed outdoors {standing:.4}, with \
             a splice going in at once {unglided_in:.4} and out {unglided_out:.4}, a switch {switched:.4}"
        );
    }
    assert!(going_in <= standing * 1.01, "going in stepped {going_in}, the bed alone {standing}");
    assert!(going_out <= standing * 1.01, "going out stepped {going_out}, the bed alone {standing}");
    assert!(
        unglided_in > standing * 1.5,
        "the measure sees a splice in at once: {unglided_in} against {standing}"
    );
    assert!(
        unglided_out > standing * 1.5,
        "the measure sees a splice out at once: {unglided_out} against {standing}"
    );
    assert!(switched > standing, "the measure sees a switch: {switched} against {standing}");

    let held = frames(IN + SWEEP + 5, OUT);
    let reached = db(loudness(&swept[held.clone()]) / loudness(&inside[held.clone()]));
    assert!(reached.abs() < 0.1, "indoors, {reached:.2} dB off a bed indoors throughout");
    let down = db(loudness(&swept[held.clone()]) / loudness(&outdoors[held]));
    assert!(
        (-12.0..=-9.5).contains(&down),
        "indoors, the bed is {down:.2} dB down: 9 by volume, more by filter"
    );
    let after = frames(OUT + SWEEP + 5, FRAMES);
    let back = db(loudness(&swept[after.clone()]) / loudness(&outdoors[after]));
    assert!(back.abs() < 0.1, "outdoors again, {back:.2} dB off");
}

/// As `rain` rises from none to full over a second, the bed's share moves live from its light loop to its heavy one
/// by equal power: the light alone before, the two even halfway, the heavy alone after, about as loud throughout,
/// with no step larger than the two loops make together.
#[test]
fn a_blend_moves_its_share_live() {
    let rain = |frame: usize| ((frame as f32 - 30.0) / 60.0).clamp(0.0, 1.0);
    let rising = play(|frame| (rain(frame), 0.0));
    let heavy = play(|_| (1.0, 0.0));
    let window = |from: usize| &rising[frames(from, from + 6)];
    let shares = |samples: &[f32]| (db(energy_at(samples, LIGHT_HZ)), db(energy_at(samples, HEAVY_HZ)));
    let (dry_light, dry_heavy) = shares(window(10));
    let (half_light, half_heavy) = shares(window(57));
    let (wet_light, wet_heavy) = shares(window(110));
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!(
            "light, heavy: {dry_light:.1}, {dry_heavy:.1} dB dry; {half_light:.1}, {half_heavy:.1} halfway; \
             {wet_light:.1}, {wet_heavy:.1} wet"
        );
    }
    assert!(dry_light - dry_heavy > 40.0, "dry, the light loop alone: {dry_light:.1} against {dry_heavy:.1}");
    assert!(wet_heavy - wet_light > 40.0, "wet, the heavy loop alone: {wet_heavy:.1} against {wet_light:.1}");
    // The window lags the value by the voices' 30 ms glide, about 0.03 of the way.
    assert!((half_light - half_heavy).abs() < 1.5, "halfway, even: {half_light:.1} and {half_heavy:.1}");
    assert!((half_light - (dry_light - 3.0)).abs() < 0.75, "halfway, each 3 dB down: {half_light:.1}");
    let total =
        |(light, heavy): (f32, f32)| 10.0 * (10f32.powf(light / 10.0) + 10f32.powf(heavy / 10.0)).log10();
    let (dry, half, wet) =
        (total((dry_light, dry_heavy)), total((half_light, half_heavy)), total((wet_light, wet_heavy)));
    assert!(
        (half - dry).abs() < 0.5 && (wet - dry).abs() < 0.5,
        "equal power: {dry:.2}, {half:.2}, {wet:.2}"
    );
    let crossing = largest_step(&rising[frames(29, 95)]);
    let standing = largest_step(&heavy[frames(10, FRAMES)]);
    // Two tones at equal power can step as far as the root of the sum of their rates' squares: 1.03 times the
    // heavy loop's own at these two, which is no click.
    assert!(crossing <= standing * 1.05, "the crossing stepped {crossing}, the heavy loop alone {standing}");
}
