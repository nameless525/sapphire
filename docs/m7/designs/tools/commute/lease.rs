//! A closed consumer for the 8-byte causal notices. Full references stay
//! with their owners until receipt. This is a host lease experiment only.
use crate::agenda::{date, ISSUE, PER_WAVE, SERVICE, SETTLE, WAVES};
use crate::booking::{QUAY, RANK};
use crate::history::{Departure, Stage};
use crate::index::JOBS;
use std::mem::size_of;

pub const SLOTS: usize = 64;
type Checked<T> = Result<T, &'static str>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Policy {
    SameDate,
    Retained,
}
impl Policy {
    /// The occupancy calculation covers the full recurring offer, including
    /// all eight venues in each phase. Retire old pins in the private bank
    /// before replacing them. A reader that cannot do so needs more slots.
    pub fn slots(self, retire_first: bool) -> usize {
        match self {
            Self::SameDate => PER_WAVE,
            Self::Retained => JOBS + if retire_first { 0 } else { PER_WAVE },
        }
    }
}

// Equal hints are normal on successive visits. The exact due time,
// payload, generation and full ticket range belong to the source.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
struct Hint {
    kind: u16,
    job: u16,
    value: u32,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
struct Event {
    at: u64,
    ticket: u64,
    hint: Hint,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
struct Owner {
    event: Event,
    due: u64,
    generation: u64,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
struct Lease {
    generation: u64,
    slot: u16,
}
const _: () =
    assert!(size_of::<Hint>() == 8 && size_of::<Owner>() == 40 && size_of::<Lease>() == 16);
const NO_LEASE: Lease = Lease {
    generation: 0,
    slot: 0,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bus {
    hints: [Hint; SLOTS],
    owners: [Owner; SLOTS],
    waiting: [Lease; JOBS],
    usable: u64,
    pending: u64,
    policy: Policy,
    pub high: u32,
    pub sent: u64,
    pub received: u64,
}

impl Bus {
    pub fn new(policy: Policy, other: usize) -> Checked<Self> {
        if other > SLOTS || policy.slots(true) > SLOTS - other {
            return Err("unfunded pending reader");
        }
        Ok(Self {
            hints: [Hint::default(); SLOTS],
            owners: [Owner::default(); SLOTS],
            waiting: [NO_LEASE; JOBS],
            usable: u64::MAX >> other,
            pending: 0,
            policy,
            high: 0,
            sent: 0,
            received: 0,
        })
    }

    fn send(&mut self, event: Event, due: u64) -> Checked<Lease> {
        let free = self.usable & !self.pending;
        if free == 0 || due < event.at {
            return Err("lease unavailable");
        }
        let slot = free.trailing_zeros() as usize;
        let generation = self.sent.checked_add(1).ok_or("owner serial")?;
        self.hints[slot] = event.hint;
        self.owners[slot] = Owner {
            event,
            due,
            generation,
        };
        self.pending |= 1 << slot;
        self.high = self.high.max(self.pending.count_ones());
        self.sent = generation;
        Ok(Lease {
            slot: slot as u16,
            generation,
        })
    }

    fn verify(&self, claim: Lease, event: Event, now: u64) -> Checked<usize> {
        let i = claim.slot as usize;
        let owner = Owner {
            event,
            due: now,
            generation: claim.generation,
        };
        if i >= SLOTS
            || self.pending >> i & 1 == 0
            || self.owners[i] != owner
            || self.hints[i] != event.hint
        {
            return Err("changed or retired receipt");
        }
        Ok(i)
    }

    fn deliver(&mut self, claim: Lease, event: Event, now: u64) -> Checked<()> {
        let i = self.verify(claim, event, now)?;
        self.pending &= !(1 << i);
        self.hints[i] = Hint::default();
        self.owners[i] = Owner::default();
        self.received += 1;
        Ok(())
    }

    /// Stage inside the private history. A rejected attempt drops that
    /// history without consuming any of the published owner's leases.
    pub fn wave(
        &mut self,
        visit: usize,
        slot: usize,
        trips: &[Departure; JOBS],
        counts: &[usize; JOBS],
        guarded: bool,
    ) -> Checked<()> {
        if visit >= crate::history::YEARS || slot >= crate::agenda::DATES {
            return Err("unknown date");
        }
        let now = date(visit, slot);
        let phase = slot / WAVES;
        let places = std::array::from_fn::<_, PER_WAVE, _>(|i| slot % WAVES + i * WAVES);
        let event = |job: usize, kind: usize, at: u64| {
            let d = trips[job];
            let value = if kind == ISSUE {
                counts[job] as u32
            } else {
                d.granted.packed() as u32
            };
            Event {
                at,
                ticket: d.ticket,
                hint: Hint {
                    kind: kind as u16,
                    job: job as u16,
                    value,
                },
            }
        };
        // Verify all leases before retiring even the first one. The
        // required slots and the source sequence are reserved together.
        let mut retiring = 0u64;
        for j in places {
            let d = trips[j];
            let (stage, due) = match phase {
                ISSUE => (Stage::Issued, now + 480),
                SERVICE => (Stage::Selected, now),
                SETTLE => (Stage::Available, now - 480),
                _ => return Err("unknown cut"),
            };
            if d.stage != stage
                || d.due != due
                || d.ticket == 0
                || !(1..=4095).contains(&counts[j])
                || d.ticket.checked_add(counts[j] as u64).is_none()
            {
                return Err("different departure");
            }
            if phase != ISSUE && self.policy == Policy::Retained {
                let i = self.verify(self.waiting[j], event(j, phase - 1, now - 480), now)?;
                if retiring >> i & 1 != 0 {
                    return Err("repeated reader");
                }
                retiring |= 1u64 << i;
            } else if self.waiting[j] != NO_LEASE {
                return Err("outstanding owner");
            }
        }

        if (self.usable & (!self.pending | retiring)).count_ones() < PER_WAVE as u32
            || self
                .sent
                .checked_add(PER_WAVE as u64 + u64::from(guarded))
                .is_none()
        {
            return Err("wave reservation");
        }
        let guard = if guarded {
            if phase != SERVICE || !places.contains(&QUAY) {
                return Err("alarm phase");
            }
            Some(
                trips[QUAY]
                    .ticket
                    .checked_add(RANK as u64)
                    .ok_or("alarm ticket")?,
            )
        } else {
            None
        };
        if retiring != 0 {
            for j in places {
                self.deliver(self.waiting[j], event(j, phase - 1, now - 480), now)?;
                self.waiting[j] = NO_LEASE;
            }
        }
        // One private yes/no guard receipt is consumed before posting the
        // outcomes. This is an explicit synchronous consumer in both plans.
        if let Some(target) = guard {
            let d = trips[QUAY];
            let check = Event {
                at: now,
                ticket: target,
                hint: Hint {
                    kind: 3,
                    job: QUAY as u16,
                    value: u32::from(d.granted.withdrawn()),
                },
            };
            let key = self.send(check, now)?;
            self.deliver(key, check, now)?;
        }

        let immediate = phase == SETTLE || self.policy == Policy::SameDate;
        for j in places {
            self.waiting[j] = self.send(
                event(j, phase, now),
                if immediate { now } else { now + 480 },
            )?;
        }
        if immediate {
            for j in places {
                self.deliver(self.waiting[j], event(j, phase, now), now)?;
                self.waiting[j] = NO_LEASE;
            }
        }
        Ok(())
    }

    pub fn closed(&self) -> bool {
        self.sent == self.received
            && self.pending == 0
            && self.waiting.iter().all(|&l| l == NO_LEASE)
            && self.hints.iter().all(|&h| h == Hint::default())
            && self.owners.iter().all(|&o| o == Owner::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_last_reader_without_retiring_the_first() {
        let mut bus = Bus::new(Policy::Retained, 0).unwrap();
        let mut trips = [Departure::default(); JOBS];
        let counts = [1024; JOBS];
        for (j, t) in trips.iter_mut().enumerate() {
            t.ticket = 1 + 1024 * j as u64;
            t.stage = Stage::Issued;
            t.due = date(0, 8 + j % 8);
        }
        for slot in 0..8 {
            bus.wave(0, slot, &trips, &counts, false).unwrap();
        }
        assert_eq!(bus.high, 64);
        for j in (0..JOBS).step_by(8) {
            trips[j].stage = Stage::Selected;
        }
        let original = bus.clone();
        trips[56].ticket += 1 << 32;
        assert!(bus.wave(0, 8, &trips, &counts, false).is_err());
        assert_eq!(bus, original);
        trips[56].ticket -= 1 << 32;
        bus.wave(0, 8, &trips, &counts, false).unwrap();
        assert_eq!(bus.pending, u64::MAX);
        assert_eq!(bus.received, 8);
    }

    #[test]
    fn prior_lease_overflows_and_equal_hint_reuse() {
        assert!(Bus::new(Policy::Retained, 0).is_ok());
        assert!(Bus::new(Policy::Retained, 1).is_err());
        assert!(Bus::new(Policy::SameDate, 57).is_err());
        assert_eq!(Policy::Retained.slots(false), 72);
        let mut bus = Bus::new(Policy::SameDate, 56).unwrap();
        let event = Event {
            at: 42,
            ticket: (1 << 32) + 9,
            hint: Hint {
                kind: 1,
                job: 1,
                value: 42,
            },
        };
        let key = bus.send(event, 45).unwrap();
        let old = bus.clone();
        assert!(bus.deliver(key, event, 46).is_err());
        assert!(bus.deliver(key, Event { ticket: 9, ..event }, 45).is_err());
        assert_eq!(bus, old);
        bus.deliver(key, event, 45).unwrap();
        let next = bus.send(event, 45).unwrap();
        assert_eq!(key.slot, next.slot);
        assert_ne!(key.generation, next.generation);
        assert!(bus.deliver(key, event, 45).is_err());
        bus.deliver(next, event, 45).unwrap();
        assert!(bus.deliver(next, event, 45).is_err());
        assert!(bus.closed());
        for _ in 0..8 {
            bus.send(event, 45).unwrap();
        }
        let full = bus.clone();
        assert!(bus.send(event, 45).is_err());
        assert_eq!(bus, full);
    }
}
