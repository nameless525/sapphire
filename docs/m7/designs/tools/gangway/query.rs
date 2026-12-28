//! Reconstruct a historical position from a closed transport history.
//! Consume exactly one ramp and only its prefix through the rider's launch.
//! No table, event, template or pose from the original run is required.
use super::{posted, C, K, QUAY, REQUESTS, SWITCH, WIDTH};
use crate::motion::{Q, SCALE};
use crate::plan::{Offer, Tick, HORIZON};
use crate::strips::Work;
use commute::booking::{Positions, A, B, RANK};
use commute::history::{Choice, State, YEARS};
use commute::index::{Census, N as POPULATION};

#[derive(Debug, PartialEq, Eq)]
struct Crossing {
    departure: u64, // seconds
    launch: u64,    // absolute ticks
    stop: u64,
    center: (i64, i64),
}

fn read(index: &Census, state: &State<'_>, id: u32, ticket: u64, tick: u64) -> Option<Crossing> {
    let visit = usize::try_from(ticket.checked_sub(1)? / (POPULATION as u64)).ok()?;
    let receipt = state.receipt(index, visit, id)?;
    if receipt.job != QUAY || receipt.ticket != ticket || !receipt.took || receipt.withdrew {
        return None;
    }
    let at = receipt.departure.checked_mul(60)?;
    if tick >= receipt.close.checked_mul(60)? {
        return None;
    }
    let local = Tick::try_from(tick.checked_sub(at)?).ok()?;
    if local > HORIZON {
        return None;
    } // onward route is outside this trial
    let roles = if visit < SWITCH {
        Positions::default()
    } else {
        state.roles
    };
    let (job, rank) = roles.locate(index, id)?;
    let grant = state.seal.read(index, visit, QUAY)?;
    if job != QUAY || !grant.admits(rank) {
        return None;
    }
    let base = ticket.checked_sub(rank as u64)?;
    let lane = |side| posted(index, &roles, grant, base, rank / WIDTH, side);
    let (a, b) = (lane(0), lane(1));
    let mut work = Work::new();
    let mut g = work
        .open(Offer {
            lines: [&a, &b],
            holds: K,
            duration: C,
        })
        .ok()??;
    let mut pending = REQUESTS.into_iter().peekable();
    while let Some(l) = g.peek() {
        if let Some((q, d)) = pending.next_if(|&(t, _)| t <= l.start) {
            g.request(q, d).ok()?;
            continue;
        }
        g.commit(l).ok()?;
        if l.ticket == ticket {
            if l.id != u64::from(id) {
                return None;
            }
            return Some(Crossing {
                departure: receipt.departure,
                launch: at.checked_add(l.start as u64)?,
                stop: at.checked_add(l.finish as u64)?,
                center: g.position(l.side, l.rank, local)?,
            });
        }
    }
    None
}

pub fn controls(index: &Census, s: &State<'_>, choice: Choice, show: bool) {
    assert_eq!(s.seal.len(), YEARS);
    let exchanged = choice == Choice::Sell;
    let (who, other) = if exchanged { (B, A) } else { (A, B) };
    let offset = u64::from(exchanged);
    // First Quay service with all ticket numbers greater than u32::MAX.
    // Query the same world tick across histories, after the final close.
    let tick = 331_902_241_280;
    let ticket = 4_294_987_645;
    let q = read(index, s, who, ticket, tick).unwrap();
    assert_eq!(
        q,
        Crossing {
            departure: 5_531_703_900,
            launch: tick - 1 + offset,
            stop: 331_902_243_007 + offset,
            // One tick into acceleration x is 1/Q pitch. The shoulder
            // has already eased by the cubic at 1/(3Q).
            center: if exchanged {
                (0, 3 * SCALE / 4)
            } else {
                (
                    SCALE / i64::from(Q),
                    3 * SCALE / 4 - 3 * (9 * i64::from(Q) - 2),
                )
            },
        }
    );
    if show {
        println!("{choice:?} id={who} ticket={ticket} departure={} launch={} stop={} at={tick} x={} z={}",
                 q.departure,q.launch,q.stop,q.center.0,q.center.1);
    }
    for (id, bad, when) in [
        (other, ticket, tick),
        (who, 0, tick),
        (who, u64::MAX, tick),
        (who, ticket & u64::from(u32::MAX), tick),
        (who, ticket + 1, tick),
        (who, ticket, q.departure * 60 - 1),
        (who, ticket, q.departure * 60 + HORIZON as u64 + 1),
        (who, ticket, (q.departure + 480) * 60),
        (A, 1_287_645, 4_295_118_300 * 60),
    ] {
        assert!(read(index, s, id, bad, when).is_none());
    }
    // Out-of-order seeks across the carry and the role change. At the
    // same relative tick the same launch recipe reconstructs the same pose.
    for n in [YEARS - 1, SWITCH, 42_948, 42_949] {
        let r = s.receipt(index, n, who).unwrap();
        let at = r.departure * 60;
        let same = read(index, s, who, r.ticket, at + 7280).unwrap();
        assert_eq!(
            (same.launch - at, same.stop - at, same.center),
            (7279 + offset, 9007 + offset, q.center)
        );
    }
    let founding = s.receipt(index, 0, A).unwrap();
    let early = read(index, s, A, founding.ticket, founding.departure * 60).unwrap();
    assert_eq!(early.center, (-((RANK / 2) as i64) * SCALE, 3 * SCALE / 4));
    assert!(read(index, s, B, founding.ticket, founding.departure * 60).is_none());
}
