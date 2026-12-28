// Compile only. The x86 variants deliberately opt back into hardware FMA.
macro_rules! controls {
    (
        $float:ty, $uint:ty,
        $plain:ident, $sub:ident, $neg:ident, $tail:ident, $bits:ident,
        $local_plain:ident, $local_fused:ident
    ) => {
        #[unsafe(no_mangle)]
        pub fn $plain(x: $float, y: $float, z: $float) -> $float {
            x * y + z
        }

        #[unsafe(no_mangle)]
        pub fn $sub(x: $float, y: $float, z: $float) -> $float {
            x * y - z
        }

        #[unsafe(no_mangle)]
        pub fn $neg(x: $float, y: $float, z: $float) -> $float {
            z - x * y
        }

        #[unsafe(no_mangle)]
        pub fn $tail(x: $float, y: $float, z: $float) -> $float {
            x.mul_add(y, z)
        }

        // Moving the result to an integer register prevents an x86 tail call.
        #[unsafe(no_mangle)]
        pub fn $bits(x: $float, y: $float, z: $float) -> $uint {
            x.mul_add(y, z).to_bits()
        }

        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "fma")]
        #[unsafe(no_mangle)]
        pub fn $local_plain(x: $float, y: $float, z: $float) -> $float {
            x * y + z
        }

        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "fma")]
        #[unsafe(no_mangle)]
        pub fn $local_fused(x: $float, y: $float, z: $float) -> $float {
            x.mul_add(y, z)
        }
    };
}

controls!(
    f32,
    u32,
    plain32,
    sub32,
    neg32,
    tail32,
    bits32,
    local_plain32,
    local_fused32
);
controls!(
    f64,
    u64,
    plain64,
    sub64,
    neg64,
    tail64,
    bits64,
    local_plain64,
    local_fused64
);

// Unfused 4-lane vector multiply-add: verifies auto-vectorization emits
// zero ASIMD fmla/fmls or x86 vfmadd instructions across all 5 targets.
#[unsafe(no_mangle)]
pub fn vec4_plain32(a: &[f32; 4], b: &[f32; 4], c: &[f32; 4], out: &mut [f32; 4]) {
    for i in 0..4 {
        out[i] = a[i] * b[i] + c[i];
    }
}
