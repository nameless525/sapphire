use super::*;
use crate::{Joint, JointTransform, Skeleton};

#[test]
fn nearest_winding_and_cached_patch_have_bounded_continuity() {
    let positions = [
        Vec3::new(-0.1, -0.1, 0.0),
        Vec3::new(0.1, -0.1, 0.0),
        Vec3::new(0.0, 0.1, 0.0),
        Vec3::new(-0.1, -0.1, 0.003),
        Vec3::new(0.1, -0.1, 0.003),
        Vec3::new(0.0, 0.1, 0.003),
    ];
    let mut patches = [
        Patch { vertices: [0, 1, 2], rest_center: Vec3::ZERO, source: [0, 1, 2], zone: Zone::Tee },
        Patch { vertices: [3, 4, 5], rest_center: Vec3::Z * 0.003, source: [3, 4, 5], zone: Zone::Tee },
    ];
    let mut nodes = Vec::new();
    layout(&mut patches, 0, &mut nodes);
    let mut field = Field::new(patches.len(), nodes.len());
    field.refit(&nodes, &patches, &positions, &[]);
    let (contact, cached) = field.contact(&nodes, None, Vec3::Z * 0.001, None);
    assert_eq!(cached, Some(0));
    assert!((contact.depth - 0.005).abs() < 1.0e-7);
    assert_eq!(contact.normal, Vec3::Z);
    assert_eq!(field.contact(&nodes, None, Vec3::Z * 0.002, cached).1, Some(0));
    assert_eq!(field.contact(&nodes, None, Vec3::Z * 0.003, cached).1, Some(1));
    assert_eq!(field.contact(&nodes, None, Vec3::Z * 0.04, cached).1, None);
}

#[test]
fn a_ribbon_vertex_matches_the_same_influences_with_triangle_padding() {
    let parts: [SamplePart; 4] = std::array::from_fn(|i| SamplePart {
        affected: [None, Some(2), Some(3), Some(3)][i],
        joint: 0,
        local: Vec3::new(0.012 * i as f32, -0.43, 0.013),
        weight: [0.1, 0.2, 0.3, 0.4][i],
    });
    let vertex = Sample { source: [0; 3], parts };
    let mut padded = Sample { source: vertex.source, parts: [SamplePart::default(); 12] };
    padded.parts[..4].copy_from_slice(&parts);
    let links = place_links(
        &[Link { pivot: Vec3::NEG_Y * 0.3, parent: Quat::IDENTITY }; LINKS],
        [Vec3::Z * 0.04; LINKS],
    );
    let model = [Affine3A::IDENTITY];
    let a = posed_sample(&vertex, &model, Affine3A::IDENTITY);
    let b = posed_sample(&padded, &model, Affine3A::IDENTITY);
    let bits = |v: Vec3| v.to_array().map(f32::to_bits);
    assert_eq!(bits(base_position(a)), bits(base_position(b)));
    assert_eq!(bits(sample_position(&a, &links)), bits(sample_position(&b, &links)));
    assert_eq!(sample_levers(&a, &links).map(bits), sample_levers(&b, &links).map(bits));
}

#[test]
fn weighted_link_jacobian_matches_a_finite_difference() {
    let links: [Link; LINKS] = std::array::from_fn(|i| Link {
        pivot: Vec3::new(0.01 * i as f32, -0.08 * i as f32, 0.015 * i as f32),
        parent: Quat::from_rotation_y(0.09 * i as f32),
    });
    let angles = [Vec3::new(0.1, 0.04, 0.07), Vec3::new(-0.09, 0.03, 0.02), Vec3::Z * 0.05, Vec3::X * 0.04];
    let normal = Vec3::new(0.6, -0.12, 0.8).normalize();
    let mut sample = [WeightedPoint { position: Vec3::ZERO, affected: None, weight: 0.0 }; 12];
    for (i, p) in sample.iter_mut().take(6).enumerate() {
        p.position = Vec3::new(i as f32 * 0.017, -0.42 + 0.012 * i as f32, -0.03);
        p.affected = (i < 5).then_some(i.min(3) as u8);
        p.weight = 1.0 / 6.0;
    }
    let placed = place_links(&links, angles);
    let position = sample_position(&sample, &placed);
    let lever = sample_levers(&sample, &placed);
    let measured = jacobian(Contact { normal, depth: 0.01 }, lever, &placed);
    for (i, derivative) in measured.into_iter().enumerate() {
        let mut nearby = angles;
        nearby[i / 3][i % 3] += 0.0005;
        let other = sample_position(&sample, &place_links(&links, nearby));
        let expected = normal.dot(other - position) / 0.0005;
        assert!((derivative - expected).abs() < 0.0003, "axis {i}: {derivative} vs {expected}");
    }
}

fn test_pose() -> CharacterPose {
    let joints: [Joint; 5] = std::array::from_fn(|i| Joint {
        name: format!("joint-{i}"),
        parent: i.checked_sub(1).map(|v| v as u16),
        rest: JointTransform {
            translation: [0.0, if i > 1 { -0.1 } else { 0.0 }, 0.0],
            ..JointTransform::IDENTITY
        },
    });
    let bytes = Skeleton::new(&joints).to_cooked().unwrap();
    CharacterPose::new(Skeleton::read(&bytes).unwrap(), &[], &[], Vec::new())
}

fn single_sample_residual() -> (Residual, [Strand; 1]) {
    let mut sample = Sample { source: [0; 3], parts: [SamplePart::default(); 12] };
    sample.parts[0] = SamplePart { joint: 4, affected: Some(3), local: Vec3::NEG_Y * 0.1, weight: 1.0 };
    let lock = LockProfile { strand: 0, joints: [1, 2, 3, 4], samples: vec![sample] };
    let patches =
        vec![Patch { vertices: [0, 1, 2], rest_center: Vec3::ZERO, source: [0, 1, 2], zone: Zone::Tee }];
    let nodes = vec![Node::Leaf { start: 0, len: 1 }];
    let residual = Residual {
        profile: Profile { patches, nodes, leg_root: None, skin: Vec::new(), locks: vec![lock] },
        locks: vec![State::new(1)],
        fields: [Field::new(1, 1), Field::new(1, 1)],
        skin: Vec::new(),
        previous_skin: Vec::new(),
        ahead_tee: vec![Vec3::ZERO; 3],
        history: false,
        distal: None,
    };
    let strands = [Strand {
        joints: vec![1, 2, 3, 4],
        tip: None,
        samples: Vec::new(),
        side: 1.0,
        front: 1.0,
        shoulder_route: None,
        relief: Default::default(),
        before_window: None,
        lay: Default::default(),
        previous_probes: Vec::new(),
    }];
    (residual, strands)
}

fn tee_at(z: f32) -> [Vec3; 3] {
    [Vec3::new(-0.07, -0.50, z), Vec3::new(0.07, -0.50, z), Vec3::new(0.0, -0.30, z)]
}

#[test]
fn the_last_link_carries_long_strands_without_wrapping() {
    let (_, [mut strand]) = single_sample_residual();
    strand.joints = (0..=256).collect();
    assert_eq!(affected_link(&strand, 0), Some(0));
    assert_eq!(affected_link(&strand, 256), Some(3));
    assert_eq!(affected_link(&strand, 257), None);
}

#[test]
fn current_and_predicted_patches_select_their_own_surface() {
    let (mut residual, strands) = single_sample_residual();
    let shirt = residual.profile.patches[0];
    for zone in [Zone::Arm, Zone::LeftLeg, Zone::RightLeg] {
        residual.profile.patches.push(Patch { zone, ..shirt });
    }
    residual.profile.nodes[0] = Node::Leaf { start: 0, len: 4 };
    residual.fields = std::array::from_fn(|_| Field::new(4, 1));
    let skin = tee_at(0.25);
    for local in skin {
        let mut p = Point::default();
        p.parts[0].local = local;
        p.parts[0].weight = 1.0;
        residual.profile.skin.push(p);
    }
    residual.skin.resize(skin.len(), Vec3::ZERO);
    residual.previous_skin.resize(skin.len(), Vec3::ZERO);
    let mut reloaded = residual.clone();
    let step = || Step { elapsed: Some(1.0), draw_dt: 1.0 };
    let prior = tee_at(-0.25);
    let now = tee_at(-0.24);
    let previous = Affine3A::from_translation(Vec3::Z * 0.01);
    residual.apply(&mut test_pose(), previous, &strands, &tee_at(-0.30), &prior, step());
    residual.apply(&mut test_pose(), Affine3A::IDENTITY, &strands, &now, &prior, step());
    let forecast = std::array::from_fn(|i| predict(now[i], prior[i], 2.0));
    let moving = skin.map(|p| predict(p, previous.transform_point3(p), 2.0));
    for (field, (shirt, body)) in residual.fields.iter().zip([(now, skin), (forecast, moving)]) {
        assert_eq!(field.triangles[0], Triangle::new(shirt));
        assert_eq!(field.triangles[1..], [Triangle::new(body); 3]);
    }

    // Neither a prediction nor a zero-duration hold should advance skin history.
    let hold = Step { elapsed: Some(0.0), draw_dt: 0.0 };
    residual.apply(&mut test_pose(), previous, &strands, &now, &prior, hold);
    reloaded.continue_from(&residual);
    for state in [&mut residual, &mut reloaded] {
        state.apply(&mut test_pose(), Affine3A::IDENTITY, &strands, &now, &now, step());
        assert_eq!(state.fields[1].triangles[1], Triangle::new(skin));
    }

    let mut large = vec![Vec3::ZERO; 3 * TEE_PATCHES + 1];
    let last = large.len() - 1;
    large[last] = now[2];
    let mut before = large.clone();
    before[last] = prior[2];
    residual.profile.patches[0].vertices[2] = patch_index(last);
    residual.ahead_tee.resize(large.len(), Vec3::ZERO);
    residual.apply(&mut test_pose(), Affine3A::IDENTITY, &strands, &large, &before, step());
    assert_eq!(residual.fields[1].triangles[0].f, forecast[2]);
}

#[test]
fn a_zero_depth_patch_is_remembered_and_can_constrain_the_forecast_alone() {
    let (mut residual, strands) = single_sample_residual();
    let step = || Step { elapsed: Some(1.0), draw_dt: 1.0 };
    let prior = tee_at(-0.010);
    residual.apply(&mut test_pose(), Affine3A::IDENTITY, &strands, &prior, &prior, step());
    assert_eq!(residual.locks[0].patch, [Some(0)]);
    assert_eq!(residual.locks[0].angles, [Vec3::ZERO; LINKS]);

    // The gap is still 7 mm now but closes to 1 mm at the two-tick horizon.
    residual.apply(&mut test_pose(), Affine3A::IDENTITY, &strands, &tee_at(-0.007), &prior, step());
    let angles = residual.locks[0].angles;
    assert!(angles.iter().all(|angle| angle.is_finite()));
    assert!(angles.iter().any(|angle| angle.length_squared() > 0.0));
}

#[test]
fn full_apply_keeps_relief_across_frozen_lod_and_releases_at_fractional_time() {
    let (mut residual, mut strands) = single_sample_residual();
    let close = tee_at(0.013);
    let far = close.map(|p| p - Vec3::Z);
    let mut pose = test_pose();
    residual.apply(
        &mut pose,
        Affine3A::IDENTITY,
        &strands,
        &close,
        &close,
        Step { elapsed: None, draw_dt: 0.0 },
    );
    assert_eq!(pose.locals()[1].rotation, Quat::IDENTITY);
    residual.apply(
        &mut pose,
        Affine3A::IDENTITY,
        &strands,
        &close,
        &close,
        Step { elapsed: Some(1.0), draw_dt: 1.0 },
    );
    let drawn = residual.locks[0].angles;
    assert!(drawn.iter().any(|p| p.length() > 0.001));
    assert_eq!(pose.model()[1].translation, Affine3A::IDENTITY.translation);

    pose = test_pose();
    residual.sleep();
    residual.apply(
        &mut pose,
        Affine3A::IDENTITY,
        &strands,
        &far,
        &close,
        Step { elapsed: Some(0.0), draw_dt: 0.0 },
    );
    for (joint, angle) in (1..=4).zip(drawn) {
        let target = Quat::from_scaled_axis(angle);
        assert!(pose.locals()[joint].rotation.dot(target).abs() > 0.999999);
    }
    pose = test_pose();
    residual.sleep();
    residual.apply(
        &mut pose,
        Affine3A::IDENTITY,
        &strands,
        &far,
        &far,
        Step { elapsed: Some(0.25), draw_dt: 0.25 },
    );
    let released = residual.locks[0].angles;
    assert!(released.iter().zip(drawn).all(|(a, b)| a.length() <= b.length() + 1.0e-7));
    assert!(released.iter().zip(drawn).any(|(a, b)| a.length() < b.length() - 1.0e-6));

    pose = test_pose();
    residual.reset();
    residual.apply(&mut pose, Affine3A::IDENTITY, &strands, &far, &far, Step { elapsed: None, draw_dt: 0.0 });
    assert_eq!(pose.locals()[1].rotation, Quat::IDENTITY);
    assert_eq!(residual.locks[0].angles, [Vec3::ZERO; LINKS]);

    // A held 3.5 degree supplement composes with a fresh 27.966 degree
    // primary. Then the primary jumps away from the last combined draw.
    let turn = |degrees: f32| Quat::from_rotation_z(degrees.to_radians());
    residual.locks[0].angles[0] = Vec3::Z * 3.5_f32.to_radians();
    residual.locks[0].total_root = Some(turn(27.972));
    for (goal, dt) in [(27.966, 1.0), (7.944, 2.0), (26.0, 0.125), (26.0, 0.0)] {
        let previous = residual.locks[0].total_root.unwrap();
        let mut primary = turn(goal);
        residual.bound_primary(0, &mut primary, dt);
        strands[0].relief.rotation = primary;
        let mut pose = test_pose();
        residual.hold(&mut pose, Affine3A::IDENTITY, &strands, dt);
        let combined = pose.locals()[1].rotation * primary;
        assert!(degrees_between(previous, combined) <= dt * 4.5 + 0.001);
        assert!(degrees_between(Quat::IDENTITY, combined) <= 28.001);
        assert!(degrees_between(primary, combined) <= 4.001);
        let old = residual.locks[0].clone();
        residual.hold(&mut test_pose(), Affine3A::IDENTITY, &strands, 0.0);
        assert_eq!(old, residual.locks[0]);
    }
}

#[test]
fn combined_projection_preserves_global_extent_and_root_supplement_after_rate_limit() {
    let axes = [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::new(0.55, 0.8, -0.2).normalize(),
        Vec3::new(-0.4, 0.3, 0.8).normalize(),
    ];
    for dt in [0.0, 0.125, 0.25, 1.0, 2.0] {
        for old_axis in axes {
            for arm_axis in axes {
                let prior_p8 = Quat::from_axis_angle(old_axis, 26.0_f32.to_radians());
                let p8_goal = Quat::from_axis_angle(arm_axis, 28.0_f32.to_radians());
                let current_p8 = limited_turn(prior_p8, p8_goal, dt * 4.5);
                let old_direction = Quat::from_axis_angle(-arm_axis, 4.0_f32.to_radians());
                let previous = limited_turn(Quat::IDENTITY, old_direction * prior_p8, 28.0);
                let parent = Quat::from_axis_angle(arm_axis, 0.45);
                for candidate_axis in axes {
                    let mut angles = [Vec3::ZERO; LINKS];
                    angles[0] = candidate_axis * 4.0_f32.to_radians();
                    let desired = angles.map(|a| -a);
                    let result = project(desired, angles, previous, parent, current_p8, dt, dt);
                    let actual = total_root(parent, result, current_p8);
                    assert!(degrees_between(previous, actual) <= dt * 4.5 + 0.001);
                    assert!(degrees_between(Quat::IDENTITY, actual) <= 28.001);
                    assert!(degrees_between(current_p8, actual) <= 4.001);
                    assert!(result[0].length().to_degrees() <= 4.001);
                }
            }
        }
    }
}

#[test]
fn a_deferred_tie_prefers_the_lower_index_but_the_radius_is_exclusive() {
    let point = Vec3::new(0.25, 0.25, 0.0);
    let triangle = |z: f32| Triangle::new([Vec3::ZERO, Vec3::X, Vec3::Y].map(|p| p + Vec3::Z * z));
    let (a, b) = (triangle(0.01), triangle(-0.01));
    // The right bounds contain the point, so the left leaf is deferred until the
    // search already has a hit exactly as close as the left bounds.
    let wide = a.bounds().union(b.bounds());
    let nodes = [Node::Branch { right: 2 }, Node::Leaf { start: 0, len: 1 }, Node::Leaf { start: 1, len: 2 }];
    let field = Field { triangles: vec![a, a, b], bounds: vec![wide, a.bounds(), wide] };
    let mut best = (FIND_RADIUS * FIND_RADIUS, None);
    field.search(&nodes, 0, point, &mut best);
    assert_eq!(best, (0.01 * 0.01, Some(0)));
    let mut seeded = (best.0, Some(2));
    field.search(&nodes, 0, point, &mut seeded);
    assert_eq!(seeded, best);
    let mut exact = (best.0, None);
    field.search(&nodes, 0, point, &mut exact);
    assert_eq!(exact.1, None);
    assert_eq!(field.contact(&nodes, None, point, Some(2)).1, Some(2));
}

/// The search passes over nodes and triangles it can tell are no nearer than the best so far, and must
/// still find what a scan of every triangle does: the nearest within reach, the lowest index of equals.
#[test]
fn the_search_finds_what_a_scan_of_every_triangle_does() {
    let mut seed = 0x2545_f491_u32;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let positions: Vec<_> =
        (0..600).map(|_| Vec3::new(random(), random(), random() * 0.3) * 0.12 - Vec3::splat(0.06)).collect();
    let mut patches: Vec<_> = (0..200)
        .map(|i| Patch {
            vertices: [3 * i, 3 * i + 1, 3 * i + 2].map(patch_index),
            rest_center: (positions[3 * i] + positions[3 * i + 1] + positions[3 * i + 2]) / 3.0,
            source: [3 * i, 3 * i + 1, 3 * i + 2].map(|v| v as u32),
            zone: Zone::Tee,
        })
        .collect();
    let mut nodes = Vec::new();
    layout(&mut patches, 0, &mut nodes);
    let mut field = Field::new(patches.len(), nodes.len());
    field.refit(&nodes, &patches, &positions, &[]);
    let mut found = 0;
    for _ in 0..4000 {
        let point = Vec3::new(random(), random(), random()) * 0.16 - Vec3::splat(0.08);
        let mut best = (FIND_RADIUS * FIND_RADIUS, None);
        field.search(&nodes, 0, point, &mut best);
        let mut scan = (FIND_RADIUS * FIND_RADIUS, None);
        for (i, triangle) in field.triangles.iter().enumerate() {
            let distance = triangle.distance(point).0;
            if distance < scan.0 {
                scan = (distance, Some(i));
            }
        }
        assert_eq!(best, scan, "at {point}");
        found += usize::from(scan.1.is_some());
    }
    assert!(found > 1000, "{found} points had a triangle within reach");
}

/// Grouping must retain the scalar winner even on edges, on collapsed patches, and when a
/// lane ties or tightens the bound used by a later lane.
#[test]
fn four_patch_search_keeps_the_scalar_order_and_cutoff() {
    let mut seed = 0x2c41_1237_u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 0.06 - 0.03
    };
    let mut point = || Vec3::new(random(), random(), random());
    for _ in 0..512 {
        let [a, b, c, d, probe] = [(); 5].map(|()| point());
        let face = Triangle::new([a, b, c]);
        let group = [face, Triangle::new([b, b, b]), Triangle::new([c, a, d]), face];
        for p in [probe, a, (b + c) * 0.5, d] {
            let tie = face.distance(p).0;
            for seed in [(FIND_RADIUS * FIND_RADIUS, None), (tie, None), (tie, Some(3))] {
                let mut scalar = seed;
                for (i, &triangle) in group.iter().enumerate() {
                    if !triangle.beyond(p, scalar.0) {
                        Triangle::consider(i, triangle.distance(p).0, &mut scalar);
                    }
                }
                let mut batched = seed;
                Triangle::search_group(&group, 0, p, &mut batched);
                assert_eq!(batched, scalar);
            }
        }
    }
}
