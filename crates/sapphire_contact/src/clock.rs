//! A group's own time: whole ticks owed, counted exactly.
//!
//! A group may run slower or faster than the game (hitstop, slow motion, a sped-up scene), so what moves it is
//! how much of its own time each of the caller's spans gave it, in subticks. In the engine a span is a frame, by
//! the time it draws (`docs/adr/0006-how-subsystems-join.md`, section 3). This turns a run of those into zero to
//! four whole ticks to run now, and keeps the rest for later. Nothing here reads a clock or knows what drives
//! one: the caller says how far each span moved the group.

use thiserror::Error;

use crate::keys::GroupKey;

/// Where a group's time stands: how many whole ticks it has been owed since it began, and what it has of the
/// next. It never changes: [`Self::advance`] gives an interval, and the clock after it is
/// [`GroupInterval::end`], which the caller keeps once every tick of the interval is committed. A tick whose
/// solve failed is committed too, since its contacts follow from time. If one can't be, because its requests were
/// refused, keep the old clock and advance it again over the same spans, with any that have come since after them:
/// the same ticks come first, by the same numbers, so skip those that had already run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupClock {
    group: GroupKey,
    epoch: u32,
    tick: u64,
    fraction: u32,
}

impl GroupClock {
    /// How finely a tick divides: 125 × 2^17, so a rate in thousandths or in 256ths is a whole number.
    pub const SUBTICKS: u32 = 16_384_000;
    /// The most ticks one interval owes.
    pub const MAX_OWED: usize = 4;
    /// The most spans one interval takes.
    pub const MAX_SPANS: usize = 4;
    /// The most ticks a group ever runs: 2^40, 581 years of them.
    const HORIZON: u64 = 1 << 40;

    /// A new group's clock, at the start of its first tick.
    #[must_use]
    pub const fn start(group: GroupKey) -> Self {
        Self { group, epoch: 0, tick: 0, fraction: 0 }
    }

    /// The same time on the far side of a cut. Its epoch says that what comes after doesn't continue what came
    /// before, so nothing is smoothed across.
    pub fn cut(self) -> Result<Self, ClockError> {
        let epoch = self.epoch.checked_add(1).ok_or(ClockError::Exhausted)?;
        Ok(Self { epoch, ..self })
    }

    #[must_use]
    pub const fn group(&self) -> GroupKey {
        self.group
    }

    /// How many cuts there have been.
    #[must_use]
    pub const fn epoch(&self) -> u32 {
        self.epoch
    }

    /// How many whole ticks the group has been owed, which is also the next one's number.
    #[must_use]
    pub const fn tick(&self) -> u64 {
        self.tick
    }

    /// Subticks into the next tick, always under [`Self::SUBTICKS`].
    #[must_use]
    pub const fn fraction(&self) -> u32 {
        self.fraction
    }

    /// Takes as many of `spans`, in order from the first, as fit in one interval: at most
    /// [`Self::MAX_SPANS`] of them, owing at most [`Self::MAX_OWED`] ticks together. Each is how many subticks
    /// the group moved during it, and zero while it's held. What doesn't fit is for the next interval
    /// ([`GroupInterval::spans_taken`]). A span that could owe more than four ticks alone would never fit, so it's
    /// refused, wherever it is in the list: a caller that may be that late cuts it first.
    pub fn advance(&self, spans: &[u64]) -> Result<GroupInterval, ClockError> {
        let subticks = u64::from(Self::SUBTICKS);
        if let Some(&span) = spans.iter().find(|&&span| span > Self::MAX_OWED as u64 * subticks) {
            return Err(ClockError::TooFast(span));
        }
        let mut interval = GroupInterval {
            start: *self,
            end: *self,
            spans_taken: 0,
            crossings: [Crossing { span: 0, numerator: 0, denominator: 1 }; Self::MAX_OWED],
            owed: 0,
        };
        for (place, &span) in spans.iter().take(Self::MAX_SPANS).enumerate() {
            let before = u64::from(interval.end.fraction);
            let after = before + span;
            // At most four: the fraction is under a tick, and the span at most four.
            let owed = (after / subticks) as usize;
            if interval.owed + owed > Self::MAX_OWED {
                break;
            }
            for crossing in 1..=owed as u64 {
                interval.crossings[interval.owed] = Crossing {
                    span: place as u8,
                    numerator: (crossing * subticks - before) as u32,
                    denominator: span as u32,
                };
                interval.owed += 1;
            }
            interval.end.fraction = (after % subticks) as u32;
            interval.spans_taken += 1;
        }
        interval.end.tick += interval.owed as u64;
        if interval.end.tick > Self::HORIZON {
            return Err(ClockError::Exhausted);
        }
        Ok(interval)
    }
}

/// When in a span a tick ended, exactly: `numerator / denominator` of the way through span number `span` of
/// those the interval was made from. It's over 0 and at most 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub span: u8,
    pub numerator: u32,
    pub denominator: u32,
}

/// One owed tick. Only an interval gives them out, so whatever steps once a tick can't be given one that was
/// never owed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupTick {
    group: GroupKey,
    epoch: u32,
    number: u64,
    crossing: Crossing,
}

impl GroupTick {
    #[must_use]
    pub const fn group(&self) -> GroupKey {
        self.group
    }

    /// The clock's epoch: a tick in another one than the last doesn't continue it.
    #[must_use]
    pub const fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The tick's number. A group's ticks count up by one from 0, through every interval and cut.
    #[must_use]
    pub const fn number(&self) -> u64 {
        self.number
    }

    /// Where the tick ended, for sampling what moves in the world then.
    #[must_use]
    pub const fn crossing(&self) -> Crossing {
        self.crossing
    }
}

/// What one frame owes a group: zero to four whole ticks, and the exact time left over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupInterval {
    start: GroupClock,
    end: GroupClock,
    spans_taken: usize,
    crossings: [Crossing; GroupClock::MAX_OWED],
    owed: usize,
}

impl GroupInterval {
    /// The clock after, to keep once every tick has run.
    #[must_use]
    pub const fn end(&self) -> GroupClock {
        self.end
    }

    /// How many of the spans it was made from it took. The rest are still to come.
    #[must_use]
    pub const fn spans_taken(&self) -> usize {
        self.spans_taken
    }

    /// The owed ticks, in order.
    pub fn ticks(&self) -> impl ExactSizeIterator<Item = GroupTick> + '_ {
        let GroupClock { group, epoch, tick, .. } = self.start;
        self.crossings[..self.owed].iter().enumerate().map(move |(place, &crossing)| GroupTick {
            group,
            epoch,
            number: tick + place as u64,
            crossing,
        })
    }

    /// How far a frame drawn after this interval is into the next tick: from 0, and always under 1.
    #[must_use]
    pub fn display_fraction(&self) -> f32 {
        self.end.fraction as f32 / GroupClock::SUBTICKS as f32
    }
}

/// Why a clock can't move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ClockError {
    #[error("a span of {0} subticks owes over four ticks alone")]
    TooFast(u64),
    #[error("the group's clock has run out of numbers")]
    Exhausted,
}

#[cfg(test)]
mod tests {
    use sapphire_math::Pcg32;

    use super::*;

    const TICK: u64 = GroupClock::SUBTICKS as u64;
    const GROUP: GroupKey = GroupKey { run: 1, slot: 0, generation: 1 };

    /// Spans in thousandths of a tick, as the plan's vectors write them.
    fn thousandths<const N: usize>(spans: [u64; N]) -> [u64; N] {
        spans.map(|span| span * TICK / 1000)
    }

    fn at(thousandths: u64) -> GroupClock {
        GroupClock { fraction: (thousandths * TICK / 1000) as u32, ..GroupClock::start(GROUP) }
    }

    /// Every way to cut a list into runs: bit `n` of the mask ends one after item `n`.
    fn cuts<T: Copy>(list: &[T], mask: u32) -> Vec<Vec<T>> {
        let mut runs = vec![Vec::new()];
        for (place, &item) in list.iter().enumerate() {
            runs.last_mut().expect("never empty").push(item);
            if mask >> place & 1 == 1 {
                runs.push(Vec::new());
            }
        }
        runs
    }

    // The two tests below hold test_m7_contacts.py's vectors, in the M7 plan's tools.

    #[test]
    fn four_crossings_are_not_four_spans() {
        let taken = |spans: &[u64]| {
            let interval = GroupClock::start(GROUP).advance(spans).expect("spans that fit");
            (interval.spans_taken(), interval.ticks().len(), interval.end().fraction() as u64 * 1000 / TICK)
        };
        assert_eq!(taken(&thousandths([2000; 4])), (2, 4, 0));
        assert_eq!(taken(&thousandths([400; 4])), (4, 1, 600));
        assert_eq!(taken(&thousandths([400, 400])), (2, 0, 800));
        assert_eq!(taken(&thousandths([400, 2000, 2000, 600])), (3, 4, 400));
        assert_eq!(taken(&[1; 9]).0, 4, "a held group still takes four at a time");
        assert_eq!(at(999).advance(&[4 * TICK]).expect("the fastest span").ticks().len(), 4);
        let too_fast = GroupClock::start(GROUP).advance(&[0, 0, 0, 0, 0, 4 * TICK + 1]);
        assert_eq!(too_fast, Err(ClockError::TooFast(4 * TICK + 1)));
        assert!(GroupClock::start(GROUP).advance(&[u64::MAX]).is_err());
    }

    #[test]
    fn a_crossing_is_exact() {
        /// Where each tick starts, is half through and ends, in samples of 800 to a tick of the game.
        fn samples(control: u64, clock: GroupClock, span: u64) -> Vec<[u64; 3]> {
            let mut from = (0, 1);
            clock
                .advance(&[span])
                .expect("a span")
                .ticks()
                .map(|tick| {
                    let to = (u128::from(tick.crossing().numerator), u128::from(tick.crossing().denominator));
                    let sample = |halves: u128| {
                        let numerator = from.0 * to.1 * (2 - halves) + to.0 * from.1 * halves;
                        800 * control + (800 * numerator / (2 * from.1 * to.1)) as u64
                    };
                    let row = [0, 1, 2].map(sample);
                    from = to;
                    row
                })
                .collect()
        }

        let slow: Vec<_> =
            (0..5).flat_map(|control| samples(control, at(200 * control), 200 * TICK / 1000)).collect();
        assert_eq!(slow, [[3200, 3600, 4000]]);
        assert_eq!(samples(0, at(0), 2 * TICK), [[0, 200, 400], [400, 600, 800]]);
        assert_eq!(samples(1, at(999), 4 * TICK)[0], [800, 800, 800]);
        assert_eq!(samples(2, at(400), 1900 * TICK / 1000)[1], [1852, 2063, 2273]);
    }

    #[test]
    fn however_the_spans_are_cut_the_ticks_are_the_same() {
        let mut random = Pcg32::new(7, 3);
        for _ in 0..40 {
            let spans: Vec<u64> = (0..8)
                .map(|_| match random.below(4) {
                    0 => 0,
                    1 => TICK,
                    _ => u64::from(random.below(4 * GroupClock::SUBTICKS + 1)),
                })
                .collect();
            let total: u64 = spans.iter().sum();
            for mask in 0..128 {
                let mut clock = GroupClock::start(GROUP);
                let mut numbers = Vec::new();
                for run in cuts(&spans, mask) {
                    let mut left = &run[..];
                    loop {
                        let interval = clock.advance(left).expect("spans in range");
                        // Asked again before the clock moves, it says the same.
                        assert_eq!(clock.advance(left), Ok(interval));
                        assert!(left.is_empty() || interval.spans_taken() > 0, "it always gets on");
                        assert!(interval.ticks().len() <= 4);
                        for tick in interval.ticks() {
                            let Crossing { span, numerator, denominator } = tick.crossing();
                            assert!(0 < numerator && numerator <= denominator);
                            assert_eq!(u64::from(denominator), left[usize::from(span)]);
                            numbers.push(tick.number());
                        }
                        left = &left[interval.spans_taken()..];
                        clock = interval.end();
                        if left.is_empty() {
                            break;
                        }
                    }
                }
                assert!(numbers.iter().copied().eq(0..total / TICK));
                assert_eq!((clock.tick(), u64::from(clock.fraction())), (total / TICK, total % TICK));
            }
        }
    }

    #[test]
    fn a_drawn_frame_is_never_a_whole_tick_on() {
        for fraction in [0, 1, GroupClock::SUBTICKS / 2, GroupClock::SUBTICKS - 1] {
            let clock = GroupClock { fraction, ..GroupClock::start(GROUP) };
            let interval = clock.advance(&[]).expect("nothing owed");
            assert_eq!((interval.ticks().len(), interval.end()), (0, clock));
            let shown = interval.display_fraction();
            assert!((0.0..1.0).contains(&shown), "{shown}");
        }
    }

    #[test]
    fn a_cut_keeps_the_time_and_the_numbers_run_out_rather_than_wrap() {
        let clock = at(300);
        let after = clock.cut().expect("epochs left");
        assert_eq!((after.epoch(), after.tick(), after.fraction()), (1, clock.tick(), clock.fraction()));
        assert_eq!(GroupClock { epoch: u32::MAX, ..clock }.cut(), Err(ClockError::Exhausted));
        let last = GroupClock { tick: GroupClock::HORIZON - 1, ..GroupClock::start(GROUP) };
        assert!(last.advance(&[TICK]).is_ok());
        assert_eq!(last.advance(&[2 * TICK]), Err(ClockError::Exhausted));
    }
}
