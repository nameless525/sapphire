#![forbid(unsafe_code)]
//! Optional exhaustive order check. Compile and run as described in coast.md.
//! Test every positive finite binary32 time, including subnormals.
mod coast;

fn main() {
    let mut last = 0.0;
    let mut earlier = 0.0;
    let mut negative = 0_u64;
    let mut backward = 0_u64;
    for bits in 0..=1_f32.to_bits() {
        let t = f32::from_bits(bits);
        let v = 1.0 - t;
        let old = 1.0 - v * v * v * (1.0 + 3.0 * t + 6.0 * t * t);
        negative += u64::from(old < 0.0);
        backward += u64::from(old < earlier);
        earlier = old;
        let k = coast::quintic_fade(t);
        assert!(k >= last && k <= 1.0, "fade {bits:08x}");
        last = k;
    }
    assert_eq!(last, 1.0);
    println!(
        "fade {} ordered, former curve has {negative} negatives, {backward} backward steps",
        1_f32.to_bits() + 1
    );

    let rate = std::env::args()
        .nth(1)
        .map_or(8_f32, |s| s.parse().expect("damping rate"));
    assert!(rate.is_finite() && rate >= 1e-6);
    let limit = 1.0 / rate;
    last = 0.0;
    earlier = 0.0;
    let mut snaps = 0_u64;
    for bits in 0..=f32::MAX.to_bits() {
        let t = f32::from_bits(bits);
        let x = rate * t;
        let old = if x < 0.001 {
            t
        } else {
            (1.0 - coast::fast_negexp(x)) / rate
        };
        snaps += u64::from(old < earlier);
        earlier = old;
        let k = coast::holden_extrap_dt(rate, t);
        assert!(k >= last && k <= t && k <= limit, "coast {bits:08x}");
        last = k;
    }
    assert_eq!(last, limit);
    println!(
        "coast {} ordered at rate {rate}, former curve has {snaps} backward steps",
        f32::MAX.to_bits() + 1
    );
}
