# M7 compared with its starting point

The eight native suites grew from **999 to 1,286 tests**. Of 108 rows, 61 timed rows kept the same published pins, 5 kept the output and control pins but changed candidate counters, 38 changed their comparison or output, and 4 others have no clock.

Among the 66 timed rows with matching output and control pins, **20 consistently ran faster** and **0 consistently ran slower** on this host. Here consistent means at least 14 of 16 pairs with the same strict sign and both order-specific medians pointing that way. This descriptive rule says nothing about the size of an effect, causality or statistical significance.

## What changed

The start arm is the M7 research kit before this revision. Both columns measure the candidate code in the respective kit. For comparisons to a standard algorithm or an M6 baseline, see [the current native evidence](m7-kernel-evidence.md).

- **same** means matching fixture name, baseline, work and byte counters and state digest. **recounted** allows changes to candidate counts only. Equal pins still allow differences in coverage, precision, layout or code generation. The digest summarizes the recorded fixture.
- **changed** includes a different name, control, control count or digest. Read those absolute costs when budgeting the new work. Their ratios, wins and losses are withheld. In particular, the old static P10 sweeps and the moving two-layer P10 solve answer different questions.
- Time cells show median and median absolute deviation in microseconds. Δ is the median of paired percentage changes. Negative means faster. The next column divides those pairs by which executable ran first. Faster / slower counts strict comparisons and omits ties.
- Work and bytes give the candidate counters, with arrows for changed values. Work units belong to each row. Bytes exclude anything the fixture does not count. Use the single-worker timings for W18 and the VM. No estimate of whole frames, GPU time, device performance or engine savings follows by adding rows.

## Capture design

2026-12-24T16:10:24Z to 2026-12-24T16:16:53Z, Apple M5 (Darwin 27.0.0, arm64), `rustc 1.99.0 (b940084d7 2026-09-28)`. The compiler, flags, ABI gates and test policy match the current evidence. Each suite starts 16 fresh processes per kit. Each pair runs consecutively. Only one measured process runs at a time. The OS controls scheduling and background load.

The first eight rounds put every suite in every position once and put every ordered pair of distinct suites next to each other once within a round. The next eight repeat that schedule with the two executables reversed in every position. Longer runs repeat complete blocks.

## RenderCore v2

[Source](tools/render_core_v2.rs) · 74 → 92 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| R1 | same | 341.50 (2.21) | 341.83 (1.96) | +0.2% | +0.1% / +0.8% | 6 / 10 | 709 | 39,376,128 |
| R2 | same | 39.50 (1.29) | 27.27 (0.96) | -32.7% | -32.7% / -30.9% | 16 / 0 | 5,227 | 202,416 |
| R3 | same | 534.37 (1.67) | 122.83 (1.38) | -77.1% | -76.8% / -77.3% | 16 / 0 | 31,744 | 1,267,760 |
| R4 | same | 1,510.52 (13.12) | 201.90 (0.54) | -86.7% | -86.7% / -86.7% | 16 / 0 | 2 | 2,516 |
| R5 | same | 136.65 (29.29) | 138.13 (35.37) | -2.0% | -3.8% / +5.9% | 9 / 7 | 35,651 | 5,920 |
| R6 | same | 39.19 (1.04) | 39.63 (1.48) | +3.1% | +3.7% / +2.8% | 6 / 10 | 9,777 | 265,027,584 |
| R7 | same | 54.29 (0.67) | 54.35 (0.58) | -0.1% | +1.5% / -0.5% | 8 / 8 | 7,168 | 1,024 |
| R8 | same | 27,414.38 (129.73) | 27,332.75 (102.65) | -0.0% | +0.1% / -0.4% | 8 / 8 | 2,717,316 | 418,048 |
| R9 | same | 49.65 (0.52) | 15.46 (0.04) | -68.3% | -67.8% / -68.4% | 16 / 0 | 17,954 | 459,936 |
| R10 | same | 106.35 (0.98) | 47.21 (0.06) | -55.7% | -55.4% / -56.4% | 16 / 0 | 13,462 | 125,000 |
| R11 | same | 36.79 (0.40) | 36.56 (0.42) | -1.9% | -1.6% / -2.0% | 11 / 5 | 1,098 | 12,579,328 |
| R12 | changed | 8,779.21 (58.44) | 6,265.54 (47.58) | — | — | — | 4,155,440 → 4,583,040 | 2,112 |

## AnimCore v2

[Source](tools/anim_core_v2.rs) · 86 → 114 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| K1 | same | 54.69 (0.26) | 54.94 (0.26) | +0.6% | +0.6% / +0.9% | 4 / 11 | 12,288 | 280,986 |
| K2 | changed | 156.78 (0.42) | 54.63 (0.55) | — | — | — | 51,171 → 22,761 | 267,824 → 266,492 |
| K3 | changed | 35.67 (0.49) | 36.77 (0.36) | — | — | — | 2,560 | 441,856 |
| K4 | changed | 1.04 (0.01) | 1.00 (0.01) | — | — | — | 4,352 → 3,398 | 8,880 → 6,912 |
| K5 | changed | 82.41 (0.08) | 30.01 (0.06) | — | — | — | 1,792 → 832 | 17,024 |
| K6 | changed | 3.39 (0.04) | 3.05 (0.03) | — | — | — | 37,955 → 38,087 | 6,784 |
| K7 | changed | 24.73 (1.04) | 22.68 (1.20) | — | — | — | 71,078 | 23,538 |
| K8 | same | 65.79 (0.34) | 65.73 (0.44) | +0.4% | +0.5% / -0.2% | 6 / 10 | 4,256 | 133,008 |

## WorldRenderCore v2

[Source](tools/world_render_core_v2.rs) · 244 → 287 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| G1 | same | 458.29 (4.17) | 462.08 (4.10) | +0.7% | -0.4% / +1.9% | 6 / 10 | 142,112 | 1,864,232 |
| G2 | same | 586.40 (7.98) | 558.02 (4.83) | -4.1% | -4.1% / -4.2% | 15 / 1 | 574,218 | 502,596 |
| G3 | same | 121.53 (0.75) | 120.54 (1.33) | -0.9% | -1.4% / +1.3% | 9 / 7 | 18,968 | 69,632 |
| G4 | same | 83.44 (0.52) | 83.46 (0.56) | -0.1% | -0.6% / +0.4% | 8 / 7 | 196,250 | 568,392 |
| G5 | same | 194.90 (1.25) | 194.42 (0.75) | +0.1% | +0.2% / -0.4% | 7 / 9 | 240,544 | 529,896 |
| G6 | same | 88.89 (1.32) | 88.78 (0.78) | +0.5% | +1.3% / -0.6% | 6 / 10 | 22,524 | 73,760 |
| G7 | same | 293.48 (1.42) | 267.72 (15.49) | -5.6% | -2.9% / -10.0% | 14 / 2 | 330,271 | 319,984 |
| G8 | changed | 41.40 (0.85) | 20.37 (0.04) | — | — | — | 4,376 → 4,360 | 22,272 → 21,784 |
| G9 | same | 78.30 (3.08) | 78.28 (2.49) | +0.8% | +0.1% / +2.7% | 6 / 10 | 89,983 | 755,552 |
| G10 | changed | 8.80 (0.30) | 5.23 (0.19) | — | — | — | 636 → 2,119 | 35,648 → 13,512 |
| G11 | same | 26.81 (0.16) | 26.78 (0.17) | +0.1% | -0.4% / +0.3% | 7 / 8 | 5,131 | 38,912 |
| G12 | same | 27.46 (0.29) | 27.75 (0.15) | +0.9% | -1.9% / +1.5% | 5 / 11 | 8,588 | 277,888 |
| G13 | same | 182.86 (1.18) | 181.75 (1.69) | -0.3% | -0.3% / -0.5% | 9 / 7 | 184,644 | 74,032 |
| G14 | same | 114.07 (2.88) | 113.62 (1.47) | -0.5% | -0.7% / +1.5% | 9 / 7 | 12,224 | 153,932 |
| G15 | changed | 74.24 (2.16) | 17.55 (0.13) | — | — | — | 26,940 → 9,330 | 105,792 → 105,794 |
| G16 | same | 989.65 (27.10) | 358.52 (1.93) | -63.8% | -63.3% / -64.2% | 16 / 0 | 46,863 | 243,240 |
| G17 | same | 201.74 (5.43) | 119.49 (2.20) | -40.6% | -40.4% / -40.9% | 16 / 0 | 18,231 | 317,772 |
| G18 | changed | 2,023.38 (19.24) | 78.40 (0.82) | — | — | — | 266,125 → 70,372 | 1,822,112 → 1,840,856 |

## PhysicsCore v2

[Source](tools/physics_core_v2.rs) · 68 → 123 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| P1 | changed | 13.90 (0.09) | 7.41 (0.02) | — | — | — | 5,420 → 2,192 | 309,120 → 289,216 |
| P2 | changed | 21.47 (0.22) | 15.63 (0.13) | — | — | — | 9,442 | 1,085,384 → 905,160 |
| P3 | changed | 0.65 (0.01) | 1.88 (0.00) | — | — | — | 192 | 20,568 |
| P4 | same | 19.58 (0.04) | 19.58 (0.03) | -0.1% | +0.1% / -0.3% | 8 / 8 | 7,904 | 72,640 |
| P5 | changed | 3.79 (0.03) | 14.11 (0.07) | — | — | — | 1,576 → 2,470 | 321,224 → 327,624 |
| P6 | same | 1.17 (0.00) | 1.12 (0.00) | -3.9% | -3.8% / -3.9% | 15 / 1 | 224 | 10,768 |
| P7 | recounted | 8.82 (0.06) | 2.34 (0.01) | -73.6% | -73.3% / -73.6% | 16 / 0 | 3,179 → 1,824 | 14,656 → 14,528 |
| P8 | changed | 64.73 (0.26) | 83.81 (0.43) | — | — | — | 8,192 | 15,552 → 40,528 |
| P9 | recounted | 586.93 (2.18) | 116.27 (0.25) | -80.3% | -80.3% / -80.2% | 16 / 0 | 350,685 → 149,347 | 75,496 → 42,664 |
| P10 | changed | 25.08 (0.24) | 161.10 (0.77) | — | — | — | 3,528 → 31,176 | 29,692 → 30,209 |
| P11 | same | 1.39 (0.01) | 1.37 (0.01) | -1.7% | -1.7% / -1.6% | 14 / 2 | 1,921 | 24,576 |
| P12 | changed | 54.09 (2.79) | 31.41 (0.18) | — | — | — | 14,400 → 10,737 | 187,440 → 322,552 |
| P13 | changed | 8.73 (0.05) | 6.85 (0.12) | — | — | — | 4,672 → 5,008 | 289,856 → 289,608 |
| P14 | changed | 4.16 (0.08) | 1.02 (0.03) | — | — | — | 4,828 → 1,120 | 8,704 → 8,368 |
| P15 | same | 3.12 (0.05) | 1.91 (0.01) | -38.6% | -38.4% / -38.9% | 16 / 0 | 2,259 | 35,328 |
| P16 | changed | 63.93 (0.82) | 46.93 (0.16) | — | — | — | 189,584 → 255,608 | 982,725 → 1,002,117 |

## WorldSimCore v2

[Source](tools/world_sim_core_v2.rs) · 160 → 239 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| W1 | changed | 45.69 (0.59) | 26.83 (0.24) | — | — | — | 61,010 → 56,102 | 60,434 → 65,784 |
| W2 | changed | 37.00 (0.90) | 20.35 (0.08) | — | — | — | 29,609 → 19,134 | 276,944 → 276,928 |
| W3 | changed | 3.17 (0.03) | 1.80 (0.01) | — | — | — | 7,937 → 4,609 | 1,193,728 → 1,193,920 |
| W4 | changed | 13.70 (0.35) | 9.45 (0.01) | — | — | — | 9,496 → 3,363 | 445,958 → 447,038 |
| W5 | changed | 102.31 (1.46) | 52.97 (0.30) | — | — | — | 20,907 → 33,285 | 378,934 → 153,072 |
| W6 | changed | 13.91 (0.17) | 6.69 (0.06) | — | — | — | 18,582 → 82,667 | 76,726 → 107,774 |
| W7 | same | 155.24 (0.89) | 98.12 (0.53) | -36.9% | -36.9% / -36.9% | 16 / 0 | 37,880 | 54,746 |
| W8 | changed | 26.67 (0.51) | 25.31 (0.78) | — | — | — | 19,717 → 14,609 | 10,752 → 646 |
| W9 | changed | 34.21 (0.07) | 34.26 (0.04) | — | — | — | 58,176 → 58,976 | 29,504 → 35,392 |
| W10 | same | 5.23 (0.01) | 5.23 (0.01) | +0.0% | +0.0% / -0.1% | 6 / 7 | 1,632 | 1,744 |
| W11 | recounted | 10.95 (0.08) | 6.63 (0.18) | -39.5% | -39.7% / -39.5% | 16 / 0 | 5,426 → 5,005 | 26,792 → 26,888 |
| W12 | same | 8.16 (0.15) | 8.30 (0.10) | +2.1% | +2.1% / +1.5% | 5 / 11 | 6,991 | 12,488 |
| W13 | same | 11.78 (0.07) | 11.83 (0.08) | +0.6% | +0.5% / +0.6% | 5 / 11 | 10,470 | 11,008 |
| W14 | changed | 31.43 (0.05) | 45.91 (0.62) | — | — | — | 14,796 → 14,069 | 6,850 → 6,390 |
| W15 | changed | 65.67 (1.29) | 26.45 (0.48) | — | — | — | 34,783 → 31,701 | 480 → 1,136 |
| W16 | changed | 12.35 (0.07) | 12.26 (0.06) | — | — | — | 5,518 → 5,638 | 16,848 |
| W17 | same | 1.06 (0.03) | 1.07 (0.03) | -0.6% | -0.6% / -0.4% | 8 / 7 | 169 | 328,336 |
| W18 | changed | 1,808.67 (11.64) | 1,756.72 (18.78) | — | — | — | 35,839 → 38,910 | 5,770,240 → 5,393,152 |

## OpsStudioCore v2

[Source](tools/ops_studio_core_v2.rs) · 204 → 238 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| O1 | same | 152.20 (1.27) | 151.42 (0.66) | -1.0% | -0.6% / -1.2% | 11 / 5 | 44,298 | 435,084 |
| O2 | same | 5.75 (0.13) | 5.58 (0.06) | -3.3% | -3.0% / -3.3% | 14 / 2 | 4,502 | 234,364 |
| O3 | same | 12.87 (0.20) | 12.77 (0.12) | -0.4% | +0.1% / -0.7% | 10 / 6 | 3 | 68,040 |
| O4 | same | 542.30 (6.89) | 540.68 (6.86) | -0.1% | -1.7% / +1.7% | 8 / 8 | 114,096 | 21,354 |
| O5 | same | 163.81 (1.75) | 165.83 (4.27) | +0.3% | -0.2% / +0.7% | 8 / 8 | 397,358 | 11,652 |
| O6 | same | 93.63 (0.65) | 93.61 (0.91) | -0.1% | -0.3% / +0.1% | 9 / 7 | 46,899 | 133,888 |
| O7 | same | 266.82 (1.33) | 270.00 (3.71) | +0.7% | +0.5% / +0.8% | 5 / 11 | 2,192,224 | 44,348 |
| O8 | changed | 86.60 (0.37) | 74.38 (0.36) | — | — | — | 22,883 → 22,540 | 2,544 |
| O9 | same | 68.47 (0.27) | 68.36 (0.42) | +0.1% | +0.2% / +0.1% | 7 / 9 | 52,258 | 38,480 |
| O10 | same | 27.42 (0.42) | 26.31 (1.02) | -3.4% | -5.3% / -3.0% | 12 / 4 | 192 | 171,592 |
| O11 | recounted | 38.08 (1.28) | 40.06 (1.94) | +1.1% | +0.5% / +5.2% | 6 / 10 | 9,255 | 2,157,712 → 2,157,672 |
| O12 | same | 72.21 (0.78) | 72.23 (0.27) | +0.2% | +0.8% / -0.5% | 8 / 8 | 113,945 | 15,936 |
| O13 | changed | 358.31 (1.95) | 174.44 (1.18) | — | — | — | 325,090 → 197,706 | 103,024 → 211,920 |
| O14 | changed | 382.81 (2.09) | 147.19 (0.50) | — | — | — | 573,756 → 471,866 | 107,399 → 72,192 |
| O15 | same | 26.24 (0.08) | 26.13 (0.08) | -0.2% | -0.0% / -0.4% | 9 / 7 | 14,424 | 79,680 |
| O16 | recounted | 10.27 (0.01) | 10.18 (0.09) | -1.0% | -1.0% / -0.9% | 13 / 3 | 670 → 630 | 39,424 → 39,232 |
| O17 | changed | 3.40 (0.03) | 3.42 (0.06) | — | — | — | 3,618 | 30,304 → 30,432 |
| O18 | changed | 255.45 (1.15) | 222.04 (1.07) | — | — | — | 160,056 → 244,000 | 82,944 → 83,096 |

## ProcGenCore v2

[Source](tools/procgen_core_v2.rs) · 116 → 140 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| P1 | same | 29.89 (0.25) | 30.17 (0.32) | +0.8% | +0.5% / +1.7% | 3 / 13 | 4,668 | 214,240 |
| P2 | same | 11.35 (0.04) | 11.37 (0.05) | +0.2% | +0.2% / +0.3% | 5 / 11 | 5,073 | 149,108 |
| P3 | same | 339.94 (2.74) | 339.63 (2.08) | +0.1% | -0.4% / +0.2% | 8 / 8 | 10,496 | 36,864 |
| P4 | same | 2,724.11 (5.15) | 2,700.92 (16.40) | -0.6% | -0.9% / -0.6% | 14 / 2 | 373,248 | 75,408 |
| P5 | same | 174.21 (1.23) | 168.31 (1.77) | -3.8% | -2.5% / -4.1% | 15 / 1 | 22,810 | 37,584 |
| P6 | same | 16.64 (0.17) | 16.58 (0.11) | -0.0% | +0.3% / -0.1% | 9 / 6 | 4,256 | 25,600 |
| P7 | same | 1,167.01 (17.97) | 1,165.08 (20.87) | +0.0% | -0.5% / +0.7% | 8 / 8 | 127,584 | 157,824 |
| P8 | same | 860.09 (8.07) | 842.49 (11.96) | -1.4% | -2.7% / -0.9% | 13 / 3 | 467,496 | 149,780 |
| P9 | same | 719.85 (9.47) | 701.78 (11.07) | -3.1% | -3.1% / -2.7% | 14 / 2 | 145,350 | 182,440 |
| P10 | same | 665.20 (9.22) | 674.08 (10.99) | +1.6% | +2.0% / +1.3% | 4 / 12 | 738,134 | 22,832 |
| P11 | same | 54.22 (0.28) | 54.12 (0.08) | -0.1% | +0.1% / -0.4% | 9 / 7 | 18,404 | 20,010 |
| P12 | same | 35.35 (0.23) | 35.47 (0.36) | +0.4% | -1.0% / +0.6% | 7 / 9 | 81,284 | 299,040 |

## SimKernelVM v1.1

[Source](tools/sim_kernel_vm_v1.rs) · 47 → 53 native tests.

| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| K1 | same | 148.90 (1.08) | 148.00 (0.90) | -0.8% | -0.4% / -1.6% | 12 / 4 | 10,560 | 885,504 |
| K2 | same | — | — | — | — | — | — | 2,576 |
| K3 | same | 154.31 (1.65) | 150.75 (1.48) | -2.4% | -2.4% / -2.4% | 12 / 4 | 4,864 | 844,544 |
| K4 | same | — | — | — | — | — | — | — |
| K5 | same | — | — | — | — | — | — | — |
| K6 | same | — | — | — | — | — | — | — |

## Reproduce the comparison

The [starting archive](tools/kernel_evidence/m7-start-sources.zip) contains only inputs for the eight native suites, including shaders, case data and the digest table. The [comparison tool](tools/m7_kernel_delta.py) pins its SHA-256. The offline check reconstructs the input sets, reads both sets of source constants, checks counts, runtime digests, order, timing records and hashes, then reproduces both reports. It cannot verify elapsed time independently.

The [starting measurements and actual process order](tools/kernel_evidence/before-after.json) bind the [current measurements](tools/kernel_evidence/arm64.json) by hash. The comparison payload SHA-256 is `fd9421cd2cf81874b9f27f2c8543844ad2568475e27839797efdbd0a9552a84a`.

Run `--published` to verify without compiling. For a fresh capture use a trusted copy on an idle host. The second command compiles and executes programs from both source trees.

```sh
python3 -ISB designs/tools/m7_kernel_delta.py --published
python3 -ISB designs/tools/m7_kernel_delta.py --capture /tmp/comparison.json --current /tmp/current.json --runs 16
python3 -ISB designs/tools/m7_kernel_delta.py --check /tmp/comparison.json --current /tmp/current.json --render /tmp/comparison.md
python3 -ISB designs/tools/m7_kernels.py --check /tmp/current.json --render /tmp/current.md
```
