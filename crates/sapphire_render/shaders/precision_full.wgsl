// The half type (M6 P7, `shaders::Precision`): first in each program that names it, the anime character's, the
// outlines' and post's. Here it is 32-bit, every device's program and every tier's by default, so a program that
// names `h16` builds as it did before half precision: its conversions to and from `h16` convert nothing.
// precision_half.wgsl takes this file's place in a program built in half.
alias h16 = f32;
// The smallest divisor a guard in half precision keeps: 32-bit programs keep the guard they always had.
const H16_GUARD: h16 = 1e-6;
