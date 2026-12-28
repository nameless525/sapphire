//! Fixed-size fallback for questions confined to k=1..64. Use the store
//! at 64 as reference. A rejection there is a rejection everywhere in
//! scope. Its accepted serials can have gaps, so store them explicitly.
//! The same suffix proof applies. At 64, eligible count and stock agree.

use super::{cutoff, Change, Event, Fault, Word};

#[derive(Debug)]
pub(super) struct Bounded {
    bits: Word,
    counts: [u8; 64], // each <= 64
    labels: [u8; 64], // zero-based
    ids: [u32; 64],
    head: usize,
    live: usize,
    offered: u32,
    through: u32,
}

impl Bounded {
    pub(super) fn new() -> Self {
        Self {
            bits: Word::default(),
            counts: [0; 64],
            labels: [0; 64],
            ids: [0; 64],
            head: 0,
            live: 0,
            offered: 0,
            through: 0,
        }
    }

    pub(super) fn items(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.live).map(|p| self.ids[(self.head + p) % 64])
    }

    #[inline]
    fn remove(&mut self, expired: bool) -> Change {
        let serial = self.ids[self.head];
        let a = self.labels[self.head] as usize;
        let j = if expired {
            // No orphans gives H = 0 in one-based coordinates.
            let h = 64 - self.bits.orphan.leading_zeros() as usize;
            (a + 1).max(h) - 1
        } else {
            self.bits.occupied.trailing_zeros() as usize
        };
        let mask = 1 << j;
        debug_assert_ne!(self.bits.occupied & mask, 0);
        self.bits.occupied &= !mask;
        self.bits.orphan &= !mask;
        self.counts[a] -= 1;
        if self.counts[a] == 0 {
            self.bits.orphan |= self.bits.occupied & (1 << a);
        }
        self.head = (self.head + 1) % 64;
        self.live -= 1;
        Change {
            serial,
            threshold: -(j as i64 + 1),
        }
    }

    #[inline]
    pub(super) fn step(&mut self, event: Event, mut emit: impl FnMut(Change)) -> Result<(), Fault> {
        match event {
            Event::Offer => {
                self.offered = self.offered.checked_add(1).ok_or(Fault::Serial)?;
                if self.live == 64 {
                    emit(Change::default());
                    return Ok(());
                }
                let j = (!self.bits.occupied).trailing_zeros() as usize;
                self.bits.occupied |= 1 << j;
                self.counts[j] += 1;
                let tail = (self.head + self.live) % 64;
                self.ids[tail] = self.offered;
                self.labels[tail] = j as u8;
                self.live += 1;
                emit(Change {
                    serial: self.offered,
                    threshold: j as i64 + 1,
                });
            }
            Event::Serve if self.live == 0 => emit(Change::default()),
            Event::Serve => emit(self.remove(false)),
            Event::Expire(x) => {
                self.through = cutoff(self.through, self.offered, x)?;
                while self.live != 0 && self.ids[self.head] <= x {
                    emit(self.remove(true));
                }
            }
        }
        Ok(())
    }
}
