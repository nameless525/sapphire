//! Closed-world rollback control. Rebuild from the trusted immutable
//! founding, command and prefix of the tape. These bytes alone are never
//! authority and there is no short save or short restore claim.
use crate::agenda::DATES;
use crate::booking::{QUAY, SWITCH};
use crate::cohorts::Anchors;
use crate::history::{with_offer, Choice, Offer, State};
use crate::index::Census;

const CUTS: [(usize, usize); 15] = [
    (0, 1),
    (0, 8),
    (6, 15),
    (12, 0),
    (12, 8),
    (12, 15),
    (12, 16),
    (12, 23),
    (13, 0),
    (SWITCH, 0),
    (SWITCH, 1),
    (SWITCH, 8),
    (SWITCH, 16),
    (SWITCH, 23),
    (83, 23),
];

fn receipt(s: &State<'_>) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[..4].copy_from_slice(b"CM15");
    b[4] = match s.choice {
        Choice::Protect => 1,
        Choice::Sell => 2,
        Choice::Withdraw => 3,
        Choice::Decline => 4,
        Choice::CalendarOnly => 5,
    };
    b[5] = s.next_slot as u8;
    b[6] = u8::from(s.roles.installed.is_some());
    b[7] = u8::from(s.letter);
    b[8..12].copy_from_slice(&(s.visit as u32).to_le_bytes());
    b[12..16].copy_from_slice(&(s.plot.ordinal as u32).to_le_bytes());
    for (dst, x) in b[16..].chunks_exact_mut(8).zip([
        s.cursor,
        s.completed,
        s.agenda.fired,
        s.bus.sent,
        s.withdrawal.unwrap_or(0),
        s.ledger[0].balance_q16 as u64,
    ]) {
        dst.copy_from_slice(&x.to_le_bytes());
    }
    b
}

fn approved(s: &State<'_>, raw: &[u8]) -> bool {
    raw == receipt(s) && s.agenda.check() && s.bus.closed() && s.seal.len() == s.visit
}

fn rebuild<'a>(
    offer: &Offer<'_>,
    anchors: &'a Anchors,
    target: (usize, usize),
    raw: &[u8],
) -> Option<State<'a>> {
    // The owner supplies both the date and the command. A substituted
    // packet cannot redirect the rebuild to a more expensive target.
    if target.0 >= offer.choice.visits() || target.1 >= DATES || raw.len() != 64 {
        return None;
    }
    let mut bank = State::fresh(offer, anchors);
    for _ in 0..target.0 * DATES + target.1 {
        bank.next(offer);
    }
    approved(&bank, raw).then_some(bank)
}

// Full, pinned private copies in this control. Equality never permits
// reuse after the publishing owner changes its revision.
struct Proposal<'a> {
    revision: u64,
    opening: State<'a>,
    successor: State<'a>,
}
struct Writer<'a> {
    revision: u64,
    current: State<'a>,
}

impl<'a> Writer<'a> {
    fn stage(&self, offer: &Offer<'_>) -> Proposal<'a> {
        let mut next = self.current.clone();
        next.next(offer);
        Proposal {
            revision: self.revision,
            opening: self.current.clone(),
            successor: next,
        }
    }
    fn confirm(&mut self, offer: &Offer<'_>, p: &Proposal<'a>) -> bool {
        if p.revision != self.revision
            || p.opening != self.current
            || p.opening.choice != offer.choice
            || p.successor.choice != offer.choice
        {
            return false;
        }
        let Some(revision) = self.revision.checked_add(1) else {
            return false;
        };
        let mut check = self.current.clone();
        check.next(offer);
        if p.successor != check {
            return false;
        }
        self.current = check;
        self.revision = revision;
        true
    }
}

pub fn controls(
    index: &Census,
    anchors: &Anchors,
    choice: Choice,
    tape: &[u8],
    goal: &State<'_>,
) -> (usize, usize) {
    with_offer(index, choice, tape, |offer| {
        let mut bank = State::fresh(offer, anchors);
        let mut priors = 0;
        for target in CUTS {
            while (bank.visit, bank.next_slot) < target {
                bank.next(offer);
            }
            assert_eq!((bank.visit, bank.next_slot), target);
            let raw = receipt(&bank);
            let restored = rebuild(offer, anchors, target, &raw).unwrap();
            priors += target.0 * DATES + target.1;
            assert!(restored == bank);
            assert!(!approved(&restored, &raw[..63]));
            assert!(!approved(&restored, &[0; 65]));
            for pos in 0..64 {
                let mut changed = raw;
                changed[pos] ^= 1;
                assert!(!approved(&restored, &changed));
            }

            let mut w = Writer {
                revision: 7,
                current: restored,
            };
            let original = w.current.clone();
            let mut p = w.stage(offer);
            w.revision += 1;
            assert!(!w.confirm(offer, &p));
            assert!(w.current == original);
            p = w.stage(offer);
            p.opening.cursor ^= 1 << 32;
            assert!(!w.confirm(offer, &p));
            p.opening = original.clone();
            let proper = p.successor.clone();
            p.successor.ledger[0].fee_carry_q16 ^= 1;
            assert!(!w.confirm(offer, &p));
            p.successor = proper.clone();
            p.successor.departures[QUAY].ticket ^= 1 << 32;
            assert!(!w.confirm(offer, &p));
            p.successor = proper.clone();
            p.successor.choice = if choice == Choice::Decline {
                Choice::Sell
            } else {
                Choice::Decline
            };
            assert!(!w.confirm(offer, &p));
            p.successor = proper.clone();
            if let Some(ref mut map) = p.successor.roles.installed {
                map.after.swap(0, 1);
                assert!(!w.confirm(offer, &p));
            }
            if let Some(t) = proper.withdrawal {
                p.successor = proper.clone();
                p.successor.withdrawal = Some(t + 1);
                assert!(!w.confirm(offer, &p));
            }
            assert!(w.current == original && w.revision == 8);
            p.successor = proper;
            assert!(w.confirm(offer, &p));
            assert!(!w.confirm(offer, &p));
            bank.next(offer);
            assert!(bank == w.current && w.revision == 9);
            bank = w.current;
        }
        while bank.visit < choice.visits() {
            bank.next(offer);
        }
        bank.finish(offer);
        assert!(bank == *goal);
        (CUTS.len(), priors)
    })
}
