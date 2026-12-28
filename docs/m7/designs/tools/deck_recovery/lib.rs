//! D3/D8/AK16b study. Offline proposals on released, immutable facts only.
#![forbid(unsafe_code)]
pub mod capture;
pub mod matcher;
pub mod pins;
use capture::{Input, Proposal, Step};
use matcher::{Axes, Bound, Context, Hit, Sphere, Work};

/// Full values, not a fingerprint. Each nonzero key is a sealed revision or
/// occurrence in this fixture's single realm. Bindings never survive reuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Key {
    pub run: u64,
    pub actor: u64,
    pub occurrence: u64,
    pub impact: u64,
    pub support: u64,
    pub actor_gen: u32,
    pub support_gen: u32,
    pub path: u32,
    pub geometry: u32,
    pub binding: u32,
    pub mass_set: u32,
    pub takes: u32,
    pub cut_serial: u32,
}

impl Key {
    fn valid(self) -> bool {
        [
            self.run,
            self.actor,
            self.occurrence,
            self.impact,
            self.support,
        ]
        .into_iter()
        .all(|x| x != 0)
            && [
                self.actor_gen,
                self.support_gen,
                self.path,
                self.geometry,
                self.binding,
                self.mass_set,
                self.takes,
                self.cut_serial,
            ]
            .into_iter()
            .all(|x| x != 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sample {
    Catch(Input),
    Down(Axes),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fall {
    pub key: Key,
    pub sample: Sample,
}

#[derive(Clone, Copy, Debug)]
pub enum Take {
    Step(Step),
    GetUp(u16),
}

#[derive(Clone, Copy, Debug)]
pub struct Variant {
    pub directions: u16,
    pub begin: u16,
    pub end: u16,
    pub take: Take,
}

#[derive(Clone, Copy, Debug)]
pub struct Check<'a> {
    pub current: Key,
    pub phase: u16,
    pub accepted: u8,
    pub free: u8,
    pub prior: u8,
    pub blockers: &'a [Sphere],
    pub pins: &'a [pins::Trace<'a>],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Catch(Proposal),
    GetUp(Hit),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub source: Fall,
    pub accepted: u8,
    pub phase: u16,
    pub ordinal: u8,
    pub choice: Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Invalid,
    Stale,
    Unfit,
}

/// One immutable borrow binds bank, takes and revision together.
pub struct Takes<'a> {
    bank: Bound<'a>,
    revision: u32,
    variants: &'a [Variant],
}

impl<'a> Takes<'a> {
    pub fn bind(bank: &'a matcher::Bank, revision: u32, variants: &'a [Variant]) -> Option<Self> {
        if revision == 0 || variants.is_empty() || variants.len() > 32 {
            return None;
        }
        for row in variants {
            if row.directions == 0 || row.directions >= 512 || row.begin >= row.end {
                return None;
            }
            match row.take {
                Take::Step(s)
                    if matches!(s.side, -1 | 1)
                        && s.start.norm() <= 6.0
                        && s.plant.norm() <= 6.0 => {}
                Take::GetUp(bits) if bits != 0 => {}
                _ => return None,
            }
        }
        Some(Self {
            bank: Bound::bind(bank)?,
            revision,
            variants,
        })
    }

    pub fn choose(&self, fall: Fall, check: Check) -> Result<Report, Refusal> {
        if !fall.key.valid()
            || !check.current.valid()
            || check.accepted > 8
            || check.free > 3
            || check.prior > 3
            || !matcher::valid_blockers(check.blockers)
        {
            return Err(Refusal::Invalid);
        }
        if check.current != fall.key || self.revision != fall.key.takes {
            return Err(Refusal::Stale);
        }
        if check.pins.len() > self.variants.len() {
            return Err(Refusal::Invalid);
        }
        let mut available = 0_u32;
        for trace in check.pins {
            if trace.key != fall.key {
                return Err(Refusal::Stale);
            }
            let i = usize::from(trace.ordinal);
            if i >= self.variants.len()
                || !matches!(self.variants[i].take, Take::Step(_))
                || available & (1 << i) != 0
                || trace.frames.len() > pins::MAX_SAMPLES
            {
                return Err(Refusal::Invalid);
            }
            available |= 1 << i;
        }
        let capture = match fall.sample {
            Sample::Catch(c) => Some(c.propose().ok_or(Refusal::Invalid)?),
            Sample::Down(a) if a.valid() => None,
            _ => return Err(Refusal::Invalid),
        };
        for (i, row) in self.variants.iter().enumerate() {
            if row.directions & (1 << check.accepted) == 0
                || !(row.begin..row.end).contains(&check.phase)
            {
                continue;
            }
            let choice = match (fall.sample, row.take, capture) {
                (Sample::Catch(c), Take::Step(s), Some(p))
                    if s.fits(c, p) && s.unobstructed(c.p, check.blockers) =>
                {
                    let trace = check
                        .pins
                        .iter()
                        .find(|t| usize::from(t.ordinal) == i)
                        .ok_or(Refusal::Invalid)?;
                    if trace.frames.len() != usize::from(c.ticks) + 22 {
                        return Err(Refusal::Invalid);
                    }
                    if !trace.fits(c, s) {
                        continue;
                    }
                    Choice::Catch(p)
                }
                (Sample::Down(axes), Take::GetUp(allowed), _) => {
                    let ctx = Context {
                        axes,
                        allowed,
                        free: check.free,
                        prior: check.prior,
                        blockers: check.blockers,
                    };
                    let hit = if ctx.free == 3 && allowed & (allowed >> 1) & 0x5555 != 0 {
                        self.bank
                            .select::<true, false, false>(ctx, &mut Work::default())
                    } else {
                        self.bank
                            .select::<false, false, false>(ctx, &mut Work::default())
                    };
                    match hit.map_err(|_| Refusal::Invalid)? {
                        Some(hit) => Choice::GetUp(hit),
                        None => continue,
                    }
                }
                _ => continue,
            };
            return Ok(Report {
                source: fall,
                accepted: check.accepted,
                phase: check.phase,
                ordinal: i as u8,
                choice,
            });
        }
        Err(Refusal::Unfit)
    }
}

#[cfg(test)]
mod tests;
