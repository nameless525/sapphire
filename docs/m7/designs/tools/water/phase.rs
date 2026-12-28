//! Shared 60 Hz phase reduction for the G8 and P8 host fixtures.

/// Return the high and low limbs of a product. For normal inputs whose
/// products and remainders stay normal the sum is exact. The input range
/// here excludes overflow. Keep the subtraction order and contraction off.
fn product(a: f64, b: f64) -> (f64, f64) {
    let split = |x: f64| {
        let y = x * 134_217_729.0; // 2^27 + 1
        let hi = y - (y - x);
        (hi, x - hi)
    };
    let (ah, al) = split(a);
    let (bh, bl) = split(b);
    let p = a * b;
    (p, (((ah * bh - p) + ah * bl) + al * bh) + al * bl)
}

/// Wrapped omega * tick / 60 in radians. Subtract this from the spatial
/// phase. Recompute from the absolute tick, including on seeks and replay.
/// Both the tick and the nearest whole revolution fit exactly in f64.
pub(crate) fn tick_phase(omega: f64, tick: u64) -> f64 {
    debug_assert!(omega.abs() <= 32.0 && tick <= (1 << 37));
    // 60 tau and the remainder after rounding that constant to binary64.
    const HI: f64 = 376.991_118_430_775_2;
    const LO: f64 = -1.372_594_784_063_576_9e-14;
    let (a, b) = product(omega, tick as f64);
    let n = (a / HI + if a < 0.0 { -0.5 } else { 0.5 }) as i64 as f64;
    let (c, d) = product(HI, n);
    ((a - c) + ((b - d) - n * LO)) / 60.0
}
