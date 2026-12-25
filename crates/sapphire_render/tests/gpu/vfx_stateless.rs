//! Stateless particles drawn (M6 N8b): through the renderer's own draw, each particle's pixels are where
//! `sapphire_look`'s `StatelessEmitter::particle` puts it at the instance's age, on both paths, a dead one draws
//! nothing, and the cap leaves out the farthest instances' slots, counted. Run with
//! `cargo test -p sapphire_render --test gpu vfx_stateless:: -- --ignored --test-threads=1`.

use glam::{Quat, Vec3};
use sapphire_look::vfx::stateless::{
    StatelessEmitter, StatelessFacing, StatelessInstance, StatelessNoise, StatelessParams, StatelessSource,
    StatelessSpawn,
};
use sapphire_render::{
    CameraData, PipelineInventory, RenderSettings, VfxFrame, VfxLight, VfxShape, VfxStatelessEmitter,
};

use crate::vfx::{GREY, Harness, SIDE, TOLERANCE, camera_for, paths};

const SIZE: [(f32, f32); 1] = [(0.0, 0.5)];
const ALPHA: [(f32, f32); 1] = [(0.0, 1.0)];
const COLOR: [(f32, [f32; 3]); 1] = [(0.0, [0.5, 0.3, 0.1])];

/// A burst of twelve that rises, falls and drifts through a noise, each a glowing dot, additive, as a mote is.
fn emitter() -> StatelessEmitter {
    StatelessEmitter::new(&params())
}

/// [`emitter`]'s.
fn params() -> StatelessParams<'static> {
    StatelessParams {
        spawn: StatelessSpawn::Burst { count: 12 },
        delay: 0.0,
        lifetime: (0.9, 2.6),
        source: StatelessSource::Sphere { radius: 1.6 },
        speed: (0.3, 1.5),
        direction: Vec3::Y,
        spread: 60.0,
        gravity: 1.5,
        drag: 0.4,
        wind: 0.0,
        noise: Some(StatelessNoise { strength: 0.8, frequency: 0.5, octaves: 1, drift: 0.3 }),
        facing: StatelessFacing::Camera { spin: (-1.0, 1.0) },
        size_scale: (1.0, 1.0),
        size: &SIZE,
        alpha: &ALPHA,
        color: &COLOR,
        wrap: None,
        shape: VfxShape::SoftDot,
        light: VfxLight::Emissive,
        additive: 1.0,
        soft: 1e-3,
        far_alpha: 1.0,
        far_line: None,
    }
}

/// Where the burst plays: straight ahead, 7 m off.
const PLACE: Vec3 = Vec3::new(0.0, 0.0, -7.0);

fn frame_of(emitter: StatelessEmitter, instances: &[StatelessInstance]) -> VfxFrame {
    let mut frame = VfxFrame::default();
    frame.stateless_emitters.push(VfxStatelessEmitter { emitter, sheet: None });
    frame.stateless.extend_from_slice(instances);
    frame
}

/// Adds the burst to `frame`, as it stands half a second in: what [`late_fog`](super::late_fog) draws of the family.
pub(super) fn burst(frame: &mut VfxFrame) {
    let one = frame_of(emitter(), &[StatelessInstance::new(PLACE, Quat::IDENTITY, 0.5, 0x5EED_0001, 0)]);
    frame.stateless_emitters.extend(one.stateless_emitters);
    frame.stateless.extend(one.stateless);
}

/// The pixel `point` projects into through the harness's camera, if it's on the frame.
fn pixel_of(camera: &CameraData, point: Vec3) -> Option<(u32, u32)> {
    let ndc = (camera.proj * camera.view).project_point3(point);
    let (x, y) = ((ndc.x + 1.0) * 0.5 * SIDE as f32, (1.0 - ndc.y) * 0.5 * SIDE as f32);
    ((0.0..SIDE as f32).contains(&x) && (0.0..SIDE as f32).contains(&y)).then_some((x as u32, y as u32))
}

/// The readback test against the CPU: at three ages of one instance, every particle alive by the CPU's closed form
/// lights the pixel its centre projects into by most of its own color over the sky (others may add where they
/// cross, and the dot's edge is a few pixels off), and a pixel no live particle reaches shows the sky alone, so a
/// dead particle drew nothing there. Through the renderer's draw, on
/// both paths: the main pass at its MSAA and over temporal AA's resolve.
#[test]
#[ignore = "needs a GPU"]
fn stateless_particles_land_where_the_cpu_puts_them() {
    let emitter = emitter();
    let color = Vec3::from(COLOR[0].1);
    let camera = camera_for((SIDE, SIDE));
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        for age in [0.3, 1.1, 1.9] {
            let instance = StatelessInstance::new(PLACE, Quat::IDENTITY, age, 0x5EED_0001, 0);
            let frame = harness.render(|packet| packet.vfx = frame_of(emitter, &[instance]));
            let particles: Vec<_> =
                (0..emitter.slots()).map(|index| emitter.particle(&instance, index)).collect();
            let alive: Vec<_> = particles.iter().filter(|particle| particle.alive).collect();
            assert!(
                !alive.is_empty() && alive.len() < particles.len() || age < 0.9,
                "{path} at {age}: some live"
            );
            let mut lit = 0;
            for particle in &alive {
                let Some(pixel) = pixel_of(&camera, particle.position) else { continue };
                let shown = frame.linear(pixel) - Vec3::splat(GREY);
                assert!(
                    shown.cmpge(color * 0.75).all(),
                    "{path} at {age}s: the particle at {} shows {shown} at {pixel:?}, not its {color}",
                    particle.position
                );
                lit += 1;
            }
            assert!(lit > 0, "{path} at {age}: a live particle on the frame");
            // Pixels further from every live particle than its quad reaches show the sky alone: through a 90° view
            // `SIDE` pixels wide, a metre at depth d is SIDE / 2d pixels.
            for y in (2..SIDE).step_by(9) {
                for x in (2..SIDE).step_by(9) {
                    let near = alive.iter().any(|particle| {
                        let reach = particle.half_width * SIDE as f32 / (2.0 * -particle.position.z) + 2.0;
                        let ndc = (camera.proj * camera.view).project_point3(particle.position);
                        let at = ((ndc.x + 1.0) * 0.5 * SIDE as f32, (1.0 - ndc.y) * 0.5 * SIDE as f32);
                        (at.0 - x as f32).abs().max((at.1 - y as f32).abs()) < reach
                    });
                    if !near {
                        let sky = frame.linear((x, y));
                        assert!(
                            (sky - Vec3::splat(GREY)).abs().max_element() < TOLERANCE,
                            "{path} at {age}s: {sky} at ({x}, {y}), where no live particle reaches"
                        );
                    }
                }
            }
            let stats = harness.renderer.stats().vfx;
            assert_eq!(
                (stats.stateless_written, stats.stateless_instances, stats.stateless_left_out),
                (1, 1, 0),
                "{path}"
            );
            assert_eq!(
                (stats.stateless_particles, stats.stateless_particles_left_out, stats.stateless_draws),
                (emitter.slots(), 0, 1),
                "{path}: every slot in one draw"
            );
            assert_eq!(stats.after_resolve, settings.temporal, "{path}");
            assert_eq!((stats.sprites, stats.rejected), (0, 0), "{path}");
        }
    }
}

/// A velocity facing particle whose drag has all but stopped it still draws: its speed's square is too small for a
/// float long before its speed is zero.
#[test]
#[ignore = "needs a GPU"]
fn a_particle_drag_has_all_but_stopped_still_draws() {
    let emitter = StatelessEmitter::new(&StatelessParams {
        spawn: StatelessSpawn::Burst { count: 1 },
        lifetime: (8.0, 8.0),
        source: StatelessSource::Point,
        speed: (1.0, 1.0),
        gravity: 0.0,
        drag: 10.0,
        noise: None,
        facing: StatelessFacing::Velocity { stretch: 0.05 },
        ..params()
    });
    let camera = camera_for((SIDE, SIDE));
    let color = Vec3::from(COLOR[0].1);
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        // Speeds of about 2e-9, 3e-20 and 4e-31 m/s.
        for age in [2.0, 4.5, 7.0] {
            let instance = StatelessInstance::new(PLACE, Quat::IDENTITY, age, 0x5EED_0001, 0);
            let particle = emitter.particle(&instance, 0);
            assert!(particle.alive && particle.velocity != Vec3::ZERO, "{path} at {age}s: it still moves");
            let frame = harness.render(|packet| packet.vfx = frame_of(emitter, &[instance]));
            let shown = frame.linear(pixel_of(&camera, particle.position).expect("on the frame"));
            let shown = shown - Vec3::splat(GREY);
            assert!(shown.cmpge(color * 0.75).all(), "{path} at {age}s: it shows {shown}, not its {color}");
        }
    }
}

/// Past the tier's particles slots are left out and counted through the renderer's draw: three instances of twelve
/// slots under a cap of thirty draw 30 and leave 6 out, and under twelve one instance and two left out whole. Which
/// instances take their slots (the nearest) is the slot plan's unit test (`vfx::stateless`).
#[test]
#[ignore = "needs a GPU"]
fn the_cap_leaves_out_the_farthest_slots() {
    let emitter = emitter();
    let settings = RenderSettings { stateless_particles: 30, ..crate::vfx::flat_settings() };
    let mut harness = Harness::new(settings);
    let at = |z: f32, seed| StatelessInstance::new(Vec3::new(0.0, 0.0, z), Quat::IDENTITY, 0.5, seed, 0);
    let instances = [at(-30.0, 3), at(-6.0, 1), at(-12.0, 2)];
    harness.render(|packet| packet.vfx = frame_of(emitter, &instances));
    let stats = harness.renderer.stats().vfx;
    assert_eq!((stats.stateless_written, stats.stateless_instances, stats.stateless_left_out), (3, 3, 0));
    assert_eq!((stats.stateless_particles, stats.stateless_particles_left_out), (30, 6));
    // A cap under the nearest's slots leaves the others out whole.
    let settings = RenderSettings { stateless_particles: 12, ..crate::vfx::flat_settings() };
    let mut harness = Harness::new(settings);
    harness.render(|packet| packet.vfx = frame_of(emitter, &instances));
    let stats = harness.renderer.stats().vfx;
    assert_eq!((stats.stateless_instances, stats.stateless_left_out), (1, 2));
    assert_eq!((stats.stateless_particles, stats.stateless_particles_left_out), (12, 24));
    // The selected emitter need not be first. Unused records and invalid instances cost no upload.
    harness.render(|packet| {
        let invalid = at(-2.0, 4).with_wind(Vec3::NAN);
        let mut frame = frame_of(emitter, &[instances[1].of_emitter(511), invalid]);
        let first = frame.stateless_emitters[0];
        frame.stateless_emitters.resize(512, first);
        packet.vfx = frame;
    });
    let compact = harness.renderer.stats().vfx;
    assert_eq!((compact.rejected, compact.stateless_instances, compact.stateless_left_out), (1, 1, 0));
    assert_eq!(compact.stateless_bytes, stats.stateless_bytes);
}

/// A load that declares stateless effects builds their pipeline before the first frame, and the frame builds
/// nothing more; one that doesn't builds none of it until a frame has an instance.
#[test]
#[ignore = "needs a GPU"]
fn a_declared_load_builds_the_stateless_pipeline_ahead() {
    let emitter = emitter();
    let instance = StatelessInstance::new(PLACE, Quat::IDENTITY, 0.5, 7, 0);
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.renderer.prewarm(&PipelineInventory { effects: true, ..PipelineInventory::default() });
        let plain = harness.renderer.stats().vfx.pipelines;
        harness.renderer.prewarm(&PipelineInventory {
            effects: true,
            stateless_effects: true,
            ..PipelineInventory::default()
        });
        let declared = harness.renderer.stats().vfx.pipelines;
        assert_eq!(declared, plain + 1, "{path}: the stateless pipeline, no sheet variant without sheets");
        harness.render(|packet| packet.vfx = frame_of(emitter, &[instance]));
        assert_eq!(harness.renderer.stats().vfx.pipelines, declared, "{path}: the frame builds nothing");
        assert_eq!(harness.renderer.stats().vfx.stateless_draws, 1, "{path}");
    }
}

/// A thinned instance (M6 N10, `StatelessInstance::with_stride`) draws its emitter's even slots alone, through the
/// renderer's draw: each live even slot's particle lights its pixel, a pixel only an odd slot's live particle would
/// reach shows the sky, and the draw covers half the slots, the cap counting it so.
#[test]
#[ignore = "needs a GPU"]
fn a_thinned_instance_draws_every_second_slot() {
    let emitter = emitter();
    let color = Vec3::from(COLOR[0].1);
    let camera = camera_for((SIDE, SIDE));
    let mut harness = Harness::new(crate::vfx::flat_settings());
    let instance = StatelessInstance::new(PLACE, Quat::IDENTITY, 0.6, 0x5EED_0002, 0).with_stride(2);
    let frame = harness.render(|packet| packet.vfx = frame_of(emitter, &[instance]));
    let alive = |even: bool| {
        (0..emitter.slots())
            .filter(move |index| (index % 2 == 0) == even)
            .map(|index| emitter.particle(&instance, index))
            .filter(|particle| particle.alive)
    };
    let reaches = |particle: &sapphire_look::vfx::stateless::StatelessParticle, (x, y): (u32, u32)| {
        let reach = particle.half_width * SIDE as f32 / (2.0 * -particle.position.z) + 2.0;
        let ndc = (camera.proj * camera.view).project_point3(particle.position);
        let at = ((ndc.x + 1.0) * 0.5 * SIDE as f32, (1.0 - ndc.y) * 0.5 * SIDE as f32);
        (at.0 - x as f32).abs().max((at.1 - y as f32).abs()) < reach
    };
    let mut lit = 0;
    for particle in alive(true) {
        let Some(pixel) = pixel_of(&camera, particle.position) else { continue };
        let shown = frame.linear(pixel) - Vec3::splat(GREY);
        assert!(shown.cmpge(color * 0.75).all(), "an even slot's particle shows {shown} at {pixel:?}");
        lit += 1;
    }
    let mut dark = 0;
    for particle in alive(false) {
        let Some(pixel) = pixel_of(&camera, particle.position) else { continue };
        if alive(true).any(|even| reaches(&even, pixel)) {
            continue;
        }
        let sky = frame.linear(pixel);
        assert!(
            (sky - Vec3::splat(GREY)).abs().max_element() < TOLERANCE,
            "an odd slot's particle drew {sky}"
        );
        dark += 1;
    }
    assert!(lit > 0 && dark > 0, "{lit} even particles lit, {dark} odd ones left dark");
    let stats = harness.renderer.stats().vfx;
    assert_eq!((stats.stateless_instances, stats.stateless_particles), (1, emitter.slots().div_ceil(2)));
}

/// A far emitter's particles (M6 line 51, `StatelessEmitter::far_alpha`) show their opacity times its factor at their
/// distance from the eye, through the renderer's draw, on both paths: one still additive dot 7 m off, a quarter
/// opaque, with a far opacity of 2, adds twice its light over the sky where its far line ends nearer than it, one and
/// a half times where the dot stands halfway along the line, and where the line starts beyond it the same bytes as a
/// plain emitter's dot, whose far opacity is 1 along any line.
#[test]
#[ignore = "needs a GPU"]
fn a_far_emitters_particles_grow_more_opaque_along_its_far_line() {
    let dot = |far_alpha| {
        StatelessEmitter::new(&StatelessParams {
            spawn: StatelessSpawn::Burst { count: 1 },
            lifetime: (2.0, 2.0),
            source: StatelessSource::Point,
            speed: (0.0, 0.0),
            gravity: 0.0,
            drag: 0.0,
            noise: None,
            alpha: &[(0.0, 0.25)],
            far_alpha,
            ..params()
        })
    };
    let camera = camera_for((SIDE, SIDE));
    let pixel = pixel_of(&camera, PLACE).expect("on the frame");
    let instance = StatelessInstance::new(PLACE, Quat::IDENTITY, 0.5, 0x5EED_0003, 0);
    for (path, settings) in paths() {
        // Each dot on a renderer of its own, so each is its first frame: on one renderer temporal AA would blend
        // the frames before into the sky under it, which a software adapter rounds differently from frame to frame.
        let draw = |emitter: StatelessEmitter| {
            let mut harness = Harness::new(settings);
            let frame = harness.render(|packet| packet.vfx = frame_of(emitter, &[instance]));
            let shown = frame.linear(pixel) - Vec3::splat(GREY);
            (frame.pixels, shown)
        };
        let (near_pixels, near) = draw(dot(2.0).with_far_line(20.0, 40.0));
        let (_, far) = draw(dot(2.0).with_far_line(1.0, 3.0));
        let (_, halfway) = draw(dot(2.0).with_far_line(5.0, 9.0));
        let (plain_pixels, _) = draw(dot(1.0).with_far_line(1.0, 3.0));
        assert!(near.x > 0.05, "{path}: the near dot shows {near}");
        assert!((far - near * 2.0).abs().max_element() < TOLERANCE, "{path}: {far} far against {near} near");
        assert!(
            (halfway - near * 1.5).abs().max_element() < TOLERANCE,
            "{path}: {halfway} halfway, {near} near"
        );
        assert!(near_pixels == plain_pixels, "{path}: a factor of 1 draws the plain emitter's bytes");
    }
}
