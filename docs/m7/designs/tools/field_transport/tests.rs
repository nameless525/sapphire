use super::*;
use transport::{limits, still};

const DIAGONAL: Wind = [[64, 64]; 256];

#[test]
fn bronze_watch() {
    bronze();
}

#[test]
fn all_benchmark_openings_match() {
    bench::check();
}

#[test]
fn sharp_asymmetric_no_split_box() {
    // Exhaust one axis, both ends of every 2-cell block. The two
    // independent axes then cost at most 2*floor(q/2) in total.
    for u in -66i32..=67 {
        for w in -66i32..=67 {
            for q in 0..=127 {
                let inside = u.clamp(-64, 64);
                let outside = ((u + w) >> 1).clamp(-64, 64);
                let ask = |v: i32| v.max(0) * q / 128;
                assert!(ask(inside) + ask(-outside) <= q / 2);
                assert!(ask(-inside) + ask(outside) <= q / 2);
            }
        }
    }
    assert_eq!(limits(&[[-66, 67]; 256]), (64, true));
    for (x, other, border, adverse) in [(0, 15, 31, -67), (1, 1, 2, 68)] {
        let mut flow = if x == 0 { DIAGONAL } else { [[-64, 64]; 256] };
        flow[other][0] = adverse;
        assert_eq!(limits(&flow), (64, false));
        let mut input = [0; 1024];
        input[x] = 64;
        let mut out = [0; 1024];
        visit(Mode::Axial, &input, &mut out, &flow, Mask::FULL, &[]);
        // Three requests 32+32+1 are scaled to 31+31+0. Without the
        // donor limit an extra unit would escape to the exterior.
        assert_eq!((out[x], out[border]), (2, 0));
        assert_eq!(out, reference(&input, &flow));
    }
}

#[test]
fn every_partial_fold_fits_in_a_byte() {
    for q in -127i32..=127 {
        for r in -127i32..=127 {
            let incoming = r.signum() * (r.abs() / 2).min((127 - r.signum() * q) / 4);
            let outgoing = -q.signum() * (q.abs() / 2).min((127 - q.signum() * r) / 4);
            for delta in [incoming, outgoing] {
                assert!((-127..=127).contains(&(q + 4 * delta)));
            }
        }
    }
}

#[test]
fn two_weather_probes_characterize_sleep() {
    let flow: Wind = std::array::from_fn(|i| {
        let p = (i / 16 + i % 16) % 16;
        [if p == 0 { -64 } else { 64 }, if p == 1 { -64 } else { 64 }]
    });
    let block = |i: usize| i / 64 * 16 + i % 32 / 2;
    let rank = |i: usize| {
        let b = block(i);
        let level = (b / 16 + b % 16 + 15) % 16;
        let east = (i % 2 == 1) ^ (flow[b][0] < 0);
        let south = (i / 32 % 2 == 1) ^ (flow[b][1] < 0);
        3 * level + usize::from(east) + usize::from(south)
    };
    let mut edges = vec![Vec::new(); 1024];
    for i in 0..1024 {
        for (axis, j) in [(0, i / 32 * 32 + (i + 1) % 32), (1, (i + 32) % 1024)] {
            let v = (i16::from(flow[block(i)][axis]) + i16::from(flow[block(j)][axis])) / 2;
            if v != 0 {
                assert_eq!(v.abs(), 64);
                assert!(if v > 0 {
                    rank(i) < rank(j)
                } else {
                    rank(j) < rank(i)
                });
                edges[i].push(j);
                edges[j].push(i);
            }
        }
    }
    let mut seen = [false; 1024];
    let mut stack = vec![0];
    while let Some(i) = stack.pop() {
        if !seen[i] {
            seen[i] = true;
            stack.extend(&edges[i]);
        }
    }
    assert!(seen.into_iter().all(|v| v));
    let blocked = |q: i32, r: i32| q.abs() < 2 || q.signum() * r >= 124;
    for q in -127i32..=127 {
        for r in -127i32..=127 {
            let same_band = q.min(r) >= 124 || q.max(r) <= -124 || q.abs().max(r.abs()) <= 1;
            assert_eq!(blocked(q, r) && blocked(r, q), same_band);
        }
    }
    for speed in 0..=64i8 {
        let wind = flow.map(|pair| pair.map(|v| v.signum() * speed));
        let reverse = wind.map(|[x, y]| [-x, -y]);
        let floor = 127 / speed.max(1);
        for start in [-127, -floor, 0, 1, 43, 123, 124, 127] {
            for perturb in [-125, -2, 0, 1, floor.saturating_add(1), 124, 127, start] {
                let mut plane = [start; 1024];
                plane[1023] = perturb;
                assert_eq!(
                    still(&plane, i16::from(speed)),
                    reference(&plane, &wind) == plane && reference(&plane, &reverse) == plane
                );
            }
        }
    }
}

#[test]
fn weather_stillness_never_retires_a_source() {
    let prior = [1; 1024];
    let mut next = [0; 1024];
    let due = visit(
        Mode::Axial,
        &prior,
        &mut next,
        &DIAGONAL,
        Mask::FULL,
        &[(7, 32767), (7, -32760), (7, 3)],
    );
    assert_eq!(next[7], 11);
    assert!(!still(&next, 64));
    assert_ne!(due, Mask::EMPTY);
    let mut after = [0; 1024];
    visit(Mode::Axial, &next, &mut after, &DIAGONAL, due, &[]);
    assert_eq!(after, reference(&next, &DIAGONAL));
    assert_eq!(after[8], 6);
}

#[test]
fn retirement_and_frozen_one_ring() {
    let east = [[64, 0]; 256];
    let mut input = [0; 1024];
    input[1] = 2;
    let mut out = [0; 1024];
    let due = visit(
        Mode::Axial,
        &input,
        &mut out,
        &east,
        Mask::FULL,
        &[(1, 1), (2, -1)],
    );
    assert_eq!(input, out);
    assert_eq!(due.count(), 2);
    let mut next = [0; 1024];
    visit(Mode::Axial, &out, &mut next, &east, due, &[]);
    assert_eq!((next[1], next[2]), (1, 1));
    // The active left block needs a packet from a sleeping wrapping donor.
    // The sleeping donor must retain its original value.
    visit(
        Mode::Axial,
        &[8; 1024],
        &mut out,
        &east,
        Mask::EMPTY,
        &[(0, 1)],
    );
    assert_eq!((out[31], out[0], out[1], out[2]), (8, 9, 8, 8));
}

#[test]
fn emptying_receiver_restarts_the_donor() {
    let east = [[64, 0]; 256];
    let mut initial = [0; 1024];
    (initial[1], initial[2]) = (64, 124);
    let mut next = [0; 1024];
    let mut after = [0; 1024];
    let due = visit(Mode::Axial, &initial, &mut next, &east, Mask::FULL, &[]);
    assert_eq!((next[1], next[2]), (64, 93));
    visit(Mode::Axial, &next, &mut after, &east, due, &[]);
    assert_eq!(after[1], 56);
    assert_eq!(after, reference(&next, &east));
}

#[test]
fn sharp_edit_bounds() {
    let mut wind = [[0; 2]; 256];
    wind[0] = [32, 32];
    wind[1] = [-64, 0];
    wind[16] = [0, -64];
    let advance = |q, west, east| {
        let mut old = [0; 1024];
        old[33] = q;
        (old[1], old[32], old[34], old[65]) = (west, west, east, east);
        let mut next = [0; 1024];
        visit(Mode::Axial, &old, &mut next, &wind, Mask::FULL, &[]);
        assert_eq!(next, reference(&old, &wind));
        next
    };
    let a = advance(123, 64, 64);
    let b = advance(124, 64, 64);
    assert_eq!((a[33], b[33]), (127, 124));
    assert_eq!(
        a.iter()
            .zip(&b)
            .map(|(&x, &y)| i32::from(x.abs_diff(y)))
            .sum::<i32>(),
        7
    );
    let gains: i32 = [1, 32, 34, 65]
        .iter()
        .map(|&i| i32::from(b[i]) - i32::from(a[i]))
        .sum();
    assert_eq!(gains, 4);
    assert_eq!((advance(0, 3, 7)[33], advance(1, 4, 8)[33]), (0, 5));
}

#[test]
fn corner_counts_and_diagonal_gust_after_capture() {
    let mut old = [0; 1024];
    old[1023] = 127;
    let mut stage = [0; 1024];
    let square = visit(Mode::Square, &old, &mut stage, &DIAGONAL, Mask::FULL, &[]);
    let axial = visit(Mode::Axial, &old, &mut stage, &DIAGONAL, Mask::FULL, &[]);
    let senders = visit(Mode::Donors, &old, &mut stage, &DIAGONAL, Mask::FULL, &[]);
    assert_eq!((square.count(), axial.count(), senders.count()), (15, 4, 3));
    assert_eq!(axial.donor_count(), 12);
    assert_eq!(
        (stage[31], stage[992], stage[1023], stage[0]),
        (31, 31, 65, 0)
    );

    // The same weather obligation arrives after capture. Keep the new
    // copy even if the outgoing work was a completely balanced field.
    old.fill(40);
    assert_eq!(
        visit(Mode::Donors, &old, &mut stage, &DIAGONAL, Mask::FULL, &[]),
        Mask::FULL
    );
    let mut later = Mask::EMPTY;
    later.gust(0);
    let mut following = visit(Mode::Axial, &old, &mut stage, &DIAGONAL, Mask::FULL, &[]);
    assert_eq!(following, Mask::EMPTY);
    following.merge(later);
    let mut changed = DIAGONAL;
    changed[0][0] = -127;
    visit(Mode::Axial, &old, &mut stage, &changed, following, &[]);
    assert_eq!(stage[66], 36);
    assert_eq!(stage, reference(&old, &changed));
}

#[test]
fn random_weather_signed_replay_and_resume() {
    let mut seed = 0x2607_2026u32;
    let mut draw = |range: u32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) % range
    };
    let sum = |p: &Plane| p.iter().map(|&q| i32::from(q)).sum::<i32>();
    let positive = |p: &Plane| p.iter().map(|&q| i32::from(q).max(0)).sum::<i32>();
    for case in 0..24 {
        let mut plane = [if case % 3 == 2 { 124 } else { 0 }; 1024];
        for _ in 0..[1, 16, 256, 1024][case % 4] {
            plane[draw(1024) as usize] = (draw(255) as i16 - 127) as i8;
        }
        let mut flow = DIAGONAL;
        let mut due = Mask::FULL;
        let mut donors = Mask::FULL;
        let mut holes = Mask::FULL;
        let mut out = [0; 1024];
        for tick in 0..64 {
            for _ in 0..if tick == 0 && case % 2 == 1 {
                256
            } else {
                tick % 3
            } {
                let b = draw(256) as usize;
                flow[b] = std::array::from_fn(|_| (draw(255) as i16 - 127) as i8);
                due.gust(b);
            }
            let expected = reference(&plane, &flow);
            holes = visit(Mode::Holes, &plane, &mut out, &flow, holes, &[]);
            assert_eq!(out, expected);
            donors = visit(Mode::Donors, &plane, &mut out, &flow, donors, &[]);
            assert_eq!(out, expected);
            let next = visit(Mode::Axial, &plane, &mut out, &flow, due, &[]);
            assert_eq!(out, expected);
            assert_eq!(sum(&plane), sum(&out));
            assert!(positive(&out) <= positive(&plane));
            assert_eq!(out.map(|q| -q), reference(&plane.map(|q| -q), &flow));
            if tick % 7 == 0 {
                // Discard the private result. Replay from the same opening,
                // with poisoned scratch and the original mask still captured.
                out.fill(-128);
                assert_eq!(visit(Mode::Axial, &plane, &mut out, &flow, due, &[]), next);
                assert_eq!(out, expected);
            }
            plane = out;
            due = next;
        }
    }
}

#[test]
fn case_framing() {
    let mut frame = vec![1];
    frame.extend([128; 1536]);
    let mut out = Vec::new();
    cases(&frame[..], &mut out).unwrap();
    assert_eq!(out, vec![129u8; 1024]);
    for end in [1, 1024, 1536] {
        assert!(cases(&frame[..end], io::sink()).is_err());
    }
    assert!(cases(&[0u8][..], io::sink()).is_err());
}
