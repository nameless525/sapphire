"""D7 offline controls. Synthetic reports, no SDK or archive required."""
from pathlib import Path
import re
import sys
import unittest
from unittest.mock import Mock

if __package__:
    from .jolt import slices
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from jolt import slices


# Model prelaunch selection over decoded CPUID features. No optimized image
# may load until the platform has also established the required register state.
BASE_CPU = set("sse3 ssse3 sse4_1 sse4_2 popcnt".split())
V3_CPU = BASE_CPU | set("cx16 lahf_sahf avx avx2 bmi1 bmi2 f16c fma lzcnt movbe xsave osxsave".split())


def choose_image(features, read_xcr0, images):
    if not BASE_CPU <= features:
        return None
    if "v3" in images and V3_CPU <= features and read_xcr0() & 6 == 6:
        return "v3"
    return "baseline" if "baseline" in images else None


class JoltSlices(unittest.TestCase):
    BASE = ".build_version iossimulator, 26, 0\nretq\n"
    AVX2 = ".build_version macos, 14, 0\nvcvtps2ph $0, %xmm0, %xmm0\nretq\n"

    def test_masked_features_and_direct_launch(self):
        both = {"baseline", "v3"}
        unavailable = Mock(side_effect=AssertionError("unsafe XGETBV"))
        for bit in V3_CPU:
            with self.subTest(bit=bit):
                visible = V3_CPU - {bit}
                expected = None if bit in BASE_CPU else "baseline"
                self.assertEqual(choose_image(visible, unavailable, both), expected)
                self.assertIsNone(choose_image(visible, unavailable, {"v3"}))
        self.assertEqual(choose_image(V3_CPU, unavailable, {"baseline"}), "baseline")
        for xcr0 in range(16):
            expected = "v3" if xcr0 in (6, 7, 14, 15) else "baseline"
            self.assertEqual(choose_image(V3_CPU, lambda: xcr0, both), expected)

    def test_documented_shipping_options(self):
        design = Path(__file__).resolve().parents[1] / "subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md"
        block = design.read_text(encoding="utf-8").split("```cmake\n", 1)[1].split("```", 1)[0]
        common, baseline, v3 = {}, {}, {}
        for line in block.splitlines():
            if line.startswith("# -D"):
                target = v3
            elif line.startswith("-DUSE_SSE"):
                target = baseline
            elif line.startswith("-D"):
                target = common
            else:
                continue
            for key, value in re.findall(r"-D(\w+)=(\w+)", line):
                self.assertNotIn(key, target)
                target[key] = value
        self.assertEqual(common["USE_STATIC_MSVC_RUNTIME_LIBRARY"], "ON")
        self.assertEqual(common["USE_AVX512"], "OFF")
        self.assertEqual(common["USE_FMADD"], "OFF")
        for profile, flag in ((baseline, "OFF"), (v3, "ON")):
            self.assertTrue(common.keys().isdisjoint(profile))
            self.assertEqual(profile, dict(USE_SSE4_1="ON", USE_SSE4_2="ON", USE_AVX=flag, USE_AVX2=flag,
                                           USE_TZCNT=flag, USE_LZCNT=flag, USE_F16C=flag))

    def test_compiler_and_jolt_features_are_independent(self):
        for avx2, asm in ((False, self.BASE), (True, self.AVX2)):
            required = slices.BASE | (slices.FAST if avx2 else set())
            slices.check(required, asm, avx2, not avx2)
            for missing in required:
                with self.subTest(missing=missing), self.assertRaisesRegex(ValueError, "ISA"):
                    slices.check(required - {missing}, asm, avx2, not avx2)
            for extra in slices.FORBID | (set() if avx2 else slices.FAST):
                with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, "ISA"):
                    slices.check(required | {extra}, asm, avx2, not avx2)

    def test_wrong_sdk_and_inconsistent_machine_code(self):
        fast = slices.BASE | slices.FAST
        with self.assertRaisesRegex(ValueError, "SDK"):
            slices.check(fast, self.AVX2, True, True)
        for bad in (self.AVX2.replace("vcvtps2ph", "nop"), self.AVX2.replace("retq", "")):
            with self.assertRaisesRegex(ValueError, "half conversion"):
                slices.check(fast, bad, True, False)
        with self.assertRaisesRegex(ValueError, "half conversion"):
            slices.check(slices.BASE, self.AVX2.replace("macos, 14", "iossimulator, 26"), False, True)

    def test_deployment_drift_and_fused_instructions_without_macros(self):
        for fast, asm in ((False, self.BASE), (True, self.AVX2)):
            macros = slices.BASE | (slices.FAST if fast else set())
            slices.check(macros, asm.replace(", 0\n", ", 0 sdk_version 26, 2\n"), fast, not fast)
            for bad in (asm + asm, asm.replace(", 0\n", ", 1\n"),
                        asm.replace(", 0\n", ", 0, 1\n"),
                        asm.replace(", 26" if not fast else ", 14", ", 17")):
                with self.subTest(asm=bad), self.assertRaisesRegex(ValueError, "SDK"):
                    slices.check(macros, bad, fast, not fast)
            for op in ("vfmadd132pd", "vfmsub231ss", "vfnmadd213ps", "vfnmsub231sd",
                       "vfmaddsub132ps", "vfmsubadd231pd"):
                with self.subTest(op=op), self.assertRaisesRegex(ValueError, "fused"):
                    slices.check(macros, asm + "\t" + op + " %xmm0, %xmm1, %xmm2\n", fast, not fast)


if __name__ == "__main__":
    unittest.main()
