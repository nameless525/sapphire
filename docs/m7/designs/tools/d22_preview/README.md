# Three-copy preview replay on the M6 mobile cook

**Keep the existing plane order for these assets.** Moving outlines first cut one synthetic gap between two mutable planes in the Python fixture. It tied the original ML order on every single target and every within-mesh pair below. Closing smaller gaps within the existing private bank delivered the transfer savings.

## Reproduce offline

Set `ENGINE` to a local Git checkout containing the pinned commit. Start at the research repository root on a 64-bit little-endian host with Rust 1.99.0 and the locked dependencies already cached. The temporary export leaves the checkout unchanged. If the [mesh census](../mesh_census/README.md) already produced this exact mobile cook, use its temporary tree for `T` and resume at the copy step.

```bash
set -euo pipefail
D="$PWD/designs/tools/d22_preview"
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
mkdir -p tools/sapphire_pipeline/src/bin
cp "$D/preview.rs" tools/sapphire_pipeline/src/bin/m7_preview.rs
cargo +1.99.0 rustc --locked --offline --jobs 6 -p sapphire_pipeline --bin m7_preview -- -Copt-level=3 -Dwarnings
target/debug/m7_preview target/loose/mobile
```

The executable checks the mobile tag, every archive via `Mesh::read`, lengths and the same framed BLAKE3 as the census. It uses 12 deformable meshes, 83,170 vertices, 19 LODs and 117 material ranges. The totals below are deterministic byte counts.

## What the test covers

- **Skin.** Ten meshes carry real skin. Preserve distinct inverse-bind indices, merge duplicate palette entries, double the 255-sum weights to 510 units and encode D4's 9/8/8 weight fields plus a 7-bit tuple index. Keep the fourth weight implicit. Verify both tier readers against all four mapped indices and the expected word. The two morph-only meshes have a fixed one-weight placeholder. There are 5,282 four-way corners and 1,300 with a bind above 255. Truncating such binds would corrupt the mapping. The probe splits on LOD prefixes or the 129th distinct tuple, so a domain holds at most 128 tuples. Its 41 domains and 3,513 tuples cost 17,712 B at 16 B per domain plus four bytes per tuple and word-aligned u16 remaps, including placeholders. The retired `S = 511` packer needed 85 domains, 4,741 tuples and 25,348 B on the same cook. This checks packing, without certifying deformation error or allowing a wider live palette.
- **Dependencies.** Start each of the 114 morph targets independently on a neutral, initialized destination. Mark all delta vertices and every vertex of a triangle incident to one of them at any LOD. The 58,969 seeds touch 66,445 corners counting across trials. For pairs take the union. M6 supplies no D22 authored weld, SPLOCS, CoR or clothing dependency map. Never infer welds from coincident positions. The incidence closure is a transfer probe. Missing production dependencies still require a qualified full bake or refusal.
- **Bytes.** Use the real quantized position and shading bytes as inputs. Copy probes change designated bytes on moved positions and on incident normals, retaining the face weight, pad, auxiliary, palette and skin bytes. ML selects opaque two-byte tokens from the shading and outline words and charges an outline for **every** corner. Desktop/MH uses both words. These are synthetic mutations, unsuitable for rendering. The shader's separate surface and morph assets remain independently resident. Compare the whole destination with a dense reference, including aligned neighbors and 16-byte plane padding. No-op and all-dirty controls run on every bank.

## Results with three copy descriptors

| Sum over 114 independent edits | Sparse or full on overflow | Fill private gaps | Separate position mask |
|---|---:|---:|---:|
| ML projected bytes | 24,099,432 | 1,235,688 | Position and shading packed together |
| Desktop/MH projected bytes | 32,140,736 | 2,125,408 | 2,100,504 |

Both ML orders transfer 53,375,348 B over 2,481 pairs. On Desktop/MH, only 58,795 seeds have nonzero position deltas. Limiting position writes to these while retaining the complete normal closure saves another 24,904 B across 95 edits. Use this only when the fixed position quantizer, face weights and every other position dependency are proven unchanged.

The largest ML bank is 273,536 B plus a 64 B source directory. ML Pool 1 totals `7,190,848 / 7,817,536 / 7,854,400 B` with morph slabs of `188,416 / 225,280 / 262,144 B`, so its smallest spare is 534,208 B. One extra bank fits and leaves 260,608 B before other charges. For the 18,400-corner hero, a 165,664 B mutable-only bank with its 64 B directory leaves 368,544 B. A full second bank of 312,800 B leaves 221,408 B, or 221,344 B with its own 64 B directory. The mutable-only bank stays the ML default because it cuts memory and upload by 47%. Two private banks with directories, one shared 9,476 B map and a 31,600 B edit stage cost 588,276 B. Full reinitialization with directory staging brings this to 830,276 B. These are component sums before other live inputs, staging metadata, alignment between allocations and fences. No automatic admission, CPU time, visual quality or GPU latency follows from the byte counts.
