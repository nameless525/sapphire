//! A held cascade's refit drawn on two of its turns (M6 S1b, `CascadeRefit::Split`): two renderers holding their
//! last cascade walk the same street, one drawing each refit whole and one in halves. Wherever the two read a
//! cascade under the same fit their maps agree texel for texel, so the two halves make the map drawing it whole
//! makes; and where they don't, the split one reads a fit and a whole map the other read a frame or two before,
//! while its refit's second half waits, so no receiver ever reads a half-drawn map. Lost frames forget a refit:
//! a split renderer whose lost frame drew a refit's half fits that cascade again, where the whole one may hold the
//! fit it drew before, so the two part until both have refitted it.

use super::*;
use sapphire_render::{CascadeCache, CascadeRefit};

/// Desktop-High's cascades at 1024, the last one held, its refits drawn as `refit` says, without spots. One held
/// cascade, so a split refit never waits for another's half and both renderers refit it on the same frames (the
/// plan's unit tests hold the waits).
fn refitting(refit: CascadeRefit) -> RenderSettings {
    let shadows = ShadowSettings {
        resolution: 1024,
        spots: 0,
        cached_cascades: 1,
        cache: CascadeCache::Held,
        refit,
        ..ShadowSettings::default()
    };
    RenderSettings { shadows: Some(shadows), ..RenderSettings::default() }
}

/// A ground and a street of boxes out into the far cascades, under a low sun, seen from `x` across.
fn street(refit: CascadeRefit) -> Harness {
    let mut harness = Harness::new(refitting(refit));
    harness.ground();
    for index in 0..18 {
        let size = Vec3::new(1.0, 2.0 + (index % 4) as f32, 1.0);
        let at = Vec3::new(-6.0 + (index % 3) as f32 * 6.0, size.y * 0.5, -4.0 - 5.0 * index as f32);
        harness.cuboid(at, size);
    }
    harness.sun_toward(toward(35.0, 30.0));
    harness.camera = view_from(0.0);
    harness
}

fn view_from(x: f32) -> CameraData {
    looking(Vec3::new(x, 2.0, 6.0), Vec3::new(x, 1.0, -20.0))
}

/// One frame of the walk: the view `x` across, or a frame lost there.
#[derive(Clone, Copy, Debug)]
enum Step {
    Walk(f32),
    Lost(Loss, f32),
}

fn script() -> Vec<Step> {
    let mut steps: Vec<Step> = (0..80).map(|frame| Step::Walk(0.5 * frame as f32)).collect();
    steps.insert(43, Step::Lost(Loss::Dropped, 21.4));
    // Then a jump past a quarter of any cascade's radius, which both draw whole, and still: every cascade under
    // the view's fit, both alike, a lost frame's parting healed.
    steps.extend([Step::Walk(100.0); 4]);
    steps
}

#[test]
#[ignore = "needs a GPU"]
fn a_split_refit_draws_what_a_whole_one_does_and_no_receiver_reads_half_a_map() {
    let (mut whole, mut split) = (street(CascadeRefit::Whole), street(CascadeRefit::Split));
    // The whole renderer's cascades, the last few frames since a lost one, newest last.
    let mut recent: Vec<Vec<([f32; 8], Vec<f32>)>> = Vec::new();
    let (mut halves, mut trailing, mut agreeing) = (0, 0, 0);
    // Per cascade: parted by a lost frame, until the two read it under the same fit again.
    let (mut parted, mut lost) = ([false; 8], false);
    let steps = script();
    for (frame, step) in steps.iter().enumerate() {
        if let Step::Lost(loss, x) = *step {
            for harness in [&mut whole, &mut split] {
                harness.camera = view_from(x);
                harness.lose(loss);
            }
            recent.clear();
            lost = true;
            continue;
        }
        let Step::Walk(x) = *step else { unreachable!() };
        let [(whole_frame, whole_maps), (split_frame, split_maps)] =
            [&mut whole, &mut split].map(|harness| {
                harness.camera = view_from(x);
                let frame = harness.render();
                (frame, harness.renderer.shadow_cascades())
            });
        assert_eq!(whole_frame.stats.shadows.refit_halves, 0, "frame {frame}: whole draws no halves");
        halves += split_frame.stats.shadows.refit_halves;
        let same = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
        let mut agree = true;
        for (index, ((fit, map), (split_fit, split_map))) in whole_maps.iter().zip(&split_maps).enumerate() {
            if fit == split_fit {
                parted[index] = false;
                assert!(same(map, split_map), "frame {frame} ({step:?}), cascade {index}: the maps differ");
                continue;
            }
            agree = false;
            assert_eq!(index, 3, "frame {frame}: cascade {index} isn't held");
            if lost || parted[index] {
                parted[index] = true;
                continue;
            }
            trailing += 1;
            // The split one still reads a fit the whole one read a frame or two before, and its whole map.
            let before = recent.iter().rev().map(|maps| &maps[index]).find(|(fit, _)| fit == split_fit);
            let (_, before_map) =
                before.unwrap_or_else(|| panic!("frame {frame}, cascade {index}: an old fit"));
            assert!(same(split_map, before_map), "frame {frame}, cascade {index}: the old map, whole");
        }
        if agree {
            agreeing += 1;
            assert_eq!(differing(&whole_frame, &split_frame), 0, "frame {frame} ({step:?}): pixels differ");
        }
        recent.push(whole_maps);
        if recent.len() > 4 {
            recent.remove(0);
        }
        lost = false;
    }
    assert_eq!(parted, [false; 8], "the still frames end with every cascade under the same fit");
    assert!(halves >= 20, "{halves} halves drawn");
    assert!(trailing >= 15, "{trailing} cascades a frame behind");
    assert!(agreeing >= 40, "{agreeing} of {} frames agree whole", steps.len() - 1);
}
