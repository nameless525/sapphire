# Metal allocation and RF1 copy checks

**The eight baseline layouts exceeded the outside-Pool-5 limit during M5 stress.** A separate [padded capture trial](#padded-capture-trial) held the modeled increment to 704,512 B in four configurations. Its margin is smaller than one 16 KiB page. These are development diagnostics for [D39 §9.2](../../../subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md). Mobile admission remains open.

## Reproduce on macOS

Use a Metal-capable Mac with Rust 1.99.0 and the locked crates cached locally. This standalone crate uses the dependency versions in [M6 development](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/Cargo.lock), including wgpu 30.0.2. From the repository root run

```sh
cd designs/tools/metal/backend
out=$(mktemp -d)
cargo +1.99.0 build --frozen --target-dir "$out"
cargo +1.99.0 test --frozen --target-dir "$out"
"$out/debug/m7-metal-backend" --strip-pack > "$out/allocations.txt"
"$out/debug/strips" --strip-pack > "$out/strips.txt"
```

The local `--strip-pack` flag adds the independent RF1 attachment trial to each executable. Omit it for the baseline stress and transfer checks. The per-texture survey always covers every supported row. The tests check the recorded data, descriptor mapping and duplicate rejection without a GPU. Run both executables for new evidence. Neither needs a surface or network. Keep the source tree in place. The allocation binary and optional strip trial read [apple_m5.csv](../apple_m5.csv) at startup relative to the build manifest. Regenerate that reference with [layouts.m](../layouts.m) only for an intentional native recapture. Record macOS version and build alongside both logs. A missing adapter fails startup. Unsupported optional features can skip cases. A successful process exit means the diagnostic ran. Inspect skips, differences and rejections before using any result.

## What the allocation run measures

[Recorded output](apple_m5.txt) came from Apple M5, macOS 27.0.1 build 26A434. Two runs agreed byte for byte. The driver strings were empty. The adapter advertised transient savings and wgpu returned no allocator report. The tool requests only available ASTC, R11 renderability, D32 plus stencil and adapter-specific format features. It checks usage and sample support for each format. Matching the requested texture size, layers, samples and mips is mandatory. All supported texture `allocatedSize` values matched the native survey. See the final line of the recorded output for counts. The textures of the 42-page ML set of D39 §9.2 are in this survey only. No run here holds them live together.

The [reader](src/survey.rs) maps read-only sampled inputs to sampled textures with copy destination usage. Render targets retain their sampling requirement. The RF1 pack output allows copy source. The cube array uses 24 underlying 2D layers and a cube-array view. Native type, usage and storage codes are printed because wgpu may select different flags or backing types. Equal sizes alone do not establish descriptor equivalence. The separate texture and view deltas sample `MTLDevice.currentAllocatedSize`.

The [allocation binary](src/main.rs) submits no rendering or transfers. Its only two unsafe operations borrow the Metal device and texture under wgpu guards on one thread to read properties. No native handle escapes, is retained, mutated or destroyed. No engine or shipping HAL code is involved. The Metal buffer handle is private in this version. Buffer numbers below are device counter deltas around creation of an unmapped buffer with storage, uniform and both copy usages.

| Request in bytes | Vertex usage | Device delta in bytes |
|---:|:---:|---:|
| 163,840 | Off | 163,840 |
| 163,840 | On | 180,224 |
| 163,836 | On | 163,840 |
| 161,280 | On | 163,840 |

In `wgpu-core-30.0.2/src/device/resource.rs`, a nonzero vertex request gains one byte before rounding to four bytes. The full vertex request exceeded the ten-page allowance by 16,384 B here. The signed ranges in [lib.rs](src/lib.rs) request 161,280 B.

### Baseline allocations

Each set keeps the buffer, ten textures and their views live together. The seven fixed textures are `cr3_shared`, both native GI1 planes, RF1 depth and pack, HI5 heights and HI8 snow. Cross both banks and captures with `hi57_mip5` ASTC and the reduced `hi57_trial8` RGBA8 cook. Both color layouts yielded these same byte counts on M5. For each combination run the signed and full vertex requests separately, then hold 16 signed sets simultaneously.

| Bank | Texture sum R11 / RGBA16F | Resource model with host R11 / RGBA16F | First device increment | Largest device increment | Device high water over 16 sets |
|---|---:|---:|---:|---:|---:|
| `rf1_cube` | 485,760 / 489,856 | 698,752 / 702,848 | 638,976 | 770,048 | 10,485,760 |
| `rf1_bank32` | 452,992 / 457,088 | 665,984 / 670,080 | 606,208 | 737,280 | 9,961,472 |

The resource model adds the buffer delta and 49,152 B modeled host arena to the texture sum. The independent device readings sample the counter after each complete set. High water is relative to the pre-group reading. The post-drop column follows a bounded device wait. Small targets can report nonzero individual sizes with zero immediate device delta. Do not add the device readings to the resource model.

On this run increments rose by 131,072 B at sets 8 and 16 for R11 and 7 and 13 for RGBA16F. Charging the largest increment to one set plus the modeled host gives **819,200 B** for the cube and **786,432 B** for the packed bank. Both exceed **715,264 B**. This conservative screen rejects those increments. Smaller readings remain unproven. Allocation order, prior activity and device can change the result. These samples establish neither attribution to an individual resource nor physical residency, frame cost, allocator behavior under real commands or a valid mobile profile.

### Padded capture trial

The optional trial keeps independent targets and the `rf1_bank32` probe layout. The 32×32 capture viewport occupies the upper left of a 33×33 R11 or 32×33 RGBA16F texture. A transient D16 attachment matches the full target. Clear color and depth on each capture, store color, discard depth, then read only the active square. The R32Uint pack target is 175×9. Clear it before packing. Ten scissored draws cover ten rectangles in a single pass. They use at most eight rows. The batched arm of the transfer check uses a different pack target and bank, which this allocation run does not include. The four base strips begin at x = 0, 32, 64 and 96. The two mip-1 strips start at 128 and 144. The last four squares begin at 160, 168, 172 and 174. Row nine remains padding. No bloom surface is shared.

On this M5 the capture, depth and pack reported 32,768 B, 0 B and 16,384 B respectively. With either color cook, all 16 increments for each capture were 655,360 B. The ten textures summed to 491,520 B and the signed buffer added 163,840 B. The 16-set device high water was 10,485,760 B. Adding the 49,152 B host model to one increment leaves 10,752 B below the independent limit. The full vertex control instead reached 720,896 B with host, exceeding the limit by 5,632 B.

A transient depth attachment needs its own measurement even if the adapter advertises savings. Reject excess physical backing, uncharged metadata, simultaneous old and new sets or any unresolved allocation spike. Retest the exact padded targets and the actual render lifetime before selecting this trial on a device.

## Separate transfer and resolve check

[Source](src/bin/strips.rs) and [M5 output](strips_m5.txt) cover 144 synthetic R32Uint draws across 24 faces and six logical levels. The test orders 168 texture-to-buffer and buffer-to-texture pairs through the same 4,096 B range at byte 154,624. Full 256 B row pitches sum to 387,072 B in each direction. The RGB9E5 bank readback matched all 32,760 expected words and eight unused zero words. Compare the [scalar mapping and page tests](../../test_m7_crhi.py). The test also cleared 4× RGBA16F and R11 color with transient D32 depth, resolved the color, discarded multisample contents and verified the first resolved red pixel in each format.

With `--strip-pack` each capture format runs two arms with 24 capture draws and the same readback checks. The arms use different pack shaders, pack targets and bank shapes.

| Arm | Pack target | Bank | Pack draws | Reads + writes | Read pitch in bytes | Peak strip bytes |
|---|---|---|---:|---:|---:|---:|
| Scissored (`batch=false`) | 175×9 | 32×8×128 | 240 | 240 + 240 | 387,072 | 2,048 |
| Batched (`batch=true`) | 64×24 | 64×8×64 | 24 | 48 + 96 | 141,312 | 4,096 |

Each pack draw has three vertices. The batched arm packs a whole face so that every row fills 256 B. It issues 144 copies in place of 480. No timing comparison was made. In a standalone M5 allocation the 64×8×64 bank reported 131,072 B, the same as 32×8×128, and the 64×24 pack reported 8,320 B against 16,384 B for 175×9. Those two shapes are not in the survey, so their allocation inside a full live set is unmeasured. The shader point-loads a synthetic coordinate and face gradient. All active and spare words matched on M5. A production filter and RGB9E5 encoder require separate tests.

This safe-only executable uses extra readback buffers and copy-source usage outside the allocation experiment. The readback checks bit transport. Seam sampling, real probe generation, cancellation, epoch publication, full-frame rendering, visual quality, timing and energy still need device tests.

## R7 and R11 fragment readback

[light_probe](src/bin/light_probe.rs) submits the two unmodified [RenderCore](../../render_core_v2.rs) fragment modules to Metal via wgpu 30.0.2. A test vertex shader draws one single-pixel quad per input into a 64×128 RGBA32Float target. Each of six passes checks that the unused tail stays clear. The [fixture and verifier](../../test_m7_light_readback.py) builds independent CPU expectations and checks the readback files. Run from the repository root with the existing Rust tools and cached crates.

```sh
python3 -ISB designs/tools/test_m7_light_readback.py
out=$(mktemp -d)
python3 -ISB designs/tools/test_m7_light_readback.py --prepare "$out/case"
cargo build --locked --offline -j 2 --manifest-path designs/tools/metal/backend/Cargo.toml --target-dir "$out/target" --bin light_probe
"$out/target/debug/light_probe" "$out/case"
python3 -ISB designs/tools/test_m7_light_readback.py --verify "$out/case"
```

The first line tests the packed fixtures offline. Only the explicit Rust invocation opens a device. A missing Metal adapter reports `UNVERIFIED` and exits with status 2. Use a fresh case directory. Verification requires the completion file, exact input bytes, all six finite captures and detection of the adverse controls.

One Apple M5 running macOS 27.0.1 (26A434) returned the following results. All material passes used 4,313 pixels. The [physical grid](../../lighting/README.md#quality) supplies the first 3,169 points for the three error columns. The remaining inputs sample all 1,024 texel centers and 120 combinations of rotation, axes, peak and enable state. The direct error compares the **unclipped isotropic** energy ratio, independent of the separate D check.

| R11 path | RMS of A and B | Peak channel | Peak direct error |
|---|---:|---:|---:|
| ML analytic | 0.00147349 | 0.00738837 | 0.789% |
| RG16Float linear | 0.00022212 | 0.00154086 | 0.115% |
| Nearest control | 0.00927364 | 0.05807285 | 12.015% |

Against ideal bilinear interpolation of the same packed bytes, the maximum absolute channel difference on this M5 was 0.00042962, falling to 0.000000040 at the knots. The analytic shader differed from the independent polynomial evaluation by at most 0.000000277. Relative to the textbook anisotropic GGX with the same cap, the largest D error scaled by `max(1, |reference|)` was 4.66×10⁻⁷ or less. Supplying the rotation cosine as strength pushed 2,051 pixels above 10⁻⁴.

Each R7 pass used 273 cells with RGB9E5, signed normalized direction texels and 12,288 packed half pairs following a five-word prefix. The cases cover a nonuniform field over all three simultaneous ring wraps, each corner in isolation, opposing directions, a dark side, zero normal, HDR, all-occluded fill and adjacent half values around the visible-share threshold. The largest scaled RGB error was 1.76×10⁻⁵ at the fill transition. Shifting the moment suffix one word pushed 269 cells above 10⁻⁴. A constant field survives complete occlusion by design, so this fallback can leak light.

These diagnostics exercise shader arithmetic, bindings and sampling on one adapter. The targets, staging buffers and diagnostic passes are outside the shipping budget. Scene rendering, material interchange, captures on other devices, performance and power remain open.
