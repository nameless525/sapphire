use super::*;
use checks::{broad, one, GEN};

fn item() -> Source {
    Source {
        key: (u64::MAX, 0),
        features: [0; 24],
        weighted: [0.; 24],
        tags: Tag {
            rig: 12,
            style: 1,
            load: 2,
            direction: 4,
        },
        predicate: Pred {
            sets: 1 << 63,
            support: 0,
            valid: true,
            lead: 128,
            stance: 4,
        },
        penalty: 0,
    }
}

#[test]
fn source_boundaries() {
    checks::boundary_checks();
    let r = item();
    let reject = |rows: &[Source]| Bank::cook(rows, GEN, 12).err().unwrap();
    assert_eq!(reject(&[]), "row count");
    assert_eq!(reject(&vec![r; 18001]), "row count");
    assert_eq!(Bank::cook(&[r], GEN, 9).err(), Some("rig"));
    assert_eq!(
        reject(&[Source {
            tags: Tag { rig: 8, ..r.tags },
            ..r
        }]),
        "clip tags"
    );
    assert_eq!(
        reject(&[Source {
            features: [-65; 24],
            ..r
        }]),
        "i7 range"
    );
    for bad in [
        Pred {
            lead: 0,
            ..r.predicate
        },
        Pred {
            stance: 0,
            ..r.predicate
        },
        Pred {
            support: 4096,
            ..r.predicate
        },
    ] {
        assert_eq!(
            reject(&[Source {
                predicate: bad,
                ..r
            }]),
            "predicate"
        );
    }
    let extreme = Source {
        key: (u64::MAX, u32::MAX),
        features: [-64; 24],
        penalty: 35,
        ..r
    };
    let bank = Bank::cook(&[extreme], GEN, 12).unwrap();
    assert_eq!(
        one(
            &[extreme],
            &bank,
            Query {
                features: [63; 24],
                ..broad(&r)
            }
        ),
        Some((NO - 1, extreme.key))
    );
    assert!(one(
        &[extreme],
        &bank,
        Query {
            features: [64; 24],
            ..broad(&r)
        }
    )
    .is_none());
}

#[test]
fn all_feet() {
    let r = item();
    // The tempting zero-cost candidate is wrong by one foot. Include all
    // four clip-driven legs, including the one above the eighth mask bit.
    for foot in 0..12 {
        let alt = Source {
            key: (r.key.0, 1),
            penalty: 35,
            predicate: Pred {
                support: 1 << foot,
                ..r.predicate
            },
            ..r
        };
        let rows = [r, alt];
        let bank = Bank::cook(&rows, GEN, 12).unwrap();
        let q = Query {
            required: 1 << foot,
            care: 4095,
            ..broad(&r)
        };
        assert_eq!(one(&rows, &bank, q), Some((53, alt.key)));
        assert_eq!(
            one(
                &rows,
                &bank,
                Query {
                    care: q.care ^ (1 << foot),
                    ..q
                }
            ),
            Some((18, r.key))
        );
    }
    let mut seen = 0u16;
    for channel in 0..8 {
        seen |= 1 << gait::endpoint(12, channel)
    }
    assert_eq!(4095 ^ seen, (1 << 2) | (1 << 3) | (1 << 8) | (1 << 9));
}

#[test]
fn packing() {
    let mut seed = 119u64;
    // All eight widths, all shifts, arbitrary neighbouring bytes after
    // the last field, alternating ends of the i7 cube and zero strides.
    let mut covered = [[false; 8]; 8];
    for k in 0..1024 {
        let mut b = Aabb {
            lo: [-64; 24],
            hi: [63; 24],
        };
        let mut bytes = [0u8; 32];
        let mut actual = [0i8; 24];
        let mut pos = 0;
        for (i, v) in actual.iter_mut().enumerate() {
            let width = if k < 8 {
                k
            } else {
                (checks::next(&mut seed) >> 61) as usize
            };
            covered[width][pos % 8] = true;
            let span = (1u16 << width) - 1;
            b.hi[i] = -64 + span as i8;
            let delta = if k == 7 {
                span
            } else {
                checks::next(&mut seed) as u16 & span
            };
            *v = -64 + delta as i8;
            for bit in 0..width {
                bytes[pos / 8] |= (((delta >> bit) & 1) as u8) << (pos % 8);
                pos += 1
            }
        }
        bytes[b.stride()..].fill(255);
        assert_eq!(decode::unpack(&b, &bytes), Some(actual));
        for v in [-64, 0, 63] {
            let q = [v; 24];
            let d2 = actual
                .iter()
                .map(|&x| (i32::from(x) - i32::from(v)).pow(2))
                .sum();
            assert_eq!(decode::Plan::new(&b, &q).score(&bytes), d2);
            assert_eq!(decode::bound(&b, &q), decode::scalar_bound(&b, &q));
        }
    }
    assert!(covered.iter().flatten().all(|&v| v));
}

#[test]
fn corrupt_binding() {
    let rows = gait::generate(12, 600, 2);
    let mut b = Bank::cook(&rows, GEN, 12).unwrap();
    assert!(b.validate(&rows, GEN + 1, 12).is_err());
    assert!(b.validate(&rows, GEN, 8).is_err());
    macro_rules! mutate {
        ($slot:expr,$bad:expr) => {{
            let save = $slot;
            $slot = $bad;
            assert!(b.validate(&rows, GEN, 12).is_err(), "{}", stringify!($slot));
            $slot = save;
        }};
    }
    mutate!(b.h.n_rows, 0);
    mutate!(b.h.bytes, u32::MAX);
    mutate!(b.h.scale[1], f32::NAN);
    mutate!(b.clips[0].first, 1);
    mutate!(b.clips[0].start, u32::MAX);
    mutate!(b.clips[0].gap.hi[21], 64);
    mutate!(b.clips[0].min_pen, 255);
    mutate!(b.clips[0].bb.hi[0], -65);
    mutate!(b.clips[0].sets, 0);
    mutate!(b.leaves[0].offset, u32::MAX);
    mutate!(b.leaves[0].n, 65);
    mutate!(b.leaves[0].stride, 255);
    mutate!(b.leaves[0].present, 0);
    mutate!(b.clips[0].enabled, b.clips[0].enabled ^ 1);
    mutate!(b.leaves[0].bb.lo[0], -65);
    mutate!(b.predicates[0][0], 255);
    mutate!(b.predicates[0][2], b.predicates[0][2] ^ 128);
    mutate!(b.meta[0][0], b.meta[0][0] ^ 1);
    mutate!(b.meta[0][2], 255);
    mutate!(b.data[0], b.data[0] ^ 1);
    let last = b.data.len() - 1;
    mutate!(b.data[last], 1);
    b.validate(&rows, GEN, 12).unwrap();
}

#[test]
fn capacities() {
    let r = item();
    let mut rows: Vec<_> = (0u32..64 * 41)
        .map(|i| Source {
            key: ((i / 64) as u64, i % 64),
            predicate: Pred {
                sets: 1 + u64::from(i % 256),
                ..r.predicate
            },
            ..r
        })
        .collect();
    let exact = Bank::cook(&rows[..64 * 40], GEN, 12).unwrap();
    assert_eq!(exact.predicates.len(), 2560);
    assert_eq!(exact.sets.len(), 256);
    assert_eq!(Bank::cook(&rows, GEN, 12).err(), Some("bank predicates"));
    rows.clear();
    let mut seed = 1388;
    for k in 0..1500 {
        let features = std::array::from_fn(|_| (checks::next(&mut seed) >> 57) as i8 - 64);
        for lane in 0..12 {
            rows.push(Source {
                key: (0, k * 12 + lane),
                features,
                ..r
            });
        }
    }
    assert_eq!(Bank::cook(&rows, GEN, 12).err(), Some("leaf capacity"));
    for row in &mut rows {
        row.features = std::array::from_fn(|_| (checks::next(&mut seed) >> 57) as i8 - 64)
    }
    assert_eq!(Bank::cook(&rows, GEN, 12).err(), Some("byte capacity"));
}

#[test]
fn continuation() {
    let rows = gait::generate(8, 600, 0);
    let bank = Bank::cook(&rows, GEN, 8).unwrap();
    let cur = checks::verify_rows(&rows, &bank, false);
    checks::cursor_controls(&rows, &bank, &cur);
    let i = rows.iter().position(|r| r.predicate.valid).unwrap();
    let r = rows[i];
    let q = Query {
        cursor: Some(cur[i]),
        continuation: Some(rows[i + 1].key),
        active: Some(r.key.0),
        ..broad(&r)
    };
    let mut w = Work::default();
    assert_eq!(bank.search(&q, &mut w).map(|v| v.0), one(&rows, &bank, q));
    assert_eq!(w.seed, 0);
    for bad in [
        Tag {
            style: !r.tags.style,
            ..q.tags
        },
        Tag {
            direction: !r.tags.direction,
            ..q.tags
        },
        Tag {
            load: !r.tags.load,
            ..q.tags
        },
    ] {
        assert!(one(
            &rows,
            &bank,
            Query {
                tags: bad,
                only: Some(r.key),
                continuation: Some(r.key),
                ..q
            }
        )
        .is_none());
    }
}

#[test]
fn ties() {
    let r = item();
    let mut source: Vec<_> = (0..512)
        .map(|n| Source {
            key: (u64::MAX, n),
            features: [if n % 2 == 0 { 1 } else { -1 }; 24],
            ..r
        })
        .collect();
    let bank = Bank::cook(&source, GEN, 12).unwrap();
    let cur = checks::verify_rows(
        &source
            .iter()
            .map(|s| Source {
                weighted: s.features.map(f64::from),
                ..*s
            })
            .collect::<Vec<_>>(),
        &bank,
        false,
    );
    let q = Query {
        cursor: Some(cur[511]),
        continuation: Some(cur[511].key),
        active: Some(r.key.0),
        ..broad(&r)
    };
    assert_eq!(one(&source, &bank, q), Some((24, r.key)));
    source.reverse();
    let shuffled = Bank::cook(&source, GEN, 12).unwrap();
    assert_eq!(bank.meta, shuffled.meta);
    assert_eq!(bank.data, shuffled.data);
    let flat = flat::Flat::new(&source, GEN);
    assert!(flat.bytes() > shuffled.used_bytes());
    assert_eq!(flat.search(&q), one(&source, &shuffled, q));
}

#[test]
fn admission() {
    use bind::{admit, Charge};
    let c = Charge {
        species: 1,
        generation: GEN,
        image: CAP - 100,
        additional: 100,
    };
    let mut four: Vec<_> = (1..=4).map(|species| Charge { species, ..c }).collect();
    let other = 32 * 1024 * 1024 - 4 * CAP;
    assert_eq!(admit(&four, other), Ok(4 * CAP));
    assert_eq!(admit(&four, other + 1), Err("shared clip bank"));
    assert_eq!(admit(&[c, c], 0), Err("duplicate generation"));
    assert_eq!(
        admit(
            &[Charge {
                additional: 101,
                ..c
            }],
            0
        ),
        Err("index limit")
    );
    assert_eq!(
        admit(
            &[Charge {
                additional: usize::MAX,
                ..c
            }],
            0
        ),
        Err("charge overflow")
    );
    four.push(Charge {
        species: 5,
        image: 1024,
        ..c
    });
    assert_eq!(admit(&four, 0), Err("species limit"));
    four[4] = Charge {
        generation: GEN + 1,
        ..c
    };
    assert_eq!(admit(&four, 0), Err("search pool"));
    four[4].image = TOTAL - 4 * CAP - 100;
    assert_eq!(admit(&four, 0), Ok(TOTAL));
}

#[test]
fn sparse_masks_and_holes() {
    let mut seed = 3981;
    let mut rows = gait::generate(12, 60 * 24, 9);
    for (i, r) in rows.iter_mut().enumerate() {
        let ordinal = i as u32 % 24;
        r.key.1 = u32::MAX - (23 - ordinal) * 1373;
        r.features = std::array::from_fn(|_| (checks::next(&mut seed) >> 57) as i8 - 64);
        r.weighted = r.features.map(f64::from);
        r.predicate.sets = match i % 4 {
            0 => u64::MAX,
            1 => 0,
            2 => 1 << 63,
            _ => 1 << (checks::next(&mut seed) >> 58),
        };
        r.predicate.support = (checks::next(&mut seed) >> 52) as u16;
        r.predicate.lead = 1 << (checks::next(&mut seed) >> 61);
        r.predicate.valid = checks::next(&mut seed) >> 61 != 0;
    }
    let bank = Bank::cook(&rows, GEN, 12).unwrap();
    let flat = flat::Flat::new(&rows, GEN);
    let mut empty = 0;
    for j in 0..2048 {
        let r = &rows[checks::next(&mut seed) as usize % rows.len()];
        let mut q = broad(r);
        q.features = std::array::from_fn(|_| (checks::next(&mut seed) >> 57) as i8 - 64);
        if j % 7 != 0 {
            q.mask = checks::next(&mut seed)
        }
        if j % 3 == 0 {
            q.tags = r.tags
        }
        if j % 5 != 0 {
            q.care = (checks::next(&mut seed) >> 52) as u16;
            q.required = r.predicate.support
        }
        if j % 2 == 0 {
            q.lead = r.predicate.lead
        }
        if j % 3 == 1 {
            q.stance = r.predicate.stance
        }
        if j % 4 == 0 {
            q.active = Some(r.key.0)
        }
        if j % 31 == 0 {
            q.only = Some(r.key)
        }
        let expected = one(&rows, &bank, q);
        assert_eq!(flat.search(&q), expected);
        assert_eq!(
            bank.visit::<false>(&q, &mut Work::default()).map(|x| x.0),
            expected
        );
        empty += usize::from(expected.is_none());
    }
    assert!(empty > 0 && empty < 2048);
}

#[path = "contact.rs"]
mod contact;
