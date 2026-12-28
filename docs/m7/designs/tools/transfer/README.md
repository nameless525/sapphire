# Transfer probes

The default binary remains `m7-transfer-probe`. See [the full set of controls](../../m7-optimization.md#texture-transfers) for texture layout, filtering and packing. Use `--bin hud` for the separate [D19 primary-buffer trial](../test_m7_ui_primary.py).

## Recapture the M5 records

Build every binary, then write one log per record from this directory. Run each program twice and compare the logs before replacing a record. [apple_m5.txt](apple_m5.txt) joins six programs in this order. `scroll` needs its flag to show the rejected copy without a row pitch.

```sh
export CARGO_TARGET_DIR="$(mktemp -d)"
cargo build --locked --offline --bins
bin="$CARGO_TARGET_DIR/debug"
{ "$bin/m7-transfer-probe"; "$bin/glyphs"; "$bin/animation"; "$bin/sparse"; "$bin/scroll" --adverse-omitted-pitch; "$bin/cartography"; } > apple_m5.txt
"$bin/fog" > fog_m5.txt
"$bin/fog_float" > fog_float_m5.txt
```

`grid` reads its fixture from standard input. Its source gives the command. After a recapture, update the hashes in the [record checks](../test_m7_metal_records.py). They read every line and never open a device.

The adopted L31 layout is the `L31 array` rows: one 256×128 layer per 32³ brick in an R8Snorm 2D array, one copy per dirty layer. Twelve sparse bricks stage 393,216 B against 3,145,728 B for one slab per run in the 3D atlas. The `Dx12Linear` compute scatter and `Dx12Slab` rows are rejected comparisons.

## Run the D19 comparison

Use the pinned Rust toolchain with the locked dependencies cached and a Metal device. Run from this directory. Exit 77 means the requested device or capabilities were unavailable. If only `MAPPABLE_PRIMARY_BUFFERS` is missing, the probe still checks the copied control, prints `PARTIAL` and exits 77. Only `PASS` with exit 0 covers the primary ring.

```sh
export CARGO_TARGET_DIR="$(mktemp -d)"
python3 -ISB ../test_m7_ui_direct.py
python3 -ISB ../test_m7_ui_primary.py
python3 -ISB ../m7_ui_ring.py | cargo run --locked --offline --bin hud
```

The [generator](../m7_ui_ring.py) checks the SHA-256 of each 6,704,128 B synthetic fixture. The [probe](src/bin/hud.rs) requires exactly three in fixed, dense, mixed order. It checks lengths, page bases and a transport checksum before device access. Only use the generated fixtures. These checks do not confer authority to use an asset or publish a screen.

The [Apple M5 run](hud_m5.txt) matched the CPU reference in all six comparisons. The copied control (`ring_bound=false`) transfers five buffer spans to separate storage. The primary path (`ring_bound=true`) binds the exact same spans in a 4 MiB ring after unmap. Both arms use the same [four-vertex strip shader](src/bin/hud.wgsl), no vertex buffers and first instance zero. Each draws 903, 667 and 666 instances in one pass. Both upload the complete XZ image and restore its final prefix after the pass. The last 96 B stop immediately before the live pins.

Each comparison checks 4,688,640 clamped nibble taps for 2,000 glyphs and 35 pins. A diagnostic row per instance checks all 53,664 B of records, 30,912 B of uniforms and 2,048 B of theme data. The 1,536 × 875 RGBA8Uint target and the full final R8Unorm atlas give 5,900,288 B of readback. The probe waits for completion and remaps after each comparison.

## What the copy counts imply

The primary path removes five buffer copies totaling 86,624 B each way. It keeps the 524,288 B initial image, 192,096 B final refill and all draw fetches. If both directions and one cold read of the dictionary and buffer spans cross external memory in the same 60 µs, the implied rates before blending are as follows.

| Case | Copy bytes per direction | Read bytes | Total bytes | GB/s |
|---|---:|---:|---:|---:|
| Copied control | 803,008 | 278,720 | 1,884,736 | 31.4123 |
| Primary | 716,384 | 278,720 | 1,711,488 | 28.5248 |
| Primary with one full atlas read in place of the dictionary read | 716,384 | 610,912 | 2,043,680 | 34.0613 |

The last row includes the book, pins and SDF. Additional fetches, hidden copies, clears, cache writeback, blending and surface loads or stores can raise these costs. Keep the full 59,257,696 B booked on [date 72](../../m7-grid-transfer.md#direct-mapping-for-a-separately-approved-screen), the 995,840 B decode debit, both source reads and the original clock. If a full atlas and the buffer reads are additional, the date reaches 59,868,608 B.

Require a separate grant, adapter support and device enablement for `MAPPABLE_PRIMARY_BUFFERS`, the XZ dimension limit, vertex storage access, exact alignment and every reader retained until completion. Charge first-map initialization and any change in allocation or traffic across the entire ring lifetime. The CPU checks cover the synthetic grants. The GPU trial isolates addressing, queue order and remapping. It uses synthetic geometry, an integer output with no blending, an extra atlas copy-source usage and diagnostic readback. Measure the shipping HUD, including widgets, filter arithmetic, real attachments and concurrent service, before judging the 60 µs deadline or claiming external bandwidth savings.
