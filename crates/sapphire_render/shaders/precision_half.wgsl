// The half type (M6 P7, `shaders::Precision`) in a program built in half, in precision_full.wgsl's place: 16-bit,
// only where the device has `shader_f16` and the tier asks for it (`RenderSettings::half_precision`). Positions,
// depths, texture coordinates and their derivatives stay `f32`; what a program names `h16` is colour and what
// weighs it.
enable f16;
alias h16 = f16;
// The smallest divisor a guard in half precision keeps: f16's smallest normal number, since a GPU may flush the
// subnormals below it to zero, and a guard of zero guards nothing.
const H16_GUARD: h16 = 6.103515625e-5;
