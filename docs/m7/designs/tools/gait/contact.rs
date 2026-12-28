//! A separate, annotated 48-tick stride on a moving deck. Measure the
//! selected clip's terminal anchors, including the four unsearched feet.
//! This fixture has no terrain solver, skeletal IK, skinning or game events.
use super::*;

const CLIP: u64 = 51;
const PERIOD: u32 = 48;
const STANCE: u32 = 28;
const STEP: f64 = 0.012; // metres per owner tick, measured leg length 1 m

fn offset(legs: usize, foot: usize) -> u32 {
    ((foot / 2) * 48 / (legs / 2) + (foot % 2) * 24) as u32
}

fn track(legs: usize, tick: u32, foot: usize) -> (bool, f64, f64) {
    let phase = (tick + offset(legs, foot)) % PERIOD;
    let u = (f64::from(phase) - 28.).max(0.) / 20.;
    let travel = 48. * u * u * (3. - 2. * u);
    (
        phase < STANCE,
        STEP * (14. - f64::from(phase) + travel),
        1.6 * u * u * (1. - u) * (1. - u),
    )
}

fn sample(legs: usize, tick: u32) -> Source {
    let mut r = item();
    r.key = (CLIP, tick);
    r.tags.rig = legs as u8;
    for foot in 0..legs {
        if track(legs, tick, foot).0 {
            r.predicate.support |= 1 << foot;
        }
    }
    let channels = legs.min(8);
    for i in 0..channels {
        let (_, z, h) = track(legs, tick, gait::endpoint(legs, i));
        r.weighted[i] = 64. * z;
        r.weighted[i + channels] = 190. * h;
    }
    r.features = r.weighted.map(|v| v.round_ties_even() as i8);
    r
}

fn query(row: &Source) -> Query {
    Query {
        care: (1 << row.tags.rig) - 1,
        required: row.predicate.support,
        active: Some(CLIP),
        ..broad(row)
    }
}

// Independent annotation on the unwrapped control axis. A contact at the
// right endpoint belongs to the next stride segment exactly once.
fn annotation(legs: usize, quarter: i32, foot: usize) -> (bool, f64) {
    let start = -(offset(legs, foot) as i32);
    let turn = (quarter - 4 * start).div_euclid(4 * PERIOD as i32);
    let onset = start + turn * PERIOD as i32;
    (
        quarter < 4 * (onset + STANCE as i32),
        f64::from(onset + 14) * STEP,
    )
}

fn deck_z(quarter: i32, foot: usize, z: f64) -> f64 {
    // A rigid translating, yawing carrier and a world origin change.
    let t = f64::from(quarter) / 4.;
    let u = (t - 48.) / 160.;
    let (s, c) = (2. * u / (1. + u * u), (1. - u * u) / (1. + u * u));
    let base = if quarter < 157 {
        1_000_000.
    } else {
        -1_000_000.
    };
    let (tx, tz) = (base + 0.01 * t, -base + 0.025 * t);
    let x = if foot & 1 == 0 { -0.3 } else { 0.3 };
    let world = (tx + c * x + s * z, tz - s * x + c * z);
    s * (world.0 - tx) + c * (world.1 - tz)
}

#[test]
fn moving_deck() {
    for legs in [4, 6, 8, 12] {
        let rows: Vec<_> = (0..PERIOD).step_by(2).map(|t| sample(legs, t)).collect();
        let bank = Bank::cook(&rows, GEN, legs).unwrap();
        let (mut checks, mut secondary) = (0, 0);
        let (mut max_error, mut wrong) = (0f64, 0f64);
        let mut slipped = 0;
        let mut at_plant = [None; 12];
        for right in (2..=2 * PERIOD).step_by(2) {
            let opening = &rows[((right - 2) % PERIOD / 2) as usize];
            let (_, cursor) = bank.search(&query(opening), &mut Work::default()).unwrap();
            assert_eq!(cursor.key, opening.key);
            // Resolve both ends of the source clip span, not another search
            // on an interpolated pose. The last sample wraps to frame zero.
            let t = cursor.key.1;
            let end = (t + 2) % PERIOD;
            for q in 0..8 {
                let quarter = (4 * right as i32 - 8) + q;
                let alpha = f64::from(q) / 8.;
                let root = STEP * f64::from(quarter) / 4.;
                for (foot, plant) in at_plant[..legs].iter_mut().enumerate() {
                    let (loaded, mark) = annotation(legs, quarter, foot);
                    let (active, a, _) = track(legs, t, foot);
                    assert_eq!(active, loaded);
                    if !loaded {
                        *plant = None;
                        continue;
                    }
                    let (_, b, _) = track(legs, end, foot);
                    let hip = 0.46 - 0.92 * (foot / 2) as f64 / (legs / 2 - 1) as f64;
                    let from_clip = deck_z(quarter, foot, root + hip + a + alpha * (b - a));
                    checks += 1;
                    max_error = max_error.max((from_clip - (hip + mark)).abs());
                    if let Some(i) = (0..legs.min(8)).position(|i| gait::endpoint(legs, i) == foot)
                    {
                        let x = f64::from(opening.features[i]) / 64.;
                        let y = f64::from(rows[(end / 2) as usize].features[i]) / 64.;
                        let bad = deck_z(quarter, foot, root + hip + x + alpha * (y - x));
                        let first = plant.get_or_insert(bad);
                        wrong = wrong.max((bad - *first).abs());
                        slipped += usize::from((bad - *first).abs() >= 0.005);
                    } else {
                        secondary += 1
                    }
                }
            }
        }
        assert_eq!(checks, legs * 2 * 28 * 4);
        assert_eq!(secondary, legs.saturating_sub(8) * 2 * 28 * 4);
        assert!(max_error < 1e-8 && wrong >= 0.005 && slipped > 0);
        println!("legs={legs} samples={checks} secondary={secondary} clip_error_m={max_error:.3e} bad_slide_mm={:.5} bad_samples={slipped}",wrong*1000.);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Frame {
    revision: u64,
    supports: u16,
    carriers: [u32; 12],
    onset_count: u32,
    at: Key,
}

/// The accepted previous frame is immutable. Stage every landing together
/// and publish a replacement only after the final support has been checked.
fn settle(old: Frame, pick: Cursor, row: Source, probe: [u32; 12]) -> Result<Frame, &'static str> {
    if pick.generation != old.revision || row.key != pick.key {
        return Err("binding");
    }
    let mut pending = old;
    pending.at = pick.key;
    for (i, &revision) in probe.iter().enumerate() {
        let bit = 1 << i;
        let expected = annotation(12, pick.key.1 as i32 * 4, i).0;
        if expected != (row.predicate.support & bit != 0) {
            return Err("phase");
        }
        if expected {
            if revision == 0 || old.carriers[i] != revision {
                return Err("carrier");
            }
            if old.supports & bit == 0 {
                pending.onset_count += 1;
            }
            pending.supports |= bit;
        } else {
            pending.supports &= !bit;
        }
    }
    Ok(pending)
}

#[test]
fn secondary_carrier() {
    let row = sample(12, 16);
    let previous = sample(12, 14);
    let old = Frame {
        revision: GEN,
        supports: previous.predicate.support,
        carriers: [7; 12],
        onset_count: 0,
        at: previous.key,
    };
    let bank = Bank::cook(&[row], GEN, 12).unwrap();
    let (_, pick) = bank.search(&query(&row), &mut Work::default()).unwrap();
    let committed = settle(old, pick, row, [7; 12]).unwrap();
    assert_eq!(committed.supports, row.predicate.support);
    assert_eq!(committed.onset_count, 2);
    assert_eq!(settle(committed, pick, row, [7; 12]), Ok(committed));
    // Limb 8 (zero-based, pair 5) lands together with limb 3 (pair 2).
    // Lose the later carrier after staging the first onset.
    assert_eq!(committed.supports & !old.supports, (1 << 3) | (1 << 8));
    let mut probe = [7; 12];
    probe[8] = 8;
    assert_eq!(settle(old, pick, row, probe), Err("carrier"));
    assert_eq!(old.onset_count, 0);
    assert_eq!(settle(old, pick, row, [7; 12]), Ok(committed));
    let refreshed = Bank::cook(&[row], GEN + 1, 12).unwrap();
    let mut q = query(&row);
    assert!(refreshed.search(&q, &mut Work::default()).is_none());
    q.generation += 1;
    q.cursor = Some(pick);
    q.continuation = Some(pick.key);
    let mut w = Work::default();
    let (_, fresh) = refreshed.search(&q, &mut w).unwrap();
    assert_eq!(w.seed, 0);
    assert_eq!(settle(old, fresh, row, [7; 12]), Err("binding"));

    // Only an unsearched limb changed. The primary feature vector is
    // identical. The obsolete take wins a tie if that bit is ignored.
    let mut bad = row;
    bad.key.0 = 1;
    bad.predicate.support ^= 1 << 8;
    let bank = Bank::cook(&[bad, row], GEN, 12).unwrap();
    let full = Query {
        active: None,
        ..query(&row)
    };
    assert_eq!(
        bank.search(&full, &mut Work::default()).unwrap().1.key,
        row.key
    );
    let partial = Query {
        care: full.care ^ (1 << 8),
        ..full
    };
    let (_, wrong) = bank.search(&partial, &mut Work::default()).unwrap();
    assert_eq!(wrong.key, bad.key);
    assert_eq!(settle(old, wrong, bad, [7; 12]), Err("phase"));
}
