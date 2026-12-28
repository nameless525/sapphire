# D19 glyph upload experiments

For [D19’s 35-pin workload](../../subsystems/05-ux-studio-and-liveops/m7-d19-motion-ui-interactive-audio-loc.md), **fold the pins and keep the book copy separate** as the first candidate. Pairing adjacent mask rows saved 116,736 B of staging. Joining book and overflow rows saved another two commands at a measurable CPU cost. Measure both paths through submission and display before selecting a device profile.

## Packing the three refills

[pack.rs](src/bin/pack.rs) copies 651,616 B of prebuilt inputs into ordinary host memory. The first batch holds 667 new masks, 15 high pins, 20 Zone A pins and the book. The next batches stream 667 and 666 masks. A separate byte scatter checks the output and all padding before timing.

| Layout | Bytes reserved | Atlas copies | Process 1 | Process 2 | Process 3 | Process 4 |
|---|---:|---:|---:|---:|---:|---:|
| Vertical pins | 769,280 | 11 | 7,606.8 | 7,585.4 | 7,527.8 | 7,472.6 |
| Folded pins | 652,544 | 11 | 7,260.1 | 7,288.4 | 7,267.2 | 7,194.2 |
| Folded pins with interleaved book | 652,544 | 9 | 8,277.3 | 8,314.5 | 8,336.3 | 8,260.3 |

Times are **median block means in ns per complete pack** on one Apple M5, macOS 27.0.1, Rust 1.99.0 for aarch64-apple-darwin. Each process discards one 240-pack block per layout, then times 18 blocks per layout using all six orders three times. Each block rotates through three preallocated destinations. The [capture](packing.txt) includes all block means in execution order for each layout. Folded packing beat vertical in 68 of 72 paired blocks and beat the interleaved layout in 71. The samples share a host and cache state. Frequency and background load were uncontrolled.

The folded strip takes 240 copies of 24 B instead of 480 copies of 12 B. Interleaving turns the two contiguous book and overflow inputs into 256 row pairs. Producing those rows at their final pitch may change the result. The program also prints `warm_dirty_delta`, a pack of only the dirty glyphs: 191,808 of 651,616 B (−70.56%). It is not part of `packing.txt`. The timer excludes rasterization, allocation, padding initialization, mapping, GPU commands and GPU execution. The [glyph diagnostic](src/bin/glyphs.rs) checks the texture and decoded masks independently. These host timings do not establish mobile HUD performance.

## Scattered masks with occupied gaps

[sparse.rs](src/bin/sparse.rs) places one packed 8 × 16 R8 rectangle in every other cell of the 512 × 256 B zone. Each destination remains a separate encoder copy. The control reserves one 4,096 B source slab per rectangle. The compact layout puts up to 32 source rectangles side by side in that same space. For lane `i`, set the source offset to `base + 8*i` with a 256 B pitch. The last lane ends at `248 + 15*256 + 8 = 4096`. The [wgpu 30.0.2 layout](https://docs.rs/wgpu/30.0.2/wgpu/struct.TexelCopyBufferLayout.html) distinguishes the source offset from the row pitch.

Reserve each slab once for one writer. Initialize it before filling the lanes. A per-copy padding fill could erase another mask. Drop the write view and unmap before submission. Protect all lanes until the last reader retires. Only group compatible updates within one authorized batch. Keep the exact destination rectangles, both nibbles and the original copy order.

| Patches | Lanes | Bytes written | Staging bytes |
|---:|---:|---:|---:|
| 1 | 32 | 128 | 4,096 |
| 31 | 32 | 3,968 | 4,096 |
| 32 | 32 | 4,096 | 4,096 |
| 33 | 32 | 4,224 | 8,192 |
| 512 | 1 | 65,536 | 2,097,152 |
| 512 | 32 | 65,536 | 65,536 |

All six cases matched all 524,288 bytes of the physical texture contents on Apple M5 Metal with wgpu 30.0.2, including every occupied gap. For 512 patches this saves **96.875% of reserved source bytes**. Both variants still issue 512 copies. A separate `bump_shelf` case packs 512 contiguous free cells into one 65,536 B copy. It never merges across an occupied cell, so the alternating layout above gains nothing. The poison initialization, diagnostic `COPY_SRC` usage and readback are outside the update. Measure allocation, implicit clears, actual traffic and time separately. This comparison uses encoder copies. The [M6 queue-write control](../experiments/studio.py) counts calls and tightly packed payloads.

## Reproduce

From this directory, use the pinned compiler and cached Cargo dependencies. The CPU probe builds independently of wgpu. The sparse probe requires Metal and exits 77 when the requested adapter or support is unavailable.

```sh
out=$(mktemp -d)
rustc --edition=2024 -O src/bin/pack.rs -o "$out/pack"
rustc --edition=2024 --test src/bin/pack.rs -o "$out/check"
"$out/check"
for run in 1 2 3 4
do
    echo "process=$run"
    "$out/pack"
done
cargo run --locked --offline --target-dir "$out/cargo" --bin sparse
```
