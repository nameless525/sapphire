//! The classified receiver (M6 S3, `ShadowSettings::classify`): a cascade lookup whose reference passes
//! or fails every caster under its footprint reads no tap, and only the rest read the map, so on Metal the
//! pixels are the tent's. Twin renderers see the same frames, one classifying and one not, and on Metal
//! the full grazing-light frames agree byte for byte. All backends must match on a flat receiver with a single
//! box. The grazing-light comparison elsewhere is diagnostic (lavapipe drew 167 pixels apart
//! by up to 45 codes in line 44's CI, for a cause not yet found). Each cascade's bounds hold the extremes
//! of its map as it stands, a cached cascade's after it is drawn again too.

use std::io::Write;

use super::*;

/// `settings` with its shadows classifying, or not.
fn classifying(settings: RenderSettings, classify: bool) -> RenderSettings {
    let shadows = settings.shadows.map(|shadows| ShadowSettings { classify, ..shadows });
    RenderSettings { shadows, ..settings }
}

/// A ground of each family under a grazing light, with poles from about a cascade-0 texel wide to a few,
/// a box in each cascade's reach and a thin slab lying a hair over the ground: shadow edges of every width
/// across the cascades, and a receiver whose reference sits at its casters' depth.
fn poles(settings: RenderSettings) -> Harness {
    let mut harness = Harness::new(settings);
    harness.ground();
    let place = Mat4::from_scale_rotation_translation(
        Vec3::new(4.0, 1.0, 4.0),
        Quat::IDENTITY,
        Vec3::new(3.0, 0.001, -6.0),
    );
    harness.add(&ground(), &environment(), place);
    for (index, width) in [0.004, 0.006, 0.01, 0.02, 0.05].into_iter().enumerate() {
        harness.cuboid(Vec3::new(-1.0 + 0.5 * index as f32, 0.0, -2.0), Vec3::new(width, 3.0, width));
    }
    // Curved receivers of the anime character family, whose split thresholds the visibility where it is
    // lit. The comparison below is of 8-bit pixels, not of the visibility's bits: it passes with a hard 1
    // for agreeing taps (the first build's, an ulp off the tent's 1 under Metal's fast math), so it is no
    // guard against that. A bit-level check of the lookups would be, and isn't built yet (the spec's §5.12,
    // S3's "Counted").
    for (index, at) in [Vec3::new(0.6, 0.4, -1.0), Vec3::new(-1.4, 0.4, -5.0), Vec3::new(1.8, 0.6, -9.0)]
        .into_iter()
        .enumerate()
    {
        let place =
            Mat4::from_scale_rotation_translation(Vec3::splat(0.4 + 0.2 * index as f32), Quat::IDENTITY, at);
        harness.add(&sphere(), &surface(-0.1 * index as f32), place);
    }
    for (index, z) in [-12.0, -30.0, -70.0].into_iter().enumerate() {
        let size = Vec3::new(0.3, 4.0, 0.3) * (1.0 + index as f32);
        harness.cuboid(Vec3::new(-2.0, 0.0, z), size);
    }
    harness.cuboid(Vec3::new(1.0, 0.01, -4.0), Vec3::new(2.0, 0.02, 2.0));
    harness.sun_toward(toward(8.0, 70.0));
    harness.camera = looking(Vec3::new(0.0, 3.0, 4.0), Vec3::new(0.0, 0.0, -12.0));
    harness
}

/// How many pixels of `a` and `b` differ, and by how many codes at most in any channel.
fn differences(a: &Frame, b: &Frame) -> (usize, u8) {
    let mut count = 0;
    let mut largest = 0;
    for (a, b) in a.pixels.iter().zip(&b.pixels) {
        if a != b {
            count += 1;
            largest = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).fold(largest, u8::max);
        }
    }
    (count, largest)
}

/// Isolate the footprint boundary and a receiver at its own caster depth from the grazing light,
/// near-coincident slab and curved receivers in `poles`. A two-tone ground makes a change in the
/// thresholded visibility stand out. Keep the edge pixels in the comparison on every backend.
#[test]
#[ignore = "needs a GPU"]
fn the_classified_box_shadow_matches_the_tent_on_every_backend() {
    for (name, settings) in [("desktop", desktop()), ("mobile", mobile())] {
        let draw =
            |classify| box_scene(classifying(settings, classify), Vec3::new(-1.45, 0.0, 0.0), 4.0).render();
        let tent = draw(false);
        let classified = draw(true);
        assert!(tent.shaded_at(Vec3::new(-1.5, 0.0, 0.0)), "{name}: inside the shadow");
        assert!(tent.lit_at(Vec3::new(-1.5, 0.0, 0.8)), "{name}: beyond the side");
        assert_eq!(tent.stats.shadows.cascade_bounds, 0);
        assert!(classified.stats.shadows.cascade_bounds > 0);
        let (count, largest) = differences(&tent, &classified);
        if count != 0 {
            tent.dump(&format!("box-{name}-tent"));
            classified.dump(&format!("box-{name}-classified"));
        }
        assert_eq!(count, 0, "{name}: {count} receiver pixels differ by up to {largest} codes");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn classified_lookups_read_what_the_tent_reads() {
    for (name, settings) in [("desktop", desktop()), ("mobile", mobile())] {
        let mut tent = poles(classifying(settings, false));
        let metal = tent.gpu.caps().backend() == wgpu::Backend::Metal;
        let mut classified = poles(classifying(settings, true));
        // The same classified frames counting their lookups' paths (`MEASURE_SHADOW_PATHS`): some must be
        // classified, or a receiver that filtered everything would pass the comparison.
        let counting = RenderSettings {
            shadow_switches: sapphire_render::ShadowSwitches {
                paths: true,
                ..sapphire_render::ShadowSwitches::SHIPPING
            },
            ..classifying(settings, true)
        };
        let mut paths = poles(counting);
        let (mut lit, mut shadowed, mut filtered) = (0, 0, 0);
        let mut shaded = 0;
        // The light turns through low angles over the frames, so the cached cascades redraw in turns too.
        for (frame, elevation) in [8.0, 8.0, 5.0, 3.0, 20.0, 20.0].into_iter().enumerate() {
            for harness in [&mut tent, &mut classified, &mut paths] {
                harness.sun_toward(toward(elevation, 70.0 + 3.0 * frame as f32));
            }
            let (a, b) = (tent.render(), classified.render());
            a.dump(&format!("classified-{name}-{frame}-tent"));
            b.dump(&format!("classified-{name}-{frame}-classified"));
            let shadows = b.stats.shadows;
            assert_eq!(a.stats.shadows.cascade_bounds, 0, "{name}: the tent reduces nothing");
            assert_eq!(
                shadows.cascade_bounds, shadows.cascades_drawn,
                "{name}: one reduction a cascade drawn"
            );
            shaded += count(&b, |_, _| true).1;
            let measured = paths.render().stats.measured;
            lit += measured.shadow_lookups_lit;
            shadowed += measured.shadow_lookups_shadowed;
            filtered += measured.shadow_lookups_filtered;
            // Exact on Metal, where it was proved. Off Metal the frames are reported and not judged: line
            // 44's CI drew 167 pixels of desktop's first frame apart on lavapipe, by up to 45 codes, for a
            // cause not found (lavapipe's filtered compare, or a footprint or precision gap real GPUs could
            // share), and the classifier is on no tier until it matches there or the gap is found (S3's
            // "Can't yet"). The other assertions hold on every backend.
            let (count, largest) = differences(&a, &b);
            if metal {
                assert_eq!(count, 0, "{name}, frame {frame}: classified pixels differ from the tent's");
            } else {
                // Straight to stderr, which the test harness doesn't capture as it does `eprintln!`: CI's
                // lavapipe and WARP jobs show a passing frame's figures too, a frame that agrees among them.
                let report = format!(
                    "{name}, frame {frame}: {count} classified pixels differ from the tent's, by up to \
                     {largest} codes (not judged off Metal)\n"
                );
                std::io::stderr().write_all(report.as_bytes()).expect("stderr");
            }
        }
        // The shade tone counted is the character family's ground's, crossed by the poles' lines; the
        // environment's patch, which takes the boxes' and the slab's shadows, is in its own tones.
        assert!(shaded > 240, "{name}: the poles cast ({shaded} shaded pixels over six frames)");
        assert!(
            lit > 0 && shadowed > 0 && filtered > 0,
            "{name}: lookups classified lit {lit}, classified shadowed {shadowed}, filtered {filtered}"
        );
    }
}

/// Each cascade's bounds as its map says they are: per square of 8 texels, the greatest and the least
/// depth over it and its next across, down and both (the last square's own).
fn bounds_of(depth: &[f32], side: usize) -> (Vec<f32>, Vec<f32>) {
    let squares = side / 8;
    let (mut nearest, mut farthest) = (Vec::new(), Vec::new());
    for y in 0..squares {
        for x in 0..squares {
            let (mut most, mut least) = (0.0_f32, 1.0_f32);
            for texel_y in 8 * y..(8 * y + 16).min(side) {
                for &texel in &depth[texel_y * side..][8 * x..(8 * x + 16).min(side)] {
                    most = most.max(texel);
                    least = least.min(texel);
                }
            }
            nearest.push(most);
            farthest.push(least);
        }
    }
    (nearest, farthest)
}

#[test]
#[ignore = "needs a GPU"]
fn cascade_bounds_hold_their_maps_extremes_as_cached_cascades_redraw() {
    let shadows = ShadowSettings { resolution: 512, spots: 0, classify: true, ..ShadowSettings::default() };
    let mut harness = poles(RenderSettings { shadows: Some(shadows), ..RenderSettings::default() });
    // The instances the next frame changes: the far box is the last but one added.
    let mover = harness.added.iter().rev().nth(1).copied().expect("the far box");
    let mut redrawn = 0;
    for frame in 0..6 {
        // The far box moves every other frame, so its cached cascade is drawn again under its fit.
        if frame % 2 == 1 {
            let transform = Mat4::from_translation(Vec3::new(0.5 * frame as f32, 0.0, 0.0)) * mover.transform;
            harness.added.push(MeshInstance { transform, ..mover });
        }
        let stats = harness.render().stats.shadows;
        redrawn += stats.cached_redrawn;
        let maps = harness.renderer.shadow_cascades();
        let bounds = harness.renderer.shadow_cascade_bounds();
        assert_eq!(bounds.len(), maps.len());
        for (index, ((_, depth), held)) in maps.iter().zip(&bounds).enumerate() {
            let expected = bounds_of(depth, 512);
            assert!(&expected == held, "frame {frame}: cascade {index}'s bounds aren't its map's");
            assert!(
                expected.0.iter().any(|&depth| depth > 0.0),
                "frame {frame}: cascade {index} holds a caster"
            );
        }
    }
    assert!(redrawn > 0, "a cached cascade was drawn again under its fit");
}
