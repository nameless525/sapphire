# Sapphire code conventions

These apply to every crate. The engine spec ([engine-spec.md](engine-spec.md)) says *what* to build; this file says how the code should read.

## Workspace

- **Layout:**
  - `crates/` holds runtime crates (they ship).
  - `apps/` holds shipping binaries.
  - `tools/` holds never-shipped tools.
  - `xtask/` holds build automation.
- **Layering:** every crate is placed in [`xtask/layers.toml`](../xtask/layers.toml). `cargo xtask check-layers` enforces it, and adding a crate means placing it there deliberately.
- **Dependencies** are declared once in the root `[workspace.dependencies]` and used with `dep.workspace = true`. Never put a version number in a member crate.
- **Features** select platform or backend only (rule R8). Dev tooling enters through the leaf app crate.
- **Lints:** every crate has `[lints] workspace = true`. Code must be clean under `cargo clippy --workspace --all-targets`.

## Code

- **Docs:** every crate starts with a `//!` doc comment saying what it owns and what it deliberately does not. Public items get a `///` comment when the name alone doesn't say what it does or what invariant it keeps.
  - The docs are read with private items too (`cargo doc --document-private-items`): internal modules carry much of the design, such as the renderer's passes.
  - Every intra-doc link resolves, in those docs and in the public ones. A public item's docs link only to public items and name private ones in code spans instead (the `sky` module, `Program`); a link split across lines (`[name]` then `(path)` on the next) is no link. Put what a public type's users need on the type itself rather than on a private module.
  - CI's Lint job builds the docs with warnings denied, without and with the sandbox's `dev` feature; the workspace's lints add rustdoc's `unescaped_backticks`, since a lone backtick garbles the rest of its paragraph (write a literal one as ``` `` ` `` ```). Doctests run with `cargo test`; mark one `ignore` only when it is an outline that can't compile, and `no_run` when it needs a GPU or a window.
- **Comments** explain *why*: constraints, platform quirks, links to the spec section. Don't narrate what the code obviously does.
- **Errors:**
  - Libraries use `thiserror` enums; `anyhow` is for tools, xtask and app `main`s.
  - No `unwrap()` in runtime code. Use `expect("reason the invariant holds")` only for genuine invariants.
- **Unsafe:**
  - Keep it in the smallest possible scope.
  - Every `unsafe` block has a `// SAFETY:` comment.
  - FFI wrappers expose safe APIs; raw pointers don't leak out of the module that owns them.
- **Time:** never read the OS clock outside `sapphire_time` and `sapphire_platform` (rule R2, enforced by `clippy.toml`). Call sites that must read it carry `#[allow(clippy::disallowed_methods)]` plus a justification.
- **The simulation's crates** (`[simulation]` in [`xtask/layers.toml`](../xtask/layers.toml)) take their time from owner clocks, their floats from `sapphire_math::det`, their random numbers from a seeded generator, and go through actors in ID order. Their `clippy.toml` bans the alternatives, and `sapphire_gameplay`'s crate docs have the rules. Replays' checksums are per architecture, but anything that bakes into cooked data must come out byte for byte the same on all of them, so a bake keeps to scalars and `det`, never `Quat`, `Vec4` or `Vec3A` arithmetic.
- **Platform code:** `#[cfg(target_os = ...)]` belongs in `sapphire_platform`, `sapphire_crash` and the backend selection in `sapphire_rhi` (rule R7). Anywhere else it is a review flag.
- **Logging:** use `tracing` macros, with targets in the form `sapphire::<subsystem>`. Don't use `println!` in runtime code.
- **Profiling:** use `profiling::scope!("Name")` / `#[profiling::function]` on anything that could appear in a frame budget.
- **The main thread's stack:** iOS gives it 1 MiB, and startup's values move through several frames near `main`, each holding its copies. A type that moves by value there stays small, so box what only some runs use or what takes kilobytes (the renderer's ambient and scene, the scene's arena); `Renderer` and `Scene` each have a test holding their size. [`development-iteration.md`](development-iteration.md) has how to read frames and sizes.
- **A lost device panics nothing:** a device can be lost at any moment, on the frame or a warm-up job, and a shipped build aborts on any panic (`panic = "abort"`), so GPU code calls no wgpu API that panics on a lost device without checking `GpuContext::lost_flag()` first. A buffer written once is made with `sapphire_render`'s `buffer::filled`, never `wgpu::util::DeviceExt::create_buffer_init`, and a write through a staging belt goes by `buffer::stage` or `buffer::staged`, never `wgpu::util::StagingBelt::write_buffer`, which expects the mapping: `clippy.toml` forbids both. Tests that lose a device on purpose count panics on every thread (`tests/gpu/panics.rs`, `comes_back`), since a warm-up answers one rather than failing the run: its scopes re-raise a task's panic once every task has finished, the warm-up's job catches it, and the renderer builds what the warm-up didn't on the frame's thread.
- **A pipeline layout that leaves a group out** (`None` in `bind_group_layouts`) is drawn only in passes whose other pipelines leave the same group out, as every shadow caster leaves group 0 out; elsewhere the layout takes a real group, bound before the draw, even one its shader doesn't read. After a pipeline whose layout has a group at that index, wgpu-core (30) counts the gap as no change and sends the groups after it again only from the first whose layout differs, while D3D12's root indices shift with the gap: the draw reads the old pipeline's root arguments in place of its own, and WARP removes the device (terrain's scene prepass, M6 line 36). Vulkan can draw on stale bindings the same way; Metal, lavapipe and a GPU test drawing the pipeline alone showed nothing, and WARP's goldens caught it. It is wgpu's bug ([gfx-rs/wgpu#10813](https://github.com/gfx-rs/wgpu/issues/10813)), fixed in wgpu 31.0.0 ([#11203](https://github.com/gfx-rs/wgpu/pull/11203)) and not in 30.x: the rule holds while the workspace is on wgpu 30.
- **GPU structs:** use `#[repr(C)]` plus `bytemuck::Pod` with plain arrays (`[f32; 4]`), padded explicitly to WGSL's alignment rules. Convert from `glam` types at the boundary.
- **Fragment stages that cut pixels out** take their derivatives first, decide the cut, and `discard` once, at their exit, after the shading; only a 2 × 2 quad cut whole may leave early, where the stage has real work after the cut to skip (`quad_any` in `frame.wgsl`, called in top-level uniform control flow). Apple's Metal compiler has miscompiled a per-pixel `discard` taken before the end: in M1 C7's dithered fade the pixels it cut came out black, with their depth written. Whether it does depends on the whole function, down to branches no pixel takes, so the single exit is the only shape known to be safe, and every stage takes it. Every stage that cuts pixels out has a GPU test whose holes must show a background that isn't black: over a black sky a black hole passes. In `sapphire_render` they are `tests/gpu/cutouts.rs` (the environment and foliage), `tests/gpu/character.rs` (the anime character shader's alpha test and its outlines, over a grey sky), `tests/gpu/layers.rs` (the proximity fade's dither through surfaces and outlines, before a grey wall) and `tests/gpu/eyes.rs` (the fade through an eye's layers, before a grey backdrop); the masked prepasses' cuts are read back against the main pass's depth (`characters::gpu_tests`). WARP's compiler wants the single exit too where the condition is per pixel, in every fragment entry point, cutting or not: it has crashed on an early `return` under a per-pixel condition, at the pipeline's first draw (M6 V10's `fs_beam` in `beams.wgsl`, `if front == near { return ...; }` under `@builtin(front_facing)`, line 41), though other entry points of that shape drew (the shafts' march and the upscale's edge pass, given one exit since); a helper function's early return didn't crash. Set a `var` inside the branch and return it once, or `select`. An early return under a constant or uniform condition is fine (`fs_environment`, `fs_bloom_prefilter`, `fs_composite`, `fs_composite_distorted` take one and draw on WARP): leave those, since reshaping a stage can move Metal's pixels. Gate that exit's `discard` by the permutation constants that can cut (`if (PERMUTATION_ALPHA_TEST || PERMUTATION_TRANSPARENT) && !kept`), not only by the computed flag: where the shading isn't inlined, the driver can't tell the flag is always true in an opaque variant, keeps a reachable discard there and loses hidden surface removal on tile-based GPUs (M1 C7 measured 7 µs of Mobile-Low's main pass).

## Tests

- Unit tests sit next to the code (`#[cfg(test)] mod tests`).
- Tests that need a GPU or window are `#[ignore]` by default, with a note saying how to run them, so `cargo test --workspace` stays headless and deterministic.
- Determinism-sensitive code (`sapphire_time`, `sapphire_math::det`) gets exhaustive edge-case tests.
