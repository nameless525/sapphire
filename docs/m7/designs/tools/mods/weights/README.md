# Loot patch input parity

Use typed `f64` fields and enable `serde_json/float_roundtrip` in the offline cooker. [D36](../../../subsystems/04-gameplay-and-scripting/m7-d36-action-combat-battalions-dungeons.md#loot-weight) rounds decimal text to binary64 before quantizing to 16 fractional bits. One bit can change a drop.

For example, multiply 65,536 by `0.00000762939453125000001`. This decimal rounds to exactly 2⁻¹⁷ in binary64. Its scaled value of ½ rounds to even zero.

| Parser | Binary64 bits | Raw multiplier | Result |
|---|---|---:|---:|
| RON 0.12.3, Luau 740, JSON with `float_roundtrip` | `3ee0000000000000` | 0 | 0 |
| serde_json 1.0.157 with its default features | `3ee0000000000001` | 1 | 1 |

## Reproduce offline

From the repository root run `python3 -B designs/tools/mods/weights/verify.py`. Use Python 3.9+, POSIX, a C++17 compiler, Rust 1.99.0 and the local Cargo cache for [Luau](../../luau_check.py) and [the lockfile](Cargo.lock). The 14 registry versions and checksums match the [M6 development lock](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/Cargo.lock). [The driver](verify.py) runs Cargo with `--offline --locked` and a temporary `--target-dir`. It repeats the example with `--no-default-features` to isolate the effect of the parser flag.

On macOS arm64 the [trusted cook](../../../luau/tests/cook.luau), [rational oracle](../../test_m7_patch_weights.py) and [Rust reader](src/main.rs) agreed on 526 cases. All 1,052 finite RON and JSON inputs round-tripped through **both** serializers with unchanged typed fields and operand bits. The reader rejected 22 malformed records. The default JSON control reproduced the one-bit difference above.

The driver embeds each original decimal token directly into three sources. It checks operand bits, raw integers, every resulting weight and rejection stage. Cases include exact decimal midpoints, adjacent values at operand limits and fixed-point ties, signed zero, reordered edits, an intermediate total over 2³² that recovers and a final overflow. A mismatch prints the source and both traces.

## Try an edit

The Rust helper reads one prefixed record per line. These fixture inputs correspond to the B7 Luau `ModifyWeightMul` edit.

```text
ron (silver_powder:8,salt:5,edits:[ModifyWeightMul(key:"silver_powder",mul:1.5)])
json {"silver_powder":8,"salt":5,"edits":[{"ModifyWeightMul":{"key":"silver_powder","mul":1.5}}]}
```

Run `cargo run --offline --locked --target-dir "$(mktemp -d)"` in this directory and paste either line. Expect `3ff8000000000000 98304 12 ok`. Use the Python driver for automatic build cleanup and a failing exit status on mismatches.

This two-row fixture edits only `silver_powder` in supplied order. It calls the pilot's `lower`, `applyWeight` and `checkTotal` functions. Native package resolution, schema qualification, sampler rebuild, production `.sloot` bytes, digests and other hosts remain untested here.
