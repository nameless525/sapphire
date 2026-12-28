//! A sensitivity check for the three transport phases. Whole trial chunks
//! are explicit. Even this subset can fail before adding any other owner.
use crate::agenda::{date, DATES, PER_WAVE, SERVICE, SETTLE, WAVES};
use crate::booking::{fits, Layout, SWITCH};
use crate::cohorts::planned;
use crate::history::VISITS;
use crate::index::JOBS;
use crate::needs::TEST_DATE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quote {
    pub operators: u32,
    pub notices: u32,
    pub cells: u32,
    pub dispatches: u32,
}

impl Quote {
    pub fn wave(layout: &[Layout; JOBS], calendar: bool, n: usize, slot: usize) -> Self {
        let at = date(n, slot);
        let armed = u32::from(!calendar && at == TEST_DATE);
        let habitat = u32::from(!calendar && n < VISITS && at % 100 == 0);
        let watch = u32::from(!calendar && n < SWITCH && n % 3 == 0 && slot == DATES - 1);
        let phase = slot / WAVES;
        let mut operators = 16 + armed;
        let mut cells = 0;
        for j in (slot % WAVES..JOBS).step_by(WAVES) {
            operators += layout[j].charge();
            if phase == SERVICE {
                // Reserve every possible career refinement, independent
                // of the unobserved answer to the contract offer.
                cells += planned(j, !calendar && n >= SWITCH);
            }
        }
        let venues = PER_WAVE as u32;
        let orders = venues * u32::from(phase == SETTLE);
        let archive = u32::from(slot == DATES - 1);
        let wheel = 1;
        let notices = venues + armed;
        let dispatches = wheel + venues + cells + orders + archive + watch + armed + 2 * habitat;
        Self {
            operators,
            notices,
            cells,
            dispatches,
        }
    }
    pub fn admits(self, separate: bool, extra: u32) -> bool {
        let extra_reads = if separate { self.notices } else { 0 };
        (self.dispatches + extra_reads)
            .checked_add(extra)
            .is_some_and(|work| fits(self.operators, work, self.notices))
    }
}

// PERIOD is a multiple of 100. Every other offset and width is fixed.
// The classes cover the watched dawn, armed departure, optional new
// careers and the later years without ecological observation.
pub fn reserve(layout: &[Layout; JOBS], calendar: bool) -> (u32, u32) {
    let mut inline = 0;
    let mut separate = 0;
    for n in [0, 12, SWITCH, VISITS] {
        for slot in 0..DATES {
            let q = Quote::wave(layout, calendar, n, slot);
            assert!(q.admits(false, 0));
            inline = inline.max(q.dispatches);
            separate = separate.max(q.dispatches + q.notices);
        }
    }
    (inline, separate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Census;
    #[test]
    fn matching_calendar_with_unfunded_delivery() {
        let index = Census::compact();
        let l = std::array::from_fn(|j| Layout::build(&index, j, 1, 0).unwrap());
        assert_eq!(reserve(&l, false), (45, 53));
        assert_eq!(reserve(&l, true), (41, 49));
        let busiest = Quote::wave(&l, false, 18, 15);
        assert_eq!(
            busiest,
            Quote {
                operators: 59,
                notices: 8,
                cells: 34,
                dispatches: 45
            }
        );
        assert!(busiest.admits(false, 3));
        assert!(!busiest.admits(false, 4));
        assert!(!busiest.admits(true, 0));
        let alarm = Quote::wave(&l, false, 12, 15);
        assert_eq!(
            alarm,
            Quote {
                operators: 60,
                notices: 9,
                cells: 32,
                dispatches: 44
            }
        );
        assert!(!alarm.admits(true, 0));
    }
}
