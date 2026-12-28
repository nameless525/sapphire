//! Synthetic two-foot timeline on a single uninterrupted support.
//! Local sole centers in micrometres, after inverse carrier placement.
use crate::{
    capture::{Input, Step, V},
    Key,
};

pub const FULL: u16 = 65532;
pub const INCREMENT: u16 = 10922;
pub const MAX_SAMPLES: usize = 37;

#[derive(Clone, Copy, Debug, Default)]
pub struct Foot {
    pub xyz: [i32; 3],
    pub weight: u16,
    pub side: i8,  // -1 or +1, one resolved foot slot per side
    pub met: bool, // independent contact result
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Pair {
    pub binding: u32,
    pub planted: Foot,
    pub moving: Foot,
}

#[derive(Clone, Copy, Debug)]
pub struct Trace<'a> {
    pub key: Key,
    pub ordinal: u8,
    pub frames: &'a [Pair],
}

fn near(foot: Foot, target: V, y: f64) -> bool {
    let [x, h, z] = foot.xyz.map(f64::from);
    // Tighter than the 150 μm rigid planting comparison. A 1 μm
    // guard covers nearest-micrometre rounding on all three axes.
    (x - target.0 * 1e6).powi(2) + (z - target.1 * 1e6).powi(2) + (h - y * 1e6).powi(2)
        < 149.0f64.powi(2)
}

impl Trace<'_> {
    /// Keep both emitters, even during the single-support window.
    /// One sample per 60 Hz crossing from opening through transfer + 15.
    pub(super) fn fits(self, input: Input, step: Step) -> bool {
        let qualify = usize::from(input.ticks);
        if self.frames.len() != qualify + 6 + 15 + 1 {
            return false;
        }
        let land = qualify - 6;
        self.frames.iter().enumerate().all(|(tick, pair)| {
            let Pair {
                binding,
                planted,
                moving,
            } = *pair;
            let (target, height) = step.swing(tick as f64 / land as f64);
            let expected = tick.saturating_sub(land).min(6) as u16 * INCREMENT;
            binding == self.key.binding
                && planted.side == -step.side
                && planted.weight == FULL
                && planted.met
                && near(planted, input.p, 0.0)
                && moving.side == step.side
                && moving.weight == expected
                && moving.met == (tick >= land)
                && near(moving, target, height)
        })
    }
}
