# Mobile mesh indices after the M6 cook

**380 of 381 cooked meshes can use u16 without changing a vertex address.** The exception is `zones/town/town.cell.-1.-1.smesh`, a merged cell with 135,792 vertices. Checking the input GLB primitives misses it. Keep that mesh wide in the first experiment. All 19 of its existing material draws also fit after per-draw rebasing, but that second experiment saves no further pool capacity here.

This is an offline CPU replay on the real mobile archives. It changes neither the cooked files nor the engine. The population is the complete loose mesh catalogue, including unused assets. It is **not a traced resident scene**.

## Reproduce

The kernel tests require only Rust on a 64-bit host. Run from the research repository root.

```sh
T=$(mktemp -d)
rustc --edition=2024 -Dwarnings --test designs/tools/mesh_census/kernel.rs -o "$T/check"
"$T/check"
```

For the full census set `ENGINE` to a local engine Git checkout containing the commit below. These commands require a little-endian host, an installed Rust 1.99.0 toolchain and its cached locked dependencies. The temporary tree took about 4 GiB on arm64 macOS. The source checkout is read only.

```bash
set -euo pipefail
D="$PWD/designs/tools/mesh_census"
T=$(mktemp -d)
pin=185b06b484655979c4fe93ca5cab5c281037c3d1
git -C "$ENGINE" archive "$pin" -- .cargo Cargo.toml Cargo.lock crates tools xtask apps game content |
  tar -xf - -C "$T"
cd "$T"
export CARGO_PROFILE_DEV_DEBUG=0 RAYON_NUM_THREADS=6
cargo +1.99.0 build --locked --offline --jobs 6 -p sapphire_pipeline --bin sapphire_pipeline
target/debug/sapphire_pipeline generate --source "$PWD/content" --lock "$PWD/target/generation.lock" --locked
target/debug/sapphire_pipeline cook --source "$PWD/content" --out "$PWD/target/loose/mobile" \
  --packs "$PWD/target/packs/mobile" --cook mobile --code "$PWD" --locked --report
B=tools/sapphire_pipeline/src/bin/m7_mesh_census
mkdir -p "$B"
cp "$D/census.rs" "$B/main.rs"
cp "$D/kernel.rs" "$D/reserve.rs" "$D/waves.rs" "$B/"
cargo +1.99.0 rustc --locked --offline --jobs 6 -p sapphire_pipeline --bin m7_mesh_census -- -Copt-level=3
target/debug/m7_mesh_census target/loose/mobile --bench
target/debug/m7_mesh_census target/loose/mobile --reserve target/packs/mobile
target/debug/m7_mesh_census target/loose/mobile --waves target/packs/mobile
```

Pass only the loose mobile directory for deterministic census output. Two cooks agreed on 29,389,012 mesh archive bytes. The executable pins BLAKE3 `cf4625448e612e989ae654ac10559327258609964895c93ba799b1a88913365c` over each asset ID's 16 bytes, u64 LE size and entire file in `AssetIndex` order. Changing the cook label to desktop or swapping two same-size mobile meshes with matching LOD summaries both failed the probe.

## Byte and draw checks

`Mesh::read` validates every u32 against the archived vertex count. Mixed width selects u16 when that count is at most 65,536 (all `0..=65535` are valid on `TriangleList`, which has no primitive restart in WebGPU Core). No second max scan is needed. The census independently verifies this choice against every actual index. Rebased additionally checks the wide mesh for disjoint whole-triangle ranges covering its list. It subtracts the draw minimum when the maximum reaches 65,536, restoring it as the signed draw base with unchanged vertex bindings. Here 17 bases change. The widest interval spans 45,930 addresses. Reject the exception before writing if any range, draw base, device capability or reader is incompatible. Ordinary wide draws remain available under mixed width.

The replay keeps a single pool, offsets in 4-byte units and one whole-list write per asset. Pad odd u16 triangle counts with one zero u16 index for 4-byte writes. Padding is never drawn. At byte placement `p`, each global first index becomes `p / width + original_mesh_relative_first`. Absolute addresses move. For homogeneous u16, the census also checks that a binding offset equal to accumulated padding preserves the old global first index, at the price of extra binding changes.

The inverse fetch checks every ordered index against the original LE u32 bytes and the actual LOD prefix, with LOD0 material ordering, zero-count missing slots and coarsest-prefix canopy proxy. The corpus has no missing slots, so the standalone tests supply one. They also exercise boundary values, a span too wide, holes, overlap, invalid prefixes, partial records, wrong bases, offsets, padding and widths. A second pool image repacks assets in reverse order while old readers still see the first. Material variants must borrow the owner's exact allocation and generation. Keep old buffers, ranges and draw metadata through the last reader fence. The replay makes no savings claim for deduplication or earlier release.

| Group | Assets | LODs | Draw ranges | u32 bytes | Mixed bytes | Rebased bytes |
|---|---:|---:|---:|---:|---:|---:|
| Fixed excluding foliage | 351 | 361 | 797 | 5,903,724 | 3,321,056 | 2,951,884 |
| Foliage including one proxy | 18 | 21 | 35 | 171,084 | 85,556 | 85,556 |
| Deformable, 10 skin and 5 morph with overlap | 12 | 19 | 117 | 1,332,684 | 666,344 | 666,344 |
| All 1,851,873 indices | 381 | 401 | 949 | 7,407,492 | 4,072,956 | 3,703,784 |

The mixed and rebased byte counts here and the first and third rows of the next table are recomputed for the 2-byte padding above. The capture padded each odd list with 6 bytes. All growth-copy, retained-capacity, queue-write and wave rows still come from that capture and need a new census run with the cooked pack.

## Costs and limits

Model one upload of each asset in ID order in one frame, without frees, device loss or binding caps below these sizes. Use M6 `sapphire_render/src/mesh_pool.rs` placement order and stream sizes including regrouped morph sources, `buffer.rs` growth and `mesh_pool/uploads.rs` staging gates. Counts below are bytes. Pool capacity includes the two three-stream vertex slabs, deformable sources, foliage and indices. It excludes frame skinning outputs, CPU data and staging allocations.

| Model | Original | Mixed | Rebased |
|---|---:|---:|---:|
| Index padding included above | 0 | 36 | 38 |
| Extra CPU fields, one u32 per mesh or draw | 0 | 1,524 | 3,796 |
| All pool writes | 28,933,624 | 25,599,088 | 25,229,916 |
| Final index capacity | 8,388,608 | 4,194,304 | 4,194,304 |
| Final pool capacity | 41,156,608 | 36,962,304 | 36,962,304 |
| Copies on pool growth | 29,333,092 | 24,624,328 | 25,727,116 |
| Capacity if every replaced growth buffer still lives | 72,671,312 | 63,234,128 | 64,282,704 |
| Queue writes retaining original staging decisions | 20,545,016 | 18,019,952 | 18,019,952 |

Mixed saves 45.02% of index writes, 11.52% of all pool writes and 10.19% of modelled final pool capacity. A single triangle costs 8 bytes. Foliage alone stays at the 524,288-byte index floor. Switching a live full catalogue from u32 to either new bank would temporarily hold 12,582,912 bytes of index capacity alone if the old one is still read.

Service parity requires reserving the original lengths against the 1 MiB write and 8 MiB frame gates, then transferring the actual lengths. This preserves all 1,084 queue decisions and write order. Charging reduced sizes instead changes 29 routes for mixed and 35 for rebased. Growth flushes may also change. Preserve the original flush and visibility barriers wherever observable. The model does not time a queue, allocator or GPU.

One arm64 run of `--bench` rotated seven paths through 14 warmup and 98 measured rounds in preallocated memory. Median/p95 microseconds for all index writes were 136/274 for direct u32 copy, 101/321 for mixed direct packing, 182/443 for mixed with a redundant scan and 148/344 for rebased including exception planning. If queue spills need a contiguous temporary, the original routing requires up to 275,496 bytes of reusable scratch. Including the extra copy gave 139/308 mixed and 188/385 rebased. Timing excludes common archive validation and actual submission. Direct packing has a faster median here, with worse tails and no dependable speedup on the fallback.

An engine trial must update allocator and compaction units, range and coverage lookups, every pool binding and replay including water, unseen and debug wireframe expansion, and every draw path using a shifted base. Mixed widths can add state changes even at the same draw count. No runtime adoption, GPU time, pixel parity, pack-size reduction or frame deadline follows from the CPU result.

## Cold pool growth with real pack loads

**For a pool that may receive more meshes, try skipping growth steps while keeping M6's final powers of two.** This works with today's u32 draws. The alternative of tighter final capacities has a measurable downside when another zone arrives.

`--reserve` reads the packed tables and the eight cooked zones. It models `sapphire_world::streaming` mobile preload at `player_start` (origin if absent), including the backdrop, cells within 128 m of the focus in XZ, and first occurrence per place with far proxies off. It asks M6's `AssetServer` for those meshes at critical priority from a `MemoryPackSource`, with mobile admission and upload budgets and all handles held. Lantern Ward's 236 placements issue 211 requests for 103 unique meshes. This covers ordinary zone meshes and their dependencies. Characters loaded separately, scatter, water, terrain replacement and other renderer work are outside this preload. A separate stress pass requests all 381 meshes.

The server supplies real callback order and decoded content. `submitted` counts callback bytes including dependencies. The comparison then replays the **same order** for each capacity policy. At every append it checks the same nine stream ends and physically copies and verifies the 4 MiB trial's growing index image. Capacity changes leave asset order, stream starts, draw bases, write lengths and staging eligibility intact within each width mode. Growth flushes can disappear. Preserve ordering before every observable queue or reader boundary in an integration.

The proposed 88-byte hint per mesh holds ID, decoded pack hash, nine u32 lengths and the width flag. It costs 33,528 bytes across the catalogue, separate from GPU capacities. The probe builds this table offline and matches it against the pack and uploads. No hints ship. Target sizes count each owner once. A production reader would discard missing, mismatched or oversized hints, use actual validated lengths for placement and check device limits. The probe fails mismatched inputs so a stale comparison cannot pass.

Only grow when an accepted write needs room. Jump to the requested final size if the sum of positive differences over M6's current capacities fits the chosen allowance. Otherwise take the normal growth step. This bounds speculative current capacity at every prefix, even on cancellation. The allowance excludes retired buffers, staging and allocator overhead. The experiment starts empty, with no frees. Disable the forecast when free ranges can be reused or the append frontier is unknown. The replacement experiment below holds every old range until the end.

| Upload order | M6 growth copies | Elastic 8 MiB | Paged 4 MiB | Paged 8 MiB |
|---|---:|---:|---:|---:|
| Town, u32 | 9,513,048 | 1,748,040 | 2,358,936 | 452,892 |
| Lantern Ward, u32 | 9,286,152 | 516,384 | 1,925,464 | 516,384 |
| Catalogue, u32 | 33,990,360 | 23,993,340 | 18,756,480 | 11,576,152 |
| Catalogue, mixed | 29,960,112 | 18,428,260 | 15,199,056 | 8,033,180 |

Bytes copied during growth, medians by column across 11 runs. Worker completion order varies. **Elastic** uses the M6 power-of-two target and matches normal final capacity. **Paged** rounds whole buffers to 64 KiB, capped at their M6 target. This puts the full catalogue at 29,163,520 bytes for u32 or 25,821,184 for mixed. The paired output fields compare normal growth to paged 4 MiB. `retained` includes every replaced allocation. `excess` reports maximum capacity ahead of M6 for paged allowances 0, 4 MiB, 8 MiB and unlimited. Unlimited reached a median 19,038,208 extra bytes mid-load on mixed, even though it finished smaller.

The adverse trace holds Town and appends Lantern Ward in request order. Total mixed growth copies rose from 15,531,816 to 17,216,332 bytes with paged 4 MiB. Elastic 8 MiB took 7,260,576 and matched every subsequent growth step. `total_copies` prints these three policies in that order. The reverse trace is also checked. These are buffer-copy estimates with real input, without GPU execution or a claim about frame time.

The stream survey found all 726,840 vertices used. Uniform non-deforming shading and surface arrays cover only 274,264 bytes. There are 86,340 repeated complete non-deforming vertex tuples within meshes. Merging them would change vertex identities and require a separate proof for every consumer. Both transformations stay off.

## A second arrival and a replacement generation

`--waves` builds native CPU buffers from Town and Lantern Ward in both orders. It loads the first zone, appends the other, then replaces the first zone's meshes with the same cooked bytes at fresh addresses. A revisit of unchanged resident handles would need no new uploads. This stress case keeps **every old range and buffer** through the third check. It uses deterministic first-request order, independent of the asset server timing above. Both sets contain static meshes only.

The replay checks old and current bytes after each group. It derives the common vertex base separately for each slab, checks 8- or 12-byte position strides, both 8-byte attribute strides, the separate 8-byte foliage base, all index draws and each retired prefix. Buffer capacities can end between vertices. Only whole records are addressed and growth copies the used prefix. The check also reconciles actual copied bytes and buffer lengths with the growth model.

Each forecast uses the current append frontier plus the incoming owners, within 8 MiB of extra current capacity. `Elastic` forecasts once. `Rolling` refreshes power-of-two targets on each arrival. **Use `Sealed` only for a known final group.** It refreshes like Rolling and switches to 64 KiB rounding on the last group. `Early` switches one arrival too soon. `Legacy` uses on-demand growth for the selected index encoding. `VirtualSlab` appends 2 MiB fixed pages, so it never copies or retires a buffer. The three vertex streams of a mesh change page together, because one `base_vertex` addresses them. It is unqualified: the pack was not at hand to run it, so its capacity, held bytes, over-reservation, page-boundary bindings and timing are not reported.

| Mixed indices, three groups | Final capacity B | Current + retained B | Copied B | CPU median / p95 ms |
|---|---:|---:|---:|---:|
| Town first, Elastic | 38,600,720 | 62,570,576 | 23,285,632 | 1.509 / 1.660 |
| Town first, Sealed | 27,000,848 | 50,921,552 | 23,250,208 | 1.529 / 1.742 |
| Ward first, Elastic | 30,277,648 | 50,790,480 | 18,492,364 | 1.348 / 1.570 |
| Ward first, Sealed | 24,641,552 | 43,057,232 | 16,500,808 | 1.328 / 1.557 |

Sealed cut retained destination bytes 18.6% and 15.2% against Elastic. Ward first, Early increased copies to 24,200,132 bytes. With the original u32 encoding, Sealed reduced held bytes from 70,959,184 to 56,688,720 for Town first and from 58,130,512 to 50,069,584 for Ward first.

One arm64 run, before `VirtualSlab` was added, rotated five policies for ten warmups and 50 samples each. Timings include hint lookups, address records, allocation, index packing, writes, growth copies and final release. They exclude common loading, validation, queue staging and GPU work. Three runs agreed on bytes. Timing differences varied and give no reliable speedup over Elastic. Held bytes count requested destination capacities. The 17,859,184 bytes of decoded source geometry used here, hint table, other catalogue inputs, CPU bookkeeping and allocator overhead are separate. This is not process peak memory.
