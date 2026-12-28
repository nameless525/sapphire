//! Host-only scalar differentials and explicit rejections.
use super::*;
use crate::age::{apply, Dense, Overflow, Pair, Plan, Shift, Stage};
use crate::fixture::*;
use crate::masked::{Masked, Patch};
use crate::roster::*;
use crate::snapshot::{Frozen, Stream, WINDOW};
use std::mem::size_of;

fn plan_of(n: usize, pairs: &[Pair]) -> Plan {
    Plan::new(n, pairs).unwrap()
}
fn check_trial(d: &Dense, n: usize, pairs: &[Pair], partial: bool) -> usize {
    let reference = scalar(d, n, pairs);
    let mut live = d.clone();
    let p = plan_of(n, pairs);
    let mut stage = [Overflow::default(); WIDE];
    let mut wire = [0u8; LOG];
    let count = p.encode(&mut wire).unwrap();
    let checked = Plan::decode(&wire[..count], &p).unwrap();
    apply(&mut live, &p, &mut stage, None).unwrap();
    assert!(live == reference);
    apply(&mut live, &checked.reversed(), &mut stage, None).unwrap();
    assert!(live == *d);
    let mut cuts = 0;
    if partial {
        for c in 0..=p.shifts().len() + pairs.len() + d.used {
            assert_eq!(
                apply(&mut live, &p, &mut stage, Some(c)),
                Err("interrupted")
            );
            assert!(live == *d);
            cuts += 1;
        }
    }
    cuts
}

fn choose(v: u64, n: usize) -> Vec<usize> {
    (0..n).filter(|i| v >> (*i as u32) & 1 != 0).collect()
}
#[test]
fn all_small() {
    let mut count = 0u64;
    let mut cuts = 0usize;
    let mut mixed = 0u64;
    for n in 0..=9usize {
        let d = dense(n);
        for x in 0..1u64 << n {
            let ds = choose(x, n);
            let slots = (0..ds.len()).collect::<Vec<_>>();
            for y in 0..1u64 << n {
                if x.count_ones() != y.count_ones() {
                    continue;
                }
                let mut es = choose(y, n);
                if count % 2 == 1 {
                    es.reverse();
                }
                let s = pairs_for(&d, &slots, &ds, &es);
                let p = plan_of(n, &s);
                let l = p.shifts().iter().any(|s| s.dst < s.src);
                let r = p.shifts().iter().any(|s| s.dst > s.src);
                if l && r {
                    mixed += 1
                }
                assert!(p.bytes() <= n);
                if !s.is_empty() {
                    assert!(p.shifts().len() < 2 * s.len());
                }
                cuts += check_trial(&d, n, &s, true);
                count += 1;
            }
        }
    }
    assert_eq!((count, cuts), (66197, 505312));
    println!("exhaustive n=0..9 choices={count} mixed={mixed} interrupted_cuts={cuts}");
}
#[test]
fn crossing_counterexample() {
    let d = dense(6);
    let e = pairs_for(&d, &[1, 2], &[0, 5], &[2, 3]);
    let p = plan_of(6, &e);
    let target = scalar(&d, 6, &e);
    assert_eq!(
        p.shifts(),
        [
            Shift {
                src: 1,
                dst: 0,
                n: 2
            },
            Shift {
                src: 3,
                dst: 4,
                n: 2
            }
        ]
    );
    for rev in [false, true] {
        let mut a = d.ext[..6].to_vec();
        let mut pairs = vec![(1, 0), (2, 1), (3, 4), (4, 5)];
        if rev {
            pairs.reverse();
        }
        for (x, y) in pairs {
            a[y] = a[x];
        }
        for t in &e {
            a[t.gain as usize] = t.base;
        }
        assert_ne!(a, target.ext[..6]);
    }
    check_trial(&d, 6, &e, true);
}
#[test]
fn random_wide_roundtrip() {
    let mut seed = 811u64;
    let mut cuts = 0;
    for attempt in 0..256 {
        let n = if attempt < 64 {
            MAX
        } else {
            11 + draw(&mut seed) % (MAX - 10)
        };
        let mut d = dense(n);
        let k = 1 + draw(&mut seed) % K;
        let mut slots = sample(MICRO, k, &mut seed);
        slots.sort();
        let ds = sample(n, k, &mut seed);
        let es = sample(n, k, &mut seed);
        let mut wide = vec![slots[0], BASE + ds[0]];
        while wide.len() < 128 {
            let a = draw(&mut seed) % (MICRO + n);
            let r = if a >= MICRO { a + BASE - MICRO } else { a };
            if !wide.contains(&r) {
                wide.push(r);
            }
        }
        wide.sort();
        for (i, r) in wide.into_iter().enumerate() {
            add_wide(&mut d, r, if i == 0 { 65535 } else { 255 + i as u16 });
        }
        // An additional saturated citizen without a table entry is legal only with pinned evidence.
        d.ext[(ds[0] + 1) % n] = 255;
        let s = pairs_for(&d, &slots, &ds, &es);
        cuts += check_trial(&d, n, &s, attempt < 32);
    }
    println!("random mixed n=11..75000 cases=256 full 128-row overflow interrupted_cuts={cuts}");
}
#[test]
fn masked_change_and_singles() {
    let lo = MESO + 80;
    let individual = Row {
        first: lo - 2,
        len: 1,
        kind: SINGLE,
        mask: CLEAN,
    };
    let high_micro = Row {
        first: MESO + 1,
        len: 10,
        kind: HOT,
        mask: CLEAN,
    };
    let x = Row {
        first: lo,
        len: 257,
        kind: RUN,
        mask: 0,
    };
    let y = Row {
        first: u32::MAX - 1,
        len: 1,
        kind: RUN,
        mask: CLEAN,
    };
    let mut ma = [[0u64; 16]];
    let mut mb = [[0u64; 16]];
    let holes = [3, 64, 103, 127, 256];
    let holes2 = [3, 63, 101, 127, 256];
    for &v in &holes {
        ma[0][v / 64] |= 1u64 << (v % 64);
    }
    for &v in &holes2 {
        mb[0][v / 64] |= 1u64 << (v % 64);
    }
    let rows = [high_micro, individual, x, y];
    let a = Book {
        rows: &rows,
        masks: &ma,
    };
    let b = Book {
        rows: &rows,
        masks: &mb,
    };
    let d = dense(254);
    let ops = [
        Swap {
            slot: 1,
            incoming: lo + 63,
            outgoing: lo + 103,
        },
        Swap {
            slot: 25_000,
            incoming: lo + 101,
            outgoing: lo + 64,
        },
    ];
    let p = bind(a, b, &ops, &d).unwrap();
    assert_eq!(p.population(), 254); // 1 singleton + 252 members + the final legal ID. Micro run must not count.
    assert_eq!(
        (
            p.pairs()[0].drop,
            p.pairs()[0].gain,
            p.pairs()[1].drop,
            p.pairs()[1].gain
        ),
        (63, 101, 100, 63)
    );
    check_trial(&d, 254, p.pairs(), true);
    let ids = (0..257)
        .filter(|v| !holes2.contains(v))
        .map(|i| lo + i as u32)
        .collect::<Vec<_>>();
    let mut target = vec![individual];
    target.extend(runrows(&ids, 43, RUN));
    target.push(y);
    let c = book(&target);
    let q = bind(a, c, &ops, &d).unwrap();
    assert_eq!(q.pairs(), p.pairs());
    let mut wrong = mb;
    wrong[0][0] ^= 3; // different unregistered IDs
    assert!(bind(
        a,
        Book {
            rows: &rows,
            masks: &wrong
        },
        &ops,
        &d
    )
    .is_err());
    let mut doubled = rows;
    doubled[1].first = x.first;
    assert!(Book {
        rows: &doubled,
        masks: &ma
    }
    .validate()
    .is_err());
    let mut bad = ma;
    bad[0][13] = 1;
    assert!(Book {
        rows: &rows,
        masks: &bad
    }
    .validate()
    .is_err());
    for r in [
        Row {
            first: u32::MAX,
            ..y
        },
        Row { first: 0, ..y },
        Row {
            len: 2,
            first: MESO + COHORT - 1,
            ..y
        },
        Row {
            first: MESO - 1,
            len: 2,
            kind: HOT,
            ..y
        },
        Row { len: 1025, ..y },
        Row { len: 0, ..y },
        Row { kind: 3, ..y },
    ] {
        assert!(book(&[r]).validate().is_err());
    }
}
#[test]
fn longest_shift_and_original_threshold() {
    // Instant 22 years into the current lattice. The older pupil reaches
    // their retained 30-year threshold at tick 59. The younger neighbor
    // was born 2 years into this lattice, so hi=0 instead of 1.
    let year = 365i64 * 24 * 60;
    let period = 1i64 << 27;
    let origin = period / 2;
    let now = origin + 22 * year;
    let born = now - 30 * year;
    let offset = (born - origin).rem_euclid(period);
    let phase = 59i64;
    let restored = |b: u8| (origin + offset - i64::from(b) * period) * 3600 + phase;
    let mut d = dense(MAX);
    for i in 0..MAX {
        d.ext[i] = u8::from(i % 2 == 0);
    }
    // old 0/1 pattern ends in 0; final gain must differ.
    d.base[0] = 1;
    let pairs = pairs_for(&d, &[0], &[0], &[MAX - 1]);
    let p = plan_of(MAX, &pairs);
    let old = d.clone();
    let mut stage = [Overflow::default(); 128];
    apply(&mut d, &p, &mut stage, None).unwrap();
    assert_eq!(
        d.ext[..MAX]
            .iter()
            .zip(&old.ext)
            .filter(|(a, b)| a != b)
            .count(),
        MAX
    );
    let ticks = now * 3600;
    let mature = |at: i64| at >= restored(d.base[0]) + 30 * year * 3600;
    assert!(!mature(ticks + 58) && mature(ticks + 59));
    assert_eq!(restored(d.base[0]), born * 3600 + 59);
    assert_eq!(restored(d.ext[1]), born * 3600 + 59); // a surviving person changed rank
    assert_ne!(restored(old.ext[1]), born * 3600 + 59);
    let changed = d
        .ext
        .chunks(512)
        .zip(old.ext.chunks(512))
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(changed, 147);
    assert_eq!(p.bytes(), 75_000);
    let writes = p.writes(0).unwrap();
    assert_eq!(writes.iter().map(|v| v.count_ones()).sum::<u32>(), 148);
    for i in 0..256 {
        assert_eq!(
            writes[i / 64] >> (i % 64) & 1,
            u64::from(i == 0 || (50..197).contains(&i))
        );
    }
    println!(
        "alternating epochs {} bytes changed, {} stripes, exact tick 58/59 maturity check",
        p.bytes(),
        changed
    );
}
fn expand(b: Book<'_>) -> Vec<u32> {
    let mut a = vec![];
    for r in b.rows {
        if r.kind == HOT {
            continue;
        }
        for i in 0..r.len as usize {
            if r.mask == CLEAN || b.masks[r.mask as usize][i / 64] >> (i % 64) & 1 == 0 {
                a.push(r.first + i as u32);
            }
        }
    }
    a
}

#[test]
fn all_masks_and_tight_bound() {
    for seed in 0..128u64 {
        let t = near_masks(seed);
        let p = t.bind();
        let (a, b) = t.books();
        let x = expand(a);
        let y = expand(b);
        for (&o, q) in t.ops.iter().zip(p.pairs()) {
            assert_eq!(x[q.drop as usize], o.incoming);
            assert_eq!(y[q.gain as usize], o.outgoing);
        }
        check_trial(&t.d, MAX, p.pairs(), seed == 0);
    }
    let d = dense(MAX);
    let e = pairs_for(
        &d,
        &(0..K).collect::<Vec<_>>(),
        &(0..K).map(|i| 2 * i).collect::<Vec<_>>(),
        &(0..K).map(|i| MAX - 19 + 2 * i).collect::<Vec<_>>(),
    );
    let p = plan_of(MAX, &e);
    assert_eq!(p.shifts().len(), 19);
    assert_eq!(p.bytes(), MAX);
    check_trial(&d, MAX, &e, true);
    let t = straight(false, false);
    assert_eq!((t.a.len(), t.b.len()), (99, 101));
    check_trial(&t.d, MAX, t.bind().pairs(), true);
    println!("128 full 64-mask/1024-row reader tests, 19-move tight witness, 99->101 split roster");
}
#[test]
fn ferry_tickets_keep_their_age_owners() {
    // 99 previously issued runs. Transfer two identities between storage
    // classes, split exactly the two leading positions, and never reticket
    // or merge a single old appointment. Admission outside this check.
    let mut t = straight(false, false);
    let mut old = vec![];
    let mut new = vec![];
    let mut rows = vec![];
    let (mut prev, mut next) = ([1u16; 4], [1u16; 4]); // one seat pool each
    let mut ticket = u32::MAX as u64;
    let op = t.ops[0];
    for (i, r) in t.a.iter().copied().enumerate() {
        let phase = i % 4;
        prev[phase] += 1;
        for j in 0..u32::from(r.len) {
            old.push((r.first + j, phase, ticket + u64::from(j)));
        }
        let mut cuts = vec![r];
        if r.first == op.incoming || r.first == op.outgoing {
            cuts = vec![
                Row {
                    len: 1,
                    kind: if r.kind == HOT { RUN } else { HOT },
                    ..r
                },
                Row {
                    first: r.first + 1,
                    len: r.len - 1,
                    ..r
                },
            ];
        }
        for f in cuts {
            next[phase] += 1;
            let start = ticket + u64::from(f.first - r.first);
            for j in 0..u32::from(f.len) {
                new.push((f.first + j, phase, start + u64::from(j)));
            }
            rows.push(f);
        }
        ticket += u64::from(r.len);
    }
    assert!(old == new && old.len() == 100_000 && old[1].2 == 1u64 << 32);
    assert_eq!((prev, next), ([26, 26, 26, 25], [27, 26, 27, 25]));
    t.b = rows;
    // One person at old remote rank 2 moves to rank 1 in the middle of
    // the same published booking. Validate the whole ordered remote list.
    for (i, x) in t.d.ext[..MAX].iter_mut().enumerate() {
        *x = u8::from(i % 2 == 0);
    }
    t.d.base[0] = 1;
    let p = t.bind();
    let mut projected = t.d.clone();
    let mut stage = [Overflow::default(); 128];
    apply(&mut projected, &p, &mut stage, None).unwrap();
    let (a, b) = t.books();
    let source = expand(a);
    let target = expand(b);
    assert_eq!(source[2], target[1]);
    for (i, id) in target.iter().enumerate() {
        let wanted = if *id == op.outgoing {
            t.d.base[0]
        } else {
            t.d.ext[source.binary_search(id).unwrap()]
        };
        assert_eq!(projected.ext[i], wanted);
    }
    let all_changed = t.d.ext[..MAX]
        .iter()
        .zip(&projected.ext[..MAX])
        .all(|(u, v)| u != v);
    assert!(all_changed);
    assert_eq!(p.bytes(), MAX);
    assert_eq!(p.encode(&mut [0u8; 128]).unwrap(), 20);
    println!("issued 100,000 full tickets across 2^32; runs + seat pools by phase {:?} -> {:?}, no other charges modeled",prev,next);
}
#[test]
fn age_preimage_policy_and_dirty_bound() {
    // Independent Mode 0..4 lengths for full nonzero prefix, all words = 0x01010101.
    let mut bill = 16;
    let mut left = MAX;
    for _ in 0..MAX.div_ceil(512) {
        let count = 512.min(left);
        left -= count;
        assert_eq!(count % 8, 0);
        let four = 3 + count / 8 * 10 + usize::from(count != 512);
        let choices = [
            512,
            64 + count,
            16 + count,
            16 + count + (count / 4).div_ceil(4),
            four,
        ];
        bill += 6 + *choices.iter().min().unwrap();
    }
    assert_eq!(bill, 75914);
    assert_eq!(size_of::<Frozen>() + 1536, 7 * STRIPE);
    assert!(size_of::<Stream>().max(WINDOW) + size_of::<Plan>() + K * size_of::<Pair>() <= 1536);
    assert_eq!(size_of::<Stage>(), 768);
    assert_eq!(size_of::<Patch>(), 128);
    // D24's 6,720 B of existing obligations also occupy the aligned slab.
    assert_eq!(
        1_966_080 - (1_953_856 + 6_720 + crate::masked::INDEX),
        3_328
    );
    assert_eq!(
        7 * 16_384 - (102_400 + 768 + 512 + crate::masked::INDEX),
        8_832
    );
    println!(
        "literal preimage typed 75000+header; standalone canonical extension XOR frame {bill}"
    );
}

#[test]
fn valley_replay() {
    assert_eq!(replay().len(), EDGES * (LOG + BASE + EXT + WIDE * 6));
}

#[test]
fn record_requires_the_exact_edge() {
    let t = straight(true, true);
    let p = t.bind();
    let mut record = [42; LOG];
    assert_eq!(p.encode(&mut record), Ok(LOG));
    let mut short = [5; LOG - 1];
    assert_eq!(p.encode(&mut short), Err("log full"));
    assert_eq!(short, [5; LOG - 1]);
    for bit in 0..8 * LOG {
        let mut bad = record;
        bad[bit / 8] ^= 1 << (bit % 8);
        assert!(Plan::decode(&bad, &p).is_err());
    }
    for len in 0..LOG {
        assert!(Plan::decode(&record[..len], &p).is_err());
    }
    let mut trailing = record.to_vec();
    trailing.push(0);
    assert!(Plan::decode(&trailing, &p).is_err());
    let mut reused = p.clone();
    assert!(reused.parse_private(&trailing, MAX).is_err());
    assert!(reused.pairs().is_empty() && reused.shifts().is_empty());
    assert_eq!(reused.population(), 0);
    // All shape checks can pass for a valid plan with the wrong old byte.
    let mut bad = record;
    bad[2] ^= 1;
    assert!(Plan::default().parse_private(&bad, MAX).is_ok());
    assert!(Plan::decode(&bad, &p).is_err());
    assert!(Plan::decode(&record, &plan_of(MAX - 1, &[])).is_err());

    let pairs = pairs_for(&t.d, &[0, 1], &[4, 8], &[15, 7]);
    let (r, s) = (pairs[0], pairs[1]);
    for bad in [
        Pair { slot: r.slot, ..s },
        Pair { drop: r.drop, ..s },
        Pair { gain: r.gain, ..s },
        Pair { slot: 0, ..s },
        Pair {
            drop: MAX as u32,
            ..s
        },
        Pair {
            gain: MAX as u32,
            ..s
        },
        Pair { slot: 25_001, ..s },
    ] {
        assert!(Plan::new(MAX, &[r, bad]).is_err());
    }
    assert!(Plan::new(MAX, &[s, r]).is_err());
    assert!(Plan::new(MAX + 1, &pairs).is_err());
    assert!(Plan::new(MAX, &[r; K + 1]).is_err());
    assert!(Plan::new(1, &pairs).is_err());
}

#[test]
fn invalid_ages_are_atomic() {
    let t = straight(true, true);
    let plan = t.bind();
    let corruptions: &[fn(&mut Dense)] = &[
        |d| d.base[0] ^= 1,
        |d| d.ext[0] ^= 1,
        |d| {
            d.ext.pop();
        },
        |d| d.base.push(0),
        |d| d.used = WIDE + 1,
        |d| d.population -= 1,
        |d| d.wide[0].hi = 254,
        |d| d.wide.swap(42, 43),
        |d| d.wide[2] = d.wide[1],
        |d| d.wide[0] = d.wide[0].moved(MICRO as u32),
        |d| d.wide[127] = d.wide[127].moved((BASE + MAX) as u32),
        |d| d.wide[127].row = [255; 3],
        |d| d.ext[631] = 254,
        |d| d.base[2687] = 254,
    ];
    for edit in corruptions {
        let mut d = t.d.clone();
        edit(&mut d);
        let old = d.clone();
        assert!(apply(&mut d, &plan, &mut [Overflow::default(); WIDE], None).is_err());
        assert!(d == old);
    }
    let mut d = dense(64);
    d.base[MICRO] = 1;
    assert!(d.opening(64).is_err());
    d.base[MICRO] = 0;
    d.ext[64] = 255;
    assert!(d.opening(64).is_err());
    d.ext[64] = 0;
    d.wide[0].flags = 1;
    assert!(d.opening(64).is_err());
    assert!(plan.writes(129).is_err());
}

#[test]
fn install_and_owner_coverage() {
    let mut before = vec![0; MICRO];
    let mut after = before.clone();
    let swap = Swap {
        slot: 1,
        incoming: MESO + 1,
        outgoing: MESO + 2,
    };
    before[0] = swap.outgoing;
    after[0] = swap.incoming;
    verify_slots(&before, &after, &[swap], true).unwrap();
    verify_slots(&before, &before, &[], false).unwrap();
    assert!(verify_slots(&before, &after, &[], true).is_err());
    assert!(verify_slots(&before, &before, &[swap], true).is_err());
    assert!(verify_slots(&before, &after, &[swap], false).is_err());
    assert!(verify_slots(&before[1..], &after, &[swap], true).is_err());
    after[MICRO - 1] = 123;
    assert!(verify_slots(&before, &after, &[swap], true).is_err());
    let t = straight(true, false);
    let (old, new) = t.books();
    assert!(bind(old, new, &[], &t.d).is_err());
    assert!(bind(old, old, &t.ops, &t.d).is_err());
    assert!(bind(new, old, &t.ops, &t.d).is_err());
    assert!(bind(old, new, &[swap; K + 1], &t.d).is_err());
    let a = t.ops[0];
    let b = t.ops[1];
    for bad in [
        Swap { slot: 0, ..b },
        Swap { slot: 25_001, ..b },
        Swap { slot: a.slot, ..b },
        Swap { incoming: 0, ..b },
        Swap { incoming: 1, ..b },
        Swap {
            incoming: u32::MAX,
            ..b
        },
        Swap { outgoing: 0, ..b },
        Swap { outgoing: 1, ..b },
        Swap {
            outgoing: u32::MAX,
            ..b
        },
        Swap {
            outgoing: b.incoming,
            ..b
        },
        Swap {
            outgoing: a.incoming,
            ..b
        },
        Swap {
            incoming: a.outgoing,
            ..b
        },
        Swap {
            incoming: a.incoming,
            ..b
        },
        Swap {
            outgoing: a.outgoing,
            ..b
        },
    ] {
        assert!(validate_ops(&[a, bad]).is_err());
    }
    assert!(validate_ops(&[b, a]).is_err());
    let overflow = (MESO..=MESO + MAX as u32).collect::<Vec<_>>();
    let too_many = runrows(&overflow, 1024, RUN);
    assert!(bind(book(&too_many), book(&too_many), &[], &t.d).is_err());
    let first = Row {
        first: MESO,
        len: 16,
        mask: 0,
        kind: RUN,
    };
    let rows = [
        first,
        Row {
            first: MESO + 16,
            ..first
        },
    ];
    let mut holes = [[0; 16]; 2];
    holes[0][0] = 15;
    holes[1][0] = 15;
    let invalid = |rows: &[Row], masks: &[Mask]| assert!(Book { rows, masks }.validate().is_err());
    invalid(&rows, &holes);
    invalid(&rows[..1], &holes);
    invalid(&[Row { mask: 64, ..first }], &holes);
    invalid(
        &[Row {
            kind: SINGLE,
            ..first
        }],
        &holes[..1],
    );
    invalid(&[first; 1025], &holes);
    invalid(&[], &[[0; 16]; 65]);
    for mask in [0, 7, 65535] {
        holes[0][0] = mask;
        invalid(&rows[..1], &holes[..1]);
    }
}

#[test]
fn indexed_writer_matches_rebuild() {
    for i in 0..256 {
        let t = if i % 2 == 0 {
            near_masks(i)
        } else {
            far_masks(i)
        };
        let p = t.bind();
        let mut ma = t.ma.clone();
        let mut mb = t.mb.clone();
        let mut prefix = crate::masked::Prefix::empty();
        let mut owner = Masked::new(&t.a, &mut ma, 7, &mut prefix).unwrap();
        assert!(owner.prepare(6, &t.ops, &t.d).is_err());
        let edit = owner.prepare(7, &t.ops, &t.d).unwrap();
        assert_eq!(edit.plan().pairs(), p.pairs());
        assert_eq!(edit.plan().shifts(), p.shifts());
        let installed = edit.install();
        assert_eq!(installed.owner().masks(), t.mb);
        let mut prefix = crate::masked::Prefix::empty();
        let fresh = Masked::new(&t.b, &mut mb, 8, &mut prefix).unwrap();
        assert!(installed.owner().same_prefix(&fresh));
        installed.undo();
        assert_eq!(owner.masks(), t.ma);
        assert_eq!(owner.frontier(), 9);
        let mut opening = t.ma.clone();
        assert!(owner.same_prefix(
            &Masked::new(&t.a, &mut opening, 9, &mut crate::masked::Prefix::empty()).unwrap()
        ));
        let mut bad = t.ops.clone();
        bad[1].incoming = bad[0].incoming;
        assert!(owner.prepare(9, &bad, &t.d).is_err());
        assert!(owner.prepare(7, &t.ops, &t.d).is_err());
    }
}

#[test]
fn index_rejects_structure_and_generation_changes() {
    let t = straight(false, false);
    let mut prefix = crate::masked::Prefix::empty();
    let mut owner = Masked::new(&t.a, &mut [], 1, &mut prefix).unwrap();
    assert!(owner.prepare(1, &t.ops, &t.d).is_err());
    let mut t = near_masks(7);
    assert!(Masked::new(&t.a, &mut t.ma, 0, &mut crate::masked::Prefix::empty()).is_err());
    let mut prefix = crate::masked::Prefix::empty();
    let mut owner = Masked::new(&t.a, &mut t.ma, u64::MAX - 2, &mut prefix).unwrap();
    owner
        .prepare(u64::MAX - 2, &t.ops, &t.d)
        .unwrap()
        .install()
        .undo();
    assert_eq!(owner.frontier(), u64::MAX);
    assert!(owner.prepare(u64::MAX, &t.ops, &t.d).is_err());
    let rows = [
        Row {
            first: MESO,
            len: 6,
            kind: RUN,
            mask: 0,
        },
        Row {
            first: MESO + 6,
            len: 6,
            kind: RUN,
            mask: 1,
        },
    ];
    let mut masks = [[0; 16]; 2];
    for (a, b) in [(15, 15), (31, 31), (15, 31)] {
        masks[0][0] = a;
        masks[1][0] = b;
        let opening = masks;
        let mut prefix = crate::masked::Prefix::empty();
        let mut owner = Masked::new(&rows, &mut masks, 1, &mut prefix).unwrap();
        // A fifth hole on the left is fine. A sixth, or only three
        // remaining on the right, requires a different representation.
        let op = Swap {
            incoming: MESO + 5,
            outgoing: MESO + 6,
            slot: 1,
        };
        let ages = dense(12 - (a.count_ones() + b.count_ones()) as usize);
        assert_eq!(owner.prepare(1, &[op], &ages).is_ok(), a == 15 && b == 31);
        let reverse = Swap {
            incoming: op.outgoing,
            outgoing: op.incoming,
            ..op
        };
        assert!(owner.prepare(1, &[reverse], &ages).is_err());
        assert_eq!(owner.masks(), opening);
    }
}

#[test]
fn equal_population_does_not_bind_a_cache() {
    // Both independently validated books have the same owner token,
    // shape, population and named edits but differ below one drop.
    let t = far_masks(119);
    let mut changed = t.ma.clone();
    let mut closing = t.mb.clone();
    let x = (1..1024)
        .find(|&o| {
            changed[0][o / 64] >> (o % 64) & 1 == 0 && closing[0][o / 64] >> (o % 64) & 1 == 0
        })
        .unwrap();
    let y = (0..1024)
        .find(|&o| changed[16][o / 64] >> (o % 64) & 1 != 0)
        .unwrap();
    for m in [&mut changed, &mut closing] {
        m[0][x / 64] |= 1u64 << (x % 64);
        m[16][y / 64] &= !(1u64 << (y % 64));
    }
    let expected = bind(
        Book {
            rows: &t.a,
            masks: &changed,
        },
        Book {
            rows: &t.b,
            masks: &closing,
        },
        &t.ops,
        &t.d,
    )
    .unwrap();
    let old = t.bind();
    assert_eq!(
        (old.pairs()[1].drop, expected.pairs()[1].drop),
        (1016, 1015)
    );
    let mut prefix = crate::masked::Prefix::empty();
    let mut borrowed = Masked::new(&t.a, &mut changed, 17, &mut prefix).unwrap();
    let edit = borrowed.prepare(17, &t.ops, &t.d).unwrap();
    assert_eq!(edit.plan().pairs(), expected.pairs());
}

#[test]
fn final_ancient_slot_is_a_noncommuting_resource() {
    // One free overflow row. Two citizens at 254 vie in ascending row order.
    // For the other citizen the exact pinned fallback remains available.
    fn rebase(d: &mut Dense) {
        for z in &mut d.wide[..d.used] {
            z.hi = z.hi.saturating_add(1);
        }
        assert_eq!(d.used, 127);
        assert_eq!((d.base[0], d.ext[0]), (254, 254));
        // The earliest 254 is always physical base slot zero.
        d.wide.copy_within(..127, 1);
        d.wide[0] = Overflow {
            hi: 255,
            row: [0; 3],
            flags: 0,
        };
        d.used = 128;
        for x in &mut d.base[..MICRO] {
            *x = x.saturating_add(1)
        }
        d.ext[0] += 1;
    }
    fn exchange(d: &mut Dense) {
        let p = plan_of(1, &pairs_for(d, &[0], &[0], &[0]));
        let mut stage = [Overflow::default(); 128];
        apply(d, &p, &mut stage, None).unwrap();
    }
    let mut a = dense(1);
    for i in 1..128 {
        add_wide(&mut a, i, 256 + i as u16);
    }
    a.base[0] = 254;
    a.ext[0] = 254;
    let mut b = a.clone();
    rebase(&mut a);
    exchange(&mut a);
    exchange(&mut b);
    rebase(&mut b);
    assert_eq!(a.base, b.base);
    assert_eq!(a.ext, b.ext);
    assert_ne!(a.wide, b.wide);
    assert_eq!(a.wide[127].index(), BASE as u32);
    assert_eq!(b.wide[0].index(), 0);
    println!(
        "Same dense bytes, different overflow winners at rows {} and {}",
        a.wide[127].index(),
        b.wide[0].index()
    );
}

#[test]
fn unaligned_mask_pairs() {
    // Shift the raw start through every word phase. The common active
    // window crosses multiple words. Opposite ends have masked padding.
    for delta in 1..64usize {
        let mut old = [[0; 16]];
        let mut new = [[0; 16]];
        let row = Row {
            first: MESO + delta as u32,
            len: 1024,
            kind: RUN,
            mask: 0,
        };
        let left = [row];
        let right = [Row { first: MESO, ..row }];
        let mut closing = Vec::new();
        for i in 0..1024 {
            if i >= 960 || i % 97 == 1 {
                old[0][i / 64] |= 1u64 << (i % 64);
            } else {
                closing.push(row.first + i as u32);
            }
        }
        let incoming = closing.remove(401);
        let outgoing = row.first + 195;
        closing.push(outgoing);
        closing.sort_unstable();
        for i in 0..1024 {
            if closing.binary_search(&(MESO + i as u32)).is_err() {
                new[0][i / 64] |= 1u64 << (i % 64);
            }
        }
        let a = Book {
            rows: &left,
            masks: &old,
        };
        let b = Book {
            rows: &right,
            masks: &new,
        };
        let op = Swap {
            incoming,
            outgoing,
            slot: 1,
        };
        let d = dense(closing.len());
        let p = bind(a, b, &[op], &d).unwrap();
        assert_eq!(p.pairs()[0].drop, 401);
        assert_eq!(closing[p.pairs()[0].gain as usize], outgoing);
        check_trial(&d, closing.len(), p.pairs(), true);
    }
}

#[test]
fn concentrated_mask_edits_and_save() {
    // Move ten people between two runs on opposite sides of a group
    // boundary. Each prefix must reflect one signed change of magnitude 10.
    let mut rows = (0..128)
        .map(|i| Row {
            first: MESO + i * 32,
            len: 32,
            kind: RUN,
            mask: CLEAN,
        })
        .collect::<Vec<_>>();
    rows[62].mask = 0;
    rows[64].mask = 1;
    let mut masks = [[0; 16]; 2];
    masks[0][0] = 15;
    masks[1][0] = (1 << 14) - 1;
    let original = masks;
    let mut target = masks;
    target.swap(0, 1);
    let ops = (0..K as u32)
        .map(|i| Swap {
            slot: i + 1,
            incoming: rows[62].first + 4 + i,
            outgoing: rows[64].first + 4 + i,
        })
        .collect::<Vec<_>>();
    let n = 128 * 32 - 18;
    let mut d = dense(n);
    let initial = d.clone();
    let p = bind(
        Book {
            rows: &rows,
            masks: &masks,
        },
        Book {
            rows: &rows,
            masks: &target,
        },
        &ops,
        &d,
    )
    .unwrap();
    let mut prefix = crate::masked::Prefix::empty();
    let mut owner = Masked::new(&rows, &mut masks, 1, &mut prefix).unwrap();
    let mut save = crate::snapshot::Frozen::empty();
    let mut cut = crate::snapshot::Cut::start(&mut d, n, 1, &mut save).unwrap();
    let mut stage = [Overflow::default(); WIDE];
    // A failed age preflight or interruption publishes no patch.
    {
        let pending = owner.prepare(1, &ops, cut.live()).unwrap();
        assert!(cut
            .advance(pending.plan(), 1, 1, &mut stage, Some(5))
            .is_err());
    }
    assert_eq!(owner.masks(), original);
    let edit = owner.prepare(1, &ops, cut.live()).unwrap();
    assert_eq!(edit.plan().pairs(), p.pairs());
    cut.advance(edit.plan(), 1, 1, &mut stage, None).unwrap();
    let installed = edit.install();
    assert!(cut.live() == &scalar(&initial, n, p.pairs()));
    assert_eq!(installed.owner().masks(), target);
    assert!(installed.owner().same_prefix(
        &Masked::new(&rows, &mut target, 2, &mut crate::masked::Prefix::empty()).unwrap()
    ));
    cut.retreat(&p, 1, 1, &mut stage).unwrap();
    installed.undo();
    assert_eq!(owner.masks(), original);
    assert!(cut.live() == &initial);
}

#[test]
fn owner_projection_coverage() {
    let mut owners = vec![0; MICRO];
    owners[0] = MESO + 1;
    let mut d = dense(1);
    d.base[1..].fill(0);
    let mut rows = [
        Row {
            first: MESO,
            len: 1,
            kind: SINGLE,
            mask: CLEAN,
        },
        Row {
            first: MESO + 1,
            len: 1,
            kind: HOT,
            mask: CLEAN,
        },
    ];
    audit(&owners, &[MESO], book(&rows), &d).unwrap();
    assert!(audit(&owners, &[MESO + 1], book(&rows), &d).is_err());
    assert!(audit(&owners, &[MESO], book(&rows[1..]), &d).is_err());
    for bad in [u32::MAX, MESO, MESO + 1] {
        owners[MICRO - 1] = bad;
        assert!(audit(&owners, &[MESO], book(&rows), &d).is_err());
    }
    owners[MICRO - 1] = 0;
    d.base[MICRO - 1] = 1;
    assert!(audit(&owners, &[MESO], book(&rows), &d).is_err());
    d.base[MICRO - 1] = 0;
    rows[1].first += 1;
    assert!(audit(&owners, &[MESO], book(&rows), &d).is_err());
}
