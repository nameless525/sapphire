//! Q21 sums before capacity selection. A region can exceed the cut only
//! after several small events. Evicting its partial sum made the eight
//! loudest depend on event order during storms.

use super::*;
use std::cmp::Reverse;

type Ring64 = [ImpulseDedupEntry16; 64];
pub(super) type Onsets = [(u32, u64); IMPACT_ONSETS];

fn key(e: &ImpulseDedupEntry16) -> u64 {
    u64::from(e.pair_region_key_hi) << 32 | u64::from(e.pair_region_key_lo)
}

fn rank(e: &ImpulseDedupEntry16) -> (u32, Reverse<u64>) {
    (e.peak_impulse_q16, Reverse(key(e)))
}

fn q16(x: f32) -> u32 {
    (x * 65536.) as u32
}

#[inline(never)]
fn grouped(keys: &[u64], impulses: &[f32], mut push: impl FnMut(u64, u32)) -> u64 {
    let mut work = 0;
    if keys.len() <= 256 {
        let mut order = std::array::from_fn::<_, 256, _>(|i| i as u8);
        let ids = &mut order[..keys.len()];
        ids.sort_unstable_by(|&a, &b| {
            work += 1;
            keys[a as usize].cmp(&keys[b as usize])
        });
        let mut i = 0;
        while i < ids.len() {
            let k = keys[ids[i] as usize];
            let mut sum = 0u32;
            while i < ids.len() && keys[ids[i] as usize] == k {
                sum = sum.saturating_add(q16(impulses[ids[i] as usize]));
                i += 1;
                work += 1;
            }
            push(k, sum);
        }
    } else {
        // Beyond the 256-event fixture stream one key at a time with
        // constant memory. O(events * distinct keys), no truncation.
        let mut prev = 0;
        loop {
            let mut next = None;
            let mut sum = 0u32;
            for (&k, &x) in keys.iter().zip(impulses) {
                work += 1;
                if k <= prev || next.is_some_and(|v| v < k) {
                    continue;
                }
                if next != Some(k) {
                    next = Some(k);
                    sum = 0;
                }
                sum = sum.saturating_add(q16(x));
            }
            let Some(k) = next else {
                break;
            };
            push(k, sum);
            prev = k;
        }
    }
    work
}

/// Advance once per tick, including silent ticks. Refresh before a u32
/// timestamp could alias a very old record. At most 24 entries survive.
#[inline(never)]
fn refresh(ring: &mut Ring64, start: &impl Fn(u64) -> usize, now: u32, work: &mut u64) {
    let old = *ring;
    ring.fill(ImpulseDedupEntry16::default());
    for e in old {
        *work += 1;
        let k = key(&e);
        if k != 0 && now.wrapping_sub(e.last_tick) < IMPACT_COOLDOWN {
            for i in 0..64 {
                *work += 1;
                let at = (start(k) + i) & 63;
                if key(&ring[at]) == 0 {
                    ring[at] = e;
                    break;
                }
            }
        }
    }
}

pub(super) fn tick<'a>(
    ring: &mut Ring64,
    start: impl Fn(u64) -> usize,
    now: u32,
    keys: &[u64],
    impulses: &[f32],
    work: &mut u64,
    out: &'a mut Onsets,
) -> (&'a [(u32, u64)], u32) {
    assert_eq!(keys.len(), impulses.len());
    assert!(!keys.contains(&0), "zero marks an empty slot");
    if now & 0x7fff_ffff == 0 {
        refresh(ring, &start, now, work);
    }
    let mut fresh = 0u64;
    let mut refused = 0u32;
    let mut push = |k: u64, sum: u32| {
        let mut free = None;
        for step in 0..64 {
            *work += 1;
            let slot = (start(k) + step) & 63;
            let e = &mut ring[slot];
            let have = key(e);
            let cooling = now.wrapping_sub(e.last_tick) < IMPACT_COOLDOWN;
            if have == k {
                if cooling {
                    e.peak_impulse_q16 = e.peak_impulse_q16.saturating_add(sum);
                    return;
                }
                free = Some(slot);
                break;
            }
            if free.is_none() && (have == 0 || !cooling) {
                free = Some(slot);
            }
            if have == 0 {
                break;
            }
        }
        // The rank includes the whole unique key, so traversal order
        // cannot change a tie. Each fresh slot needs just one bit.
        let slot = if let Some(s) = free {
            fresh |= 1u64 << s;
            s
        } else {
            refused += 1;
            *work += u64::from(fresh.count_ones());
            let s = mask_slots(fresh).min_by_key(|&i| rank(&ring[i])).unwrap();
            if (sum, Reverse(k)) < rank(&ring[s]) {
                return;
            }
            s
        };
        ring[slot] = ImpulseDedupEntry16 {
            pair_region_key_lo: k as u32,
            pair_region_key_hi: (k >> 32) as u32,
            last_tick: now,
            peak_impulse_q16: sum,
        };
    };
    // <=40 events cannot exhaust capacity. Above it, group before eviction.
    if keys.len() <= 40 {
        for (&k, &v) in keys.iter().zip(impulses) {
            push(k, q16(v));
        }
    } else {
        let sort_work = grouped(keys, impulses, push);
        *work += sort_work;
    }

    // Stable rank by (larger impulse, smaller key). Keep just eight indices.
    let mut best = [0u8; IMPACT_ONSETS];
    let mut len = 0;
    for i in mask_slots(fresh) {
        ring[i].last_tick = now.wrapping_sub(IMPACT_COOLDOWN);
        let item = rank(&ring[i]);
        if item.0 <= IMPACT_J_MIN_Q16 {
            continue;
        }
        let mut pos = len;
        while pos > 0 && item > rank(&ring[best[pos - 1] as usize]) {
            if pos < IMPACT_ONSETS {
                best[pos] = best[pos - 1];
            }
            pos -= 1;
        }
        if pos < IMPACT_ONSETS {
            best[pos] = i as u8;
            len = (len + 1).min(IMPACT_ONSETS);
        }
    }
    for (&i, o) in best[..len].iter().zip(&mut out[..len]) {
        let e = &mut ring[i as usize];
        e.last_tick = now;
        *o = (e.peak_impulse_q16, key(e));
    }
    (&out[..len], refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p14_quiet_fragments_win_after_full_reduction() {
        for n in [64, 200, 512] {
            let mut keys: Vec<u64> = (1..=n).collect();
            let mut impulses = vec![1.; keys.len()];
            for _ in 0..10 {
                keys.push(n + 1);
                impulses.push(0.25);
            }
            for _ in 0..2 {
                let mut ring = [ImpulseDedupEntry16::default(); 64];
                let (got, lost) =
                    impact_onsets(&mut ring, impact_hash, 3, &keys, &impulses, &mut 0);
                assert_eq!(got[0], (163840, n + 1));
                assert_eq!(got[7], (65536, 7));
                assert_eq!(lost as u64, n + 1 - 64);
                keys.reverse();
                impulses.reverse();
            }
        }
    }

    #[test]
    fn p14_wrap_preserves_current_onsets_and_expires_old_tombstones() {
        let mut ring = [ImpulseDedupEntry16::default(); 64];
        for now in [1, 1 << 31, u32::MAX - 1, 0, 1, 2] {
            let keys: &[u64] = match now {
                0 => &[7],
                1 => &[1],
                2 => &[7],
                n if n == 1 << 31 => &[],
                _ => &[7],
            };
            let got = impact_onsets(
                &mut ring,
                impact_hash,
                now,
                keys,
                &[1.][..keys.len()],
                &mut 0,
            );
            assert_eq!(got.0.len(), usize::from(now != 0 && !keys.is_empty()));
        }
    }
}
