//! Exact 60 Hz playback of a continuous standing-queue trajectory.
//! Use one unit d = 800 mm. Q subunits of d make x quadratic in integer
//! ticks with leading coefficient one. SCALE also makes the cubic z exact.
use crate::plan::{Gate, Tick};

pub const STEP: Tick = 72;
pub const HALF: Tick = STEP / 2;
pub const LENGTH: Tick = 12;
pub const CLEAR: Tick = (LENGTH + 2) * HALF;
pub const Q: Tick = 2 * HALF * HALF;
const THROAT: i64 = (3 * Q) as i64;
pub const SCALE: i64 = 4 * THROAT * THROAT * THROAT;

pub fn finish(count: usize, j: usize) -> Tick {
    (LENGTH + 1 + (count - j) as Tick) * HALF
}

fn step(age: Tick) -> Tick {
    if age <= 0 {
        0
    } else if age < HALF {
        age * age
    } else if age < STEP {
        Q - (STEP - age) * (STEP - age)
    } else {
        Q
    }
}

fn cross(age: Tick, end: Tick) -> Tick {
    if age < HALF {
        return age * age;
    }
    if age < end - HALF {
        return STEP * age - HALF * HALF;
    }
    (end / HALF - 1) * Q - step(end - age)
}

fn wait(phases: &[Tick], j: usize, local: Tick, started: usize) -> Tick {
    if started == 0 {
        return -(j as Tick) * Q;
    }
    (started as Tick - 1 - j as Tick) * Q + step(local - phases[started - 1])
}

// The two directions use opposite shoulders until their paths merge.
fn project(side: usize, x: Tick) -> (i64, i64) {
    let y = i64::from(x.min(LENGTH * Q - x).clamp(0, 3 * Q));
    let z = 3 * (THROAT * THROAT * THROAT - y * y * (3 * THROAT - 2 * y));
    let world = if side == 0 { x } else { LENGTH * Q - x };
    (
        i64::from(world) * (SCALE / i64::from(Q)),
        if side == 0 { z } else { -z },
    )
}

impl<S: crate::plan::Source> Gate<S> {
    // For rider j, the r-th step begins at phases[r] + delay(j).
    // Strict phase gaps of at least STEP leave at most one unfinished step.
    fn distance(&self, side: usize, j: usize, t: Tick) -> Tick {
        let phases = self.phases(side);
        let local = t - self.delay(side, j);
        if let Some(&start) = phases.get(j) {
            if local >= start {
                return cross(local - start, finish(self.offer().lines[side].len(), j));
            }
        }
        let prev = &phases[..j.min(phases.len())];
        let started = prev.partition_point(|&theta| theta <= local);
        wait(prev, j, local, started)
    }

    pub fn position(&self, side: usize, j: usize, t: Tick) -> Option<(i64, i64)> {
        self.offer().lines.get(side)?.get(j)?;
        if t < 0 {
            return None;
        }
        Some(project(side, self.distance(side, j, t)))
    }

    // Emit A then B. Local time only *decreases* down the waiting line,
    // so the boundary between started and pending steps moves one way.
    pub fn frame(&self, t: Tick, out: &mut [(i64, i64)]) -> Option<usize> {
        let sizes = self.offer().shape();
        let total = sizes[0] + sizes[1];
        if t < 0 || out.len() < total {
            return None;
        }
        let mut base = 0;
        for (side, n) in sizes.into_iter().enumerate() {
            let phases = self.phases(side);
            let mut j = 0;
            while j < phases.len() {
                let age = t - self.delay(side, j) - phases[j];
                if age < 0 {
                    break;
                }
                out[base + j] = project(side, cross(age, finish(n, j)));
                j += 1;
            }
            let mut started = j;
            while j < n {
                let local = t - self.delay(side, j);
                while started > 0 && phases[started - 1] > local {
                    started -= 1;
                }
                out[base + j] = project(side, wait(phases, j, local, started));
                j += 1;
            }
            base += n;
        }
        Some(total)
    }
}
