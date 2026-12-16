//! Light beams (M6 V10): nothing is built for them until a load declares them or a frame has one, and a declared
//! pipeline means the first frame with a beam builds nothing; a frame without one adds no pass and draws
//! nothing; under temporal AA beams draw after the resolve, never into the history, so the frame after they go
//! is byte for byte a frame that never had them; and the tier's cap keeps the nearest and brightest. Run with
//! `cargo test -p sapphire_render --test gpu beams:: -- --ignored --test-threads=1`.
//!
//! Over [`vfx`](super::vfx)'s harness: a flat grey sky, the camera at the origin looking down -Z.

use glam::Vec3;
use sapphire_render::{Beam, BeamSettings, FramePacket, PipelineInventory, RenderSettings};

use super::vfx::{Harness, flat_settings, paths, temporal_settings};

/// A lamp's beam two metres up, four metres ahead, straight down to the floor.
fn lamp(x: f32, light: f32) -> Beam {
    Beam {
        position: Vec3::new(x, 1.5, -4.0),
        direction: Vec3::NEG_Y,
        half_angle: 0.5,
        radius: 0.1,
        length: 3.0,
        softness: 0.6,
        light: Vec3::new(1.0, 0.72, 0.42) * light,
    }
}

fn beam(packet: &mut FramePacket) {
    packet.beams.push(lamp(0.0, 8.0));
}

/// The pixels two frames differ in.
fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

#[test]
#[ignore = "needs a GPU"]
fn nothing_is_built_for_beams_until_declared_and_then_nothing_at_the_first() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
        harness.render(|_| {});
        let before = harness.render_pipelines();
        assert_eq!(harness.renderer.stats().beams.pipelines, 0, "{path}: nothing without a beam");
        let built =
            harness.renderer.prewarm(&PipelineInventory { beams: true, ..PipelineInventory::default() });
        assert!(built > 0, "{path}: the declaration builds the pipeline");
        let declared = harness.render_pipelines();
        assert_eq!(declared, before + 1, "{path}: one pipeline");
        let builds = harness.renderer.stats().pipelines.first_use_builds;
        harness.render(beam);
        let stats = harness.renderer.stats();
        assert_eq!(stats.beams.pipelines, 1, "{path}: the declared one");
        assert_eq!(harness.render_pipelines(), declared, "{path}: none at the first beam");
        assert_eq!(stats.pipelines.first_use_builds, builds, "{path}: and no first use");
        assert_eq!((stats.beams.offered, stats.beams.drawn), (1, 1), "{path}: {stats:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_frame_without_beams_adds_no_pass_and_draws_nothing() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
        harness.renderer.prewarm(&PipelineInventory { beams: true, ..PipelineInventory::default() });
        for _ in 0..2 {
            harness.render(|_| {});
        }
        let (pipelines, passes) = (harness.render_pipelines(), harness.graph.stats().passes);
        let dark = harness.render(|_| {});
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass");
        assert_eq!(harness.render_pipelines(), pipelines, "{path}: no pipeline");
        let stats = harness.renderer.stats().beams;
        assert_eq!((stats.offered, stats.drawn, stats.passes), (0, 0, 0), "{path}");

        let lit = harness.render(beam);
        // A pass of its own only after the resolve; without temporal AA it draws at the main pass's end.
        let stats = harness.renderer.stats().beams;
        assert_eq!(stats.drawn, 1, "{path}: the beam draws");
        assert_eq!(stats.passes, u32::from(settings.temporal), "{path}: its passes");
        assert!(differing(&lit.pixels, &dark.pixels) > 0, "{path}: and shows");
        let again = harness.render(|_| {});
        assert_eq!(harness.renderer.stats().beams.passes, 0, "{path}");
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass again");
        if !settings.temporal {
            assert_eq!(differing(&again.pixels, &dark.pixels), 0, "{path}");
        }
    }
}

/// Beams under temporal AA draw after the resolve, so the history never holds one: once they go, the frame is
/// byte for byte what a renderer that never had them shows.
#[test]
#[ignore = "needs a GPU"]
fn beams_under_temporal_aa_leave_the_history_untouched() {
    let wall = Vec3::new(0.05, 0.1, 0.05);
    let mut clean = Harness::new(temporal_settings());
    let mut lit = Harness::new(temporal_settings());
    clean.add_wall(-5.0, wall);
    lit.add_wall(-5.0, wall);
    let mut shown = 0;
    for _ in 0..6 {
        let a = clean.render(|_| {});
        let b = lit.render(beam);
        shown = shown.max(differing(&a.pixels, &b.pixels));
    }
    assert!(shown > 0, "the beam showed");
    for _ in 0..3 {
        let (a, b) = (clean.render(|_| {}), lit.render(|_| {}));
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "the frames after the beam");
    }
}

/// The tier's cap keeps the brightest of beams as near: three offered, a cap of one draws the brightest alone,
/// the frame as one with that beam alone.
#[test]
#[ignore = "needs a GPU"]
fn the_cap_draws_the_brightest_alone() {
    let wall = Vec3::new(0.05, 0.1, 0.05);
    let capped = RenderSettings { beams: BeamSettings { cap: 1 }, ..flat_settings() };
    let mut three = Harness::new(capped);
    let mut one = Harness::new(capped);
    three.add_wall(-5.0, wall);
    one.add_wall(-5.0, wall);
    let (a, b) = (
        three.render(|packet| packet.beams.extend([lamp(-1.0, 2.0), lamp(0.0, 8.0), lamp(1.0, 4.0)])),
        one.render(beam),
    );
    let stats = three.renderer.stats().beams;
    assert_eq!((stats.offered, stats.drawn), (3, 1), "{stats:?}");
    assert_eq!(differing(&a.pixels, &b.pixels), 0, "the brightest drew");
}

/// A beam whose round cone holds the eye, and one whose hull passes within the near plane of it, both draw on
/// both paths (V10's review): the march's entry is found from the ray and the cone, not from the face that
/// drew, so neither the eye inside the hull nor a front face cut by the near plane loses the beam.
#[test]
#[ignore = "needs a GPU"]
fn a_beam_draws_with_the_eye_inside_it_or_at_its_hull() {
    // The lamp's cone is 0.919 m in radius at the eye's height, 1.5 m below its light; its hull's vertex toward
    // -X is at 0.927. So 0.923 puts the eye inside the hull but outside the round cone (round 1's blind spot:
    // its back faces drew only from inside the cone and its front faces are all behind the eye, so it drew
    // nothing), and 0.98 puts the hull 5.3 cm from the eye, its front faces cut by the near plane below and right
    // of the eye, where the cone widens.
    let over = |x: f32| Beam { position: Vec3::new(x, 1.5, 0.0), length: 3.0, ..lamp(0.0, 8.0) };
    for (path, settings) in paths() {
        for (place, x) in [
            ("inside its cone", 0.0),
            ("inside its hull, outside its cone", 0.923),
            ("at its hull, within the near plane", 0.98),
        ] {
            let mut harness = Harness::new(settings);
            harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
            let dark = harness.render(|_| {});
            let lit = harness.render(|packet| packet.beams.push(over(x)));
            let stats = harness.renderer.stats().beams;
            assert_eq!(stats.drawn, 1, "{path}, {place}: {stats:?}");
            let shown = differing(&lit.pixels, &dark.pixels);
            assert!(shown > lit.pixels.len() / 20, "{path}, {place}: it shows, over {shown} pixels");
            // The bottom-right pixel: its near-plane point is inside the round cone in all three places, and at
            // 0.98 it looks in through the near plane's cut of the hull's front faces (rows 86 to 127 of the right
            // column), where round 1 left it dark.
            let corner = lit.pixels.len() - 1;
            assert_ne!(lit.pixels[corner], dark.pixels[corner], "{path}, {place}: lit through the cut");
        }
    }
}

/// The output's last column reads the scene's depth inside the scene (M6 Z3): at 1280×540 drawn from 853×360 under
/// temporal AA, column 1279 lands on texel 853, one past the scene's edge, which Vulkan's robust access and D3D12
/// read as 0, the sky, so a beam behind a wall showed through it there. A beam wholly behind a wall a metre off, on
/// the right edge's line of sight, draws nothing anywhere, the last column too; without the wall it shows there.
/// Metal clamps the load on its own, so this fails only on lavapipe and WARP (CI).
#[test]
#[ignore = "needs a GPU"]
fn a_beam_behind_a_wall_stays_hidden_in_the_last_column() {
    const SIZE: (u32, u32) = (1280, 540);
    // Column 1279's centre looks along x = 2.3685 × depth (90° high, 1280 / 540 wide): a cone from 0.6 m up, 3 m
    // ahead, 1.2 m long and 0.35 wide at its foot, wholly behind the wall at z = -1.
    let behind = Beam { position: Vec3::new(7.1, 0.6, -3.0), half_angle: 0.3, length: 1.2, ..lamp(0.0, 8.0) };
    let mut shown = Vec::new();
    for wall in [true, false] {
        let mut clean = Harness::sized(temporal_settings(), SIZE);
        let mut lit = Harness::sized(temporal_settings(), SIZE);
        for harness in [&mut clean, &mut lit] {
            harness.renderer.set_render_scale(2.0 / 3.0);
            if wall {
                harness.add_wall(-1.0, Vec3::new(0.05, 0.1, 0.05));
            }
        }
        let (mut a, mut b) = (clean.render(|_| {}), lit.render(|_| {}));
        for _ in 0..3 {
            a = clean.render(|_| {});
            b = lit.render(|packet| packet.beams.push(behind));
        }
        assert_eq!(lit.renderer.stats().beams.drawn, 1, "the beam is offered and drawn");
        let edge = |frame: &super::vfx::Frame, y: u32| frame.pixels[(y * SIZE.0 + SIZE.0 - 1) as usize];
        let column = (0..SIZE.1).filter(|&y| edge(&a, y) != edge(&b, y)).count();
        shown.push((differing(&a.pixels, &b.pixels), column));
    }
    let (behind_the_wall, open) = (shown[0], shown[1]);
    assert_eq!(
        behind_the_wall.0, 0,
        "nothing in front of the wall, the last column too: {behind_the_wall:?}"
    );
    assert!(open.1 > 0, "without the wall the beam shows in the last column: {open:?}");
}
