# M7 native kernel evidence

Of 102 kernels, 88 have an M6 or standard comparison. Within those 88, 6 took longer by paired median, 2 did more counted work and 16 used more counted bytes. These groups overlap. The six SimKernelVM gates are separate.

Captured from 2026-12-24T16:10:24Z to 2026-12-24T16:16:53Z on Apple M5 (Darwin 27.0.0, arm64) with `rustc 1.99.0 (b940084d7 2026-09-28)`. Each suite ran in 16 fresh processes, one process at a time. The first suite rotated each round. The tables use the single-worker measurements. The host scheduler chose the cores.

**Read each row independently.** Work counts use each fixture’s own unit. Bytes cover the storage that fixture counts. Live process memory, GPU cost, whole frames and sustained device performance remain unmeasured here. Changes in work, digest or fixture scope can invalidate comparisons to earlier builds even when an ID stays the same. Do not add rows or infer a release speedup. Use the [paired M7 comparison](m7-kernel-delta.md) to compare this candidate with its predecessor.

| Suite | Rows | Rust tests | ABI check | Overall state digest | Source |
|---|---:|---:|---|---|---|
| [RenderCore v2](#render-core-v2) | 12 | 92 | `--check-abi` | `0xc492c69fcb506a98` | [Rust](tools/render_core_v2.rs) |
| [AnimCore v2](#anim-core-v2) | 8 | 114 | `--check-abi` | `0x4ce524f15155165d` | [Rust](tools/anim_core_v2.rs) |
| [WorldRenderCore v2](#world-render-core-v2) | 18 | 287 | `--check-abi` | `0x78caec93678cf852` | [Rust](tools/world_render_core_v2.rs) |
| [PhysicsCore v2](#physics-core-v2) | 16 | 123 | `--check-abi` | `0xa1b5b0aedaeff61a` | [Rust](tools/physics_core_v2.rs) |
| [WorldSimCore v2](#world-sim-core-v2) | 18 | 239 | compile time | `0x89188b34fc6063a0` | [Rust](tools/world_sim_core_v2.rs) |
| [OpsStudioCore v2](#ops-studio-core-v2) | 18 | 238 | `--check-abi` | `0x14640506b7e1ec49` | [Rust](tools/ops_studio_core_v2.rs) |
| [ProcGenCore v2](#procgen-core-v2) | 12 | 140 | `--check-abi` | `0xe68200c7a6e8fdf8` | [Rust](tools/procgen_core_v2.rs) |
| [SimKernelVM v1.1](#sim-kernel-vm-v1) | 6 | 53 | `--check-abi` | `0x5776907a2bfd2081` | [Rust](tools/sim_kernel_vm_v1.rs) |

## Reading the comparisons

- Each time cell gives the median in microseconds and the median absolute deviation in parentheses. Each sample is the elapsed time reported by the Rust fixture for that arm. The Δ column takes the median of the percentage changes within processes. Positive means slower.
- Arrows run from baseline to candidate. The suite names the baseline. A standard algorithm need not represent M6. Synthetic and uncached arms receive no savings credit. A dash marks a missing or inapplicable comparison.
- Each process labels a row **meets target** when all applicable reductions reach 70%. Mixed labels show how many processes met the target. Only correctness, digests and counts gate the native results. Timings can vary with scheduling and load.

<a id="render-core-v2"></a>

## RenderCore v2

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| R1 | 799.50 (2.15) | 341.83 (1.96) | -57.4% | 3,246 → 709 | 39,376,128 → 39,376,128 | below target | standard: M6's equal-descriptor pool, early-exit relaxation, pairwise check of packed pipeline keys |
| R2 | 241.21 (2.98) | 27.27 (0.96) | — | 174,400 → 5,227 | 661,844 → 202,416 | no fair baseline | synthetic |
| R3 | 3,182.06 (9.85) | 122.83 (1.38) | — | 262,144 → 31,744 | 10,476,416 → 1,267,760 | no fair baseline | uncached |
| R4 | 73.17 (0.19) | 201.90 (0.54) | +175.5% | 8 → 2 | 8,516 → 2,516 | below target | standard: 16-entry bind-group cache, one group for each history view, dirty-span upload of 64 B rigs |
| R5 | 1,578.42 (22.33) | 138.13 (35.37) | -91.5% | 908,548 → 35,651 | 110,592 → 5,920 | meets target | m6: every light tested against a 16 x 9 x 24 froxel grid |
| R6 | 272.19 (2.85) | 39.63 (1.48) | -85.5% | 246,747 → 9,777 | 1,714,421,760 → 265,027,584 | meets target | m6: whole cascade redrawn when its fit moved or a caster in it changed |
| R7 | 79.79 (1.31) | 54.35 (0.58) | -32.2% | 7,168 → 7,168 | 16,384 → 1,024 | below target | standard: plain trace with the same number of rays, whole probe grid uploaded |
| R8 | 195,561.56 (768.79) | 27,332.75 (102.65) | — | 21,233,664 → 2,717,316 | 2,359,296 → 418,048 | no fair baseline | uncached |
| R9 | 14.42 (0.04) | 15.46 (0.04) | +7.4% | 17,954 → 17,954 | 883,296 → 459,936 | below target | standard: same cull and LOD cut, 24 B float vertices and u32 indices |
| R10 | 44.58 (0.12) | 47.21 (0.06) | +5.7% | 13,462 → 13,462 | 800,000 → 125,000 | below target | m6: same CDLOD quadtree and chunk cull, 16 B a plant |
| R11 | 596.92 (18.77) | 36.56 (0.42) | — | 36,864 → 1,098 | 44,756,992 → 12,579,328 | no fair baseline | synthetic |
| R12 | 8,864.62 (131.71) | 6,265.54 (47.58) | -29.0% | 8,148,400 → 4,583,040 | 25,124 → 2,112 | below target | standard: strip comments, split into a token list, then the same rules |

<a id="anim-core-v2"></a>

## AnimCore v2

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| K1 | 166.66 (1.27) | 54.94 (0.26) | -67.0% | 19,904 → 12,288 | 732,064 → 280,986 | below target | m6: Clip v2 tracks, nlerp and affine FK |
| K2 | 1,288.22 (7.47) | 54.63 (0.55) | -95.8% | 274,624 → 22,761 | 1,404,000 → 266,492 | meets target | standard: exact linear scan in f32 |
| K3 | 177.39 (2.14) | 36.77 (0.36) | -79.4% | 2,560 → 2,560 | 514,048 → 441,856 | below target | m6: 76 B JointDecay entries of the active joints, same blend in f32 |
| K4 | 11.41 (0.12) | 1.00 (0.01) | -91.2% | 36,495 → 3,398 | 37,120 → 6,912 | meets target | standard: ordered rule scan, quaternion warp, binary search of dense curves |
| K5 | 420.40 (0.16) | 30.01 (0.06) | -92.9% | 5,632 → 832 | 31,232 → 17,024 | below target | m6: closed-form two_bone; standard CCD for the spine, which M6 lacks |
| K6 | 11.82 (0.10) | 3.05 (0.03) | -74.2% | 85,600 → 38,087 | 20,516 → 6,784 | below target | standard: same rank-6 f32 network and dense Cartesian Wendland RBF |
| K7 | 27.75 (0.34) | 22.68 (1.20) | -18.1% | 92,208 → 71,078 | 43,858 → 23,538 | below target | standard: the same features in scalar f32, all springs stepped, dense projection |
| K8 | 672.44 (4.88) | 65.73 (0.44) | -90.3% | 30,624 → 4,256 | 6,144,000 → 133,008 | meets target | m6: full FK at the Desktop-High pose bands |

<a id="world-render-core-v2"></a>

## WorldRenderCore v2

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| G1 | 5,211.60 (29.39) | 462.08 (4.10) | -91.1% | 3,876,180 → 142,112 | 7,174,080 → 1,864,232 | meets target | standard: full-resolution 8-sector Kuwahara, every actor posed |
| G2 | 1,951.65 (9.94) | 558.02 (4.83) | -71.3% | 3,488,496 → 574,218 | 1,221,888 → 502,596 | below target | standard: all 16 ID taps kept, full-frame readback and encode, dense Viterbi |
| G3 | 130.56 (1.14) | 120.54 (1.33) | -7.0% | 18,968 → 18,968 | 162,800 → 69,632 | below target | standard: node-graph rig that keeps every node value, plain depth-first refusal search |
| G4 | 128.00 (0.73) | 83.46 (0.56) | — | 1,087,936 → 196,250 | 741,888 → 568,392 | no fair baseline | synthetic: full-quad flipbooks, light grid without the Hi-T mask; m6: dense live particle list |
| G5 | 225.44 (0.69) | 194.42 (0.75) | -13.9% | 593,296 → 240,544 | 2,814,976 → 529,896 | below target | standard: 16-segment dual-rail ribbons, 1 KiB tree meter, 49-tap gather where a pixel is blurred |
| G6 | 540.78 (2.82) | 88.78 (0.78) | -83.5% | 577,388 → 22,524 | 178,176 → 73,760 | below target | standard: f32 depth raster of the same size, per-pixel box test |
| G7 | 765.58 (14.49) | 267.72 (15.49) | -64.9% | 571,328 → 330,271 | 1,032,324 → 319,984 | below target | standard: 6 m grid crowd, dense trample layers, full Floyd-Warshall; m6: all-pairs lean of 64 |
| G8 | 37.86 (0.42) | 20.37 (0.04) | -46.5% | 8,128 → 4,360 | 21,784 → 21,784 | below target | standard: direct residual and height at the same 512 warm Newton nodes with planar IS7 damping |
| G9 | 762.36 (5.55) | 78.28 (2.49) | -89.7% | 1,114,112 → 89,983 | 9,564,304 → 755,552 | meets target | m6: 128 x 72 x 64 froxel grid in two RGBA16F textures; standard: every shelter box tested |
| G10 | 8.68 (0.29) | 5.23 (0.19) | -38.8% | 2,403 → 2,119 | 36,928 → 13,512 | below target | standard: merged rectangles, exact bounds, three-way rejection, separate half-plane clips and packed CoW |
| G11 | 193.56 (1.12) | 26.78 (0.17) | -86.1% | 56,654 → 5,131 | 65,024 → 38,912 | below target | standard: full reverse Dijkstra per edit |
| G12 | 47.68 (0.67) | 27.75 (0.15) | -41.9% | 28,393 → 8,588 | 828,928 → 277,888 | below target | m6: NavGraph::locate grid; standard: scalar StateTree |
| G13 | 1,108.52 (3.41) | 181.75 (1.69) | — | 646,128 → 184,644 | 44,960 → 74,032 | no fair baseline | uncached |
| G14 | 178.02 (2.42) | 113.62 (1.47) | -36.2% | 115,744 → 12,224 | 131,588 → 153,932 | below target | m6: two_bone plus a coxa step; standard: Frenet spine, per-tick gait scan, 60-edge slime |
| G15 | 38.65 (0.79) | 17.55 (0.13) | -54.3% | 12,073 → 9,330 | 130,236 → 105,794 | below target | standard: 1 m uniform grid, exact exponentials and Newton catenary, two draw records per fading unit |
| G16 | 1,097.09 (43.30) | 358.52 (1.93) | -67.3% | 88,224 → 46,863 | 336,392 → 243,240 | below target | standard: linear probe textures, one copy per probe, 32x32 cube probes |
| G17 | 246.37 (4.94) | 119.49 (2.20) | -51.6% | 36,018 → 18,231 | 599,143 → 317,772 | below target | standard: waves per swimmer, a lens test per tick, plain Golomb-Rice cells, a disk of blocks, 8 sweep steps |
| G18 | 165.06 (1.32) | 78.40 (0.82) | -52.7% | 90,301 → 70,372 | 3,294,146 → 1,840,856 | below target | standard: bodies sorted into cells, every decal and light per tile, 8-leaf BVH once per tile, packed sky, RGBA16F and R16F |

<a id="physics-core-v2"></a>

## PhysicsCore v2

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| P1 | 25.71 (0.46) | 7.41 (0.02) | -71.3% | 9,219 → 2,192 | 290,560 → 289,216 | below target | standard: 3D spatial hash filled again every tick, same cells and query |
| P2 | 48.37 (0.31) | 15.63 (0.13) | -67.6% | 24,930 → 9,442 | 827,336 → 905,160 | below target | standard: binary BVH query for every probe, same capsule-OBB solver |
| P3 | 2.70 (0.01) | 1.88 (0.00) | -30.4% | 712 → 192 | 27,992 → 20,568 | below target | standard: continuous upright capsule cast through the static BVH for every Tier-1 mover |
| P4 | 22.95 (0.26) | 19.58 (0.03) | -15.0% | 9,584 → 7,904 | 52,128 → 72,640 | below target | standard: union-find over all contacts every tick, same solver |
| P5 | 66.18 (0.47) | 14.11 (0.07) | -78.6% | 12,932 → 2,470 | 325,832 → 327,624 | below target | standard: BVH cylinder cast per wheel and ray per mid-distance vehicle |
| P6 | 1.55 (0.02) | 1.12 (0.00) | -27.2% | 496 → 224 | 11,032 → 10,768 | below target | standard: breadth-first search over neighbor lists |
| P7 | 6.72 (0.02) | 2.34 (0.01) | -65.3% | 3,449 → 1,824 | 14,528 → 14,528 | below target | standard: flat 16^3 bit grid, same carve box |
| P8 | 103.33 (0.56) | 83.81 (0.43) | -18.6% | 15,872 → 8,192 | 40,528 → 40,528 | below target | standard: warm Newton wave inversion with direct phases and the same residual gate |
| P9 | 604.88 (1.60) | 116.27 (0.25) | -80.8% | 613,400 → 149,347 | 48,712 → 42,664 | below target | standard: boxes around leaves of 8 Morton-sorted capsules |
| P10 | 594.63 (4.07) | 161.10 (0.77) | -72.8% | 51,738 → 31,176 | 36,088 → 30,209 | below target | standard: 27-cell spatial hash, scalar 8x2 cloth solve, same Jacobi summation order per vertex |
| P11 | 3.57 (0.02) | 1.37 (0.01) | -61.7% | 6,204 → 1,921 | 14,336 → 24,576 | below target | standard: contacts sorted by key every tick + binary search |
| P12 | 27.11 (0.23) | 31.41 (0.18) | +16.1% | 10,737 → 10,737 | 365,712 → 322,552 | below target | standard: same independent tet pressure solve with f32 storage |
| P13 | 9.96 (0.12) | 6.85 (0.12) | -31.3% | 10,240 → 5,008 | 291,584 → 289,608 | below target | standard: RK4 springs to 1 mm, Thomas factored for every strand, same tile bytes |
| P14 | 6.49 (0.15) | 1.02 (0.03) | -84.4% | 7,988 → 1,120 | 8,336 → 8,368 | below target | standard: early-out blocker scan for each camera candidate, plain scan of the impact ring |
| P15 | 7.70 (0.04) | 1.91 (0.01) | -75.2% | 6,901 → 2,259 | 26,056 → 35,328 | below target | standard: BVH over the field boxes, full sort of the foley candidates, same hit test |
| P16 | 53.08 (0.15) | 46.93 (0.16) | -11.4% | 545,048 → 255,608 | 1,026,452 → 1,002,117 | below target | standard: full state per tick with CRC-32C and full body hash |

<a id="world-sim-core-v2"></a>

## WorldSimCore v2

W18 uses the one-worker time. The eight-worker scaling run is excluded.

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| W1 | 163.39 (1.24) | 26.83 (0.24) | — | 253,955 → 56,102 | 58,192 → 65,784 | no fair baseline | synthetic |
| W2 | 198.49 (9.40) | 20.35 (0.08) | — | 289,084 → 19,134 | 894,976 → 276,928 | no fair baseline | synthetic |
| W3 | 106.45 (5.50) | 1.80 (0.01) | — | 254,016 → 4,609 | 1,114,112 → 1,193,920 | no fair baseline | synthetic |
| W4 | 142.72 (1.11) | 9.45 (0.01) | -93.4% | 412,288 → 3,363 | 1,024,838 → 447,038 | below target | standard: 40 B row scan, one closed-form jump per kernel |
| W5 | 86.45 (1.48) | 52.97 (0.30) | -39.0% | 34,972 → 33,285 | 239,920 → 153,072 | below target | standard: binary-heap router, direct fold, word-scan SIEVE |
| W6 | 26.49 (0.27) | 6.69 (0.06) | -74.9% | 239,585 → 82,667 | 120,688 → 107,774 | below target | standard: full snapshot replay and full hash |
| W7 | 341.82 (1.56) | 98.12 (0.53) | -71.2% | 124,032 → 37,880 | 108,944 → 54,746 | below target | standard: dense active planes and bricks, one flux per face |
| W8 | 52.10 (1.38) | 25.31 (0.78) | -50.9% | 42,877 → 14,609 | 384 → 646 | below target | standard: sorted uniform-price sweep, pro-rata fills, sparse BOM |
| W9 | 182.19 (1.00) | 34.26 (0.04) | -81.2% | 345,472 → 58,976 | 119,680 → 35,392 | meets target | standard: dense census, scan migration, dense surface nets |
| W10 | 25.78 (0.78) | 5.23 (0.01) | -78.8% | 31,336 → 1,632 | 22,176 → 1,744 | meets target | standard: direct district fold |
| W11 | 12.31 (0.25) | 6.63 (0.18) | -45.4% | 13,284 → 5,005 | 47,104 → 26,888 | below target | standard: binary heap timers |
| W12 | 49.91 (1.11) | 8.30 (0.10) | -83.6% | 83,369 → 6,991 | 12,676 → 12,488 | below target | standard: per-target edge index |
| W13 | 329.12 (0.71) | 11.83 (0.08) | -96.4% | 260,930 → 10,470 | 11,008 → 11,008 | below target | standard: 5 x 5 stamps, full rebuild |
| W14 | 1,241.84 (7.26) | 45.91 (0.62) | -96.3% | 332,999 → 14,069 | 36,338 → 6,390 | meets target | standard: sorted rules, dense diffusion, scalar EMA and four-guild census |
| W15 | 20.55 (0.57) | 26.45 (0.48) | — | 27,072 → 31,701 | 260 → 1,136 | no fair baseline | synthetic |
| W16 | 14.96 (0.08) | 12.26 (0.06) | -18.2% | 10,662 → 5,638 | 29,312 → 16,848 | below target | standard: one bit grid, full Dijkstra, sorted quests, flag scan, full DNA rows, room-row memo |
| W17 | 28.04 (0.10) | 1.07 (0.03) | -96.2% | 40,400 → 169 | 327,680 → 328,336 | below target | standard: full 320 KiB arena reset |
| W18 | 2,897.24 (18.78) | 1,756.72 (18.78) | -39.5% | 137,214 → 38,910 | 8,651,008 → 5,393,152 | below target | standard: AoS in natural order, serial full-key sort |

<a id="ops-studio-core-v2"></a>

## OpsStudioCore v2

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| O1 | 474.06 (0.65) | 151.42 (0.66) | -68.1% | 162,010 → 44,298 | 352,644 → 435,084 | below target | m6: dirty layout and measure cache, full quad list |
| O2 | 631.37 (9.82) | 5.58 (0.06) | -99.1% | 1,545,054 → 4,502 | 208,768 → 234,364 | below target | standard: step every spring, scan the row heights |
| O3 | 23.97 (0.56) | 12.77 (0.12) | -46.0% | 208 → 3 | 75,776 → 68,040 | below target | m6: page bands, one scissor draw a clip |
| O4 | 6,416.62 (113.89) | 540.68 (6.86) | -91.7% | 2,111,148 → 114,096 | 20,040 → 21,354 | below target | standard: scan every node, Tarjan, atan2 |
| O5 | 314.95 (1.85) | 165.83 (4.27) | -47.6% | 592,623 → 397,358 | 12,411 → 11,652 | below target | m6: parsed parts into a scratch string, shape cache |
| O6 | 180.27 (1.42) | 93.61 (0.91) | -48.1% | 124,488 → 46,899 | 128,504 → 133,888 | below target | standard: command heap, full voice scan, M6 limiter |
| O7 | 859.36 (7.09) | 270.00 (3.71) | -68.8% | 3,411,968 → 2,192,224 | 81,048 → 44,348 | below target | standard: active voices, HRIR each, f32 dense FDN |
| O8 | 140.44 (0.33) | 74.38 (0.36) | -47.2% | 45,888 → 22,540 | 2,304 → 2,544 | below target | standard: 16-row table rebuilt every tick |
| O9 | 106.58 (0.70) | 68.36 (0.42) | -35.9% | 58,409 → 52,258 | 75,608 → 38,480 | below target | standard: hash map and sort, f32 ring |
| O10 | 37.46 (0.38) | 26.31 (1.02) | -28.7% | 212 → 192 | 206,496 → 171,592 | below target | standard: M6 dirty-cone recook, incremental 4-ary tree |
| O11 | 3,723.03 (67.90) | 40.06 (1.94) | — | 489,592 → 9,255 | 2,272,256 → 2,157,672 | no fair baseline | synthetic |
| O12 | 93.16 (0.48) | 72.23 (0.27) | -22.4% | 128,405 → 113,945 | 17,508 → 15,936 | below target | standard: one replay a drain, rANS and two parity rows |
| O13 | 273.14 (2.64) | 174.44 (1.18) | -36.2% | 404,019 → 197,706 | 2,171,200 → 211,920 | below target | standard: one shared hash pass, one 2 MiB staging buffer |
| O14 | 143.51 (0.29) | 147.19 (0.50) | +2.7% | 394,672 → 471,866 | 131,760 → 72,192 | below target | m6: block dedup, matched immutable digest reuse |
| O15 | 294.75 (3.03) | 26.13 (0.08) | — | 14,336 → 14,424 | 451,112 → 79,680 | no fair baseline | synthetic |
| O16 | 71.73 (1.01) | 10.18 (0.09) | -85.9% | 17,853 → 630 | 29,192 → 39,232 | below target | standard: M6 checksum trail, replay from tick 0, plain ddmin |
| O17 | 249.34 (2.21) | 3.42 (0.06) | — | 59,954 → 3,618 | 321,864 → 30,432 | no fair baseline | synthetic |
| O18 | 3,242.50 (31.33) | 222.04 (1.07) | — | 815,880 → 244,000 | 1,234,812 → 83,096 | no fair baseline | synthetic |

<a id="procgen-core-v2"></a>

## ProcGenCore v2

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| P1 | 197.42 (1.89) | 30.17 (0.32) | -84.7% | 25,553 → 4,668 | 293,664 → 214,240 | below target | standard: full vertex refresh, bounds refit |
| P2 | 72.39 (0.22) | 11.37 (0.05) | -84.3% | 44,357 → 5,073 | 447,860 → 149,108 | below target | standard: full mip rebuild |
| P3 | 1,199.00 (3.48) | 339.63 (2.08) | -71.7% | 135,168 → 10,496 | 163,840 → 36,864 | meets target | standard: one pass per field |
| P4 | 4,221.00 (12.88) | 2,700.92 (16.40) | -36.0% | 393,216 → 373,248 | 131,552 → 75,408 | below target | standard: each node once per texel |
| P5 | 523.57 (2.32) | 168.31 (1.77) | -67.9% | 49,386 → 22,810 | 44,752 → 37,584 | below target | standard: module cache keyed by source text |
| P6 | 22.75 (0.26) | 16.58 (0.11) | -27.0% | 6,632 → 4,256 | 25,856 → 25,600 | below target | standard: shader looked up by name per draw |
| P7 | 5,358.35 (8.57) | 1,165.08 (20.87) | -78.2% | 786,432 → 127,584 | 413,696 → 157,824 | below target | standard: dense double-buffered erosion |
| P8 | 896.38 (7.32) | 842.49 (11.96) | -6.3% | 469,772 → 467,496 | 425,984 → 149,780 | below target | standard: heap priority flood with a flat queue |
| P9 | 243.96 (5.60) | 701.78 (11.07) | +183.6% | 28,555 → 145,350 | 56,320 → 182,440 | below target | standard: grid dart throwing |
| P10 | 5,739.69 (76.68) | 674.08 (10.99) | -88.3% | 8,979,053 → 738,134 | 225,696 → 22,832 | meets target | standard: AC-3 WFC on arrays with grid snapshots |
| P11 | 498.29 (3.65) | 54.12 (0.08) | -89.1% | 609,612 → 18,404 | 22,016 → 20,010 | below target | standard: full zone rebuild after each edit |
| P12 | 122.16 (1.12) | 35.47 (0.36) | -70.9% | 203,252 → 81,284 | 661,184 → 299,040 | below target | standard: shared-ring mesh, full precision |

<a id="sim-kernel-vm-v1"></a>

## SimKernelVM v1.1

K1 and K3 compare scalar bytecode to the VM at one worker. Work counts dispatches. K2 compares only bytes. K4–K6 check invariants. Multiworker and AOT times and design estimates are excluded.

| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |
|---|---:|---:|---:|---:|---:|---|---|
| K1 | 1,072.81 (26.17) | 148.00 (0.90) | -86.2% | 675,840 → 10,560 | 458,888 → 885,504 | below target | standard: scalar interpreter, one entity per dispatch |
| K2 | — | — | — | — | 3,072 → 2,576 | below target | standard: full copy of the 64 hot rows |
| K3 | 411.40 (12.92) | 150.75 (1.48) | -63.2% | 311,296 → 4,864 | 524,424 → 844,544 | below target | standard: scalar interpreter, one particle per dispatch |
| K4 | — | — | — | — | — | no fair baseline | none |
| K5 | — | — | — | — | — | no fair baseline | none |
| K6 | — | — | — | — | — | no fair baseline | none |

## Reproduction

The [capture tool](tools/m7_kernels.py) checks native test counts and suite digests against the [published values](tools/m7_core_truth.py). Every process must pass and return the pinned row digests and counts. SHA-256 covers binary and test source inputs from Rust dependency files, plus the WGSL files R12 reads at runtime. The offline check needs only Python 3.9+ and the same source tree. It checks the record and report without rerunning timings.

Rust flags were `--edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`. Test binaries used `--test` and `--test-threads=1`. Capture looks for `rustc` on PATH and then in `~/.cargo/bin`. Use `--host` with a public hardware model to record it. The model otherwise stays unrecorded.

See the [retained arm64 pairs and labels](tools/kernel_evidence/arm64.json). The canonical payload SHA-256 for this report is `9879f7be32a5099a71b538645ec25f14febebdf67404553878b5d13aab81c96a`.

```sh
python3 -ISB designs/tools/m7_kernels.py --check designs/tools/kernel_evidence/arm64.json --verify designs/m7-kernel-evidence.md
python3 -ISB designs/tools/m7_kernels.py --capture /tmp/kernels.json --runs 16
python3 -ISB designs/tools/m7_kernels.py --check /tmp/kernels.json --render /tmp/kernels.md
```
