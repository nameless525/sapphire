//! sRGB transfer functions (IEC 61966-2-1) and 8-bit quantization, for the tools.
//!
//! glTF stores material factors and `COLOR_0` as linear values, while the cooked vertex
//! color is sRGB-encoded so 8 bits keep precision in the darks. Ramps interpolate their
//! color stops in OkLab (Ottosson 2020) by default, where equal steps look like equal
//! changes of lightness and color.
//!
//! OkLab is `sapphire_math::color`'s (the ramp bake reaches it through `sapphire_assets::ramp`), shared with the runtime (time of day blends its colors in
//! OkLab), so tools and the engine blend colors the same way; its cube roots are `libm`'s, the
//! same everywhere. The transfer functions and the 8-bit quantization are
//! `sapphire_math::color::exact`'s, the same formulas with their powers through `sapphire_math::det`:
//! the runtime's call `std`'s `powf`, which rounds by each platform's C library, and everything the
//! tools write must be the same bytes on every OS (spec §5.27, "Reproducible cooks"). The editor
//! previews a ramp's row through them too (M6 T15b), so its preview is the cook's bytes.

pub(crate) use sapphire_math::color::exact::{linear_to_srgb, srgb_to_linear, unorm8};

/// Linear RGBA (opaque) from 8-bit sRGB components, the way artists pick palette colors.
pub(crate) fn srgb8_to_linear(r: u8, g: u8, b: u8) -> [f32; 4] {
    let channel = |v: u8| srgb_to_linear(f32::from(v) / 255.0);
    [channel(r), channel(g), channel(b), 1.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_8bit_srgb_value_round_trips_through_linear() {
        for v in 0..=255u8 {
            let linear = srgb_to_linear(f32::from(v) / 255.0);
            assert_eq!(unorm8(linear_to_srgb(linear)), v, "value {v}");
        }
    }

    #[test]
    fn known_points() {
        assert_eq!(unorm8(linear_to_srgb(0.0)), 0);
        assert_eq!(unorm8(linear_to_srgb(1.0)), 255);
        // sRGB mid-grey is linear 0.214.
        assert!((linear_to_srgb(0.214_041_14) - 0.5).abs() < 1e-6);
        assert!((srgb_to_linear(0.5) - 0.214_041_14).abs() < 1e-6);
        assert_eq!(unorm8(linear_to_srgb(2.0)), 255);
        assert_eq!(unorm8(f32::NAN), 0);
    }
}
