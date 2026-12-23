//! A held cascade's refit drawn on two of its turns (M6 S1b, `CascadeRefit::Split`): two renderers holding their
//! last cascade walk the same street, one drawing each refit whole and one in halves. Wherever the two read a
//! cascade under the same fit their maps agree texel for texel, so the two halves make the map drawing it whole
//! makes; and where they don't, the split one reads a fit and a whole map the other read a frame or two before,
//! while its refit's second half waits, so no receiver ever reads a half-drawn map. Lost frames forget a refit:
//! a split renderer whose lost frame drew a refit's half fits that cascade again, where the whole one may hold the
//! fit it drew before, so the two part until both have refitted it.
//!
//! Balanced (M6 S1f, `CascadeRefit::Balanced`): the same walk over terrain, through a foliage field swaying in the
//! wind as the frames' time runs, the field's casting chunks and terrain's patches split between the halves too.
//! Wherever it reads a cascade under the whole renderer's fit, its map is the whole one's texel for texel, the field
//! as the first half's frame swayed it and terrain as it morphed then; split isn't, its second half drawing the whole
//! field at its own frame's wind.

use super::*;
use crate::foliage::{CARD, STILL, card_map, flat, mesh as foliage_mesh, square, stored};
use sapphire_assets::material::Wind as WindResponse;
use sapphire_assets::mesh::FoliageVertex;
use sapphire_render::{CascadeCache, CascadeRefit, FieldChunk, FieldInstance, FieldKind, Wind};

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

/// A plant of two cards, a trunk and a crown, the crown's top swaying and fluttering by 0.4 (the foliage tests'
/// swaying plant), its leaves cut out of their card.
fn swaying_plant(harness: &mut Harness) -> MeshHandle {
    let map = card_map(&harness.gpu, |u, v| if (u - 0.5).abs() + (v - 0.5).abs() < 0.45 { 1.0 } else { 0.0 });
    let response = WindResponse { sway: 0.4, flutter: 0.4, ..STILL };
    let leaves = harness.material(&flat(0.5, 0.5, response), &[(CARD, &map)]);
    let bark = harness.material(&flat(0.3, 0.0, response), &[(CARD, &map)]);
    let data = [(0.0, 0.0), (0.0, 0.0), (1.0, 0.0), (1.0, 0.4)].map(|(weight, phase)| {
        stored(FoliageVertex { sway: weight, bend: 0.0, flutter: weight, phase, gradient: 0.6, hang: 0.0 })
    });
    let across = Vec3::new(0.3, 0.0, 1.0).normalize();
    let trunk = square(Vec3::new(0.0, 0.25, 0.0), across, Vec3::Y.cross(across), 0.25);
    let crown = square(Vec3::new(0.0, 0.6, 0.0), Vec3::new(-0.2, 0.1, 1.0).normalize(), Vec3::X, 0.3);
    let mut plant = foliage_mesh(vec![trunk, crown], None);
    plant.streams = plant.streams.clone().with_foliage(&[data, data].concat());
    let bytes = plant.to_cooked().expect("cook");
    let plant = Mesh::read(&bytes).expect("a valid mesh");
    harness.renderer.upload_mesh(plant, &[bark, leaves]).expect("upload")
}

/// A plant of one card, level, 0.6 m over its root, its leaves cut out of it, whose vertices take the whole of grass's
/// trail's push (M6 S1g's pushed bush): a small sphere about a wide shadow, which the push carries farther than the
/// sphere reaches.
pub(super) fn level_crown(harness: &mut Harness) -> MeshHandle {
    let map = card_map(&harness.gpu, |u, v| if (u - 0.5).abs() + (v - 0.5).abs() < 0.45 { 1.0 } else { 0.0 });
    let leaves = harness.material(&flat(0.5, 0.5, STILL), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let mut plant = foliage_mesh(vec![square(Vec3::new(0.0, 0.6, 0.0), Vec3::Y, Vec3::X, 0.3)], None);
    plant.streams = plant.streams.clone().with_foliage(&[data; 4]);
    let bytes = plant.to_cooked().expect("cook");
    let plant = Mesh::read(&bytes).expect("a valid mesh");
    harness.renderer.upload_mesh(plant, &[leaves]).expect("upload")
}

/// [`street`] over the terrain tests' rolling ground in place of the flat one, in a steady wind, with a foliage
/// field of swaying plants that cast along the street out into the far cascades: twelve chunks of eight plants each,
/// scaled 2, so a refit's halves have chunks to share.
fn nature(refit: CascadeRefit) -> Harness {
    nature_in(refitting(refit))
}

/// [`nature`] drawn with `settings` (M6 S1g's walk takes it too).
pub(super) fn nature_in(settings: RenderSettings) -> Harness {
    let mut harness = Harness::new(settings);
    harness.renderer.set_terrain(Some(crate::terrain::terrain())).expect("terrain");
    for index in 0..18 {
        let size = Vec3::new(1.0, 2.0 + (index % 4) as f32, 1.0);
        let at = Vec3::new(-6.0 + (index % 3) as f32 * 6.0, size.y * 0.5, -4.0 - 5.0 * index as f32);
        harness.cuboid(at, size);
    }
    let plant = swaying_plant(&mut harness);
    let kind = FieldKind {
        mesh: plant,
        casts_shadows: true,
        ring_grass: false,
        impostor: None,
        vine: false,
        palettes: 0,
    };
    harness.renderer.set_field_kinds(&[kind]).expect("kinds");
    let chunks: Vec<Vec<FieldInstance>> = (0..12)
        .map(|chunk| {
            (0..8)
                .map(|plant| {
                    let at = Vec3::new(-9.0 + 2.5 * plant as f32, 0.0, -6.0 - 7.0 * chunk as f32);
                    FieldInstance::new(at, (plant * 37 % 256) as u8, 255, 0, 0)
                })
                .collect()
        })
        .collect();
    let placed: Vec<FieldChunk<'_>> = chunks
        .iter()
        .map(|plants| {
            let roots = plants.iter().map(|plant| Vec3::from(plant.position));
            let (low, high) = roots
                .fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(low, high), at| {
                    (low.min(at), high.max(at))
                });
            FieldChunk { kind: 0, roots_min: low, roots_max: high, instances: plants, far: false }
        })
        .collect();
    harness.renderer.place_field_cell([0, 0], &placed).expect("a cell");
    harness.wind = Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 }.into();
    harness.sun_toward(toward(35.0, 30.0));
    harness.camera = view_from(0.0);
    harness
}

#[test]
#[ignore = "needs a GPU"]
fn a_balanced_refit_draws_what_a_whole_one_does_with_the_field_swaying_and_terrain() {
    let [mut whole, mut split, mut balanced] =
        [CascadeRefit::Whole, CascadeRefit::Split, CascadeRefit::Balanced].map(nature);
    let (mut agreeing, mut split_differs) = ([0; 2], 0);
    // Each half's triangles over the walk, split and balanced: [first, second].
    let mut halves = [[0u64; 2]; 2];
    // Balanced second halves, and those that drew field chunks and terrain quarters through the held groups.
    let (mut seconds, mut held) = (0, 0);
    let steps = script();
    for (frame, step) in steps.iter().enumerate() {
        let time = frame as f64 / 60.0;
        if let Step::Lost(loss, x) = *step {
            for harness in [&mut whole, &mut split, &mut balanced] {
                (harness.camera, harness.time) = (view_from(x), time);
                harness.lose(loss);
            }
            continue;
        }
        let Step::Walk(x) = *step else { unreachable!() };
        let [(_, whole_maps), (split_frame, split_maps), (balanced_frame, balanced_maps)] =
            [&mut whole, &mut split, &mut balanced].map(|harness| {
                (harness.camera, harness.time) = (view_from(x), time);
                let frame = harness.render();
                (frame, harness.renderer.shadow_cascades())
            });
        for (at, frame) in [&split_frame, &balanced_frame].into_iter().enumerate() {
            let (passes, masks) = (&frame.stats.passes, frame.stats.shadows.refit_masks);
            let (field, terrain) = (&frame.stats.foliage_field, &frame.stats.terrain);
            let through_held = (field.held_caster_draws, terrain.held_quarters);
            if at == 1 && masks[1] != 0 {
                seconds += 1;
                held += usize::from(through_held.0 > 0 && through_held.1 > 0);
            } else {
                assert_eq!(through_held, (0, 0), "{step:?}: only a balanced second half draws held");
            }
            for (half, mask) in masks.into_iter().enumerate() {
                let drawing =
                    passes.cascades.iter().enumerate().filter(|(index, _)| mask & (1 << index) != 0);
                halves[at][half] += drawing.map(|(_, cascade)| cascade.triangles).sum::<u64>();
            }
        }
        let same = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
        for (at, maps) in [&split_maps, &balanced_maps].into_iter().enumerate() {
            // Under the same fit, the maps agree; under another, the split renderers read an old fit and map while a
            // refit's second half waits (the split test's).
            for (index, ((fit, map), (other_fit, other_map))) in whole_maps.iter().zip(maps).enumerate() {
                if fit != other_fit {
                    continue;
                }
                agreeing[at] += 1;
                if at == 1 {
                    assert!(
                        same(map, other_map),
                        "frame {frame} ({step:?}), cascade {index}: the maps differ"
                    );
                } else if !same(map, other_map) {
                    split_differs += 1;
                }
            }
        }
    }
    assert!(agreeing[1] >= 200, "{} cascades read under the same fit, balanced", agreeing[1]);
    // The held groups are what the exactness rests on: the second halves draw their shares through them.
    assert!(
        seconds >= 8 && held == seconds,
        "{held} of {seconds} balanced second halves drew field and terrain held"
    );
    assert!(split_differs > 0, "split's second half sways the field at its own frame: no map differs");
    let [split_halves, balanced_halves] = halves;
    assert!(balanced_halves.iter().all(|&triangles| triangles > 0), "balanced halves: {balanced_halves:?}");
    // Split, the second half draws the field and terrain whole; balanced, each about half of the two together.
    let share = |[first, second]: [u64; 2]| second as f64 / (first + second) as f64;
    assert!(
        share(split_halves) > share(balanced_halves),
        "split {split_halves:?}, balanced {balanced_halves:?}"
    );
    assert!(
        (0.3..=0.7).contains(&share(balanced_halves)),
        "balanced {balanced_halves:?}: the second half's share {}",
        share(balanced_halves)
    );
}
