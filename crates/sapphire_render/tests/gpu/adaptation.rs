//! Eye adaptation (M6 V4, `post`'s `adaptation` module): the GPU's offset follows the CPU's model of the step frame by
//! frame over a scripted walk from the band into the dark, into daylight and back, rates and band included; the frame
//! is exposed by it; a held presentation clock (a pause, a menu's held scene) holds the step; a frame inside the dead band
//! draws the bytes it draws without adaptation; and its one compute pipeline builds with the renderer on the three
//! tiers that have it, a tier change in place included, and on Mobile-Low not at all. Run with
//! `cargo test -p sapphire_render --test gpu adaptation:: -- --ignored --test-threads=1 --nocapture`.
//!
//! The scenes are `vfx`'s: post passes linear values below about 0.98 through as they are, so a frame of a flat sky
//! of luminance `L` reads `L × 2^offset`.

use glam::Vec3;
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::{
    ADAPTATION_BAND, ADAPTATION_DEAD_BAND, ADAPTATION_KEY, AdaptationStats, Msaa, RenderSettings,
    SkyGradient, adaptation_step, adaptation_wanted,
};

use super::vfx::{Frame, Harness};

const SIZE: (u32, u32) = (128, 128);
/// Sixty frames a second on the presentation clock.
const FRAME_SECONDS: f64 = 1.0 / 60.0;

fn settings(adaptation: bool) -> RenderSettings {
    RenderSettings { msaa: Msaa::Off, bloom_levels: 5, adaptation, ..RenderSettings::default() }
}

/// One frame of a flat sky of luminance `luminance` at presentation time `time`.
fn frame(harness: &mut Harness, luminance: f32, time: f64) -> Frame {
    shot(harness, Vec3::splat(luminance), time, false)
}

/// One frame of a flat sky of colour `sky` at presentation time `time`, the first of a new shot if `cut`
/// (`ViewData::cut`).
fn shot(harness: &mut Harness, sky: Vec3, time: f64, cut: bool) -> Frame {
    harness.render(|packet| {
        packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
        packet.time_seconds = time;
        packet.views[0].cut = cut;
    })
}

/// Renders frames of the same sky on a held clock (so they step nothing) until the stats read the state the frame
/// before them left, a few frames late, and gives that reading.
fn read_now(harness: &mut Harness, luminance: f32, time: f64) -> AdaptationStats {
    for _ in 0..8 {
        frame(harness, luminance, time);
    }
    harness.renderer.stats().adaptation
}

fn compute_pipelines(harness: &Harness) -> usize {
    let report = harness.gpu.instance().raw().generate_report().expect("a wgpu-core backend");
    report.hub.compute_pipelines.num_kept_from_user
}

/// The script: a second inside the band (the look-dev key's grey), a second and a half in a cave's dark (opening at 1
/// EV a second to the band's top), half a second in bright daylight (closing at 3 EV a second, to an offset the band
/// doesn't clamp) and half a second back in the band.
fn script() -> Vec<f32> {
    [(0.25, 60), (0.02, 90), (0.4, 30), (0.25, 30)]
        .into_iter()
        .flat_map(|(luminance, frames)| std::iter::repeat_n(luminance, frames))
        .collect()
}

/// The smoothing test: the GPU's offset, read back for its frames, against the CPU's model stepped over the same
/// luminances, within 3 milli-EV (the readback's rounding, and the half-float scene colour's log of the sky); the
/// exposed log-mean within 5; and each frame's pixel exposed by the model's offset.
#[test]
#[ignore = "needs a GPU"]
fn the_offset_follows_the_model_of_the_step_frame_by_frame() {
    let mut harness = Harness::sized(settings(true), SIZE);
    let script = script();
    let mut model = vec![0.0f32; script.len() + 1];
    let mut offset = 0.0;
    for (index, &luminance) in script.iter().enumerate() {
        // The first frame starts over at the authored exposure and steps no time.
        let seconds = if index == 0 { 0.0 } else { FRAME_SECONDS as f32 };
        offset = adaptation_step(offset, adaptation_wanted(luminance.log2()), seconds);
        model[index + 1] = offset;
    }
    // The script reaches both edges of what it asks for.
    assert!((model[150] - ADAPTATION_BAND).abs() < 1e-5, "{}", model[150]);
    let bright = adaptation_wanted(0.4f32.log2());
    assert!(bright > -ADAPTATION_BAND && (model[180] - bright).abs() < 1e-5, "{} {bright}", model[180]);

    let mut read = Vec::<AdaptationStats>::new();
    for (index, &luminance) in script.iter().enumerate() {
        let shown = frame(&mut harness, luminance, index as f64 * FRAME_SECONDS);
        assert!(harness.renderer.stats().post.adaptation, "the pass ran");
        // The frame is exposed by this frame's offset, up to where post's passthrough clips (about 0.98): the
        // first frames into daylight, still opened from the dark, clip.
        let expected = luminance * model[index + 1].exp2();
        let pixel = shown.middle().x;
        if expected < 0.9 {
            let apart = (pixel / expected).log2().abs();
            assert!(apart < 0.06, "frame {}: {pixel} against {expected}", index + 1);
        } else {
            assert!(pixel > 0.85, "frame {}: {pixel} against {expected}, clipped", index + 1);
        }
        let stats = harness.renderer.stats().adaptation;
        if stats.frame > read.last().map_or(0, |last| last.frame) {
            read.push(stats);
        }
    }
    assert!(read.len() >= script.len() / 3, "{} readings of {} frames", read.len(), script.len());
    for stats in &read {
        let at = stats.frame as usize;
        let expected = (model[at] * 1000.0).round() as i32;
        assert!((stats.offset_milli_ev - expected).abs() <= 3, "frame {at}: {stats:?} against {expected}");
        let exposed = (script[at - 1].log2() * 1000.0).round() as i32;
        assert!((stats.exposed_milli_ev - exposed).abs() <= 5, "frame {at}: {stats:?} against {exposed}");
        assert_eq!(stats.steps, stats.frame as u32, "one step a frame from the first");
    }
    assert!(read.iter().any(|stats| stats.offset_milli_ev == 750), "the band's top was read");
}

/// A pause or a menu's held scene holds the presentation clock (the world clock; slow motion slows it, and a hitstop,
/// which holds only the struck entities' clocks, doesn't touch it): frames that don't move it don't step the eye,
/// however dark the scene; when the clock moves again, the eye moves from where it was.
#[test]
#[ignore = "needs a GPU"]
fn a_held_clock_holds_the_step() {
    let mut harness = Harness::sized(settings(true), SIZE);
    frame(&mut harness, 0.25, 0.0);
    let mut held = Vec::new();
    for _ in 0..20 {
        held.push(frame(&mut harness, 0.02, 1.0).middle().x);
    }
    // The first frame at 1.0 steps the 0.25 s at most a frame steps: the rest hold.
    assert!(held[1..].iter().all(|pixel| pixel == &held[1]), "{held:?}");
    let opened = 0.02 * 0.25f32.exp2();
    assert!((held[1] / opened).log2().abs() < 0.06, "{} against {opened}", held[1]);
    let moving = frame(&mut harness, 0.02, 1.0 + 0.25).middle().x;
    let further = 0.02 * 0.5f32.exp2();
    assert!((moving / further).log2().abs() < 0.06, "{moving} against {further}");
    for _ in 0..4 {
        frame(&mut harness, 0.02, 1.25);
    }
    let stats = harness.renderer.stats().adaptation;
    assert_eq!(stats.offset_milli_ev, 500, "{stats:?}");
}

/// Inside the dead band the authored exposure stands to the byte: the frame a tier with adaptation draws is the one a
/// tier without draws, whose renderer builds no compute pipeline of it and records no pass of it.
#[test]
#[ignore = "needs a GPU"]
fn inside_the_dead_band_the_frame_is_the_authored_one_to_the_byte() {
    let mut with = Harness::sized(settings(true), SIZE);
    let with_pipelines = compute_pipelines(&with);
    let mut without = Harness::sized(settings(false), SIZE);
    let without_pipelines = compute_pipelines(&without);
    assert_eq!(with_pipelines, without_pipelines + 1, "its one pipeline, built with the renderer");
    // The key itself, and the band's edges a little inside.
    const EDGE: f32 = ADAPTATION_DEAD_BAND - 0.05;
    for (index, ev) in [ADAPTATION_KEY, ADAPTATION_KEY - EDGE, ADAPTATION_KEY + EDGE].into_iter().enumerate()
    {
        let luminance = ev.exp2();
        for step in 0..8 {
            let time = (index * 8 + step) as f64 * FRAME_SECONDS;
            let (a, b) = (frame(&mut with, luminance, time), frame(&mut without, luminance, time));
            assert!(a.pixels == b.pixels, "{ev} EV, frame {step}");
        }
    }
    let (with_stats, without_stats) = (with.renderer.stats(), without.renderer.stats());
    assert!(with_stats.post.adaptation && !without_stats.post.adaptation);
    assert_eq!(without_stats.adaptation, AdaptationStats::default());
    assert_eq!(with_stats.adaptation.offset_milli_ev, 0, "{:?}", with_stats.adaptation);
    assert_eq!(with_stats.pipelines.frame_thread_builds, 0, "nothing built on a frame");
}

/// The tiers: Desktop-High, Desktop-Low and Mobile-High build its pipeline with the renderer and run its pass every
/// frame; Mobile-Low builds nothing of it, runs nothing and keeps the authored exposure in the dark. A tier change in
/// place to one with it builds it with the new renderer, off the frame.
#[test]
#[ignore = "needs a GPU"]
fn the_pass_builds_and_runs_where_the_tier_says() {
    let table = TierTable::shipped();
    for id in TierId::ALL {
        let tier = table.get(id).render_settings();
        assert_eq!(tier.adaptation, id != TierId::MobileLow, "{id}");
        let mut harness = Harness::sized(tier, SIZE);
        let mut without = Harness::sized(RenderSettings { adaptation: false, ..tier }, SIZE);
        let built = compute_pipelines(&harness) - compute_pipelines(&without);
        assert_eq!(built, usize::from(tier.adaptation), "{id}");
        let mut dark = 0.0;
        for index in 0..40 {
            dark = frame(&mut harness, 0.02, index as f64 * FRAME_SECONDS).middle().x;
        }
        let stats = harness.renderer.stats();
        assert_eq!(stats.post.adaptation, tier.adaptation, "{id}");
        assert_eq!(stats.pipelines.frame_thread_builds, 0, "{id}");
        let authored = frame(&mut without, 0.02, 0.0).middle().x;
        if tier.adaptation {
            assert!(dark > authored * 1.3, "{id}: opened into the dark, {dark} against {authored}");
        } else {
            assert_eq!(dark, authored, "{id}: the authored exposure");
            assert_eq!(stats.adaptation, AdaptationStats::default(), "{id}");
        }
    }
    // A tier change in place, from Mobile-Low to Mobile-High.
    let mut harness = Harness::sized(table.get(TierId::MobileLow).render_settings(), SIZE);
    frame(&mut harness, 0.02, 0.0);
    harness.change_tier(table.get(TierId::MobileHigh).render_settings());
    let builds = harness.renderer.stats().pipelines.frame_thread_builds;
    frame(&mut harness, 0.02, FRAME_SECONDS);
    let stats = harness.renderer.stats();
    assert!(stats.post.adaptation, "the new tier's pass runs");
    assert_eq!(stats.pipelines.frame_thread_builds, builds, "built with the new renderer, not on the frame");
    // A tier change in place is a cut, so its first frame settles at what the dark wants: on this held clock a start
    // at the authored exposure would read no offset at all.
    let read = read_now(&mut harness, 0.02, FRAME_SECONDS);
    assert!(read.steps > 0, "the new tier's pass steps: {read:?}");
    assert_eq!((read.offset_milli_ev, read.wanted_milli_ev), (750, 750), "a tier change settles: {read:?}");
}

/// A camera cut (a new shot, a trip's wipe, a zone's arrival) settles the eye at once at what its frame wants, as
/// temporal AA starts its history again: from daylight (closed) straight to the band's top in a cave's dark, and
/// back, with no ramp; without a cut the same jump ramps.
#[test]
#[ignore = "needs a GPU"]
fn a_cut_settles_the_eye_at_once() {
    let mut harness = Harness::sized(settings(true), SIZE);
    let bright = adaptation_wanted(0.4f32.log2());
    assert!(bright < -0.1, "{bright}");
    let mut time = 0.0;
    for _ in 0..60 {
        frame(&mut harness, 0.4, time);
        time += FRAME_SECONDS;
    }
    assert_eq!(read_now(&mut harness, 0.4, time).offset_milli_ev, (bright * 1000.0).round() as i32);
    // The cut into the dark draws its first frame opened to the band's top.
    time += FRAME_SECONDS;
    let opened = shot(&mut harness, Vec3::splat(0.02), time, true).middle().x;
    let expected = 0.02 * ADAPTATION_BAND.exp2();
    assert!((opened / expected).log2().abs() < 0.06, "{opened} against {expected}");
    let read = read_now(&mut harness, 0.02, time);
    assert_eq!((read.offset_milli_ev, read.wanted_milli_ev), (750, 750), "{read:?}");
    // And back out into daylight, closed at once.
    time += FRAME_SECONDS;
    let closed = shot(&mut harness, Vec3::splat(0.4), time, true).middle().x;
    let expected = 0.4 * bright.exp2();
    assert!((closed / expected).log2().abs() < 0.06, "{closed} against {expected}");
    // Without a cut the same jump into the dark ramps: a frame's opening, no more.
    time += FRAME_SECONDS;
    frame(&mut harness, 0.02, time);
    let read = read_now(&mut harness, 0.02, time);
    let ramped = adaptation_step(bright, ADAPTATION_BAND, FRAME_SECONDS as f32);
    assert!(
        (read.offset_milli_ev - (ramped * 1000.0).round() as i32).abs() <= 3,
        "{read:?} against {ramped}"
    );
}

/// A still preview (`Renderer::settle_eye`, the editor's weather pane), whose clock never moves, draws the offset its
/// frame wants from its first frame; without it, a held clock never steps.
#[test]
#[ignore = "needs a GPU"]
fn a_still_preview_settles_the_eye_at_once() {
    let mut held = Harness::sized(settings(true), SIZE);
    let mut settled = Harness::sized(settings(true), SIZE);
    let expected = 0.02 * ADAPTATION_BAND.exp2();
    for index in 0..16 {
        let authored = frame(&mut held, 0.02, 0.0).middle().x;
        settled.renderer.settle_eye();
        let drawn = frame(&mut settled, 0.02, 0.0).middle().x;
        assert!((authored / 0.02).log2().abs() < 0.06, "frame {index}: the held clock's {authored}");
        assert!((drawn / expected).log2().abs() < 0.06, "frame {index}: {drawn} against {expected}");
    }
    let stats = settled.renderer.stats().adaptation;
    assert_eq!((stats.offset_milli_ev, stats.wanted_milli_ev), (750, 750), "{stats:?}");
}

/// A hidden window still prepares packets and flushes pending uploads, without advancing the eye.
#[test]
#[ignore = "needs a GPU"]
fn skipped_frames_flush_uploads_before_the_next_draw() {
    use sapphire_rhi::wgpu;

    let mut harness = Harness::sized(settings(true), SIZE);
    let mut packet = sapphire_render::FramePacket::default();
    let gpu = &harness.gpu;
    let marker = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    for index in 1..=128u32 {
        packet.frame += 1;
        packet.time_seconds += FRAME_SECONDS;
        harness.renderer.prepare(gpu, &packet);
        gpu.queue().write_buffer(&marker, 0, &index.to_ne_bytes());
        harness.renderer.finish_skipped_frame(gpu);
    }
    // Read the last write before submitting a graph or anything else that could flush it.
    marker.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
    gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    assert_eq!(&marker.get_mapped_range(..).expect("mapped")[..], &128u32.to_ne_bytes());
    marker.unmap();
    assert_eq!(harness.renderer.stats().adaptation.steps, 0);
    let resumed = frame(&mut harness, 0.25, packet.time_seconds + FRAME_SECONDS);
    assert!((resumed.middle().x - 0.25).abs() < 0.01);
    assert_eq!(harness.gpu.errors(), 0);
}

/// A frame lost before its passes run (RC-4) mid-ramp, outside the dead band: the next frame that runs steps the
/// eye by the time since the last frame that ran, both frames' worth, as the CPU's model stepping the combined
/// interval does; one that took the lost frame's clock would step one frame's, 17 milli-EV short.
#[test]
#[ignore = "needs a GPU"]
fn a_lost_frame_mid_ramp_steps_from_the_last_that_ran() {
    let mut harness = Harness::sized(settings(true), SIZE);
    let wanted = adaptation_wanted(0.02f32.log2());
    let mut offset = 0.0;
    frame(&mut harness, 0.25, 0.0);
    let mut ran = 0.0;
    for index in 1..=20 {
        let time = f64::from(index) * FRAME_SECONDS;
        if index == 12 {
            harness.lose(|packet| {
                let sky = Vec3::splat(0.02);
                packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
                packet.time_seconds = time;
            });
            continue;
        }
        frame(&mut harness, 0.02, time);
        offset = adaptation_step(offset, wanted, (time - ran) as f32);
        ran = time;
        if index == 13 {
            // The frame after the loss, read on a held clock before the walk steps on.
            let read = read_now(&mut harness, 0.02, time);
            let expected = (offset * 1000.0).round() as i32;
            assert!(offset > 0.1 && offset < ADAPTATION_BAND - 0.1, "mid-ramp: {offset}");
            assert!((read.offset_milli_ev - expected).abs() <= 3, "{read:?} against {expected}");
        }
    }
    let read = read_now(&mut harness, 0.02, ran);
    let expected = (offset * 1000.0).round() as i32;
    assert!((read.offset_milli_ev - expected).abs() <= 3, "{read:?} against {expected}");
}

/// Frames whose texels aren't finite (a NaN sky): the pass drops them by their bits before the sum, and with nothing
/// left to read the eye holds where it was on a moving clock, neither stepping toward the authored exposure nor
/// settling there; its state stays finite, the stats say how many it dropped, and the frames after step on from
/// there as the model does.
#[test]
#[ignore = "needs a GPU"]
fn texels_that_arent_finite_are_dropped_and_the_eye_carries_on() {
    let mut harness = Harness::sized(settings(true), SIZE);
    let wanted = adaptation_wanted(0.02f32.log2());
    let mut offset = 0.0;
    let mut time = 0.0;
    for index in 0..30 {
        time = f64::from(index) * FRAME_SECONDS;
        frame(&mut harness, 0.02, time);
        if index > 0 {
            offset = adaptation_step(offset, wanted, FRAME_SECONDS as f32);
        }
    }
    // NaN skies on a moving clock: the eye, opened into the dark, holds where it was.
    assert!(offset > 0.2, "opened: {offset}");
    for _ in 0..12 {
        time += FRAME_SECONDS;
        shot(&mut harness, Vec3::splat(f32::NAN), time, false);
    }
    let read = harness.renderer.stats().adaptation;
    let expected = (offset * 1000.0).round() as i32;
    assert_eq!(read.dropped, 64 * 64, "the NaN sky reached the pass whole: {read:?}");
    assert!(!read.non_finite && read.resets == 0, "{read:?}");
    assert!((read.offset_milli_ev - expected).abs() <= 3, "{read:?} against {expected}");
    // With nothing read, the state keeps the last reading: the dark's, not the key's and no offset.
    let dark = (0.02f32.log2() * 1000.0).round() as i32;
    assert!((read.exposed_milli_ev - dark).abs() <= 5, "{read:?}: the last reading, {dark}");
    assert_eq!(read.wanted_milli_ev, (wanted * 1000.0).round() as i32, "{read:?}");
    // Back to the dark: the eye carries on opening from where it was.
    for index in 1..=10 {
        frame(&mut harness, 0.02, time + f64::from(index) * FRAME_SECONDS);
        offset = adaptation_step(offset, wanted, FRAME_SECONDS as f32);
    }
    let read = read_now(&mut harness, 0.02, time + 10.0 * FRAME_SECONDS);
    let expected = (offset * 1000.0).round() as i32;
    assert!(!read.non_finite && read.dropped == 0 && read.resets == 0, "{read:?}");
    assert!((read.offset_milli_ev - expected).abs() <= 3, "{read:?} against {expected}");
}

/// A cut whose first frame has nothing finite to read (a NaN sky) can't settle there, so the settle is owed: the eye
/// holds the last shot's offset through the NaN frames, and the first frame that reads settles at once at what it
/// wants, with no cut of its own, rather than ramping from the last shot's eye.
#[test]
#[ignore = "needs a GPU"]
fn a_cut_with_nothing_to_read_settles_on_the_next_frame_that_reads() {
    let mut harness = Harness::sized(settings(true), SIZE);
    let bright = adaptation_wanted(0.4f32.log2());
    let bright_milli = (bright * 1000.0).round() as i32;
    let mut time = 0.0;
    for _ in 0..60 {
        frame(&mut harness, 0.4, time);
        time += FRAME_SECONDS;
    }
    assert_eq!(read_now(&mut harness, 0.4, time).offset_milli_ev, bright_milli);
    // The cut lands on a NaN frame: nothing read, so the eye holds the daylight's offset, on a moving clock too.
    time += FRAME_SECONDS;
    shot(&mut harness, Vec3::splat(f32::NAN), time, true);
    for _ in 0..4 {
        time += FRAME_SECONDS;
        frame(&mut harness, f32::NAN, time);
    }
    let read = read_now(&mut harness, f32::NAN, time);
    assert_eq!(read.dropped, 64 * 64, "{read:?}");
    assert_eq!(read.offset_milli_ev, bright_milli, "held through the NaN frames: {read:?}");
    // The first frame that reads, in a cave's dark and with no cut of its own, settles at once at the band's top.
    time += FRAME_SECONDS;
    let opened = frame(&mut harness, 0.02, time).middle().x;
    let expected = 0.02 * ADAPTATION_BAND.exp2();
    assert!((opened / expected).log2().abs() < 0.06, "{opened} against {expected}");
    let read = read_now(&mut harness, 0.02, time);
    assert_eq!((read.offset_milli_ev, read.wanted_milli_ev), (750, 750), "the owed settle: {read:?}");
    assert!(read.dropped == 0 && read.resets == 0 && !read.non_finite, "{read:?}");
    // Spent: the next jump without a cut ramps again.
    time += FRAME_SECONDS;
    frame(&mut harness, 0.4, time);
    let read = read_now(&mut harness, 0.4, time);
    let ramped = adaptation_step(ADAPTATION_BAND, bright, FRAME_SECONDS as f32);
    assert!(
        (read.offset_milli_ev - (ramped * 1000.0).round() as i32).abs() <= 3,
        "{read:?} against {ramped}"
    );
}

/// Half a frame that isn't finite (a sky whose zenith is NaN, so the view's upper half, above the horizon, is NaN,
/// and the ground's half below is a dim 0.04, which wants an offset inside the band) on a moving clock: the pass drops
/// the NaN texels and reads the rest, so the eye opens toward what the finite half's mean alone wants. It is compared
/// with the CPU's model once, after the eye has reached that offset and held there: the offset pins the finite
/// half's mean as closely as the exposed reading does, since the band doesn't clamp it.
#[test]
#[ignore = "needs a GPU"]
fn half_a_frame_that_isnt_finite_is_dropped_and_the_rest_is_read() {
    let mut harness = Harness::sized(settings(true), SIZE);
    let half = |harness: &mut Harness, time: f64| {
        harness.render(|packet| {
            let dim = Vec3::splat(0.04);
            packet.sky = SkyGradient { zenith: Vec3::splat(f32::NAN), horizon: dim, ground: dim };
            packet.time_seconds = time;
        })
    };
    let wanted = adaptation_wanted(0.04f32.log2());
    assert!(wanted > 0.2 && wanted < ADAPTATION_BAND - 0.1, "inside the band: {wanted}");
    let mut offset = 0.0;
    let mut time = 0.0;
    for index in 0..40 {
        time = f64::from(index) * FRAME_SECONDS;
        half(&mut harness, time);
        if index > 0 {
            offset = adaptation_step(offset, wanted, FRAME_SECONDS as f32);
        }
    }
    assert!((offset - wanted).abs() < 1e-6, "the model reached what the finite half wants: {offset}");
    for _ in 0..8 {
        half(&mut harness, time);
    }
    let read = harness.renderer.stats().adaptation;
    let grid = 64 * 64;
    assert!(
        read.dropped * 10 >= grid * 4 && read.dropped * 10 <= grid * 6,
        "about half the grid dropped: {read:?}"
    );
    assert!(!read.non_finite && read.resets == 0, "{read:?}");
    let exposed = (0.04f32.log2() * 1000.0).round() as i32;
    assert!((read.exposed_milli_ev - exposed).abs() <= 5, "{read:?}: the finite half's mean, {exposed}");
    let expected = (offset * 1000.0).round() as i32;
    assert!((read.offset_milli_ev - expected).abs() <= 3, "{read:?} against {expected}");
    assert!((read.wanted_milli_ev - expected).abs() <= 3, "{read:?} against {expected}");
}
