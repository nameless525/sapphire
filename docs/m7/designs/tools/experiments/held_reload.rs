// Append to crates/sapphire_body_pose/src/graph/tests.rs in a disposable copy of
// a73ae4fcc6ec799488fe037bdacd6dceb476742e. From that workspace run
// cargo +1.99.0 test --locked --offline -p sapphire_body_pose --lib held_reload -- --nocapture
// The assertions reproduce M6 behavior before any further evaluate. No Stage or GPU timing.
#[cfg(not(standalone_test))]
#[test]
fn held_reload_before_the_next_evaluation() {
    use crate::ik::{TwoBone, TwoBoneGoal, two_bone};
    use sapphire_assets::mesh::SkinBind;
    use sapphire_math::{Affine3A, Mat4};

    let f = fixture();
    let source = f.source();
    let binds = [SPINE, ARM, HAND].map(|joint| SkinBind {
        joint,
        inverse_bind_matrix: Mat4::from(f.pose().model()[joint as usize].inverse()).to_cols_array_2d(),
    });
    let player = || {
        let pose = CharacterPose::new(f.skeleton(), &binds, &[], vec![0.0, 0.0, 0.25])
            .with_morph_names(vec!["smile".into(), "blink".into(), "rest".into()]);
        GraphPlayer::new(f.bind(&f.graph(&plain())), pose, 11)
    };
    let packet = |p: &GraphPlayer| {
        let mut palette = [Affine3A::IDENTITY; 3];
        p.pose().write_palette(&mut palette);
        (palette, p.pose().weights().to_vec())
    };

    let mut old = player();
    let rest = packet(&old);
    assert!(old.evaluate(&in_move(30.0, JAB, 1, 30.0), source.as_slice(), 0));
    old.finish();
    let graph = packet(&old);
    assert_ne!(graph.0, rest.0);
    assert!(graph.1[2] > 0.0);
    let chain = TwoBone { root: SPINE as usize, mid: ARM as usize, end: HAND as usize };
    let goal =
        TwoBoneGoal { target: Vec3::new(0.4, 1.4, 0.2), pole: None, hint: Vec3::Y, soften: 1.0, weight: 1.0 };
    assert!(two_bone(&mut old.pose_mut().solving(), chain, &goal) < 0.0001);
    old.pose_mut().weights_mut().copy_from_slice(&[0.0, 0.75, 0.0]);
    old.finish();
    let held = packet(&old);
    assert_ne!(held.0, graph.0);
    assert_ne!(held.0, rest.0);

    let mut new = player();
    assert!(new.pose().compatible_with(old.pose()));
    new.continue_from(&old);
    assert_eq!(new.output.joints, old.output.joints);
    assert_eq!(new.output.weights, old.output.weights);
    let immediate = packet(&new);
    assert_eq!(immediate, rest);
    assert_ne!(immediate.0, held.0);
    assert_ne!(immediate.1, held.1);
    println!("immediate palette == rest, weights {:?} -> {:?}", held.1, immediate.1);

    // Isolate the repair on a staged presentation pose. Same fixture
    // skeleton and empty constraint set. Change bind order, one inverse
    // bind and morph order. No evaluation, solver or second FK pass.
    let mut reordered = binds.clone();
    reordered.rotate_left(1);
    reordered[0].inverse_bind_matrix[3][0] += 0.01;
    let mut staged = CharacterPose::new(f.skeleton(), &reordered, &[], vec![0.25, 0.0, 0.0])
        .with_morph_names(vec!["rest".into(), "smile".into(), "blink".into()]);
    let source = old.pose();
    assert!(!staged.compatible_with(source)); // no index-only continuation
    let layout = source.joint_layout();
    let protected: Arc<[bool]> = vec![false; source.joint_count()].into();
    let weights = [2, 0, 1].map(|i| source.weights()[i]);
    for (dst, src) in [2, 0, 1].into_iter().enumerate() {
        assert_eq!(staged.morph_names().unwrap()[dst], source.morph_names().unwrap()[src]);
        assert_eq!(staged.rest_weights()[dst].to_bits(), source.rest_weights()[src].to_bits());
    }
    // Matching lengths alone cannot authorize either transfer.
    assert!(!staged.adopt_body_sample(&layout, &protected, source.locals(), source.model(), &weights));
    assert!(staged.bind_body_layout(&layout));
    assert!(!staged.adopt_body_sample(&layout, &protected, source.locals(), source.model(), &weights[..2]));
    assert_eq!(staged.weights(), staged.rest_weights());
    assert!(staged.adopt_body_sample(&layout, &protected, source.locals(), source.model(), &weights));
    let mut palette = [Affine3A::IDENTITY; 3];
    staged.write_palette(&mut palette);
    let bits = |m: Affine3A| m.to_cols_array().map(f32::to_bits);
    for (row, bind) in palette.into_iter().zip(&reordered) {
        let inverse = Affine3A::from_mat4(Mat4::from_cols_array_2d(&bind.inverse_bind_matrix));
        assert_eq!(bits(row), bits(source.model()[bind.joint as usize] * inverse));
    }
    assert_ne!(bits(palette[0]), bits(held.0[1]));
    assert_eq!(bits(palette[1]), bits(held.0[2]));
    assert_eq!(bits(palette[2]), bits(held.0[0]));
    assert_eq!(staged.weights().iter().copied().map(f32::to_bits).collect::<Vec<_>>(),
               [0.0, 0.0, 0.75].map(f32::to_bits));
    assert_eq!(packet(&old), held);
    println!("staged replacement matched all 36 palette words and 3 morph words");
}

// Optional CPU membership timing. Use the same command as above, adding
// --ignored after --. No ECS, producer, palette copies, renderer or GPU.
#[test]
#[ignore = "manual CPU timing"]
fn held_reload_lookup() {
    use std::hint::black_box;
    use std::time::Instant;

    #[repr(C)]
    #[derive(PartialEq, Eq, PartialOrd, Ord, Copy, Clone)]
    struct Key {
        index: u32,
        generation: u64,
    }
    const _: () = assert!(size_of::<Key>() == 16);

    #[inline]
    fn splitmix64(mut x: u64) -> u64 {
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    impl Key {
        // Bijective SplitMix64 hash eliminates systematic cancellation when
        // generation == (index << 32).
        #[inline]
        fn bucket(self) -> usize {
            let h = splitmix64(self.generation.wrapping_add(0x9e37_79b9_7f4a_7c15))
                ^ splitmix64(u64::from(self.index).wrapping_mul(0x94d0_49bb_1331_11eb));
            (splitmix64(h) >> 56) as usize
        }
    }

    // The source keys remain in the pinned 64-key buffer. Zero means empty.
    // Guard against unsorted keys (falling back to linear scan
    // instead of returning binary_search false negatives) and widen `slots` from u8 to
    // u16 so `keys.len() >= 255` never truncates `(i + 1)` to the empty sentinel `0`!
    fn scan<const MODE: usize>(keys: &[Key], proxies: &[(Key, bool)], out: &mut [u32]) -> usize {
        // Guard empty key slice before indexing keys[0] / keys[len - 1].
        if keys.is_empty() {
            let mut count = 0;
            for (i, &(_, dirty)) in proxies.iter().enumerate() {
                if dirty {
                    out[count] = i as u32;
                    count += 1;
                }
            }
            return count;
        }
        let sorted = keys.windows(2).all(|w| w[0] <= w[1]);
        if (MODE == 1 || MODE == 3) && !sorted {
            return scan::<0>(keys, proxies, out);
        }
        let mut slots = [0u16; 256];
        if MODE == 2 {
            if keys.len() <= 1 {
                return scan::<0>(keys, proxies, out);
            }
            if keys.len() > 192 {
                return if sorted {
                    scan::<1>(keys, proxies, out)
                } else {
                    scan::<0>(keys, proxies, out)
                };
            }
            for (i, key) in keys.iter().enumerate() {
                let mut b = key.bucket();
                let mut collisions = 0;
                while slots[b] != 0 {
                    collisions += 1;
                    if collisions == 8 {
                        return if sorted {
                            scan::<1>(keys, proxies, out)
                        } else {
                            scan::<0>(keys, proxies, out)
                        };
                    }
                    b = (b + 1) & 255;
                }
                slots[b] = (i + 1) as u16;
            }
        }
        let mut count = 0;
        let (first, last) = (keys[0], keys[keys.len() - 1]);
        for (i, &(key, dirty)) in proxies.iter().enumerate() {
            let send = dirty || match MODE {
                0 => keys.contains(&key),
                3 if key == first => true,
                3 if key < first || key > last => false,
                1 | 3 => keys.binary_search(&key).is_ok(),
                _ => {
                    let mut b = key.bucket();
                    let mut probes = 0;
                    loop {
                        let slot = slots[b] as usize;
                        if slot == 0 { break false; }
                        if keys[slot - 1] == key { break true; }
                        probes += 1;
                        if probes == 8 {
                            break if sorted {
                                keys.binary_search(&key).is_ok()
                            } else {
                                keys.contains(&key)
                            };
                        }
                        b = (b + 1) & 255;
                    }
                }
            };
            if send {
                out[count] = i as u32;
                count += 1;
            }
        }
        count
    }

    // Regression check: empty keys, unsorted keys, and >=255 keys (u16 slots).
    {
        let sample_proxies = [
            (Key { index: 0, generation: 1 }, false),
            (Key { index: 1, generation: 2 }, true),
            (Key { index: 2, generation: 3 }, false),
        ];
        let mut empty_out = [u32::MAX; 3];
        for method in [scan::<0>, scan::<1>, scan::<2>, scan::<3>] {
            let n = method(&[], &sample_proxies, &mut empty_out);
            assert_eq!(&empty_out[..n], &[1]);
        }

        // Unsorted keys MUST NOT drop matches in MODE 1/2/3.
        let unsorted_keys = [
            Key { index: 40, generation: 1 },
            Key { index: 10, generation: 1 },
            Key { index: 30, generation: 1 },
            Key { index: 20, generation: 1 },
        ];
        let unsorted_proxies = [
            (Key { index: 10, generation: 1 }, false),
            (Key { index: 25, generation: 1 }, false),
            (Key { index: 40, generation: 1 }, false),
            (Key { index: 20, generation: 1 }, false),
        ];
        let mut u_out = [u32::MAX; 4];
        for method in [scan::<0>, scan::<1>, scan::<2>, scan::<3>] {
            let n = method(&unsorted_keys, &unsorted_proxies, &mut u_out);
            assert_eq!(&u_out[..n], &[0, 2, 3]);
        }

        // >=255 keys (index 255 previously truncated `(255 + 1) as u8 == 0`) MUST match in all modes!
        let many_keys: Vec<Key> = (0..260u32)
            .map(|i| Key { index: i, generation: 1 })
            .collect();
        let many_proxies = [
            (Key { index: 0, generation: 1 }, false),
            (Key { index: 255, generation: 1 }, false),
            (Key { index: 259, generation: 1 }, false),
            (Key { index: 999, generation: 1 }, false),
        ];
        let mut m_out = [u32::MAX; 4];
        for method in [scan::<0>, scan::<1>, scan::<2>, scan::<3>] {
            let n = method(&many_keys, &many_proxies, &mut m_out);
            assert_eq!(&m_out[..n], &[0, 1, 2]);
        }
    }

    for (n, k, dirty, mode) in [(60, 1, false, "plain"), (60, 64, false, "plain"),
                               (5000, 64, false, "plain"), (5000, 64, true, "plain"),
                               (5000, 64, false, "collision"), (5000, 64, false, "mixed"),
                               (5000, 64, false, "shared"), (5000, 64, false, "spread")] {
        let key = |i: usize| Key {
            index: i as u32,
            // Deliberate collision: the rotated generation cancels the index.
            generation: if mode == "collision" { (i as u64) << 32 } else { 1 << 32 },
        };
        let stride = if mode == "spread" || mode == "collision" { 79 } else { 1 };
        let keys: Vec<_> = (0..k).map(|i| key(i * stride)).collect();
        let proxies: Vec<_> = (0..n).map(|i| match mode {
            "mixed" => {
                let mut mesh = key(i * 103 % 257);
                if i % 5 == 0 { mesh.generation += 1 << 32; }
                (mesh, i % 8 == 0)
            }
            "shared" => (key(0), false),
            _ => (key(i), dirty),
        }).collect();
        let mut output = vec![0; n];
        let methods = [scan::<0>, scan::<1>, scan::<3>, scan::<2>];
        let expected: Vec<_> = proxies.iter().enumerate().filter_map(|(i, &(mesh, changed))| {
            let index = mesh.index as usize;
            (changed || (index < k * stride && index % stride == 0 && mesh == key(index)))
                .then_some(i as u32)
        }).collect();
        let mut samples = [[0u128; 9]; 4];
        let repeats = 200_000 / n;
        for round in 0..10 {
            for j in 0..4 {
                let m = (round + j) % 4;
                output.fill(u32::MAX);
                let got = methods[m](&keys, &proxies, &mut output);
                assert_eq!(&output[..got], &expected);
                let start = Instant::now();
                for _ in 0..repeats {
                    let count = methods[m](black_box(&keys), black_box(&proxies), &mut output);
                    black_box(&output[..count]);
                }
                if round != 0 {
                    samples[m][round - 1] = start.elapsed().as_nanos() / repeats as u128;
                }
            }
        }
        let ns = samples.map(|mut times| { times.sort_unstable(); times[4] });
        println!("{n} proxies {k} keys dirty={dirty} {mode} linear/sorted/range/index ns {ns:?}");
    }
}
