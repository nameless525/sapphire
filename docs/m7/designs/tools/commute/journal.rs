//! Reversible decisions for one fixed offer. Actual answers are checked at
//! close against the signed timetable plus exactly eight funded deviations.
//! Unknown changes fail before this private bank can replace any history.
use crate::agenda::{date, WAVES};
use crate::booking::{Grant, Positions, QUAY, RANK, SWITCH};
use crate::history::{fare, Choice};
use crate::index::{Census, JOBS, N};
use std::mem::size_of;

const EXTRAS: usize = 8;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
struct Deviation {
    visit: u16,
    job: u16,
    answer: Grant,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct Journal {
    extra: [Deviation; EXTRAS],
    commits: u16,
    used: u16,
}
const _: () = assert!(size_of::<Journal>() == 52);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub job: usize,
    pub ticket: u64,
    pub departure: u64,
    pub close: u64,
    pub took: bool,
    pub withdrew: bool,
    pub gross_q16: i64,
}

fn ordinary(census: &Census, n: usize, j: usize) -> Grant {
    // A closure has phase 0. On the following visit the reserve service
    // takes everyone. Its predecessor is absent only at founding.
    let cohorts = match (n + 13 * j) % 31 {
        0 => 0,
        2..=4 => 2,
        5..=7 => 3,
        _ => 4,
    };
    let seats = (0..cohorts).map(|t| census.count(t, j)).sum();
    Grant::plain(seats).unwrap()
}
fn can_vary(n: usize, j: usize) -> bool {
    (n == 0 && (13 * j) % 31 == 1) || (j == QUAY && n < SWITCH && n % 3 == 0)
}

impl Journal {
    pub fn len(&self) -> usize {
        usize::from(self.commits)
    }
    pub fn changes(&self) -> usize {
        usize::from(self.used)
    }

    /// A valid journal from a different run can have the same length and
    /// the same career owners. Recheck the bounded exceptions against the
    /// command before attributing a decision to any individual.
    pub(crate) fn matches(&self, index: &Census, choice: Choice) -> bool {
        let mornings = if choice == Choice::CalendarOnly {
            0
        } else {
            self.len().min(SWITCH).div_ceil(3)
        };
        // close() admits each (visit, job) at most once. Counting the
        // required exceptions also catches any missing override.
        if self.changes() != 2 * usize::from(self.len() != 0) + mornings {
            return false;
        }
        self.extra[..self.changes()].iter().all(|d| {
            let (n, j) = (usize::from(d.visit), usize::from(d.job));
            let seats = d.answer.seats() as usize;
            if j != QUAY {
                return n == 0
                    && matches!(j, 12 | 43)
                    && !d.answer.withdrawn()
                    && seats == index.count(0, j) + index.count(1, j);
            }
            let extra = match n {
                0 | 3 | 9 => true,
                6 | 15 => false,
                12 => !choice.sale(),
                _ => return false,
            };
            n / 3 < mornings
                && seats == RANK + usize::from(extra)
                && d.answer.withdrawn() == (n == 12 && choice == Choice::Withdraw)
        })
    }

    pub fn close(
        &mut self,
        index: &Census,
        visit: usize,
        answers: [Grant; JOBS],
    ) -> Result<(), &'static str> {
        if visit != self.len() {
            return Err("already closed or gap");
        }
        let mut projected = *self;
        projected.commits = projected
            .commits
            .checked_add(1)
            .ok_or("horizon exhausted")?;
        for (j, answer) in answers.into_iter().enumerate() {
            if answer != ordinary(index, visit, j) {
                if !can_vary(visit, j)
                    || answer.seats() == 0
                    || projected.changes() >= EXTRAS
                    || answer.seats() as usize > index.total(j)
                    || (answer.withdrawn() && (j != QUAY || visit != 12 || answer.seats() != 59))
                {
                    return Err("unpriced decision");
                }
                projected.extra[projected.changes()] = Deviation {
                    visit: visit as u16,
                    job: j as u16,
                    answer,
                };
                projected.used += 1;
            }
        }
        *self = projected;
        Ok(())
    }

    pub fn read(&self, index: &Census, n: usize, j: usize) -> Option<Grant> {
        if n >= self.len() || j >= JOBS {
            return None;
        }
        if can_vary(n, j) {
            for row in &self.extra[..self.changes()] {
                if (usize::from(row.visit), usize::from(row.job)) == (n, j) {
                    return Some(row.answer);
                }
            }
        }
        Some(ordinary(index, n, j))
    }

    /// The caller supplies the immutable founding and career owners for
    /// this exact history. All occurrence keys are reconstructed in u64.
    pub(crate) fn receipt(
        &self,
        index: &Census,
        roles: &Positions,
        n: usize,
        cid: u32,
    ) -> Option<Receipt> {
        if n >= self.len() {
            return None;
        }
        let (j, r) = if n < SWITCH {
            index.position(cid)?
        } else {
            roles.locate(index, cid)?
        };
        let grant = self.read(index, n, j)?;
        let mut first = 1 + n as u64 * N as u64;
        // The canonical issue order is (wave, job, full ID), never the
        // physical sequence in the occupation index.
        for wave in 0..=j % WAVES {
            for job in (wave..JOBS).step_by(WAVES) {
                if job == j {
                    let took = grant.admits(r);
                    return Some(Receipt {
                        job: j,
                        ticket: first + r as u64,
                        departure: date(n, WAVES + wave),
                        close: date(n, 2 * WAVES + wave),
                        took,
                        withdrew: grant.withdrawn() && r == RANK,
                        gross_q16: if took { i64::from(fare(j)) } else { 0 },
                    });
                }
                first += index.total(job) as u64;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promised_eight_changes_and_no_more() {
        let index = Census::compact();
        let mut j = Journal::default();
        for n in 0..=18 {
            let actual = std::array::from_fn(|k| {
                if n == 0 && (k == 12 || k == 43) {
                    Grant::plain(index.count(0, k) + index.count(1, k)).unwrap()
                } else if k == 7 && n < 18 && n % 3 == 0 {
                    Grant::plain(if [0, 3, 9].contains(&n) { 59 } else { 58 }).unwrap()
                } else {
                    ordinary(&index, n, k)
                }
            });
            j.close(&index, n, actual).unwrap();
            assert!(j.matches(&index, Choice::Sell));
            assert!(j.matches(&index, Choice::Decline));
            assert_eq!(j.matches(&index, Choice::Protect), n < 12);
            assert_eq!(j.matches(&index, Choice::Withdraw), n < 12);
            assert!(!j.matches(&index, Choice::CalendarOnly));
            let old = j;
            assert!(j.close(&index, n, actual).is_err());
            assert_eq!(old, j);
        }
        assert_eq!(j.changes(), 8);
        let mut next = std::array::from_fn(|k| ordinary(&index, 19, k));
        next[5] = Grant::plain(index.count(0, 5) + index.count(1, 5)).unwrap();
        let old = j;
        assert!(j.close(&index, 19, next).is_err());
        assert_eq!(old, j);
        assert_eq!(j.read(&index, 19, 0), None);
        assert_eq!(j.receipt(&index, &Positions::default(), 0, 0), None);
        assert!(Grant::plain(4096).is_none());
    }
}
