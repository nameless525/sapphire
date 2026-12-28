enable f16;

// Halfway product, then subtract the least positive half subnormal.
const x = 1.5h;
const y = 1.0009765625h;
const z = -0.000000059604644775390625h;
const halfway = fma(x, y, z);
const separate = x * y + z;

// (1 + 2^-k)(1 - 2^-k) - 1 with k = 10, 23 and 52.
const half_fma = fma(y, 0.9990234375h, -1.0h);
const half_split = y * 0.9990234375h - 1.0h;
const single_fma = fma(0x1.000002p0f, 0x1.fffffcp-1f, -1.0f);
const single_split = 0x1.000002p0f * 0x1.fffffcp-1f - 1.0f;

// Naga discards abstract constants during compaction. Check before conversion.
const a = 0x1.0000000000001p0;
const b = 0x1.ffffffffffffep-1;
const fused = fma(a, b, -1.0);
const split = a * b - 1.0;
const_assert fused == -0x1p-104;
const_assert split == 0.0;
const abstract_fma = f32(fused);
const abstract_split = f32(split);

fn deferred(value: f32) -> f32 {
    return fma(value, 2.0f, 3.0f);
}
