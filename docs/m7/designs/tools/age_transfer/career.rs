//! A closed, host-only bridge to the day-seven occupation exchange. Independently
//! reconstruct its slots, age ranks and map. The caller owns the actual W15
//! biography proof, settlement, reservations and gameplay publication.
use crate::age::{Overflow, Plan};
use crate::fixture::{add_wide, audit, book, dense, scalar, valley_rows, Trace};
use crate::resident::{Map, Work};
use crate::roster::{bind, verify_slots, Swap};
use crate::snapshot::Cut;
use crate::{Check, COHORT, LOG, MAX, MESO, MICRO, WIDE};

const A: u32 = MESO + 0xcc5;
const C: u32 = MESO + 3 * COHORT;
type Rows = [(u32, usize, usize, usize); 4];
const ROLES: Rows = [
    (A, 7, 58, 30),
    (A + 1, 30, 51, 7),
    (C, 27, 1189, 27),
    (C + 1, 37, 1168, 37),
];
const INSTALL: [Swap; 2] = [
    Swap {
        incoming: A,
        outgoing: C,
        slot: 1,
    },
    Swap {
        incoming: A + 1,
        outgoing: C + 1,
        slot: 2,
    },
];
const DAY: u64 = 7;
const CURSOR: u64 = 1_800_001;
const PINS: [u64; 4] = [1, 1, 2, 3];
const WORK: [[u64; 4]; 2] = [[12, 11, 5, 9], [12, 12, 5, 9]];

/// Private test projections. Never serialize this struct as an engine record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Exchange {
    pub before: [u32; 2],
    pub after: [u32; 2],
    pub drop: [u32; 2],
    pub gain: [u32; 2],
    pub age_bytes: usize,
    pub moved: usize,
    pub search_before: u64,
    pub search_after: u64,
    /// Map probes, owner reads, moves and writes. Binding costs are separate.
    pub forward: [u64; 4],
    pub inverse: [u64; 4],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pending {
    target: u64,
    ops: [Swap; 2],
    pins: [[u64; 4]; 2],
}

const OPEN: Pending = Pending {
    target: 1,
    ops: INSTALL,
    pins: [PINS; 2],
};

/// The fixture uses the first local gameplay edge after settlement. The
/// biography epoch and issuance cursor are separate from this local index.
impl Pending {
    fn check(&self, game: u64, carry: bool, owners: &[u32], pins: &[[u64; 4]]) -> Check<()> {
        let target = game.checked_add(u64::from(!carry)).ok_or("target wrap")?;
        demand!(*self == OPEN && self.target == target, "stale S0");
        demand!(owners.len() == MICRO && pins.len() == MICRO, "pin coverage");
        for block in pins.chunks(64) {
            let generation = block[0][1];
            demand!(
                generation <= u64::from(u32::MAX) && block.iter().all(|p| p[1] == generation),
                "block generation"
            );
        }
        for (&op, &pin) in self.ops.iter().zip(&self.pins) {
            let i = op.slot as usize - 1;
            demand!(
                owners[i] == op.outgoing && pin == pins[i] && pin[1] < u64::from(u32::MAX),
                "stale owner"
            );
        }
        Ok(())
    }
}

/// Cross-check this one fixed founding issue. Each row is
/// (durable ID, founding job, global zero-based job ordinal, closing job).
/// Use the two arrivals first, followed by occupants of Micro slots 1 and 2.
/// A matching witness only identifies the fixture. It grants no live authority.
pub fn career(epoch: u64, cursor: u64, rows: Rows) -> Result<Exchange, &'static str> {
    demand!(
        epoch == DAY && cursor == CURSOR && rows == ROLES,
        "career cut"
    );
    replay(None)
}

pub(super) struct Trial {
    pub owners: Vec<u32>,
    pub expected: Vec<u32>,
    remote: Vec<u32>,
    next: Vec<u32>,
    pub trace: Trace,
}

pub(super) fn trial() -> Trial {
    let owners = (C..C + MICRO as u32).collect::<Vec<_>>();
    let mut expected = owners.clone();
    expected[..2].copy_from_slice(&[A, A + 1]);
    let remote = (MESO..MESO + MAX as u32).collect::<Vec<_>>();
    let next = remote
        .iter()
        .copied()
        .filter(|&id| id != A && id != A + 1)
        .chain([C, C + 1])
        .collect::<Vec<_>>();
    let before = valley_rows(&remote, &owners);
    let after = valley_rows(&next, &expected);
    // W15 supplies no age. Exercise sparse exceptions at both ends of the
    // physical swap and on a shifted survivor with independent synthetic bytes.
    let mut ages = dense(MAX);
    add_wide(&mut ages, 0, 257);
    add_wide(&mut ages, crate::BASE + (A - MESO) as usize, 256);
    add_wide(&mut ages, crate::BASE + MAX - 1, 511);
    Trial {
        owners,
        expected,
        remote,
        next,
        trace: Trace {
            d: ages,
            a: before,
            b: after,
            ma: vec![],
            mb: vec![],
            ops: INSTALL.to_vec(),
        },
    }
}

fn replay(mut observation: Option<&mut Vec<u8>>) -> Check<Exchange> {
    let Trial {
        mut owners,
        expected,
        remote,
        next,
        trace,
    } = trial();
    let mut pins = vec![PINS; MICRO];
    let old = owners.clone();
    let mut ages = trace.d;
    let mut map = Map::rebuild(&old)?;
    let target = Map::rebuild(&expected)?;
    let opening = map.clone();
    let original = ages.clone();
    let mut save = crate::snapshot::Frozen::empty();
    let mut cut = Cut::start(&mut ages, MAX, DAY, &mut save)?;
    let mut stage = [Overflow::default(); WIDE];
    let mut result = None;
    let mut pending = Some(OPEN);

    // The pause retains the entire install. Execute, undo and repeat from
    // that same opening, checking canonical bytes independently each time.
    for attempt in 0..2 {
        let approval = pending.ok_or("missing S0")?;
        approval.check(0, false, &owners, &pins)?;
        verify_slots(&owners, &old, &[], false)?;
        approval.check(1, true, &owners, &pins)?;
        verify_slots(&owners, &expected, &approval.ops, true)?;
        audit(&owners, &remote, book(&trace.a), cut.live())?;
        let plan = bind(book(&trace.a), book(&trace.b), &approval.ops, cut.live())?;
        let mut log = [0; LOG];
        let len = plan.encode(&mut log)?;
        let receipt = Plan::decode(&log[..len], &plan)?;
        let mut cost = Work {
            limits: WORK,
            ..Work::default()
        };
        let edit = map.prepare(&mut owners, &approval.ops, &mut cost, target.search)?;
        cut.advance(&plan, DAY, 1, &mut stage, None)?;
        let installed = edit.install();
        pending = None;
        for p in &mut pins[..64] {
            p[1] += 1;
        }
        let (live, slots) = installed.view();
        audit(slots, &next, book(&trace.b), cut.live())?;
        demand!(
            pending.is_none() && slots == expected && *live == target,
            "closed resident image"
        );
        demand!(
            pins[..64].iter().all(|p| p[1] == 2) && pins[64..].iter().all(|p| p[1] == 1),
            "closed generation"
        );
        demand!(
            *cut.live() == scalar(&original, MAX, plan.pairs()),
            "closed ages"
        );
        // Check every remote identity against its original physical lane.
        for (rank, &id) in next.iter().enumerate() {
            let byte = if id >= C {
                original.base[(id - C) as usize]
            } else {
                original.ext[(id - MESO) as usize]
            };
            demand!(cut.live().ext[rank] == byte, "wrong remote age");
        }
        for (i, &id) in slots.iter().enumerate() {
            let byte = if id >= C {
                original.base[(id - C) as usize]
            } else {
                original.ext[(id - MESO) as usize]
            };
            demand!(cut.live().base[i] == byte, "wrong resident age");
        }
        let p = plan.pairs();
        let proof = Exchange {
            before: [old[0], old[1]],
            after: [slots[0], slots[1]],
            drop: [p[0].drop, p[1].drop],
            gain: [p[0].gain, p[1].gain],
            age_bytes: len,
            moved: plan.bytes(),
            search_before: opening.search,
            search_after: live.search,
            forward: cost.used[0],
            inverse: cost.used[1],
        };
        if attempt == 0 {
            if let Some(out) = observation.take() {
                out.extend_from_slice(&log[..len]);
                out.extend_from_slice(&cut.live().base);
                out.extend_from_slice(&cut.live().ext);
                for e in &cut.live().wide {
                    out.extend_from_slice(&e.hi.to_le_bytes());
                    out.extend_from_slice(&e.row);
                    out.push(e.flags);
                }
                for image in [&opening, live] {
                    image.append(out);
                }
                for n in proof.forward.into_iter().chain(proof.inverse) {
                    out.extend_from_slice(&n.to_le_bytes());
                }
            }
            result = Some(proof);
        } else {
            demand!(result == Some(proof), "career replay");
        }
        cut.retreat(&receipt, DAY, 1, &mut stage)?;
        installed.undo();
        pending = Some(approval);
        for p in &mut pins[..64] {
            p[1] -= 1;
        }
        demand!(
            map == opening
                && owners == old
                && *cut.live() == original
                && pins.iter().all(|p| *p == PINS)
                && pending == Some(OPEN),
            "career rollback"
        );
    }
    result.ok_or("missing exchange")
}

#[cfg(not(test))]
pub(crate) fn observation() -> Vec<u8> {
    let mut out = Vec::new();
    replay(Some(&mut out)).expect("career readback");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_roles_and_unsigned_ranks() {
        let x = career(DAY, CURSOR, ROLES).unwrap();
        assert_eq!(
            x,
            Exchange {
                before: [C, C + 1],
                after: [A, A + 1],
                drop: [3269, 3270],
                gain: [74998, 74999],
                age_bytes: 32,
                moved: 71_731,
                search_before: 28284,
                search_after: 28288,
                forward: WORK[0],
                inverse: WORK[1],
            }
        );
        for j in 0..4 {
            for field in 0..4 {
                let mut rows = ROLES;
                match field {
                    0 => rows[j].0 ^= 1,
                    1 => rows[j].1 ^= 1,
                    2 => rows[j].2 ^= 1,
                    _ => rows[j].3 ^= 1,
                }
                assert_eq!(career(DAY, CURSOR, rows), Err("career cut"));
            }
        }
        for (day, cursor) in [
            (DAY - 1, CURSOR),
            (DAY + 1, CURSOR),
            (DAY, CURSOR - 1),
            (DAY, CURSOR + 1),
        ] {
            assert_eq!(career(day, cursor, ROLES), Err("career cut"));
        }
        let mut rows = ROLES;
        rows.swap(0, 1);
        assert!(career(DAY, CURSOR, rows).is_err());
    }

    #[test]
    fn stale_hold_and_generation_gaps() {
        let mut owners = (C..C + MICRO as u32).collect::<Vec<_>>();
        let mut pins = vec![PINS; MICRO];
        for (game, carry) in [(1, false), (u64::MAX, false), (0, true), (2, true)] {
            assert!(OPEN.check(game, carry, &owners, &pins).is_err());
        }
        let mut stale = OPEN;
        stale.ops.reverse();
        assert!(stale.check(0, false, &owners, &pins).is_err());
        assert!(OPEN.check(1, true, &owners, &pins[1..]).is_err());
        for word in 0..4 {
            let mut altered = OPEN;
            altered.pins[1][word] += 1;
            assert!(altered.check(1, true, &owners, &pins).is_err());
            pins[1][word] += 1;
            assert!(OPEN.check(1, true, &owners, &pins).is_err());
            pins[1] = PINS;
        }
        pins[MICRO - 1][1] += 1;
        assert!(OPEN.check(1, true, &owners, &pins).is_err());
        pins[MICRO - 1] = PINS;
        owners.swap(0, 1);
        assert!(OPEN.check(1, true, &owners, &pins).is_err());
        owners.swap(0, 1);
        for p in &mut pins[..64] {
            p[1] = u64::from(u32::MAX);
        }
        assert!(OPEN.check(1, true, &owners, &pins).is_err());
    }

    #[test]
    fn both_map_passes_are_funded_before_install() {
        let mut owners = (C..C + MICRO as u32).collect::<Vec<_>>();
        let old = owners.clone();
        let mut map = Map::rebuild(&owners).unwrap();
        let opening = map.clone();
        for pass in 0..2 {
            for kind in 0..4 {
                let mut cost = Work {
                    limits: WORK,
                    ..Work::default()
                };
                cost.limits[pass][kind] -= 1;
                assert_eq!(
                    map.prepare(&mut owners, &INSTALL, &mut cost, 28_288).err(),
                    Some("map budget")
                );
                assert_eq!(cost.used[pass][kind], cost.limits[pass][kind]);
                assert!(owners == old && map == opening);
            }
        }
        let mut cost = Work::default();
        assert_eq!(
            map.prepare(&mut owners, &INSTALL, &mut cost, 28_287).err(),
            Some("restore liability")
        );
        assert_eq!(cost.used, [WORK[0], [0; 4]]);
        assert!(owners == old && map == opening);
        let mut d = dense(MAX);
        let initial = d.clone();
        let mut stage = [Overflow::default(); WIDE];
        let mut save = crate::snapshot::Frozen::empty();
        let mut cut = Cut::start(&mut d, MAX, DAY, &mut save).unwrap();
        let pairs = crate::fixture::pairs_for(&initial, &[0, 1], &[3269, 3270], &[74998, 74999]);
        let p = Plan::new(MAX, &pairs).unwrap();
        for stop in 0..=p.shifts().len() + p.pairs().len() {
            {
                let _staged = map
                    .prepare(&mut owners, &INSTALL, &mut Work::default(), 28_288)
                    .unwrap();
                assert_eq!(
                    cut.advance(&p, DAY, 1, &mut stage, Some(stop)),
                    Err("interrupted")
                );
            }
            assert!(owners == old && map == opening && cut.live() == &initial);
        }
    }
}
