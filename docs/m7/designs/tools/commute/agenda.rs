//! One immutable, globally dated, recurring offer. Every action has its own
//! W11 timer. No wheel jump creates a gameplay tick or a service credit.
use crate::index::JOBS;
use crate::{PERIOD, START};
use world::polities_society_camp::{CompactHhTwR16, HhTwHeader24, TimerRow16, TW_UNLINKED};

pub const WAVES: usize = 8;
pub const DATES: usize = 3 * WAVES;
pub const PER_WAVE: usize = JOBS / WAVES;
const SLOTS: usize = 3 * JOBS;
pub const ISSUE: usize = 0;
pub const SERVICE: usize = 1;
pub const SETTLE: usize = 2;

pub fn date(cycle: usize, slot: usize) -> u64 {
    START + cycle as u64 * PERIOD + 600 + slot as u64 * 60
}

#[derive(Clone, Eq, PartialEq)]
pub struct Agenda {
    wheel: CompactHhTwR16,
    header: HhTwHeader24,
    rows: [TimerRow16; SLOTS],
    next: [u16; SLOTS],
    pub fired: u64,
    pub work: u64,
}

impl Agenda {
    pub fn new(horizon: u64) -> Self {
        let mut wheel = CompactHhTwR16::new();
        let mut header = HhTwHeader24 {
            cursor_sec: START,
            min_due_sec: u64::MAX,
            pending_count: 0,
            _reserved: 0,
            flags_and_domain: 0,
        };
        let rows = std::array::from_fn(|i| {
            let due_sec = date(0, (i / JOBS) * WAVES + i % WAVES);
            TimerRow16 {
                due_sec,
                period_sec: PERIOD,
            }
        });
        assert!(rows.iter().all(|r| r.admits_through(START, horizon)));
        let mut next = [TW_UNLINKED; SLOTS];
        let work = wheel.rebuild_all(&mut header, &rows, &mut next).unwrap();
        Self {
            wheel,
            header,
            rows,
            next,
            fired: 0,
            work,
        }
    }

    pub fn admits(&self, through: u64) -> bool {
        self.check()
            && self.header.cursor_sec <= through
            && self
                .rows
                .iter()
                .all(|r| r.admits_through(self.header.cursor_sec, through))
    }

    pub fn check(&self) -> bool {
        if self
            .wheel
            .check_load(&self.header, &self.rows, &self.next)
            .is_err()
            || usize::from(self.header.pending_count) != SLOTS
            || self.fired % PER_WAVE as u64 != 0
            || self.fired > (crate::history::YEARS * DATES * PER_WAVE) as u64
        {
            return false;
        }
        let cut = (self.fired / PER_WAVE as u64) as usize;
        let cursor = if cut == 0 {
            START
        } else {
            date((cut - 1) / DATES, (cut - 1) % DATES) + 1
        };
        if self.header.cursor_sec != cursor {
            return false;
        }
        self.rows.iter().enumerate().all(|(i, r)| {
            let slot = (i / JOBS) * WAVES + i % WAVES;
            let cycle = cut / DATES + usize::from(slot < cut % DATES);
            r.period_sec == PERIOD && r.due_sec == date(cycle, slot)
        })
    }

    pub fn step(&mut self, cycle: usize, slot: usize) -> [usize; PER_WAVE] {
        assert!(slot < DATES);
        let at = date(cycle, slot);
        assert_eq!(self.fired, ((cycle * DATES + slot) * PER_WAVE) as u64);
        let mut jobs = [0; PER_WAVE];
        let mut found = 0;
        let (count, work) = self.wheel.advance_to(
            &mut self.header,
            &mut self.rows,
            &mut self.next,
            at,
            |t, i| {
                assert_eq!(t, at);
                assert_eq!(usize::from(i) / JOBS, slot / WAVES);
                let j = usize::from(i) % JOBS;
                assert_eq!(j, slot % WAVES + found * WAVES);
                jobs[found] = j;
                found += 1;
            },
        );
        assert_eq!((count, found), (PER_WAVE as u64, PER_WAVE));
        self.fired += count;
        self.work += work;
        jobs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_cut_on_either_side_of_low_second_wrap() {
        let mut a = Agenda::new(date(28, 0));
        let mut before = false;
        let mut after = false;
        for cycle in 0..28 {
            for slot in 0..DATES {
                let at = date(cycle, slot);
                before |= at < (1 << 32);
                after |= at > (1 << 32);
                let old = a.clone();
                a.step(cycle, slot);
                assert!(a.check());
                let mut redo = old;
                redo.step(cycle, slot);
                assert!(redo == a);
            }
        }
        assert!(before && after);
        let mut bad = a.clone();
        bad.next[0] = 0;
        assert!(!bad.check());
        bad = a.clone();
        bad.rows[7].period_sec += 1;
        assert!(!bad.check());
        bad = a.clone();
        bad.header.cursor_sec += 1;
        assert!(!bad.check());
    }
}
