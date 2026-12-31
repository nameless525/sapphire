# wgpu-hal 30.0.2, with wgpu 31's fix to its Direct3D 12 shader cache

`wgpu` 30.0.2's layer over Metal, Vulkan and Direct3D 12, as crates.io has it but for the change below. Every build of the workspace uses this copy (`[patch.crates-io]` in the root [Cargo.toml](../../Cargo.toml)). The rest of the wgpu family comes from crates.io unchanged.

| | |
|---|---|
| **Source** | <https://crates.io/crates/wgpu-hal/30.0.2>, SHA-256 `a57452fe453658e141aafdb09de1028afa498805fab518238ddf372a518813ff` |
| **Repository** | <https://github.com/gfx-rs/wgpu>, tag `v30.0.2`, folder `wgpu-hal` |
| **License** | MIT or Apache-2.0, see [LICENSE.MIT](LICENSE.MIT) and [LICENSE.APACHE](LICENSE.APACHE) |

## Why

On Direct3D 12, wgpu compiles shaders with Microsoft's FXC and caches the result for the next pipeline that uses the same shader. The cache handed out FXC's own object, an `ID3DBlob`, which doesn't count its references atomically. When two threads built pipelines from one shader, one could take a reference as the other gave its own back, and a count was lost. The blob was then freed while the cache still held it, and the next pipeline to find it there read freed memory.

The renderer builds its pipelines on every thread of the job pool, on a player's Direct3D 12 device as in WARP's GPU tests. This is the likely cause of those tests' rare crashes: access violations, a corrupt heap and, in run 52873205794, `windows-core`'s check for a misaligned pointer.

wgpu has it as [#10547](https://github.com/gfx-rs/wgpu/issues/10547), fixed by [#10805](https://github.com/gfx-rs/wgpu/pull/10805) in 31.0.0 and in no release of 30 so far.

## What changed

- `src/dx12/mod.rs`, `src/dx12/device.rs` and `src/dx12/shader_compilation.rs`: #10805, commit `b0362227689fe306898fd15f9889660e1361526f`. The cache holds a copy of the bytecode behind an `Arc`, and the thread that compiled it releases the blob. Direct3D 12 is given the same bytes.
- This file is added. `Cargo.lock`, `Cargo.toml.orig` and Cargo's own records of the package are left out.

`diff -r` against the unpacked crates.io package shows all of it.

## Security advisories

`cargo deny` matches advisories to packages from a registry, so it no longer reports one for `wgpu-hal`. Somebody has to look by hand, whenever the dependencies are updated and before a release: at [wgpu's own advisories](https://github.com/gfx-rs/wgpu/security/advisories), [GitHub's for `wgpu-hal`](https://github.com/advisories?query=wgpu-hal) and [RustSec's database](https://github.com/rustsec/advisory-db/tree/main/crates), which has a folder for each crate with one.

## Taking a newer wgpu

For another 30, copy the new package here and make the change again.

wgpu 31 has the fix. With it, this copy goes. Delete:

- this folder, and its lines in [.gitattributes](../../.gitattributes);
- its line in `[patch.crates-io]` in [Cargo.toml](../../Cargo.toml);
- its entry in [xtask/layers.toml](../../xtask/layers.toml), and in [xtask/src/layers.rs](../../xtask/src/layers.rs) the tests `the_wgpu_hal_a_build_links_is_our_copy` and `direct3d_12s_shader_cache_holds_bytes_of_its_own`;
- its paths in [package_inputs.txt](../../.github/scripts/package_inputs.txt), [pr_gates.py](../../.github/scripts/pr_gates.py) (`WARP_PATHS` and the docstring) and [test_pr_gates.py](../../.github/scripts/test_pr_gates.py);
- what is said of it in [AGENTS.md](../../AGENTS.md) (the `third_party/` row), [README.md](../../README.md) (under License, Apache-2.0), [the spec](../../docs/engine-spec.md) (the "Thread safety" item on shader builds, and the `wgpu` row of the packages) and [shader_builds.rs](../../crates/sapphire_render/src/shader_builds.rs) (the notes on threads).

`git grep -n wgpu-hal` finds each of them but the README's, among mentions of the package that stay.
