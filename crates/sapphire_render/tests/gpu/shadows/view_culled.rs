//! Casters culled to the receivers in view (M6 S1g, `CasterCulling::View`): two renderers walk the refit tests'
//! nature scene (terrain, a street of boxes out into the far cascades and a foliage field of swaying plants along it,
//! in a steady wind, under a low sun), one culling the fresh cascades' casters by their fits and one to what the
//! view's receivers read. The walk goes down the street, turns about on the spot to face away from it, loses a frame
//! there, stands, and jumps.
//!
//! Every frame the two show the same pixels, read every cascade under the same fit and hold the same held map; and
//! in each fresh cascade every texel the view's receivers can read (within eight of its texels of the view's frustum
//! to the shadows' reach, seen along the light: past the normal offset and the tent) is the same to the bit, while
//! the culled one draws fewer triangles and some texel no receiver reads differs.

use super::refit::nature_in;
use super::*;
use glam::Vec2;
use sapphire_render::{CascadeCache, CascadeRefit, CasterCulling};

/// The refit tests' cascades (Desktop-High's at 1024, the last one held and refitted in halves, without spots),
/// culling as `cull`.
fn culling(cull: CasterCulling) -> RenderSettings {
    let shadows = ShadowSettings {
        resolution: 1024,
        spots: 0,
        cached_cascades: 1,
        cache: CascadeCache::Held,
        refit: CascadeRefit::Split,
        caster_cull: cull,
        ..ShadowSettings::default()
    };
    RenderSettings { shadows: Some(shadows), ..RenderSettings::default() }
}

/// One frame of the walk: the eye at `x` across and `z` along, turned `yaw` degrees from down the street, or a frame
/// lost there.
#[derive(Clone, Copy, Debug)]
enum Step {
    At(f32, f32, f32),
    Lost(f32, f32, f32),
}

fn script() -> Vec<Step> {
    let mut steps: Vec<Step> = (0..24).map(|frame| Step::At(0.0, 6.0 - 0.5 * frame as f32, 0.0)).collect();
    // About on the spot, away from the street and back, a frame lost on the way.
    steps.extend((1..=12).map(|turn| Step::At(0.0, -6.0, 15.0 * turn as f32)));
    steps.insert(30, Step::Lost(0.0, -6.0, 90.0));
    steps.extend([Step::At(0.0, -6.0, 180.0); 4]);
    steps.extend((1..=6).map(|turn| Step::At(0.0, -6.0, 180.0 - 30.0 * turn as f32)));
    // Across the street, then a jump, and still.
    steps.extend((0..8).map(|frame| Step::At(0.5 * frame as f32, -6.0, 20.0)));
    steps.extend([Step::At(6.0, -40.0, -10.0); 4]);
    steps
}

fn camera_at(x: f32, z: f32, yaw: f32) -> CameraData {
    let eye = Vec3::new(x, 2.0, z);
    let (sin, cos) = yaw.to_radians().sin_cos();
    looking(eye, eye + Vec3::new(-sin, -0.08, -cos))
}

/// Seen along the light (`axes`, x and y), the view's frustum to `reach`: the convex hull of the eye and the four
/// corners at the reach's depth, counter-clockwise.
fn view_hull(camera: &CameraData, reach: f32, axes: [Vec3; 2]) -> Vec<Vec2> {
    let world_from_view = camera.view.inverse();
    let tangent = (FOV * 0.5).tan();
    let corners = [(0.0, 0.0, 0.0), (-1.0, -1.0, 1.0), (1.0, -1.0, 1.0), (1.0, 1.0, 1.0), (-1.0, 1.0, 1.0)];
    let mut points: Vec<Vec2> = corners
        .into_iter()
        .map(|(sx, sy, depth)| {
            let view = Vec3::new(sx * tangent * reach, sy * tangent * reach, -depth * reach);
            let point = world_from_view.transform_point3(view);
            Vec2::new(point.dot(axes[0]), point.dot(axes[1]))
        })
        .collect();
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    let mut hull: Vec<Vec2> = Vec::new();
    for pass in [points.clone(), points.iter().rev().copied().collect()] {
        let start = hull.len();
        for point in pass {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.0 {
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
    }
    hull
}

/// How far `at` lies outside `hull`, 0 inside.
fn outside(hull: &[Vec2], at: Vec2) -> f32 {
    let edges = || (0..hull.len()).map(|index| (hull[index], hull[(index + 1) % hull.len()]));
    if edges().all(|(from, to)| (to - from).perp_dot(at - from) >= 0.0) {
        return 0.0;
    }
    edges()
        .map(|(from, to)| {
            let edge = to - from;
            let along = ((at - from).dot(edge) / edge.length_squared()).clamp(0.0, 1.0);
            at.distance(from + edge * along)
        })
        .fold(f32::INFINITY, f32::min)
}

#[test]
#[ignore = "needs a GPU"]
fn casters_culled_to_the_receivers_in_view_change_no_texel_a_receiver_reads() {
    let [mut fit, mut view] = [CasterCulling::Fit, CasterCulling::View].map(|cull| nature_in(culling(cull)));
    let fresh = 3;
    let reach = ShadowSettings::default().distance as f32;
    let (mut triangles, mut read, mut unread_differing) = ([0u64; 2], 0u64, 0u64);
    let same = |a: f32, b: f32| a.to_bits() == b.to_bits();
    for (frame, step) in script().into_iter().enumerate() {
        let time = frame as f64 / 60.0;
        let (Step::At(x, z, yaw) | Step::Lost(x, z, yaw)) = step;
        for harness in [&mut fit, &mut view] {
            (harness.camera, harness.time) = (camera_at(x, z, yaw), time);
        }
        if matches!(step, Step::Lost(..)) {
            fit.lose(Loss::Dropped);
            view.lose(Loss::Dropped);
            continue;
        }
        let [(fit_frame, fit_maps), (view_frame, view_maps)] = [&mut fit, &mut view].map(|harness| {
            let frame = harness.render();
            (frame, harness.renderer.shadow_cascades())
        });
        let axes = fit.renderer.shadow_light_space();
        assert_eq!(axes, view.renderer.shadow_light_space(), "frame {frame}: the light");
        let axes = axes.map(Vec3::from);
        let hull = view_hull(&fit_frame.camera, reach, [axes[0], axes[1]]);
        for (at, stats) in [&fit_frame.stats, &view_frame.stats].into_iter().enumerate() {
            triangles[at] +=
                stats.passes.cascades[..fresh].iter().map(|cascade| cascade.triangles).sum::<u64>();
        }
        for (index, ((fit_area, fit_map), (view_area, view_map))) in
            fit_maps.iter().zip(&view_maps).enumerate()
        {
            assert_eq!(fit_area, view_area, "frame {frame} ({step:?}), cascade {index}: the fits");
            if index >= fresh {
                let differ = fit_map.iter().zip(view_map).filter(|&(&a, &b)| !same(a, b)).count();
                assert_eq!(differ, 0, "frame {frame} ({step:?}), held cascade {index}: texels differ");
                continue;
            }
            let [x, y, scale, texel, _, _, size, _] = *fit_area;
            let side = size as usize;
            for (at, (&a, &b)) in fit_map.iter().zip(view_map).enumerate() {
                let (u, v) = (((at % side) as f32 + 0.5) / size, ((at / side) as f32 + 0.5) / size);
                // Texture v runs down; light space's y up (frame.wgsl's `cascade_lookup`).
                let center = Vec2::new(x + (u - 0.5) / scale, y - (v - 0.5) / scale);
                if outside(&hull, center) <= 8.0 * texel {
                    read += 1;
                    assert!(
                        same(a, b),
                        "frame {frame} ({step:?}), cascade {index}: texel {at} at {center} differs"
                    );
                } else if !same(a, b) {
                    unread_differing += 1;
                }
            }
        }
        assert_eq!(differing(&fit_frame, &view_frame), 0, "frame {frame} ({step:?}): pixels differ");
    }
    assert!(read > 0);
    assert!(unread_differing > 0, "culling changed no texel at all");
    let [by_fit, by_view] = triangles;
    assert!(by_view < by_fit, "the fresh cascades' triangles: {by_fit} by the fits, {by_view} to the view");
}
