# M6 signed zero and modulo

**Normalizing an intermediate zero changes a board write.** With `board[0]` set to positive zero, this checked M6 hook wrote `1` to slot 1.

```luau
sapphire.set_board(1, math.atan2(-sapphire.board(0), -1) < 0 and 1 or 2)
```

The [probe](probe.rs) also ran two instrumented hooks on fresh M6 `ScriptVm` instances. Both marked the argument and angle. Only the second executed `if y == 0 then y = 0 end` before the call. The [raw results](result.txt) show binary64 bits from the command queue and board immediately after return.

| Argument to `atan2(y, -1)` | Marked y | Marked angle | Slot 1 |
|---|---|---|---|
| Negated board read | `8000000000000000` | `c00921fb60000000` | 1 |
| Explicitly normalized | `0000000000000000` | `400921fb60000000` | 2 |

The [binding](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_script/src/bindings.rs#L94-L135) narrows both operands to binary32, calls [det::atan2](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_math/src/det.rs#L109-L114) and widens the result. Both angles match the widened signed binary32 values of π. Preserve sign through legacy operations even when the stored input is already positive zero. Keep [M7 canonicalization](../../../m7-architecture.md#pinned-physics-abi-and-numerical-parity) scoped to its own profile.

## Modulo

The [M6 diagnostic](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_script/tests/determinism.rs#L866-L900) prints a classification. The probe asserts the bits. The first distinguishing pair is `i = 10`, `3.7 % 1.11`. A checked hook added the operands to a runtime board read. A second hook marked both inputs and reproduced the result.

| Path | Binary64 result |
|---|---|
| Separate product and subtraction | `3fd7ae147ae147b0` |
| Fused multiply-add control | `3fd7ae147ae147ac` |
| Checked runtime VM | `3fd7ae147ae147b0` |
| Unchecked level-1 compiler fold | `3fd7ae147ae147b0` |

The ordinary M6 cook refused the two-literal expression. The probe scanned the unchecked fold without executing it. Only the arithmetic control calls `mul_add`. Keep raw modulo excluded from [v4 Sim and Shared](../../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#admission-and-isolation).

## Repeat from the research root

```sh
python3 -ISB designs/tools/legacy_vm/numbers/check.py
python3 -ISB designs/tools/legacy_vm/numbers/check.py --engine /path/to/sapphire --target-dir /path/to/target
```

The first command checks the source and capture digest and recomputes the two rounding controls using exact fractions. The second compiles only the probe in a temporary directory and compares stdout byte for byte. Supply the [pinned M6 checkout](https://github.com/nameless525/sapphire/tree/a73ae4fcc6ec799488fe037bdacd6dceb476742e) and its trusted prebuilt debug Cargo target for `sapphire_script` as in the [legacy harness](../README.md). The driver checks selected tracked inputs and the Cargo fingerprint for `LUAU_CXXFLAGS=-ffp-contract=off`. Artifact provenance remains a trust assumption.

This observation covers one arm64 macOS debug build with Rust 1.99.0 and Luau 0.740. It tests hook behavior before gameplay drain. It does not establish replay parity on other builds, verify final machine code or exercise a v4 runtime.
