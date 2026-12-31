# mlua-sys 0.13.0, with its Luau compiler made optional and MSVC's arithmetic made like the others'

`mlua` 0.12.2's bindings to Luau, as crates.io has them but for the changes below. Every build of the workspace uses this copy (`[patch.crates-io]` in the root [Cargo.toml](../../Cargo.toml)). `mlua` itself, and the Luau 0.740 sources in `luau0-src` 0.22.0+luau740, come from crates.io unchanged.

| | |
|---|---|
| **Source** | <https://crates.io/crates/mlua-sys/0.13.0>, SHA-256 `1631cda17bd6486410ab751d91f5fd4484f441589278cdad879eb3afc721a285` |
| **Repository** | <https://github.com/mlua-rs/mlua>, commit `a186d461c7772aed4cb0a9fa1d1899121c6450e7`, folder `mlua-sys` |
| **License** | MIT, see [LICENSE](LICENSE), which is `mlua` 0.12.2's: this package ships none of its own |

## Why

A shipping game runs bytecode compiled before it was built, and must hold no compiler (M7 ED12, [engine spec §5.24](../../docs/engine-spec.md#524-sapphire_script-l4)). `mlua` names Luau's compiler wherever it takes a chunk of text, and Luau's `require`, which reads configuration files written in Luau. A game takes no text and requires nothing, but a linker can't tell that, so either one brings in the parser, the compiler and the bytecode builder.

Scripts run in the simulation, so their numbers have to come out alike on every machine (M7 ED12). Luau's `luaconf.h` turns `/fp:fast` on for MSVC alone, round `%`, `//` and the interpreter's `math.floor`, `ceil`, `round` and `sqrt`. MSVC may then reorder and shorten the arithmetic as it likes, and drop the sign of a zero.

## What changed

- `Cargo.toml`: the feature `luau-compiler`, off by default, and `luau0-src` pinned to exactly 0.22.0, the Luau the baked bytecode is for. The line naming the package's author, which has an e-mail address, is out, since this repository holds none; the licence names the author.
- `src/luau/luacode.rs`: without `luau-compiler`, `luau_compile_` returns the error a compiler returns for a chunk it refuses, `this build has no Luau compiler`, and the callbacks only a compiler calls do nothing. The one text it answers is the chunk `mlua` compiles for itself whenever it makes a VM, the function `require` is, which it matches byte for byte and returns compiled.
- `src/luau/mlua_require.luau` and `.luauc`: that text, from `mlua` 0.12.2's `src/luau/require.rs`, and its bytecode. The same bake as the game's scripts makes the bytecode, and the same test holds it. If `mlua`'s text ever differs from this copy, no VM can be made without a compiler, which every test of a build without one shows.
- `src/luau/luarequire.rs`: without it, `luarequire_pushproxyrequire` pushes a `require` that raises the same.
- `build/precise_math.rs`, `build/msvc/sapphire_luau_math.h` and the call to them in `build/find_vendored.rs`: for MSVC, a header goes ahead of every file of Luau's (`/FI`). It includes `luaconf.h`, whose `#pragma once` keeps it from being read again, and then empties the two macros that ask for `/fp:fast`. Nothing of `luau0-src` changes: it takes a caller's flags and folders from `LUAU_CXXFLAGS` and `LUAU_INCLUDE_DIRS`. A folder first in the search couldn't do it, since `lua.h` finds the `luaconf.h` beside it before any other.
- `src/luau/lua.rs`: `sapphire_luau_math_is_precise`, for MSVC, a symbol only that header makes. `sapphire_script`'s `arithmetic` test links to it, so it fails if the header stops being used. `xtask`'s `rounding` tests read Luau's files as MSVC does, with the header and without.
- `LICENSE` and this file are added. `Cargo.lock`, `Cargo.toml.orig` and Cargo's own records of the package are left out.

Nothing else differs, and the build script still builds and names every one of Luau's libraries: a linker takes from a static library only what something refers to. `cargo xtask check-shipped <artifact>` reads a linked game for what the compiler would leave in it, and `cargo xtask package` runs that on every game it packages.

`diff -r` against the unpacked crates.io package shows all of it.

## Who has the compiler

`sapphire_bytecode`'s `compile` feature turns `luau-compiler` on, and so does the editor's script crate: the cooker, the editor, `dev` builds and tests. No app's build without `dev` may, which `cargo xtask check-layers` holds on every target.

## Taking a newer `mlua`

`xtask`'s test `the_luau_a_build_links_is_the_one_patched` fails if [Cargo.lock](../../Cargo.lock) holds any other version of the three, or an `mlua-sys` from a registry. Copy the new `mlua-sys` here, make the changes again, take `mlua_require.luau` from the new `mlua`, and move the versions pinned in the root `Cargo.toml`, in that test and here together. A Luau that asks for fast maths some other way fails `xtask`'s `luau_asks_for_fast_maths_by_two_names_alone` on any machine. A new Luau also means new bytecode: bake it (`SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked`).
