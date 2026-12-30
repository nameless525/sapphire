//! How much of a contact is in force, in whole units, and the one rule for how fast that may change.

use thiserror::Error;

/// A contact's weight: 0 is let go and [`Self::FULL`] fully held. Whole units, so that "at most a sixth a tick"
/// and "fully loaded" are exact on every machine; `f32` steps between the same weights round past a sixth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct ContactLoad(u32);

const _: () = assert!(ContactLoad::FULL.0 == 6 * ContactLoad::STEP && size_of::<ContactLoad>() == 4);

impl ContactLoad {
    pub const ZERO: Self = Self(0);
    /// Fully held. Only this counts as a support that carries weight. Divisible by six, and under 2^16.
    pub const FULL: Self = Self(65_532);
    /// The most a weight may change in one tick, up or down: a sixth of [`Self::FULL`].
    pub const STEP: u32 = 10_922;

    /// The weight nearest a share from 0 to 1. A share under half a unit is zero, so a curve that ends on a
    /// denormal lets go when it should, and any other share strictly between the ends stays strictly between
    /// them, so a partial weight never counts as full.
    pub fn from_share(share: f32) -> Result<Self, LoadError> {
        if !(0.0..=1.0).contains(&share) {
            return Err(LoadError::Share(share));
        }
        let full = f64::from(Self::FULL.0);
        let share = f64::from(share);
        if share < 0.5 / full {
            return Ok(Self::ZERO);
        }
        if share == 1.0 {
            return Ok(Self::FULL);
        }
        // The product is exact: 24 bits by 16.
        Ok(Self(((share * full).round_ties_even() as u32).clamp(1, Self::FULL.0 - 1)))
    }

    /// The weight as a share, for solving with. Never compare or add up what this returns: the units are exact
    /// and this isn't.
    #[must_use]
    pub fn share(self) -> f32 {
        self.0 as f32 / Self::FULL.0 as f32
    }

    /// The weight in whole units.
    #[must_use]
    pub const fn units(self) -> u32 {
        self.0
    }

    /// The weight as records store it: four bytes, little-endian.
    #[must_use]
    pub const fn to_le_bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }

    /// Reads [`Self::to_le_bytes`]' four bytes, refusing more than [`Self::FULL`].
    pub const fn from_le_bytes(bytes: [u8; 4]) -> Result<Self, LoadError> {
        let units = u32::from_le_bytes(bytes);
        if units > Self::FULL.0 { Err(LoadError::Units(units)) } else { Ok(Self(units)) }
    }

    /// One tick's move towards `target`: the only way a weight changes from one tick to the next.
    pub(crate) fn stepped_towards(self, target: Self) -> Self {
        Self(target.0.clamp(self.0.saturating_sub(Self::STEP), self.0 + Self::STEP))
    }

    /// The weight in a ramp's 16 bits, which [`Self::FULL`] fits.
    const fn narrow(self) -> u16 {
        self.0 as u16
    }
}

/// A weight no [`ContactLoad`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Error)]
pub enum LoadError {
    #[error("a contact's weight is a share from 0 to 1, not {0}")]
    Share(f32),
    #[error("a contact's weight is at most 65532 units, not {0}")]
    Units(u32),
}

/// A straight ramp from one weight to another over whole ticks: from, to, how many ticks, how many are done.
/// Four 16-bit numbers, so it lands on the same weights wherever it's resumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ramp {
    from: u16,
    to: u16,
    ticks: u16,
    done: u16,
}

const _: () = assert!(size_of::<Ramp>() == 8);

impl Ramp {
    /// At least as long as [`ContactLoad::STEP`] needs, however few ticks are asked for.
    pub(crate) fn new(from: ContactLoad, to: ContactLoad, ticks: u16) -> Self {
        let needed = from.0.abs_diff(to.0).div_ceil(ContactLoad::STEP) as u16;
        Self { from: from.narrow(), to: to.narrow(), ticks: ticks.max(needed).max(1), done: 0 }
    }

    pub(crate) const fn to(self) -> ContactLoad {
        ContactLoad(self.to as u32)
    }

    /// Whichever of the two has fewer ticks to go: this one if they have as many.
    pub(crate) const fn sooner(self, other: Self) -> Self {
        if other.ticks - other.done < self.ticks - self.done { other } else { self }
    }

    /// Takes one tick, and says the weight it comes to. A finished ramp stays where it ended.
    pub(crate) fn step(&mut self) -> ContactLoad {
        self.done = self.done.saturating_add(1).min(self.ticks);
        let distance = u64::from(self.from.abs_diff(self.to));
        // Never past `distance`, so it fits the 16 bits it came from.
        let moved = (u64::from(self.done) * distance / u64::from(self.ticks)) as u32;
        let from = u32::from(self.from);
        ContactLoad(if self.to >= self.from { from + moved } else { from - moved })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: u32 = ContactLoad::FULL.0;
    const STEP: u32 = ContactLoad::STEP;

    fn units(share: f32) -> u32 {
        ContactLoad::from_share(share).expect("a share").units()
    }

    /// Every weight of a ramp, the one it starts from included.
    fn path(from: u32, to: u32, ticks: u16) -> Vec<u32> {
        let mut ramp = Ramp::new(ContactLoad(from), ContactLoad(to), ticks);
        let mut path = vec![from];
        path.extend((0..ramp.ticks).map(|_| ramp.step().units()));
        assert_eq!(ramp.step().units(), to, "a finished ramp stays");
        path
    }

    // The vectors below are test_m7_loads.py's, in the M7 plan's tools.

    #[test]
    fn shares_round_once_and_never_onto_an_end() {
        for refused in [-0.01, 1.01, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            assert!(ContactLoad::from_share(refused).is_err(), "{refused}");
        }
        let shares = [
            0.0,
            f32::from_bits(1),
            0.49 / FULL as f32,
            1.0 / FULL as f32,
            0.125,
            0.375,
            1.0_f32.next_down(),
        ];
        assert_eq!(shares.map(units), [0, 0, 0, 1, 8192, 24_574, FULL - 1]);
        assert_eq!((units(1.0), units(-0.0), units(1e-30)), (FULL, 0, 0));
        for unit in 0..=FULL {
            assert_eq!(units(ContactLoad(unit).share()), unit);
        }
    }

    #[test]
    fn four_bytes_there_and_back() {
        for unit in [0, 1, STEP, FULL - 1, FULL] {
            let bytes = ContactLoad(unit).to_le_bytes();
            assert_eq!(bytes, [unit as u8, (unit >> 8) as u8, 0, 0]);
            assert_eq!(ContactLoad::from_le_bytes(bytes), Ok(ContactLoad(unit)));
        }
        for refused in [FULL + 1, u32::MAX, 1.0_f32.to_bits()] {
            assert_eq!(ContactLoad::from_le_bytes(refused.to_le_bytes()), Err(LoadError::Units(refused)));
        }
    }

    #[test]
    fn a_step_is_a_sixth_both_ways() {
        for delta in [STEP - 1, STEP, STEP + 1] {
            assert_eq!(ContactLoad(0).stepped_towards(ContactLoad(delta)).0, delta.min(STEP));
            assert_eq!(
                ContactLoad::FULL.stepped_towards(ContactLoad(FULL - delta)).0,
                FULL - delta.min(STEP)
            );
        }
        let up: Vec<u32> = (0..=6).map(|tick| tick * STEP).collect();
        assert_eq!((path(0, FULL, 6), path(0, FULL, 0)), (up.clone(), up.clone()));
        assert!(path(FULL, 0, 6).iter().eq(up.iter().rev()));
        // Why the units are whole: the same steps as `f32` shares go past a sixth.
        let shares: Vec<f64> = up.iter().map(|&unit| f64::from(ContactLoad(unit).share())).collect();
        assert!(shares.windows(2).any(|pair| (pair[1] - pair[0]) * 6.0 > 1.0));
    }

    #[test]
    fn a_ramp_lands_on_its_last_tick_and_never_outruns_the_step() {
        let ends = [
            (0, FULL),
            (FULL, 0),
            (STEP + 1, 0),
            (FULL, FULL - 1),
            (17, STEP + 17),
            (17, STEP + 18),
            (42, 42),
        ];
        for (from, to) in ends {
            for asked in [0, 5, 6, 9, 12, u16::MAX] {
                let path = path(from, to, asked);
                let ticks = u32::from(asked).max(from.abs_diff(to).div_ceil(STEP)).max(1);
                assert_eq!(path.len(), ticks as usize + 1);
                assert_eq!(path.last(), Some(&to));
                assert!(from == to || path[path.len() - 2] != to);
                for pair in path.windows(2) {
                    assert_eq!(ContactLoad(pair[0]).stepped_towards(ContactLoad(pair[1])).0, pair[1]);
                }
            }
        }
        // A nine-tick ramp turned round after four.
        assert_eq!(path(path(0, FULL, 9)[4], 0, 0), [29_125, 19_417, 9_709, 0]);
    }
}
