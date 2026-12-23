//! Casters culled to the receivers in view (M6 S1g, `CasterCulling::View`): two renderers, each warmed first, draw the
//! refit tests' nature scene (terrain, a street of boxes out into the far cascades and a foliage field of swaying
//! plants along it, under a low sun), one culling the fresh cascades' casters by their fits and one to what the
//! view's receivers read.
//!
//! - **The walk** (Desktop-High's cascades with the last one held, as the refit tests hold one where Desktop-High holds
//!   two, three fresh, in a steady wind): down the street,
//!   about on the spot to face away from it, a frame lost there, standing, and a jump; the held cascade refitted in
//!   balanced halves (M6 S1f), as Desktop-High ships since line 78's verdicts, then in halves split by draw.
//! - **The creep** (the wind still, the sun straight above, 256 texels a cascade): the eye stands, then slides
//!   across 5 mm a frame, under a texel, then stands while a character behind it steps across, so the fresh maps are
//!   kept by the fits' cull while the region of the receivers (the view's hull and the character's disc) moves out of
//!   the one a culled map was culled to, which draws it again from the eye its casters were chosen from (replayed),
//!   centimetres from the frame's. It holds what replays draw where receivers read, but its texels don't tell terrain
//!   cast from the replay's eye from terrain cast from the frame's. So every comparison holds the hand-over itself
//!   (review r3's R16): what the renderer gave terrain and the field of each replay (`Renderer::terrain_replay_eyes`,
//!   `field_replay_eyes`) names exactly the cascades replayed, each with the eye of the last frame the fits' cull drew
//!   it. Terrain's replay from that eye is held by the crate's `terrain::draw_tests`: the choice and uniforms
//!   (`a_replayed_cascade_casts_its_quarters_from_its_maps_eye`), and on the GPU the upload and the cast's binding,
//!   bit for bit (`a_replayed_cascade_draws_its_quarters_as_from_its_maps_eye`).
//! - **The trail creep** (review r3's R15; the creep's still eye, still air and sun): a character runs along two rows
//!   of casting plants beside the view, its disc partly outside the view's hull, so the region moves as it runs; the
//!   trail presses the plants, refills to rest and is still; then the character is set down among them and lifted
//!   off again, a push that comes and (on Mobile-Low) goes in a frame. On the desktops' buffer and on Mobile-Low's
//!   nearest bodies. Both culls draw the fresh cascades again while it moves a plant, and keep them once it has let
//!   go.
//! - **The pushed bush** (review r4's gap; the creep's still eye, still air and sun): an entity's plant rooted
//!   beside the view, its bounding sphere just outside the receivers' region, which a character runs past and is
//!   lifted away from, so the trail leans it into the view as the character goes and its shadow reaches texels a
//!   receiver reads, then lets it back up. Both culls grow its sphere by the push's reach
//!   (`grass_trail::trail_margin`), so the view's cull draws it as the fits' does.
//! - **The phone** (one fresh cascade of two, the 3 × 3 tent, in the wind): the walk with a field cap of one draw,
//!   which the fit's listing goes over, turning about so the chunks the cap keeps lie behind the eye.
//!
//! Every frame the two show the same pixels, read every cascade under the same fit and hold the same held map; and
//! in each fresh cascade every texel the receivers can read (within eight of its texels of the view's frustum to the
//! shadows' reach, seen along the light, past the normal offset and the tent, or of a character's disc) is the same
//! to the bit, while the culled one draws fewer triangles and some texel no receiver reads differs.

use super::refit::{level_crown, nature_in};
use super::*;
use glam::Vec2;
use sapphire_render::{
    CascadeCache, CascadeRefit, CasterCulling, FieldChunk, FieldInstance, FieldSettings, GrassTrailSettings,
    PipelineInventory,
};

/// The refit tests' cascades (Desktop-High's at 1024, the last one held and refitted in halves split by draw, as
/// Desktop-High shipped them until line 78, without spots), culling as `cull`.
fn culling(cull: CasterCulling) -> RenderSettings {
    refitting_to(cull, CascadeRefit::Split)
}

/// [`culling`]'s cascades refitted as `refit`: Desktop-High's shipped shape since line 78's verdicts is
/// `CascadeRefit::Balanced` (M6 S1f) with `CasterCulling::View`.
fn refitting_to(cull: CasterCulling, refit: CascadeRefit) -> RenderSettings {
    let shadows = ShadowSettings {
        resolution: 1024,
        spots: 0,
        cached_cascades: 1,
        cache: CascadeCache::Held,
        refit,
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

/// What a comparison found over its frames.
#[derive(Default)]
struct Compared {
    /// The fresh cascades' triangles, by the fits and to the view.
    triangles: [u64; 2],
    /// Texels the receivers read, all the same; texels no receiver reads that differ.
    read: u64,
    unread_differing: u64,
    /// Frames a fresh cascade drew culled to the view where the fits' cull kept its map: replayed.
    replays: u32,
    /// Frames after the first where the fits' cull drew a fresh cascade.
    fit_draws: u32,
    /// Texels of the fresh maps by the fits that moved from one frame drawn to the next, summed over the frames.
    fit_moved: u64,
    /// Whether the last frame's fresh maps by the fits are the first frame's, bit for bit.
    fit_back: bool,
    /// Frames the field's cascade listing went over its cap.
    over_cap: u32,
    /// Frames a held cascade's refit drew its second half (M6 S1b, S1f), the same in both.
    second_halves: u32,
}

/// Walks `fit` and `view` (by the fits and to the view, warmed) through `script`, comparing every frame as the module
/// docs say: `fresh` cascades drawn fresh, `readers` the characters' discs (centre and radius) the receivers read too
/// at a frame, and `each` what changes in each scene (0 by the fits, 1 to the view) before a frame.
///
/// And every frame, what the renderers handed terrain and the foliage field of the replays (M6 S1g's review R16,
/// `Renderer::terrain_replay_eyes` and `field_replay_eyes`): to the view, exactly the cascades replayed, each from the
/// eye of the last frame the fits' cull drew it; by the fits, none.
fn compare(
    [mut fit, mut view]: [Harness; 2],
    script: &[Step],
    fresh: usize,
    readers: &dyn Fn(usize) -> Vec<(Vec3, f32)>,
    each: &dyn Fn(&mut Harness, usize, usize),
) -> Compared {
    fit.warm();
    view.warm();
    let reach = ShadowSettings::default().distance as f32;
    let mut compared = Compared::default();
    let same = |a: f32, b: f32| a.to_bits() == b.to_bits();
    // Per fresh cascade, the eye of the last frame drawn where the fits' cull drew it.
    let mut drawn_from: [Option<[f32; 3]>; 4] = [None; 4];
    // The fresh maps by the fits, the first frame's and the last.
    let (mut first, mut last): (Vec<Vec<f32>>, Vec<Vec<f32>>) = (Vec::new(), Vec::new());
    for (frame, &step) in script.iter().enumerate() {
        let time = frame as f64 / 60.0;
        let (Step::At(x, z, yaw) | Step::Lost(x, z, yaw)) = step;
        for (arm, harness) in [&mut fit, &mut view].into_iter().enumerate() {
            (harness.camera, harness.time) = (camera_at(x, z, yaw), time);
            each(harness, arm, frame);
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
        let discs: Vec<(Vec2, f32)> = (readers(frame).into_iter())
            .map(|(at, radius)| (Vec2::new(at.dot(axes[0]), at.dot(axes[1])), radius))
            .collect();
        let cascades = |frame: &Frame| -> Vec<u64> {
            frame.stats.passes.cascades[..fresh].iter().map(|cascade| cascade.triangles).collect()
        };
        let (by_fit, to_view) = (cascades(&fit_frame), cascades(&view_frame));
        compared.triangles[0] += by_fit.iter().sum::<u64>();
        compared.triangles[1] += to_view.iter().sum::<u64>();
        compared.replays += u32::from(by_fit.iter().zip(&to_view).any(|(&fit, &view)| fit == 0 && view > 0));
        compared.fit_draws += u32::from(frame > 0 && by_fit.iter().any(|&fit| fit > 0));
        compared.over_cap += u32::from(fit_frame.stats.foliage_field.caster_draws_over_cap > 0);
        let refits = fit_frame.stats.shadows.refit_masks;
        assert_eq!(
            refits, view_frame.stats.shadows.refit_masks,
            "frame {frame} ({step:?}): the refits' halves"
        );
        compared.second_halves += u32::from(refits[1] != 0);
        // The replays' hand-over to terrain and the field.
        let eye = fit_frame.camera.position.to_array();
        for (arm, renderer) in [&fit.renderer, &view.renderer].into_iter().enumerate() {
            let handed = [renderer.terrain_replay_eyes(), renderer.field_replay_eyes()];
            for (index, (&fit, &view)) in by_fit.iter().zip(&to_view).enumerate() {
                let replayed = arm == 1 && fit == 0 && view > 0;
                let wanted = drawn_from[index].filter(|_| replayed);
                assert!(
                    !replayed || wanted.is_some(),
                    "frame {frame}: cascade {index} replayed, never drawn"
                );
                for (to, eyes) in ["terrain", "the field"].into_iter().zip(&handed) {
                    assert_eq!(
                        eyes[index], wanted,
                        "frame {frame} ({step:?}), arm {arm}, cascade {index}: the replay eye handed {to}"
                    );
                }
            }
            for (to, eyes) in ["terrain", "the field"].into_iter().zip(&handed) {
                assert!(
                    eyes[fresh..].iter().all(Option::is_none),
                    "frame {frame}, arm {arm}: {to}'s held: {eyes:?}"
                );
            }
        }
        for (index, &fit) in by_fit.iter().enumerate() {
            if fit > 0 {
                drawn_from[index] = Some(eye);
            }
        }
        assert_eq!(
            fit_frame.stats.foliage_field.caster_draws_over_cap,
            view_frame.stats.foliage_field.caster_draws_over_cap,
            "frame {frame} ({step:?}): the field's draws over the cap"
        );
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
                let margin = 8.0 * texel;
                let near_disc = discs.iter().any(|&(disc, radius)| center.distance(disc) <= radius + margin);
                if outside(&hull, center) <= margin || near_disc {
                    compared.read += 1;
                    assert!(
                        same(a, b),
                        "frame {frame} ({step:?}), cascade {index}: texel {at} at {center} differs"
                    );
                } else if !same(a, b) {
                    compared.unread_differing += 1;
                }
            }
        }
        assert_eq!(differing(&fit_frame, &view_frame), 0, "frame {frame} ({step:?}): pixels differ");
        let maps: Vec<Vec<f32>> = fit_maps.into_iter().take(fresh).map(|(_, map)| map).collect();
        let moved = |a: &[f32], b: &[f32]| a.iter().zip(b).filter(|&(&a, &b)| !same(a, b)).count() as u64;
        compared.fit_moved += last.iter().zip(&maps).map(|(a, b)| moved(a, b)).sum::<u64>();
        if first.is_empty() {
            first.clone_from(&maps);
        }
        last = maps;
    }
    compared.fit_back = first.iter().zip(&last).all(|(a, b)| a.iter().zip(b).all(|(&a, &b)| same(a, b)));
    compared
}

#[test]
#[ignore = "needs a GPU"]
fn casters_culled_to_the_receivers_in_view_change_no_texel_a_receiver_reads() {
    // Desktop-High's shipped refits (balanced halves, M6 S1f, since line 78's verdicts), then split ones.
    for refit in [CascadeRefit::Balanced, CascadeRefit::Split] {
        let harnesses =
            [CasterCulling::Fit, CasterCulling::View].map(|cull| nature_in(refitting_to(cull, refit)));
        let compared = compare(harnesses, &script(), 3, &|_| Vec::new(), &|_, _, _| {});
        assert!(compared.read > 0, "{refit:?}");
        assert!(compared.unread_differing > 0, "{refit:?}: culling changed no texel at all");
        let [by_fit, by_view] = compared.triangles;
        assert!(
            by_view < by_fit,
            "{refit:?}: the fresh cascades' triangles: {by_fit} by the fits, {by_view} to the view"
        );
        assert!(compared.second_halves > 0, "{refit:?}: no refit's second half drawn");
    }
}

/// The creep (the module docs): a stand, a slide across of 5 mm a frame, then a stand while the character behind the
/// eye steps across, a tenth of a metre a frame.
fn creep() -> Vec<Step> {
    let mut steps = vec![Step::At(0.0, -6.0, 0.0); 4];
    steps.extend((1..=40).map(|frame| Step::At(0.005 * frame as f32, -6.0, 0.0)));
    steps.extend([Step::At(0.2, -6.0, 0.0); 21]);
    steps
}

/// Where the creep's character stands at frame `frame`: 3 m behind the eye, stepping across from the creep's 45th.
fn behind_at(frame: usize) -> Vec3 {
    Vec3::new(-1.0 + 0.1 * frame.saturating_sub(44).min(20) as f32, 0.9, -3.0)
}

/// The creep's character's box, standing at `at`, and its body.
fn character_box(at: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(Vec3::new(0.5, 1.8, 0.5), Quat::IDENTITY, at)
}

fn character_body(at: Vec3) -> CharacterBody {
    CharacterBody::capsule(at - Vec3::Y * 0.5, at + Vec3::Y * 0.5, 0.3)
}

#[test]
#[ignore = "needs a GPU"]
fn a_kept_map_culled_to_the_view_is_drawn_again_as_the_fits_keep_it() {
    // In still air under a sun straight above (the latch's slope (0, 0), light space's z the world's y), so a slide
    // across leaves every fresh fit's place along the light as it was: the fits' cull keeps the fresh maps while the
    // eye moves under a texel. A character stands 3 m behind the eye, whose disc the maps culled to the view draw.
    // At 256 texels a cascade, so a fit holds while the eye slides centimetres and a replay casts from an eye that
    // far from the frame's (which, for terrain, this scene doesn't tell apart: the module docs).
    let harnesses = [CasterCulling::Fit, CasterCulling::View].map(|cull| {
        let mut settings = culling(cull);
        settings.shadows.as_mut().expect("shadows").resolution = 256;
        let mut harness = nature_in(settings);
        harness.wind = sapphire_render::WindField::default();
        harness.sun_toward(Vec3::Y);
        let material = harness.material(&surface(-0.2), &[]);
        let mesh = harness.mesh(&cuboid(), material);
        let at = behind_at(0);
        let id = harness.add_mesh(mesh, character_box(at));
        harness.character(id, character_body(at), Some(at + Vec3::Y * 0.7));
        (harness, id, mesh)
    });
    let ids = harnesses.each_ref().map(|(_, id, mesh)| (*id, *mesh));
    let place = move |harness: &mut Harness, arm: usize, frame: usize| {
        let (id, mesh) = ids[arm];
        let at = behind_at(frame);
        if frame > 0 && behind_at(frame - 1) != at {
            harness.added.push(MeshInstance { id, mesh, transform: character_box(at) });
            harness.character(id, character_body(at), Some(at + Vec3::Y * 0.7));
        }
    };
    let readers: Vec<(Vec3, f32)> = (0..=20).map(|step| (behind_at(44 + step), 1.1)).collect();
    let compared = compare(harnesses.map(|(harness, ..)| harness), &creep(), 3, &|_| readers.clone(), &place);
    assert!(compared.read > 0);
    assert!(compared.replays > 0, "no kept map was drawn again for the region alone");
}

/// Where the trail creep's walker stands at frame `frame`: 3.2 m left of the still eye's line of sight, walking away
/// from 3 m in front of it at a tenth of a metre a frame (6 m/s, a run and no dash, which would cut a lane), through
/// the plants from about its 20th frame to its 70th, and on until its 80th, 11 m in front, then standing; set down
/// among the plants on its 200th, long after they came back to rest, and lifted back off on its 220th. A body set
/// down pushes at once, and on Mobile-Low its push goes the frame it leaves: the frames a signal a frame late, or one
/// that forgets the last frame that ran, would miss.
fn walker_at(frame: usize) -> Vec3 {
    let z = if (200..220).contains(&frame) { -13.5 } else { -9.0 - 0.1 * frame.min(80) as f32 };
    Vec3::new(-3.2, 0.9, z)
}

/// M6 S1g's review R15: grass's trail moves the plants its bodies push, which no kept map tracked, so a replay drew
/// the push as it was then, where the fits' cull kept a map drawn before it. The trail is tracked as the wind is: both
/// culls draw the fresh cascades again on every frame it moves a casting plant (`FieldCasters::trailed`), and keep
/// them once it has let go.
///
/// The creep's scene, the eye still, in still air under a sun straight above, with two rows of casting plants 1.8 m
/// tall 6 to 9 m in front of the eye and 2.5 to 3 m left, along which a character runs and on (its disc a reader,
/// part of it outside the view's hull, so the region of the receivers moves out of the one a culled map was culled to
/// as it runs), then stands, then is set down among the plants and lifted off again: the trail presses the plants,
/// refills to rest, and is still, the plants nearer the view in it the while. On the desktops' buffer, and Mobile-Low's
/// nearest bodies, whose push goes the frame the body leaves. (Behind the eye, as the creep's character stands, the
/// plants cast into no fresh cascade.)
#[test]
#[ignore = "needs a GPU"]
fn the_grass_trail_pushing_and_refilling_beside_a_still_eye_changes_no_texel_a_receiver_reads() {
    let phone = GrassTrailSettings { texels: 0, extent: 32, near_bodies: 4 };
    for (trail, pushing) in [(GrassTrailSettings::default(), 100), (phone, 40)] {
        let harnesses = [CasterCulling::Fit, CasterCulling::View].map(|cull| {
            let mut settings = culling(cull);
            settings.shadows.as_mut().expect("shadows").resolution = 256;
            settings.grass_trail = trail;
            let mut harness = nature_in(settings);
            // Foliage reads the trail, as a load declaring it builds it.
            harness
                .renderer
                .prewarm(&PipelineInventory { grass_trail: true, ..PipelineInventory::default() });
            // Rooted 5 cm into the rolling ground (the terrain tests' `raw`, a metre a sample from (-64, -64)), scaled
            // 2: the walker flattens the row at x = -3 and bends the one at -2.5.
            let ground = |x: f32, z: f32| 1.5 * ((x + 64.0) / 9.0).sin() * ((z + 64.0) / 11.0).cos();
            let plants: Vec<FieldInstance> = (0..14)
                .map(|index| {
                    let (x, z) = (if index < 7 { -3.0 } else { -2.5 }, -12.0 - 0.5 * (index % 7) as f32);
                    let yaw = (index * 37 % 256) as u8;
                    FieldInstance::new(Vec3::new(x, ground(x, z) - 0.05, z), yaw, 255, 0, 0)
                })
                .collect();
            let roots = |pick: fn(Vec3, Vec3) -> Vec3| {
                plants.iter().map(|plant| Vec3::from(plant.position)).reduce(pick).expect("plants")
            };
            let chunk = FieldChunk {
                kind: 0,
                roots_min: roots(Vec3::min),
                roots_max: roots(Vec3::max),
                instances: &plants,
                far: false,
            };
            harness.renderer.place_field_cell([1, 0], &[chunk]).expect("a cell");
            harness.wind = sapphire_render::WindField::default();
            harness.sun_toward(Vec3::Y);
            let material = harness.material(&surface(-0.2), &[]);
            let mesh = harness.mesh(&cuboid(), material);
            let at = walker_at(0);
            let id = harness.add_mesh(mesh, character_box(at));
            harness.character(id, character_body(at), Some(at + Vec3::Y * 0.7));
            (harness, id, mesh)
        });
        let ids = harnesses.each_ref().map(|(_, id, mesh)| (*id, *mesh));
        let place = move |harness: &mut Harness, arm: usize, frame: usize| {
            let (id, mesh) = ids[arm];
            let at = walker_at(frame);
            if frame > 0 && walker_at(frame - 1) != at {
                harness.added.push(MeshInstance { id, mesh, transform: character_box(at) });
                harness.character(id, character_body(at), Some(at + Vec3::Y * 0.7));
            }
        };
        let still = vec![Step::At(0.0, -6.0, 0.0); 330];
        let readers = |frame: usize| vec![(walker_at(frame), 1.1)];
        let compared = compare(harnesses.map(|(harness, ..)| harness), &still, 3, &readers, &place);
        assert!(compared.read > 0);
        assert!(compared.replays > 0, "{trail:?}: no kept map was drawn again for the region alone");
        assert!(
            compared.fit_draws >= pushing,
            "{trail:?}: the fits' cull drew the fresh cascades on {} frames as the trail moved the plants",
            compared.fit_draws
        );
        // The push moved the plants' shadows, and they stand back at rest.
        assert!(compared.fit_moved > 0, "{trail:?}: the trail moved no plant's shadow");
        assert!(compared.fit_back, "{trail:?}: the plants' shadows aren't back at rest");
    }
}

/// The pushed bush's root: beside the still eye's view, 5 m in front of it and 1.45 m outside its hull (seen from the
/// sun straight above), between the nature field's rows: its sphere, 0.85 m across the hull's side from its root, and
/// the region's twelve texels of cascade 0 (where the hull's sides are padded for the jitter too) miss the hull, and
/// the push lays its shadow 0.6 m past the sphere, into the texels cascade 0's receivers read.
const BUSH: Vec2 = Vec2::new(-3.43, -11.0);

/// Where the pushed bush's walker stands at frame `frame`: running past the bush's root, 0.35 m to its left (out of
/// reach of the flatten, which would lay the card under the rising ground), down the view at a tenth of a metre a
/// frame (6 m/s, a run's whole push, no dash), from 2.5 m before it (clear of the field's plants); lifted away behind
/// the eye on its 26th frame, level with the root, so the trail it leaves leans the bush toward the view, at most,
/// the frame its disc is gone.
fn bush_walker_at(frame: usize) -> Vec3 {
    let ground = |x: f32, z: f32| 1.5 * ((x + 64.0) / 9.0).sin() * ((z + 64.0) / 11.0).cos();
    let (x, z) = if frame <= 25 { (BUSH.x - 0.35, BUSH.y + 2.5 - 0.1 * frame as f32) } else { (-3.0, 30.0) };
    Vec3::new(x, ground(x, z) + 0.9, z)
}

/// M6 S1g's review r4: an entity's foliage the trail pushed past its bounding sphere could be left out of a cascade
/// culled to the view where the fits' cull draws it. Both culls grow the sphere of foliage rooted in the trail's
/// stirred ground by the push's reach (`grass_trail::trail_margin`), as the main view's culling does.
///
/// The creep's scene, the eye still, in still air under a sun straight above, with an entity's plant (a level card
/// 1.2 m up, scaled 2, taking the whole push) rooted beside the view, its sphere just outside the receivers' region;
/// a character runs down past it and is lifted away behind the eye, and the trail it left leans the bush toward the
/// view and lets it back up over a second, its shadow reaching into the texels the view's receivers read. Without the
/// growth the view's cull leaves it out of cascade 0 from the frame the character goes (a texel read differs on frame
/// 26). On the desktops' buffer, whose push outlasts the body (Mobile-Low's nearest bodies push only while the body
/// stands by, whose disc then holds the bush).
#[test]
#[ignore = "needs a GPU"]
fn an_entitys_bush_the_trail_lays_into_the_view_changes_no_texel_a_receiver_reads() {
    let harnesses = [CasterCulling::Fit, CasterCulling::View].map(|cull| {
        let mut settings = culling(cull);
        settings.shadows.as_mut().expect("shadows").resolution = 256;
        let mut harness = nature_in(settings);
        harness.renderer.prewarm(&PipelineInventory { grass_trail: true, ..PipelineInventory::default() });
        harness.wind = sapphire_render::WindField::default();
        harness.sun_toward(Vec3::Y);
        let ground = 1.5 * ((BUSH.x + 64.0) / 9.0).sin() * ((BUSH.y + 64.0) / 11.0).cos();
        let plant = level_crown(&mut harness);
        let root = Vec3::new(BUSH.x, ground - 0.05, BUSH.y);
        harness
            .add_mesh(plant, Mat4::from_scale_rotation_translation(Vec3::splat(2.0), Quat::IDENTITY, root));
        let material = harness.material(&surface(-0.2), &[]);
        let mesh = harness.mesh(&cuboid(), material);
        let at = bush_walker_at(0);
        let id = harness.add_mesh(mesh, character_box(at));
        harness.character(id, character_body(at), Some(at + Vec3::Y * 0.7));
        (harness, id, mesh)
    });
    let ids = harnesses.each_ref().map(|(_, id, mesh)| (*id, *mesh));
    let place = move |harness: &mut Harness, arm: usize, frame: usize| {
        let (id, mesh) = ids[arm];
        let at = bush_walker_at(frame);
        if frame > 0 && bush_walker_at(frame - 1) != at {
            harness.added.push(MeshInstance { id, mesh, transform: character_box(at) });
            harness.character(id, character_body(at), Some(at + Vec3::Y * 0.7));
        }
    };
    let still = vec![Step::At(0.0, -6.0, 0.0); 160];
    let readers = |frame: usize| vec![(bush_walker_at(frame), 1.1)];
    let compared = compare(harnesses.map(|(harness, ..)| harness), &still, 3, &readers, &place);
    assert!(compared.read > 0);
    assert!(
        compared.fit_draws >= 60,
        "the fits' cull drew the fresh cascades on {} frames",
        compared.fit_draws
    );
    assert!(compared.fit_moved > 0, "the trail moved no shadow");
    assert!(compared.fit_back, "the bush's shadow isn't back at rest");
}

#[test]
#[ignore = "needs a GPU"]
fn a_phone_culled_to_the_view_under_the_fields_cap_draws_what_the_fits_do() {
    let phone = |cull: CasterCulling| {
        let mut settings = culling(cull);
        let shadows = settings.shadows.as_mut().expect("shadows");
        (shadows.cascades, shadows.cached_cascades, shadows.filter) = (2, 1, ShadowFilter::Tent3);
        shadows.refit = CascadeRefit::Whole;
        settings.foliage_field = FieldSettings { max_draws: 1, ..settings.foliage_field };
        nature_in(settings)
    };
    let compared = compare(
        [CasterCulling::Fit, CasterCulling::View].map(phone),
        &script(),
        1,
        &|_| Vec::new(),
        &|_, _, _| {},
    );
    assert!(compared.read > 0);
    assert!(compared.over_cap > 0, "the field never went over its cap");
}
