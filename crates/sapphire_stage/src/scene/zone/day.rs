//! The exit run's day on the stage's 3D rail and camera, including the pond crossing.
use std::path::Path;

use sapphire_pipeline::bench::nature::walk_points;
use sapphire_time::TICK_HZ;
use sapphire_world::tod;
use sapphire_world::weather::WeatherSetup;

use super::*;
#[path = "../../../../sapphire_world/src/weather/reference.rs"]
mod reference;
use reference::{Reference, shares_of};

#[test]
#[allow(clippy::print_stdout, reason = "the exit run reads the strike and pond crossings")]
fn the_exit_runs_day_follows_the_camera_and_the_reference() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/nature");
    let points: Vec<Vec3> = walk_points(&dir, "day").unwrap().into_iter().map(Vec3::from).collect();
    for name in ["day", "day_sandstorm"] {
        let plan = std::fs::read_to_string(dir.join(format!("{name}.weather_plan.ron"))).unwrap();
        let setup = WeatherSetup::read_alone(&plan, |path| {
            std::fs::read_to_string(dir.join(path)).map_err(|error| error.to_string())
        })
        .unwrap();
        let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
        scene.set_day(7.0, Some(144.0));
        scene.set_tool_weather_plan(Some(setup));
        scene.zone_walk = Some(ZoneWalk::new(points.clone(), 32.0 / TICK_HZ as f32, Vec::new()));
        *scene.camera_mut() = OrbitCamera::shot(
            points[0] + Vec3::Y * ZONE_CAMERA_HEIGHT,
            PI,
            ZONE_CAMERA_PITCH.to_radians(),
            ZONE_CAMERA_DISTANCE,
            ZONE_CAMERA_FOV.to_radians(),
        );
        let mut reference = None::<Reference>;
        let mut previous = None::<(f64, Option<usize>)>;
        let mut first_strike = None;
        let mut pond = None;
        let mut crossings = Vec::new();
        for tick in 0..=150 * TICK_HZ {
            if tick > 0 {
                scene.step();
            }
            scene.frame_packet(1.0, Some((640, 360)), &mut ());
            let eye = scene.camera().eye();
            let weather = scene.weather_system();
            let clock = weather.clock().unwrap();
            let actual = shares_of(weather.shares());
            let dominant = weather.blend().and_then(|blend| blend.dominant());
            let reference = reference.get_or_insert(Reference { shares: actual });
            if let Some((then, state)) = previous {
                reference
                    .advance(state.and_then(|i| weather.document().states().get(i)), clock.seconds - then);
            }
            previous = Some((clock.seconds, dominant));
            for (got, want) in actual.into_iter().zip(reference.shares) {
                assert!(
                    (got - want).abs() < 1e-4,
                    "{name} tick {tick}: {clock:?} {eye:?} {dominant:?} {actual:?} vs {:?}",
                    reference.shares
                );
            }
            // Check the plan's pond box directly against the eye on the generated route.
            let inside =
                (eye.x + 480.0).abs() <= 80.0 && (eye.z - 512.0).abs() <= 60.0 && eye.y.abs() <= 100.0;
            assert_eq!(weather.stats().region.is_some(), inside, "{name} tick {tick}: {eye:?}");
            if pond.replace(inside).is_some_and(|last| last != inside) {
                crossings.push((tick, inside));
            }
            if scene.lightning_stats().strikes > 0 {
                first_strike.get_or_insert(tick);
            }
            scene.end_frame();
        }
        println!("{name}: first strike {first_strike:?}, pond crossings {crossings:?}");
        assert_eq!(first_strike, Some(2576));
        assert_eq!(crossings.first(), Some(&(4451, true)));
        assert!(matches!(crossings.last(), Some((4900..=5400, false))));
        let end = scene.weather_system().clock().unwrap();
        assert_eq!(end.day, 1);
        assert!((end.hours - 8.0).abs() < 0.01);
    }
}
