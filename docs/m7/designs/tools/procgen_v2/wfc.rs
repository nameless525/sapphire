//! P10 off-step variant. A socket-equality relation is a disjoint union
//! of complete bipartite graphs. On the 48-tile ROM, use five spare rows
//! per direction to encode these classes. A union of supported destinations
//! takes five word tests for *any* multi-tile domain. The change is local to
//! arc revision. Queue insertion order, MRV, random draws, trail and undo
//! stay identical. The historical benchmark retains per-tile support checks.

use super::*;

pub(super) const SOCKETS: usize = 5;

// Validate the whole equality factorization at cook time. A ruleset without
// spare rows, with another socket or with a tile-specific exception must use
// the original propagation. The first P10_T compatibility rows never change.
fn compile(rom: &mut WfcRulesetRom) -> bool {
    if P10_T + SOCKETS > rom.compat[0].len() {
        return false;
    }
    for d in 0..4 {
        let classes = &mut rom.compat[d][P10_T..P10_T + SOCKETS];
        classes.fill(0);
        for (t, sockets) in rom.sockets.iter().enumerate() {
            let Some(class) = classes.get_mut(sockets[d] as usize) else {
                return false;
            };
            *class |= 1 << t;
        }
    }
    (0..4).all(|d| (0..P10_T).all(|t| supports(rom, d, 1 << t) == rom.compat[d][t]))
}

#[inline(always)]
pub(super) fn supports(rom: &WfcRulesetRom, d: usize, domain: u64) -> u64 {
    let mut out = 0;
    for s in P10_T..P10_T + SOCKETS {
        let present = (domain & rom.compat[d][s]) != 0;
        out |= 0u64.wrapping_sub(u64::from(present)) & rom.compat[d ^ 1][s];
    }
    out
}

// Independent queue walk over socket IDs on emitted wire cells. Check the
// locked and unlocked traversals from scratch, including the return path
// (every traversed connection has equal, nonzero sockets on both ends).
fn check_floor(rom: &WfcRulesetRom, cells: &[WfcCellOut16; P10_N], pins: [usize; 4]) {
    let [entry, key, lock, exit] = pins;
    let socket = |i: usize, d: usize| rom.sockets[cells[i].tile_id as usize][d];
    assert_eq!(pins.map(|i| cells[i].tile_id as usize), [44, 45, 46, 47]);
    for i in 0..P10_N {
        assert_eq!(cells[i].tile_id >= 44, pins.contains(&i));
        for d in 0..4 {
            let opposite = p10_neighbor(i, d).map_or(0, |n| socket(n, d ^ 1));
            assert_eq!(socket(i, d), opposite);
        }
    }
    for locked in [true, false] {
        let mut seen = [false; P10_N];
        let mut queue = std::collections::VecDeque::from([entry]);
        seen[entry] = true;
        while let Some(i) = queue.pop_front() {
            if locked && i == lock {
                continue;
            }
            for d in 0..4 {
                if socket(i, d) != 0 {
                    let n = p10_neighbor(i, d).unwrap();
                    if !seen[n] {
                        seen[n] = true;
                        queue.push_back(n);
                    }
                }
            }
        }
        assert!(seen[key] && seen[lock]);
        assert_eq!(seen[exit], !locked);
        if !locked {
            assert!((0..P10_N).all(|i| seen[i] || (0..4).all(|d| socket(i, d) == 0)));
        }
    }
}

fn verify(rom: &WfcRulesetRom) -> (u64, u32, u32, u32) {
    let mut rng = crate::SplitMix64::new(0x5a99_0010_4010_0010);
    let (mut a, mut b) = (WfcOffStepScratch::new_boxed(), WfcOffStepScratch::new_boxed());
    let mut left = [WfcCellOut16::default(); P10_N];
    let mut right = left;
    let mut h = Fnv1a64::new();
    let (mut backtracks, mut restarts, mut fallbacks) = (0, 0, 0);
    for i in 0..1000u32 {
        let seed = match i {
            0 => 0,
            1 => u64::MAX,
            2 => u64::MAX - 2,
            _ => rng.next_u64(),
        };
        let f = i % P10_FLOORS as u32;
        let p = a.solve::<false>(rom, seed, f, f == 7, &mut left, i + 100);
        let q = b.solve::<true>(rom, seed, f, f == 7, &mut right, i + 100);
        assert_eq!(
            (p.backtracks, p.restarts, p.used_fallback),
            (q.backtracks, q.restarts, q.used_fallback)
        );
        assert_eq!(left, right, "seed {seed} floor {f}");
        check_floor(rom, &right, p10_pins(seed, f));
        backtracks += q.backtracks;
        restarts += q.restarts;
        fallbacks += u32::from(q.used_fallback);
        for c in right {
            h.write_bytes(&c.to_le_bytes());
        }
    }
    (h.finish(), backtracks, restarts, fallbacks)
}

fn run<const GROUPED: bool>(
    scratch: &mut WfcOffStepScratch,
    rom: &WfcRulesetRom,
    out: &mut [WfcCellOut16; P10_N],
    work: &mut u64,
) -> u64 {
    let mut acc = 0;
    *work = 0;
    for f in 0..P10_FLOORS as u32 {
        let floor = scratch.solve::<GROUPED>(rom, 0x5a99_0010_4010_0010, f, f == 7, out, 100 + f);
        *work += floor.work;
        std::hint::black_box(&*out);
        acc ^= u64::from(out[100].tile_id) << (8 * f);
    }
    acc
}

/// Compare the grouped solver directly to the existing P10 optimized worker.
pub fn benchmark() {
    let mut rom = p10_build_ruleset();
    assert!(compile(&mut rom));
    let (digest, backtracks, restarts, fallbacks) = verify(&rom);
    let (mut left, mut right) = (WfcOffStepScratch::new_boxed(), WfcOffStepScratch::new_boxed());
    let mut a = [WfcCellOut16::default(); P10_N];
    let mut b = a;
    let (mut per_tile, mut grouped) = (0, 0);
    let (base, fast, x, y) = measure_pair_us(
        2,
        7,
        || run::<false>(&mut left, &rom, &mut a, &mut per_tile),
        || run::<true>(&mut right, &rom, &mut b, &mut grouped),
    );
    assert_eq!(x, y);
    println!(
        concat!(
            r#"{{"schema_version":1,"baseline":"P10 per-tile supports","scratch_bytes":{},"compat_bytes":{},"#,
            r#""rom_bytes":{},"wire_bytes":{},"timed_floors":8,"base_work":{},"grouped_work":{},"base_us":{:.3},"grouped_us":{:.3},"#,
            r#""verified_floors":1000,"digest":"0x{:016x}","backtracks":{},"restarts":{},"fallbacks":{}}}"#
        ),
        size_of::<WfcOffStepScratch>(),
        size_of_val(&rom.compat),
        size_of_val(&rom),
        size_of_val(&a),
        per_tile,
        grouped,
        base,
        fast,
        digest,
        backtracks,
        restarts,
        fallbacks
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_factorization_matches_union_on_every_basis_and_random_domain() {
        let mut rom = p10_build_ruleset();
        assert!(compile(&mut rom));
        let mut rng = crate::SplitMix64::new(u64::MAX);
        for d in 0..4 {
            for i in 0..4096 {
                let bits = match i {
                    0 => 0,
                    1 => (1 << P10_T) - 1,
                    _ => rng.next_u64() & ((1 << P10_T) - 1),
                };
                let expected = (0..P10_T)
                    .filter(|t| (bits >> t) & 1 != 0)
                    .fold(0u64, |m, t| m | rom.compat[d][t]);
                assert_eq!(supports(&rom, d, bits), expected);
            }
        }
    }

    #[test]
    fn a_single_exception_or_unknown_socket_refuses_grouping() {
        let mut rom = p10_build_ruleset();
        rom.compat[1][0] ^= 1;
        assert!(!compile(&mut rom));
        let mut rom = p10_build_ruleset();
        rom.sockets[P10_TILE_LOCK][2] = u8::MAX;
        assert!(!compile(&mut rom));
    }

    #[test]
    fn grouped_supports_preserve_one_thousand_seeded_wire_floors() {
        let mut rom = p10_build_ruleset();
        assert!(compile(&mut rom));
        let (_, backtracks, _, fallbacks) = verify(&rom);
        assert!(backtracks >= 125);
        assert_eq!(fallbacks, 0);
    }

    #[test]
    fn a_reachable_key_and_a_reachable_lock_cannot_hide_an_exit_bypass() {
        let mut rom = p10_build_ruleset();
        let mut scratch = WfcOffStepScratch::new_boxed();
        let pins = p10_pins(17, 0);
        let mut out = [WfcCellOut16::default(); P10_N];
        scratch.write_rom_fallback_floor(&rom, pins, &mut out, 0);
        assert!(scratch.verify_bt2_connectivity(&rom, pins, &mut 0));
        // Connect the room above the lock to the sanctum through a new corner.
        let exit = pins[3];
        let room = (scratch.domain[exit - P10_W - 1]).trailing_zeros() as usize;
        rom.protos[room].exits_mask |= P10_EXIT_E;
        scratch.domain[exit - P10_W] = 1 << 6; // S+W
        rom.protos[P10_TILE_EXIT].exits_mask |= P10_EXIT_N;
        assert!(!scratch.verify_bt2_connectivity(&rom, pins, &mut 0));
        assert!(scratch.bt2_visited[exit >> 6] & (1 << (exit % 64)) != 0);
    }
}
