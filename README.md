<div align="center">

<img src="docs/media/sapphire-icon.png" alt="Sapphire" width="128">

# Sapphire

**A Rust engine for 3D anime-aesthetic action games.**

Anime character shading, authored light, stylized worlds and character action combat,<br>
on macOS, Windows, Linux, iOS and Android.

[![CI](https://github.com/nameless525/sapphire/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nameless525/sapphire/actions/workflows/ci.yml)
[![GPU tests](https://github.com/nameless525/sapphire/actions/workflows/gpu-tests-warp.yml/badge.svg?branch=main)](https://github.com/nameless525/sapphire/actions/workflows/gpu-tests-warp.yml)
[![Release](https://img.shields.io/github/v/release/nameless525/sapphire?label=release&color=1e6fd9)](CHANGELOG.md)
[![Rust 1.99](https://img.shields.io/badge/rust-1.99-e43716?logo=rust&logoColor=white)](rust-toolchain.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-2f81f7)](LICENSE)

[Features](#features) · [Quick start](#quick-start) · [Architecture](#architecture) · [Status](#status) · [Documentation](#documentation) · [For AI agents](AGENTS.md)

</div>

<br>

![The lantern street at night: strings of paper lanterns run between white-walled halls with lit lattice windows toward a tiered tower, and the character stands in the street](docs/media/hero.jpg)

## Features

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/media/feature-face.jpg" alt="The character's face up close at golden hour: a clean face-shadow line down the nose, eye and hair highlights, fine outlines">
<h3>Anime character shading</h3>
Authored ramps and ILM maps, SDF face shadows, layered eyes, hair highlights, depth-offset rims and stable inverted-hull outlines, under a light rig of the character's own.
</td>
<td width="50%" valign="top">
<img src="docs/media/feature-day.jpg" alt="One view of the town square at 13:00, 18:30, 19:45 and 23:00">
<h3>One key for the whole day</h3>
A single time-of-day key moves the sky, fog, ambient light, shadow tint, the character's light rig and the grade together, from noon to a night under the stars.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/media/feature-combat.webp" alt="The character fighting seven enemies in the square at golden hour, in motion">
<h3>Character action combat</h3>
Moves are data: hit windows, hitstop, perfect-dodge slow motion, cancels, party swaps, enemies and a boss, with combat screen effects and an ultimate that cuts to its own cinematic.
</td>
<td width="50%" valign="top">
<img src="docs/media/feature-story.jpg" alt="The court gate's cutscene: the gate's warden, a horned skeleton with a curved blade, mid-line, with a Japanese subtitle and Skip and Pause buttons">
<h3>Cinematics and story</h3>
Timelines, a camera director, dialogue, subtitles and scripted encounters in Luau, all authored as documents: a new enemy, encounter, boss or cutscene needs no Rust.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/media/feature-game.jpg" alt="The title menu in Japanese beside the character at dusk, with the version, v0.3.0, in the corner">
<h3>A whole game around it</h3>
Title, saves, settings with remapping, subtitles, reduced flashes and larger text, in English and Japanese: the Lantern Ward, a slice from the title to the boss.
</td>
<td width="50%" valign="top">
<img src="docs/media/feature-mobile.jpg" alt="A boss fight on the touch HUD, drawn at a phone tier: the boss winds up over a red danger zone, between health bars with phase marks, a stick and skill buttons">
<h3>Made for phones too</h3>
Four quality tiers with a ladder that steps down under heat, ASTC textures, a touch HUD, and pipelines warmed off the frame, so a scripted playthrough draws with zero shader hitches.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/media/feature-nature.jpg" alt="The character on a forest path in the morning: broadleaf trees, a willow, bushes and tall grass, with more trees and blossoms fading into the haze">
<h3>Forests, meadows and water</h3>
Trees, grass and flowers that bend in the wind, rivers, falls and a coast. This is the benchmark's generated zone, built to load the engine, and not a level of the game.
</td>
<td width="50%" valign="top">
<img src="docs/media/feature-weather.jpg" alt="One view of a waterfall and river in clear weather, a storm, snow and a sandstorm">
<h3>One weather for the whole world</h3>
One state drives the sky, fog, rain, snow, sand and wind, and what they leave on the ground, plants and rock. The same generated zone, at one hour in four weathers.
</td>
</tr>
</table>

<p align="center">
<img src="docs/media/gallery-aurora.jpg" width="32%" alt="The town square at night under stars and a green-blue aurora">
<img src="docs/media/gallery-effects.jpg" width="32%" alt="A sword arc, sparks and flares around the character at night">
<img src="docs/media/gallery-impact.jpg" width="32%" alt="A heavy sword hit on a captain, a warrior beside it: white speed lines burst from the edges, the town blurs and the blow sparks blue">
</p>
<p align="center"><sub>Every screenshot here is a frame the engine drew, captured offscreen: <a href="docs/media/README.md">how each was made</a>.</sub></p>

### Under the hood

- **Renderer:** `wgpu` over Metal, Vulkan and DX12, driven by a frame graph. HDR, bloom, a diffusion glow, gradient layers and a custom grade; cascaded shadows, ambient probes and AO; NPR foliage in the wind; TAA on desktop and 4× MSAA on phones.
- **Content:** glTF, VRM 1.0 and FBX, cooked per platform (BC7 or ASTC) through a content-hash cache into packs, loaded asynchronously by asset ID. Signed releases patch themselves by downloading only the blocks that changed.
- **Simulation:** a deterministic fixed 60 Hz step on `bevy_ecs`, whose replays are checked tick by tick on x86-64 and ARM. Our own animation runtime (inertialization, IK, spring bones), physics and navigation, with `kira` for audio.
- **World:** terrain, forests and grass, oceans and rivers, and one weather that drives rain, snow, sand, wind and wet ground, with fog, beams and caves. A generated benchmark zone draws them all; the game so far uses few of them.
- **Iteration:** hot reload, and live link to any device: content, materials, time-of-day keys, cvars and shaders change in the running app. A debug overlay, an editor for zones, timelines, effects, looks and animation graphs, a Blender add-on, and playtest builds that bring back marked moments as replays.
- **Proof:** more than 700 golden scenes compared on three GPU backends and 52 replays, on every pull request; release packages for all five platforms, built nightly.

## Quick start

You need `rustup` (the toolchain is pinned), CMake and Ninja; Xcode for Apple platforms and the Android SDK for Android. [Getting started](docs/getting-started.md) has the details.

```bash
git clone https://github.com/nameless525/sapphire.git && cd sapphire
cargo xtask run --platform desktop --release --app game_app    # play the Lantern Ward
cargo xtask run --platform desktop --release -- --look-dev hero  # the look-dev stage
```

`--platform macos`, `ios-sim` and `android` run the same apps as a macOS bundle, on the iOS Simulator and on Android. For the sandbox's debug overlay, hot reload and live link, use `cargo xtask run --platform desktop --features dev -- --debug-overlay=all`.

## Architecture

Sapphire is 73 crates in strict layers, which `cargo xtask check-layers` enforces: a crate depends only on the layers below it, and the shipping game never links the development tools.

<p align="center"><img src="docs/media/architecture.svg" alt="The crate layers: L6 the game and its apps, L5 the stage, L4 the framework, L3 the subsystems, L2 the services, L1 the platform and L0 the foundation, with the tools and the development-only crates beside them" width="100%"></p>

Each frame, the fixed step advances the simulation, then resolves everything the renderer needs into a `FramePacket`; the renderer never reads the world directly. [Architecture](docs/architecture.md) walks through the frame, the content pipeline and the test pyramid.

## Status

**Sapphire 0.3.0** is the third release: the milestones below, all built ([changelog](CHANGELOG.md)). Three of M6's fifteen exit tests were not met in full, and what M6 left open moved to M7. It runs on macOS, the iOS Simulator and the Android emulator, and it has run on one Android phone, a Galaxy S10e. Windows and Linux build, pass their tests and render the golden images in CI. Nobody has playtested it yet, and what only more devices, a store account or a person can prove is still owed.

| Milestone | What it built |
|---|---|
| **M1** Data path | The asset pipeline and runtime, the renderer and the anime look, hot reload, live link and golden images |
| **M2** Combat slice | Animation, physics, the combat core, the camera director, enemy AI, audio, VFX, touch controls and the timeline editor |
| **M3** World and tools | Zones, navigation, the sequencer and dialogue, Luau, UI and menus, saves, localization and the editor's documents: the Lantern Ward |
| **M4** Ship readiness | Pipeline warm-up, signed patches, quality tiers and heat, crash symbols, accessibility, store packages and playtests |
| **M5** Fidelity at scale | A generated benchmark at the content budgets; draw lists, instancing, culling and levels of detail; texture streaming inside a hard pool; reflection probes, wet streets, effect meshes, decals and depth of field; playable kinds, chain cloth, faces and a crowd |
| **M6** Performance and production | A measured frame with headroom in the fight; the editor and an artist's pipeline; terrain, foliage, water, weather, fog and particles; animation graphs, traversal and ragdolls; a mix, rooms and voice languages |

The spec's [milestones](docs/engine-spec.md#10-milestones) have each one's exit tests and results. M7 is next: [its plan](docs/m7/README.md) says what it builds, and [its handoff](docs/m7-handoff.md) where things stand.

## Documentation

| | |
|---|---|
| [Getting started](docs/getting-started.md) | Build and run on every platform, the sandbox's controls, the debug overlay, hot reload, captures and goldens |
| [AGENTS.md](AGENTS.md) | The fast orientation for AI agents and new contributors: the map, the rules, the checks |
| [Architecture](docs/architecture.md) | How the crates, the frame and the content pipeline fit together |
| [Docs index](docs/README.md) | Every document, and when to read it |
| [Engine spec](docs/engine-spec.md) | What gets built and how, module by module, with each one's "As built" notes |
| [Changelog](CHANGELOG.md) | What each release holds |
| [Conventions](docs/conventions.md) · [Iteration](docs/development-iteration.md) | How the code reads, and the smallest useful check for each kind of change |

## License

Sapphire is licensed under the [MIT License](LICENSE). Third-party content in [content/third_party/](content/third_party/) keeps its own licenses (CC0, the SIL Open Font License and the VRM Public License 1.0); each folder's `SOURCE.md` gives its author, source and terms. So does [third_party/](third_party/), which holds code under the MIT License, or under it or Apache-2.0, with changes.
