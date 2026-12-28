//! Detached control for a fixed sequence of spills (+) and misses (-).
//! Additional slots start empty. Neither age nor stock-dependent choices
//! can be inferred from these events. Pass --check or --bench.
#![forbid(unsafe_code)]

mod capacity_bench;
mod capacity_checks;

const UNITS: usize = 1_000_000;
const PEAK: usize = 1413; // T(1413) = 998991 <= UNITS < T(1414) = 1000405
const SPANS: usize = PEAK / 2 + 1;

#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Workspace,
    Output,
    Position,
}

/// Run-local zero-based offset. The following events have consecutive
/// one-based thresholds first..=last. Unmatched trailing misses are implicit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Span {
    offset: u64,
    first: u64,
    last: u64,
}

impl Span {
    fn accepted(self, extra: u64) -> u64 {
        extra.min(self.last).saturating_sub(self.first - 1)
    }
}

/// ends[..n] lists positive positions j where bit j differs from j+1,
/// greatest first. The infinite tail is zero, so bit 1 is n mod 2.
struct Carrier<'a, T> {
    ends: &'a mut [T],
    n: usize,
}

impl<'a, T: Copy + Into<u64> + TryFrom<u64>> Carrier<'a, T> {
    fn new(ends: &'a mut [T]) -> Self {
        Self { ends, n: 0 }
    }

    // Query cost is linear in live boundaries. The disjoint occupied runs
    // contribute at most extra in total, even at u64::MAX.
    fn stock(&self, extra: u64) -> u64 {
        self.ends[..self.n]
            .chunks(2)
            .map(|p| {
                let high = p[0].into();
                let low = p.get(1).map_or(0, |&b| b.into());
                extra.min(high) - extra.min(low)
            })
            .sum()
    }

    fn reserve(&self, index: usize, j: u64) -> Result<T, Fault> {
        if index == self.ends.len() {
            return Err(Fault::Workspace);
        }
        T::try_from(j).map_err(|_| Fault::Position)
    }

    /// Flip the first vacancy (+) or occupied bit (-). A capacity extension
    /// k accepts exactly when the threshold exists and does not exceed k.
    fn unit(&mut self, spill: bool) -> Result<Option<u64>, Fault> {
        let mut keep = self.n;
        let j = if (keep % 2 == 1) == spill {
            if keep == 0 {
                return Ok(None);
            }
            keep -= 1;
            self.ends[keep]
                .into()
                .checked_add(1)
                .ok_or(Fault::Position)?
        } else {
            1
        };
        // The left edge of the flip (if positive) is already removed.
        // Toggle its right edge. Nothing is written until all checks pass.
        if keep > 0 && self.ends[keep - 1].into() == j {
            self.n = keep - 1;
        } else {
            self.ends[keep] = self.reserve(keep, j)?;
            self.n = keep + 1;
        }
        Ok(Some(j))
    }

    /// Commit count identical events atomically and return the live output
    /// length. Errors leave the entire workspace AND output unchanged.
    fn batch(&mut self, spill: bool, mut count: u64, out: &mut [Span]) -> Result<usize, Fault> {
        if count == 0 {
            return Ok(0);
        }
        // Plan a single prefix replacement, skipping matching runs and
        // consuming whole opposite runs until the last, possibly partial.
        let mut keep = self.n;
        let mut push = None;
        while count != 0 {
            let mut low = 0;
            if (keep % 2 == 1) == spill {
                if keep == 0 {
                    break; // empty tail and outstanding misses
                }
                keep -= 1;
                low = self.ends[keep].into();
            }
            if keep == 0 || count < self.ends[keep - 1].into() - low {
                let j = low.checked_add(count).ok_or(Fault::Position)?;
                push = Some(self.reserve(keep, j)?);
                break;
            }
            keep -= 1;
            count -= self.ends[keep].into() - low;
        }

        // Exactly two endpoints per span: optionally zero, then deleted
        // boundaries in ascending order, then the optional new boundary.
        let zero = ((self.n % 2 == 1) != spill).then_some(0);
        let removed = &self.ends[keep..self.n];
        let size = removed.len() + usize::from(zero.is_some()) + usize::from(push.is_some());
        debug_assert_eq!(size % 2, 0);
        let slots = out.get_mut(..size / 2).ok_or(Fault::Output)?;
        let mut edges = zero
            .into_iter()
            .chain(removed.iter().rev().copied().map(Into::into))
            .chain(push.map(Into::into));
        let mut offset = 0;
        for slot in slots.iter_mut() {
            let low = edges.next().unwrap();
            let last = edges.next().unwrap();
            *slot = Span {
                offset,
                first: low + 1,
                last,
            };
            offset += last - low;
        }
        if let Some(j) = push {
            self.ends[keep] = j;
            keep += 1;
        }
        self.n = keep;
        Ok(slots.len())
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let arg = args.next();
    match (arg.as_deref().map(|a| a.to_str()), args.next()) {
        (None | Some(Some("--check")), None) => capacity_checks::check(),
        (Some(Some("--bench")), None) => capacity_bench::bench(),
        _ => {
            eprintln!("usage: capacity [--check|--bench]");
            std::process::exit(2);
        }
    }
}
