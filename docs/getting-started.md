# Getting started

How to build Sapphire, run its apps on every platform, and use the tools it gives you while they run. For the code's layout and rules, start at [AGENTS.md](../AGENTS.md); for how it fits together, [architecture.md](architecture.md).

- [Requirements](#requirements)
- [Run it](#run-it)
- [Sandbox controls](#sandbox-controls)
- [Debug overlay](#debug-overlay)
- [Hot reload and live link](#hot-reload-and-live-link)
- [Without a window](#without-a-window)
- [Golden images](#golden-images)
- [Replays](#replays)
- [Packages, playtests and patches](#packages-playtests-and-patches)
- [Everyday commands](#everyday-commands)
- [Troubleshooting](#troubleshooting)

## Requirements

| For | Install |
|---|---|
| Everything | `rustup`. The toolchain (Rust 1.99) and every target are pinned in `rust-toolchain.toml` and install themselves. CMake and Ninja build SDL3 from source. |
| macOS and iOS | Xcode 26 or newer, and an iOS Simulator runtime (`xcodebuild -downloadPlatform iOS`). |
| Android | Build on macOS or Linux for `arm64-v8a`. Install JDK 17 (set `JAVA_HOME` for Gradle) and the Android SDK (set `ANDROID_HOME`, default `~/Library/Android/sdk`) with NDK r28 or newer, `platforms;android-36`, `build-tools;36.0.0` and `platform-tools`. |
| Linux | SDL3 needs X11, Wayland, xkbcommon and udev development headers. On Ubuntu also install `build-essential pkg-config libasound2-dev`. Both desktop apps link the ALSA backend even for silent captures. CI's Ubuntu package list, `SDL3_LINUX_DEPS` in [ci.yml](../.github/workflows/ci.yml), includes additional SDL features. |
| Local CI script tests | Python 3.11 or newer for `tomllib` and `TestCase.enterContext`. Run `python3 .github/scripts/run_tests.py -v` from the repository root. |

On Android, either connect an ARM64 phone with USB debugging enabled and check that `adb devices` lists it as `device`, or create an emulator. A connected phone needs no emulator packages.

The emulator used for [macOS checks on Apple silicon](m6-exit-run.md) is the ARM64 AVD named `sapphire_api36`. With the SDK command-line tools and emulator directory on your path, install its image and create it once on a compatible host.

```bash
sdkmanager "emulator" "system-images;android-36;google_apis;arm64-v8a"
avdmanager create avd --name sapphire_api36 --device pixel_8 --package "system-images;android-36;google_apis;arm64-v8a"
emulator -list-avds
```

Check that the list includes `sapphire_api36`. With no device connected, the Android launcher boots it for you.

## Run it

`cargo xtask run` cooks the content, builds the app, packages it where the platform needs that, launches it and streams its log to your terminal:

```bash
cargo xtask run --platform desktop                  # Windows, Linux or macOS, in place
cargo xtask run --platform macos                    # the signed .app bundle
cargo xtask run --platform ios-sim                  # the iOS Simulator, booted headless if none is
cargo xtask run --platform android                  # the connected phone, or the sapphire_api36 emulator
```

The launcher defaults to `sapphire_sandbox`. Put launcher options before `--` and the selected app's arguments after it. Use `--release` for an optimized build, `--incremental` on desktop or macOS for an optimized build without LTO, and `--dry-run` to build and package while printing the launch command.

**Sandbox.** This example shows the look-dev town, opens the developer panels and exits after 600 presented frames. The sandbox's `dev` feature adds the debug overlay, hot reload and live link.

```bash
cargo xtask run --platform desktop --features dev -- --look-dev hero --frames 600 --debug-overlay=all
```

Run `cargo run -p sapphire_sandbox -- --help` for common arguments or `cargo doc -p sapphire_sandbox --open` for the crate's Arguments section.

**Game.** `--app game_app` runs the Lantern Ward, with a title screen, a hub, three fights, cutscenes and a boss in English and Japanese. The first command opens the game. The second runs an offscreen capture for 600 ticks. See the [game's options](../game/game_app/src/options.rs) for its arguments, including its own `dev` options. Both apps accept `--version` to print the build version and exit.

```bash
cargo xtask run --platform desktop --app game_app --release
cargo xtask run --platform desktop --app game_app --release -- --new-game --capture ward.png --ticks 600
```

- **On each platform:**
  - **desktop** runs the build against `target/content/desktop/`. `cargo xtask bundle --platform desktop` makes a self-contained directory to copy to another machine.
  - **macos** builds and signs `target/macos/<Name>.app`, which reads its bundled content as a player's copy does. A `dev` build reads `target/content/desktop/`, so a recook reaches it while it runs.
  - **ios-sim** boots a simulator headless; `--show` also opens Simulator.app.
  - **android** boots the AVD headless with `-gpu host` for hardware Vulkan, and returns when the app exits.

## Visible platform check

Run the windowed sandbox with `--platform-smoke --frames 1800` on each device. For example,
`cargo xtask run --platform desktop -- --platform-smoke --frames 1800`. Mobile CI builds the same
sandbox entry point. Use an attached display or the device screen for this check.

1. Wait for blue. Tap or left-click once and check that the screen turns white.
2. Send the app to the background and return to it. On desktop, minimize and restore its window.
3. Wait for red. Tap or left-click once and check that the screen turns green.
4. Let the frame limit finish the run. Require the four colors on screen in order, a
   `platform smoke presented` log at `Finished`, and a successful native exit. On Android check
   `main returned status=0`. A successful launch or a log alone can't rule out a frozen display.

The separate `sapphire_platform` example logs raw events and window handles without drawing.

## Sandbox controls

| Input | Action |
|---|---|
| Drag (mouse or finger), arrow keys, right stick | Orbit |
| Wheel, pinch, triggers | Zoom |
| `Space`, gamepad South or a double tap | World slow motion |
| `H`, gamepad East or a long press | Hitstop |
| `P`, `Backspace`, gamepad Start or Back, or Android's Back | Pause: the simulation stops; the overlay, hot reload and live link don't |
| `P`, `Esc`, gamepad Start or East, or a tap, while paused | Resume |
| Android's Back, gamepad Back or `Backspace`, while paused | Leave |
| `Esc` (desktop) | Quit |
| `` ` `` (below `Esc`), or two fingers held still for a second | Show or hide the debug overlay (`dev` builds) |

The bindings are documents: [`apps/sapphire_sandbox/default_bindings.ron`](../apps/sapphire_sandbox/default_bindings.ron), over combat's own in [`crates/sapphire_controls/combat_bindings.ron`](../crates/sapphire_controls/combat_bindings.ron). `--combat-input` leaves combat's alone: every verb on the pad and the keyboard. The game's controls are remappable in its settings.

## Debug overlay

Sandbox `dev` builds add the overlay (`sapphire_debug`, egui). It has these panels:

- **stats:** frame time and CPU stages against the spec's budgets.
- **graph:** the frame graph pass by pass, with GPU timings.
- **time:** pause, step one tick, speed.
- **day:** scrubs the time of day.
- **effects:** the screen effects.
- **combat:** the fight's state.
- **counts:** the benchmark's count rows for the frame, grouped, each against its spec §3.4 budget on the tier where it has one (the main view's draw calls, lights, the texture pool), past it in the warning color. Only the benchmark measures and shows frame-thread loads.
- **console:** `list` shows every cvar, `<name> <value>` sets one, Tab completes names.
- **cvars:** every cvar.

Shipping builds leave it out entirely.

```bash
cargo xtask run --platform macos --features dev -- --debug-overlay=all
```

It works in offscreen captures too:

```bash
cargo xtask run --platform desktop --features dev -- --capture overlay.png --size 1280x720 --debug-overlay=all
```

The renderer's debug views draw over the frame in any build, with a legend bar in the corner (`--debug-view <name>`, or the `r.debug_view` cvar): `wireframe`, `overdraw`, `lights` (the light list per pixel), `material-ids`, `ramp-rows` and `outline-widths` for anime character shading, and the scale views, which color each instance by what the frame did with it at scale: `levels` (the level of detail it drew at), `textures` (its material's worst streamed texture against the level wanted), `culling` (which views drew it, or which test culled it) and `runs` (the instanced run a shadow view drew it in), and the water views, `water-depth`, `water-shore` and `water-flow` (each body of water's bed depth, distance from the shore and current, with arrows along it, as its cooked info texture holds them). The scale views draw what the main view culled too, striped, and `--debug-cull-from <x>,<y>,<z>,<yaw>,<pitch>` (degrees) culls from that pose in the camera's place, so a capture shows from outside what the pose's view leaves out:

```bash
cargo xtask run --platform desktop -- --capture levels.png --zone lantern_ward --debug-view levels
```

## Hot reload and live link

`dev` builds take edits while they run, with no restart.

**Hot reload (desktop)** watches the cooked packs, the renderer's WGSL, and the time-of-day, light rig and screen effect documents:

- a saved document shows within a few tenths of a second;
- a saved shader builds its pipelines off the frame thread and swaps them in;
- after `cargo xtask content`, the assets that changed swap in behind their handles; `cargo xtask content --watch` cooks on every save, so a saved source shows with no command in between (with `link watch` below, on a device too).

**Live link (any platform)** takes the same edits from the desktop over TCP, on 127.0.0.1:7811 by default in the window and `--offscreen` (a capture or a bench listens only where `--live-link` says). Use `iproxy` for an iPhone, and `adb reverse` or `adb forward` for Android. Build the app and the tool from the same commit: different versions of the protocol refuse each other.

```bash
cargo xtask link status                                   # what the app runs, its assets and their generations
cargo xtask link push target/content/mobile/shared.spack  # sends only the assets that changed
cargo xtask link push crates/sapphire_world/default_day.ron crates/sapphire_render/shaders/post.wgsl
cargo xtask link cvar post.filter_strength 0.5
cargo xtask link capture frame.png                        # the next frame the app draws
cargo xtask link watch                                    # push whatever changes, until stopped
```

[m1-exit-run.md](m1-exit-run.md) walks through both on the desktop, the simulators and phones.

## Without a window

The sandbox has offscreen modes that never open a window or take focus, so they're safe on a machine someone is using:

| Mode | What it does |
|---|---|
| `--capture <png> [--capture-ticks N] [--capture-frames F]` | Simulates N fixed ticks, draws F frames (TAA builds its history over several) and writes the last. The golden images run on it. With `--capture-every E` it also writes a sequence (below). |
| `--bench <frames>` | Runs the per-frame CPU path that many times, and logs CPU time and allocations per frame. |
| `--offscreen` (`dev` builds) | Draws at 60 frames a second until stopped, with hot reload and live link: what a phone runs, without a window. |

They render at `--size WxH` (1920x1080 by default). `--tier` picks a quality tier (`desktop-high`, `desktop-low`, `mobile-high`, `mobile-low`), `--time-of-day <hours>` sets the hour and `--day-length <seconds>` runs the day.

```bash
cargo xtask run --platform desktop --release -- --look-dev hero --time-of-day 18 --tier desktop-high --capture-ticks 90 --capture-frames 32 --capture hero.png --size 2560x1440
```

To judge motion (shimmer, ghosting, pops), `--capture-every <ticks>` also writes one frame in `<ticks>` beside the PNG, as `<name>-NNNNN.png`, numbered by tick. `--capture-frames` says how many frames play, at the tier's own rate: a tick apart at 60 frames a second, two on Mobile-Low, which runs at 30. `--capture-step` picks another, and `<ticks>` must be a multiple of it. This writes a fight's first ten seconds at ten frames a second, the last the same frame as `fight.png`:

```bash
cargo xtask run --platform desktop --release -- --capture fight.png --size 1280x720 --capture-ticks 600 --capture-frames 600 --capture-every 6 --arena --replay tests/replays/arena-fight-won.sreplay --cues --blade on --tier desktop-high
```

What a sequence shows and doesn't:

- **Streaming:** a zone's streaming settles between frames, so nothing comes in late, as it can on a slow disk. A place still appears whole, in one tick, as it comes within the tier's reach: that pop is the game's. Textures are whole from the first frame, as in every capture, unless `--texture-streaming on`.
- **Two runs:** with `--aa msaa` they match byte for byte. With TAA they can differ: on Metal by a code value in a few pixels, and by more through a zone trip.
- **A folder in use:** it stops rather than mix with another sequence's frames of the same name, and never deletes any. A run that stops partway leaves the frames it had written.

It isn't for `--game` or `--draw-every`, and a replay that travels between zones needs `--capture-through-trips`.

```bash
cargo xtask run --platform desktop --release -- --bench 600
```

On a phone, use `xcrun simctl io booted screenshot <png>` on the iOS Simulator, or `adb exec-out screencap -p > <png>` on Android. `cargo xtask link capture <png>` works with a `dev` build on any device.

## Golden images

`cargo xtask golden` renders the golden scenes in [`tests/golden/scenes.ron`](../tests/golden/scenes.ron) with `--capture`, and compares each with its reference `tests/golden/<scene>.<family>.png` using FLIP.

- **Families:**
  - `metal`: any Apple GPU;
  - `vulkan-lavapipe`: Linux CI, in 14 shards;
  - `dx12-warp`: Windows CI, in 22 shards.

  Every pull request runs all three.
- **Gates:** the mean error, the 99th-percentile error and the worst 16×16 tile's mean error, not the maximum, because hard two-tone edges flip whole pixels between backends. Spec §9 has the numbers.
- **One scene:** `--scene <name>`. **A shard:** `--shard <index>/<count>`.
- **The cook a scene draws:** the desktop's, a phone tier's scene too, unless its row says `cook: mobile` (the `cook-` scenes). Those draw what a phone ships, whose ASTC textures only Metal samples here: the run cooks it only when it draws one, and the other two families leave them out and say so. A look change on terrain, water or foliage is judged on both cooks.
- **On failure:** `target/golden/` gets the capture (`.actual.png`) and a FLIP error map (`.diff.png`). CI uploads the folder for 7 days.
- **A new scene or an intended change:**
  1. A scene is a row in `scenes.ron`.
  2. `cargo xtask golden --update --scene <name>` writes this machine's family.
  3. The other families' images come from the CI run's artifacts. A passing run has them too, with each scene's time in `timings.json`, and that time becomes the row's `ci_seconds`.

## Replays

The simulation is deterministic. A replay (`tests/replays/*.sreplay`, each with its checksums in `checksums.aarch64.txt` and `checksums.x86_64.txt` beside them) records a fight's or a zone's input, and holds the state's checksums tick by tick.

```bash
cargo xtask replay                      # every replay; no GPU needed
cargo xtask replay --replay arena-boss  # one
cargo xtask replay --list               # scenarios, scripts and replays
```

A failure names the first tick that differs. When a change moves the simulation on purpose:

1. `cargo xtask replay --update` rewrites this machine's checksums.
2. Take x86-64's from CI's `replay-checksums-*` artifacts.

[development-iteration.md](development-iteration.md) has how to record a new replay.

## Packages, playtests and patches

| Command | Makes |
|---|---|
| `cargo xtask package --platform <platform>` | The game's store package under `target/package/`: the shipping profile, the platform's cook, the identity in `platform/identity.toml` and the icon in [`platform/icon/`](../platform/icon/), signed ad hoc and checked offline, with its symbols beside it. |
| `cargo xtask playtest --platform <platform>` | A playtest build that keeps a session's runs and marks for [the playtest procedure](playtest.md); `--crash-capture` makes the QA build that keeps crash reports too. |
| `cargo xtask check-fused <executable> --symbols <its symbols>` | An `llvm-objdump`: Xcode's, or `rustup component add llvm-tools`. It fails if anything in the linked code rounds a product and a sum once that `xtask/fused.toml` doesn't allow. `package` runs it on what it makes, and `--runners` links the replay runner and checks that. `sapphire_symbols`' tests need one too. |
| `cargo xtask check-shipped <artifact>` | Nothing: it fails if a built app, package, APK or AAB holds what no store build may: the engine's own crash capture, Luau's compiler, a script's source and, in a phone's, generated code, io_uring or a console's SDK. `package` runs it on what it makes. |
| `cargo xtask patch …` | Signed content releases and patches; a game patches itself by downloading only the blocks that changed (`cargo xtask help` lists the subcommands). |

The store checklists are in [`docs/store/`](store/), and what a first upload still needs is in [m5-handoff.md](m5-handoff.md), "Before a first upload", with what came after it in [m6-handoff.md](m6-handoff.md#stores-and-the-first-upload), "Stores and the first upload".

## Everyday commands

```bash
cargo test-fast                                           # unit and integration tests, no doctests: the inner loop
                                                          # (off a Mac, first `rustup component add llvm-tools`)
cargo test --workspace --locked                           # what CI runs
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask check-layers                                  # crate layering, xtask/layers.toml
cargo xtask check-wgsl                                    # M7's shader rules; check-wgsl-const for a half fma naga folds
cargo deny check
cargo xtask content --cook desktop                        # cook content/ into target/content/
cargo xtask content-check                                 # what's wrong with content/, by document and field
cargo xtask bench-content --preset ci                     # generate and cook the benchmark into target/bench/
cargo run -p sapphire_pipeline --profile tools -- gen-plant <spec> --out content/plants  # a tree or ground cover from its spec
cargo xtask bundle --platform android --release
```

- **`cargo xtask content`** cooks through a content cache. Only assets whose source, `.meta` sidecar, importer or cooker version changed are cooked again.
- **Sidecars:** the first cook of a new source asset creates its sidecar, which holds the asset's ID. Commit it with the source.
- **CI** runs xtask as `cargo --locked xtask --locked …`, so a build that would change `Cargo.lock`, or a source without a committed sidecar, fails.
- **`cargo xtask content-check [<file>...]`** prints everything wrong with `content/` by document and field, as the editor's Problems pane lists it: each document's parse failure or rules, the content rules of `sapphire_pipeline check`, and a cook's refusal. Its cook goes to `target/content-check/`, never `target/content/`. It fails on any problem; files it's given must be files under `content/`.
- **`sapphire_pipeline gen-plant <spec> --out <dir>`** writes one plant's model, atlas, materials and sidecars from its species' spec (`.tree.ron` or `.cover.ron`) and prints the IDs a foliage document names. [how-to-add.md](how-to-add.md)'s "A plant" and "A forest" go from there to a wood in a zone.
- **The smallest useful check** for each kind of edit is in [development-iteration.md](development-iteration.md).

### Checking content before a commit

`.githooks/content-check` is a pre-commit hook that runs `cargo xtask content-check` when a commit stages anything under `content/`, a deletion included, and refuses the commit if any document of the tree has a problem. Nothing installs it; turn it on in your own clone if you want it:

```bash
git config sapphire.contentCheck true                     # if your clone runs .githooks/ (the privacy hooks)
ln -s "$PWD/.githooks/content-check" "$(git rev-parse --git-path hooks)/pre-commit"  # if it doesn't, and has none
```

It checks the working tree's copies of the commit's documents, which are what's staged unless only part of a file is, and says so when the check itself couldn't run (a build that fails). Its first run cooks the whole tree into its own cache, which takes a while. `git commit --no-verify` skips it.

### Merging documents

`.gitattributes` names a merge driver for every kind of document the editor opens (moves, graphs, cues, effects, timelines, screens, zones, materials, ramps, prefabs, encounters, dialogues, days, light rigs, colliders, foliage and cue tables). It merges the two sides by property path: entries go by their ID or name, so two branches that each add a placement, or edit two fields of one move, merge cleanly; our comments and layout stay as they were, and theirs come with what they changed. Where both sides set one value apart, the value is marked as git marks a conflict (`<<<<<<< ours: moves["light_1"].startup`, the base after `|||||||`, theirs after `=======`), and the file doesn't read until you keep one side's lines and delete the rest. Sides at different versions of a document, or a file it has no model for, merge by lines, and it says so. Nothing turns it on; build it once, then run the one line in your clone:

```bash
cargo build -p sapphire_document --profile tools --locked
git config merge.sapphire-document.driver 'b=target/tools/sapphire_document; if [ -x "$b" ]; then "$b" merge %O %A %B -o %A --name %P; else git merge-file --diff3 -L ours -L base -L theirs %A %O %B; fi'
```

Git runs the line from the root of the checkout it merges in, during a merge, rebase or cherry-pick. The config is the clone's, so every worktree of it has the line, and each looks for its own `target/tools/sapphire_document`: where that isn't built (a fresh worktree, after `cargo clean`, or with `CARGO_TARGET_DIR` set, which moves the build elsewhere), the line falls back to git's own merge by lines, conflicts marked. Without the line, git merges these files by lines, as before. Rebuild after pulling a change to a document format; an older build merges a newer document by lines, since it can't read it.

What to know when resolving:

- **The labels are always `ours` and `theirs`,** as the driver can't tell a merge from a rebase. In a rebase, `ours` is the branch you rebase onto and `theirs` the commit being replayed, the reverse of a merge.
- **The markers are seven characters,** whatever `conflict-marker-size` says. In a criss-cross merge, git merges the two bases with the same driver first; set `git config merge.sapphire-document.recursive text` to have git merge those by lines itself.
- **A conflict with no markers:** where a merge by lines comes out clean but doesn't read as the document the base did (a byte that isn't UTF-8, a value one side broke, a material whose family one side changed), git stops with the file merged but unmarked, and the driver's message names the conflict on the whole document and why. Fix the file until it reads, or take one side whole (`git checkout --ours <file>` or `--theirs`), then `git add` it.
- **A marker inside a multi-line string or a `/* */` comment** (only a merge by lines puts one there) reads as part of it, so the file may still parse: git still stops the merge, but look for `<<<<<<<` before you `git add`. Elsewhere a marker stops the file reading, and the editor and `content-check` name it as an unresolved merge conflict, at the value its label names.

## Troubleshooting

- **SDL fails to configure on macOS with "unknown architecture arm64e.x1-macos".** The Command Line Tools SDK is newer than the active Xcode's linker. `cargo xtask` sets `SDKROOT` itself; for a plain `cargo` build, run this first:

  ```bash
  export SDKROOT=$(xcrun --sdk macosx --show-sdk-path)
  ```

- **`cargo xtask bundle` reports a minimum OS that doesn't match Info.plist.** The deployment targets in `.cargo/config.toml` (macOS 14.0, iOS 26.0) and `platform/{macos,ios}/Info.plist` have drifted apart. Change them together, then clean SDL, which doesn't rebuild on its own: `cargo clean -p sdl3-sys` for the Mac's debug build, with `--target aarch64-apple-ios` or `--target aarch64-apple-ios-sim` for iOS, and again with `--release` or `--profile shipping` for those builds.
- **SDL for Android still targets the old API level or NDK.** Run `cargo clean -p sdl3-sys --target aarch64-linux-android`.
- **A package fails because `sdl3-src` fuses.** SDL was built before its flags changed, and doesn't rebuild for them. Run `cargo clean -p sdl3-sys --profile shipping` (for a phone, with its `--target`).
- **`cargo xtask run --platform android` says the AVD is locked.** An emulator for `sapphire_api36` is starting, or still running without reaching adb. If none is running, delete the lock file the message names.
- **The macOS window logs `skipping frames reason=Occluded`.** The window isn't visible, perhaps on another Space. The loop idles at 30 Hz until it is.
