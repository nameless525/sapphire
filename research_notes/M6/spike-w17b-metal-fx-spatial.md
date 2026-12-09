# Spike W17b: MetalFX's spatial scaler against the edge upscaler

What M6 W17b had to know (m6-plan's W17 row, "Kill if: … W17b isn't cheaper than the edge upscaler at equal line contrast"): drawn in the phones' edge upscale's place, does MetalFX's spatial scaler keep the lines as the edge upscaler (F1, FSR 1's two passes written for WGSL) keeps them, at each phone tier's own scale and floor? The cost half is the timed sitting's. Run on the Mac Studio (Apple M5 Max, 40-core GPU, macOS 27.2) on 2026-12-09, at Mobile-High's and Mobile-Low's settings, while other agents' builds loaded the machine (load 24 to 36). The figures are image measures, not times.

## What was built to measure it

A dev arm, never a tier's: `Upscaler::MetalFx { sharpen }` (`sapphire_render::post`'s `upscale` module), set by a dev sandbox's `--upscaler metal-fx` (the tier's sharpen kept) and by the tests. The tier table refuses it.

- **The scaler.** `sapphire_rhi::metal_fx::SpatialScaler`, beside W17a's temporal scaler, behind the same cfg-free surface. It runs in Perceptual mode, which MetalFX's header describes as textures in "a perceptual color space (sRGB)". So the scaler is told an sRGB texture's plain format and gets a plain view of the same bytes: it works on the display-encoded values, not the linear light an sRGB read would decode them to. Metal makes that view without `PixelFormatView`, since only the sRGB-ness changes.
- **Where it draws.** The fused pass writes the scene's size, as for the edge upscale. MetalFX takes that frame graph transient to the output's size in a raw-encoder pass of its own (W17a's `PassBuilder::raw_encoder`). It writes a persistent texture in the target's format, which wgpu clears once, since wgpu can't see MetalFX's writes. The sharpen then reads it through the sRGB view as linear light, takes its square root (the edge upscale does the same to its input) and runs RCAS as before (`fs_upscale_sharpen_display`). The interface still draws in the sharpen's pass.
- **Usages.** The scaler asks for a shader read on its input and a shader read and a render target on its output (no shader write), so the output can be in the target's sRGB format.
- **One scaler a scene size,** made the first frame drawn at that size, up to six kept while the output's size holds. On this Mac each took about 0.65 ms of CPU and 213 KB of device memory after the first. A process's first scaler took longer and varied, 0.95 ms, 7.7 ms, 121 ms and 298 ms in four test processes (the OS compiling it, by the look of it, as W17a's first temporal scaler took 3.7 s), its memory with it (0.38 to 7.2 MB). Under dynamic resolution `Quality::fixed_size` resolves the arm to the edge upscaler, after the sandbox's override, as W17a's temporal scaler resolves to TAAU; the thermal ladder's `Scale` rungs keep it, a scaler made the first time each rung's size is drawn. A size MetalFX refuses draws the fused pass's bilinear read: the scaler is readied before post's constants are chosen, so they are that read's. Where the device has no MetalFX spatial scaler, the renderer draws the edge upscaler with the same sharpen, warns once and says why in `PostStats::upscaler_fallback`.

## The table

`look_tiers::metal_fx_spatial_against_the_edge_upscaler_at_each_phone_floor`: the M5 L14 sphere (a slanted 5.5 px line and a hard two-tone edge) at 1170 output rows, each measure relative to scale 1's frame. Contrast and strength are the line's, as `the_edge_upscaler_beats_bilinear_at_each_phone_floor` reads them. Error is the mean luminance distance of the line's pixels from scale 1's. The two-tone edge is its 10 to 90% width in output pixels. MetalFX runs with the tier's sharpen (50) after it, and without it in the last column.

| Tier, scale | Contrast: MetalFX / edge / bilinear | Strength: MetalFX / edge / bilinear | Error: MetalFX / edge / bilinear | Two-tone edge, px | MetalFX without the sharpen: contrast, edge |
|---|---|---|---|---|---|
| Mobile-High, 0.632 (its own) | **0.978** / 0.970 / 0.903 | 1.011 / 1.020 / 1.005 | 0.0157 / 0.0103 / 0.0179 | 1.36 / 1.62 / 2.31 | 0.975, 1.48 |
| Mobile-High, 0.538 (0.85) | **0.953** / 0.946 / 0.875 | 1.016 / 1.027 / 1.016 | 0.0186 / 0.0133 / 0.0239 | 1.69 / 1.90 / 2.64 | 0.951, 1.80 |
| Mobile-High, 0.474 (floor) | **0.950** / 0.944 / 0.855 | 1.014 / 1.021 / 1.014 | 0.0216 / 0.0146 / 0.0273 | 1.67 / 1.91 / 2.85 | 0.948, 1.81 |
| Mobile-Low, 0.504 (its own) | **0.952** / 0.943 / 0.878 | 1.020 / 1.033 / 1.014 | 0.0198 / 0.0138 / 0.0228 | 1.93 / 2.27 / 3.25 | 0.951, 1.99 |
| Mobile-Low, 0.429 (0.85) | **0.932** / 0.924 / 0.836 | 1.021 / 1.031 / 1.012 | 0.0233 / 0.0177 / 0.0309 | 2.08 / 2.42 / 3.16 | 0.929, 2.19 |
| Mobile-Low, 0.378 (floor) | **0.899** / 0.895 / 0.785 | 1.011 / 1.014 / 0.999 | 0.0286 / 0.0215 / 0.0384 | 2.70 / 2.65 / 3.58 | 0.896, 2.75 |

- **Line contrast:** MetalFX's is 0.004 to 0.009 above the edge upscaler's at every scale, so the row's "equal line contrast" holds at every floor. Lines keep their width: strength is 1.011 to 1.021, inside the look test's 0.95 to 1.05, a little nearer 1 than the edge upscaler's.
- **The two-tone edge** is sharper under MetalFX at five scales, 0.2 to 0.34 px narrower, and 0.05 px wider at Mobile-Low's floor.
- **Pixel by pixel MetalFX is further from scale 1's line** than the edge upscaler: its error is 1.3 to 1.5 times the edge upscaler's, still under bilinear's. Where MetalFX's line sits differs a little from where scale 1 draws it. Contrast and width don't show that; the error does.
- **The sharpen:** MetalFX sharpens on its own. Without the tier's sharpen its contrast is 0.002 or 0.003 lower and its edge 0.05 to 0.12 px wider. It wants little of one, and with the sharpen it gains about what the edge upscaler gains from its own. The arm keeps the tier's sharpen, so the comparison is like for like.

## Against the upscaler's other tests

`upscale`'s GPU tests run both upscalers, the MetalFX arm wherever the device has the scaler:

- **Passes:** a scale set after `prepare` upscales its own frame; the passes count apart (MetalFX's arm draws one triangle, the sharpen, and its scaler draws nothing of wgpu's), and nothing is built on the frame (its one pipeline, the sharpen's, builds with the renderer); the ladder walks down and back on both phone tiers without building on the frame (`look_tiers`). Inside dynamic resolution's steps, a step moves the line less than either scale is from scale 1 (4.96 to 6.78 codes against 7.07 to 12.97).
- **A flat field moves by a code:** a bright flat frame comes out 1 code off (codes 231 and 252), from MetalFX itself. `sapphire_rhi`'s `metal_fx_spatial_upscales_a_display_frame_where_the_device_reports_it` upscales flat frames with no sharpen after and reads the same: codes 7, 63, 124 and 188 exact, 231 and 252 off by one. The edge upscaler holds every level to the code.
- **The last steps to scale 1 pop more:** steps from 0.9, 0.95 and 0.99 to 1 move the line 4.42, 4.03 and 2.57 codes, against bilinear's 5.00, 4.41 and 1.88 and the edge upscaler's 3.42, 2.99 and 1.26. Near 1, MetalFX draws further from the frame scale 1 draws than the edge upscale does: the edge upscale's clamp to the four nearest texels holds it there. The test prints this rather than holding MetalFX to bilinear's figure.

## The kill line's reading

- **The contrast half doesn't kill W17b:** MetalFX keeps the edge upscaler's line contrast, or more, at every phone floor and own scale.
- **The cost half is the timed sitting's:** probe `metal-fx-spatial`, the district fight at Mobile-High by `district-fight`'s arguments, `edge` against `metal-fx`. MetalFX's pass takes no timestamps (it's a raw encoder), so it shows in `gpu frame` alone. Under it, `gpu upscale` is the sharpen alone. Read `gpu frame`: W17b lives only if MetalFX's frame is cheaper.
- **Whatever the sitting reads,** the arm is a dev arm. Killed means it stays one, for X3's phone session, as the brief's open item 5 says. Living means a tier change: the GPU-family entry on Apple's phones, the maintainer's call, after a phone's own figure.

## What the Simulator proved

The iOS Simulator has no MetalFX framework, so `sapphire_rhi` takes no MetalFX dependency on `aarch64-apple-ios-sim`. Its lib tests, spawned on a private simulator, read `GpuCaps::metal_fx` as neither scaler. Making either scaler answers `Unsupported`, the fallback the renderer takes to the edge upscaler. That proves the Simulator build links without MetalFX and falls back. It proves nothing of the scaler.

## What only a phone proves

- **What it costs on a phone GPU,** at a phone's bandwidth and thermal state. The Mac's figure is an estimate at the phone's settings (m6-plan §3, "Phones stay estimates"); a phone's is owed to X3's session.
- **The look on a phone.** The Mac's MetalFX may not be a phone's: a phone's driver and OS build pick their own kernels.
- **The first scaler's creation on a phone** (up to 0.3 s on this Mac), and whether each new ladder rung's scaler, made on the frame, is a visible hitch there.
- **The device link.** `cargo check` and the ad hoc-signed iOS bundle prove it links against MetalFX; running on a phone proves it loads.
- **Metal's API validation of the plain view.** An sRGB texture's plain view is made without `PixelFormatView`, which Metal waives for a view that changes only the sRGB-ness, from some OS and GPU family on. `MTL_DEBUG_LAYER=1` on the Mac passed `sapphire_rhi`'s spatial test (see the PR); a phone's validation layer is X3's.

## What stays unverified

- No timing at all here.
- macOS's MetalFX, not iOS's.
- Only the test sphere, at 1170 rows. The district fight's lines and foliage are the timed run's to show, and only the counts and the frame time are read there.
