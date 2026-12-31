//! Build automation for the Sapphire workspace (spec §7.4), run as `cargo xtask <command>`.
//!
//! Owns layer checking, content cooking, and building, bundling and launching the apps
//! (`--app`, the sandbox by default) per platform. Asset processing itself lives in `sapphire_pipeline`, which xtask runs
//! as a process, and golden-image tests (`golden`), which compare sandbox captures with
//! per-backend references; live link's desktop tool (`link`) and the replay runner (`replay`) run
//! as processes too. `package` builds the game for a store: the shipping profile, one version and build
//! number, one identity and the project's icon, staged for each store's own package; `symbolicate` reads its
//! crashes back with the symbols kept beside it, `check-shipped` refuses a built artifact that holds what no
//! store build may (M7 ED13), `symbols` writes their whole Breakpad store, and
//! `store-shots` draws the stores' screenshots by the goldens' road. `patch` serves a release from this
//! machine and runs Exit test 2's lane (M4 P4), `bench-scale` runs the benches at scale (M5 Z1), and
//! `phone-session` takes every reading M6 owes a phone on one device (M6 X3).

mod baked;
mod bench;
mod bench_scale;
mod check_wgsl;
mod cli;
mod content;
mod counts;
mod editor;
mod golden;
mod golden_android;
mod handoff;
mod layers;
mod link;
#[path = "../../tools/os_litter.rs"]
mod os_litter;
mod patch;
mod phone_session;
mod platforms;
mod playtest;
mod release;
mod replay;
mod script_api;
mod script_free;
mod store_shots;
mod test_parallel;
#[cfg(all(test, unix))]
mod test_program;
#[cfg(test)]
mod test_repo;
mod version;
mod workspace;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, bail};

use crate::content::Cook;
use crate::platforms::{App, Options, PackageTarget, Platform, SANDBOX};

const USAGE: &str = "\
Usage: cargo xtask [--locked] <command> [options]

Commands:
  check-layers
      Check crate layering against xtask/layers.toml (spec §4.1, rules R1 and R8), that solvers never
      meet, what the crates that name many name, and how long the longest files are.
  check-wgsl
      Hold every program the renderer builds, in each variant, to M7's rules W-01 to W-06, and print each
      break by program, file and line: one exit from a fragment entry point, no new `override`, no new
      storage texture on the phone tiers, workgroups and values between the stages within every device's
      limits, `f16` only in a program built in half. Runs those tests of sapphire_render, as CI's Test job does.
  check-wgsl-const
      Check that no program built in half leaves an `fma` for naga to fold, which rounds an `f16` one twice.
  verify-m6-handoff --tag v0.3.0
      Hold this checkout to what M7 takes from M6 (docs/m7/designs/m7-plan.md#m6-handoff): the release
      tag and what stood in it, read from Git's objects against xtask/m6_0_3_0_contract.lock, and the
      versions here of the formats it lists, which are M6's or the ones M7 reserved. Run it as
      `cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0`. It prints a receipt, or every
      problem at once.
  test-parallel
      Build test-fast and run native test binaries in parallel across packages, serially within
      each package. Runs executables directly. Use test-fast for target runners or test filters.
  content [--cook desktop|mobile|editor] [--report] [--cache-max <size>] [--watch]
      Generate missing sample sources under content/, then cook content/ into
      target/content/loose/<cook>/ and pack it into target/content/<cook>/ (default cook:
      desktop). Only assets whose inputs changed are cooked or compressed again (cache:
      target/content/cache/). Sources without a .meta sidecar get one, to commit with them.
      `editor` is the desktop cook with what only an editor reads (each zone's shapes), in
      target/content/editor/, which no app ships.
      --report prints how long each phase of the pipeline's cook took, and its slowest stages and
      assets (M6 C12), which no file it writes holds, and what keying hashed and the cache answered.
      --cache-max prunes the cache to <size> (bytes, or 500M, 10G) after the cook, least recently
      used first, never what the cook used (M6 C11).
      --watch then cooks again each time a file in content/ changes, until interrupted (M6 C4): a
      running dev app's hot reload remounts the packs that rewrites, and `link watch` pushes them
      to a device reading the cook. A cook that fails is printed and the watch goes on.
  content-check [--cook desktop|mobile] [<file>...]
      Print everything wrong with content/ by document and field, as the editor's problems pane
      lists it (M6 T6): each document of a kind the editor opens, the content rules (`sapphire_pipeline
      check`) and a cook (default: desktop) into target/content-check/, which no app reads, with a cache
      of its own. Named files must exist under content/. All documents are checked together since one
      can break another. The opt-in pre-commit hook checks the working tree, including unstaged edits.
  bench-content [--preset ci|budget|double] [--cook desktop|mobile] [--with-content]
      Generate the benchmark's sources from the documents in bench/ at a preset's scale into
      target/bench/<preset>/sources/ (the phones' into sources-mobile/, their district's cells
      drawing four materials where the desktop's draw sixteen), then cook them into
      target/bench/<preset>/loose/<cook>/ and pack them into target/bench/<preset>/<cook>/
      (defaults: ci, desktop; cache: target/bench/cache/). `ci` is small, for CI; `budget` is the shipped game's load, gigabytes
      of 2K texture sets: check the disk first; `double` is the budget at twice the texture pool.
      Past `ci` it also makes the kinds part (M5 C12b): content/ linked into
      target/bench/<preset>/kinds/source/ with the figures bench/kinds.ron names made again at the
      preset's rows from tools/figures/ under the same IDs, cooked into
      target/bench/<preset>/kinds/<cook>/ through content's cache. Nothing it writes is committed
      or shipped. --with-content puts the content beside the district with a release manifest
      naming both, which a shipping sandbox mounts: for `ci` content/'s cook, in
      target/bench/ci/with-content/<cook>/, what `golden` (desktop) and `counts` (both) draw and
      what CI's golden jobs bundle; past `ci` the kinds part's cook, in target/bench/<preset>/with-content/<cook>/,
      the one root a run at that preset mounts (the district, the arena's party-three-kinds fight).
  release --cook desktop|mobile --out <dir> --release-version <n> --expires <YYYY-MM-DD>
      --min-build <n> [--next-keys <hex>[,<hex>...]] [--patch-from <manifest>]
      Cook, then sign the cook's release with the keys in SAPPHIRE_RELEASE_KEY (each a 32-byte
      ed25519 seed in hex, comma-separated; only the maintainer has them) and lay it out in <dir>
      for a static host: packs/ and files/ by hash, manifests/<n>.smanifest and .arch (the
      architecture it was cooked on), and release.smanifest, written last and copied to a host
      last. <n> must be higher than <dir>'s current release's. With --patch-from, the release is
      a patch of the one that signed manifest is: refused, naming the file, if it changes anything
      the simulation reads, and unless an install of the earlier release would take it. It prints
      what an install of the earlier release would fetch, by asset kind with each one's share of
      the cook, and warns when that's over 5% of the cook or the two releases were cooked on
      different architectures. Nothing is uploaded.
  release-key new <file>
      Write a new release key to <file>, which mustn't be there: an ed25519 seed from the OS's
      generator, in hex, readable only by its owner, as SAPPHIRE_RELEASE_KEY takes it
      (SAPPHIRE_RELEASE_KEY=$(cat <file>)). Prints its public half as platform/patch.toml's
      release-keys takes it. The key is the maintainer's: keep <file> offline, never in the
      repository.
  release-key public <file>
      Print the public half of the release key in <file>, as platform/patch.toml's release-keys
      takes it (--next-keys takes the quoted digits). The seed is never printed.
  patch serve <dir> [--port <n>] [--stop-on-eof]
      Serve a release directory laid out by `release` at http://127.0.0.1:<n>/ (default 8475):
      GET with byte ranges, kept alive, each request and its bytes printed. The iOS Simulator
      reaches it there, the Android emulator after `adb reverse tcp:<n> tcp:<n>`, and a dev
      build of the game with `--update-host http://127.0.0.1:<n>/` (M4 P4). With --stop-on-eof,
      finish logging replies and exit when the launcher closes standard input.
  patch rehearse [--out <dir>]
      Exit test 2's lane (M4 P4): cook release 1 and, with one screen's edit, release 2 as its
      patch, both signed with the test key's public seed; then the game (dev, no window) patches
      from release 1 in its boot, stands on release 2 again at its next launch, refuses a release
      signed by a key it doesn't trust, and resumes a download killed mid-block. Fails unless
      each draws what it should; the bytes each fetched go to <dir>/report.txt (default
      target/patch-screen/).
  patch sizes <name>=<content dir>... [--cook desktop|mobile] [--out <dir>]
      What a player downloads for each edit (M4 Z1): release 1 of the workspace's cook, then each
      named copy of content/ cooked as release 2, a patch of it, which the game (dev, no window)
      installed with release 1 fetches in its boot. Each edit's bytes by kind (manifest, tables,
      blocks, files) and share of the cook go to <dir>/report.txt (default target/patch-sizes/).
  bundle --platform <platform> [--app <package>] [--release | --incremental] [--features <list>]
      [--exe <path>] [--identity <name> --profile <file>]
      Cook, build and assemble the app for <platform> under target/<platform>/, by the
      bundle-name in its Cargo.toml (<Name>, SapphireSandbox for the sandbox):
        desktop   <Name>/ with the executable and content/ (any host)
        macos     <Name>.app, ad-hoc signed
        ios-sim   <Name>.app for the simulator, ad-hoc signed
        ios       <Name>.app for devices, signed with --identity and --profile
                  (ad hoc without them, which no device installs)
        android   <Name>.apk, debug-signed (Gradle)
  run --platform <platform> [--app <package>] [--release | --incremental] [--features <list>]
      [--exe <path>] [--dry-run] [--show] [--identity <name> --profile <file> --device <name>]
      [-- <app args>]
      Cook, build and launch, with the app's output streamed here:
        desktop   runs the build in place with SAPPHIRE_CONTENT_DIR set (any host)
        macos     bundles, then runs the executable inside the .app
        ios-sim   bundles, boots a simulator headless if none is booted, installs and
                  launches with the console attached
        ios       bundles and signs, installs on --device and launches it there with
                  the console attached (devicectl, Xcode 15+)
        android   bundles, uses the connected device or boots the sapphire_api36
                  emulator headless, installs, launches and streams the app's logcat
                  until it exits
  package --platform <platform> [--out <dir>] [--dev]
      [--release-version <n> --expires <YYYY-MM-DD> --min-build <n> [--next-keys <hex>[,<hex>...]]
      [--patch-from <manifest>]]
      Build the game for a store under <dir>/<platform>/ (default target/package/): game_app in the
      shipping profile (fat LTO: minutes, and gigabytes), the platform's cook, the workspace's
      version and a build number counted from git, the identity in platform/identity.toml and
      the icon from platform/icon/icon.png, with package.json saying what it is and symbols/
      holding what the link split out:
        ios       <Name>.xcarchive: the app for devices, with actool's Assets.car, the store's
                  Info.plist keys, its privacy manifest and entitlements, signed ad hoc, and its
                  dSYM, checked offline (checks/)
        ios-sim   the same app for the Simulator, with no archive
        macos     <Name>.app with Assets.car and AppIcon.icns, signed ad hoc with the hardened
                  runtime and no entitlements, verified, read back (checks/)
        android   <Name>.aab (Gradle's bundleRelease, offline), held to release lint and checked
                  with bundletool, aapt2 and zipalign; checks/ has the local-testing APKs.
                  Signed with the upload key if SAPPHIRE_UPLOAD_KEYSTORE names it (with
                  SAPPHIRE_UPLOAD_KEYSTORE_PASSWORD, SAPPHIRE_UPLOAD_KEY_ALIAS and
                  SAPPHIRE_UPLOAD_KEY_PASSWORD), else with the debug key, which Play refuses
        windows   <Name>/ with the executable and content (a Windows host): the executable a GUI
                  program with platform/windows/game_app.manifest, the icon and VERSIONINFO
                  linked in, read back (checks/)
        linux     <Name>/ with the executable, content, icon and .desktop file (a Linux host,
                  in the Steam Linux Runtime 3.0 SDK): fails if the executable needs a library
                  or symbol version the runtime lacks (checks/)
      The build number is the count of commits on main at HEAD. Off main, with changes not
      committed or untracked files, it fails, unless --dev packages it anyway, marked dev in its
      build ID and package.json. A shallow clone always fails. Nothing is uploaded or notarized,
      and nothing but Android's upload key signs for a store. With a release's options, the
      content's release is signed as `release` signs it (SAPPHIRE_RELEASE_KEY), laid out for its
      host in release/, and the app carries the signed manifest; without them the app keeps the
      cook's unsigned one, and package.json says so.
  check-shipped <artifact>... [--must-leak <rule>[,<rule>...]]
      Read built artifacts (an executable, an .app or a package's folder, an APK or AAB, symbols),
      archives inside them included, and fail if one holds what no store build may: today the
      engine's own crash capture (crates, monitor, --crash, debug.sapphire.crash, the tombstone
      importer, exit history), Luau's compiler or a script's source (spec §5.24), and in a phone's build code made at run time, io_uring and a console's
      SDK. `package` checks what it makes this way. --must-leak is the
      check's control: it passes only if every rule named refuses the artifacts.
  check-fused <executable or library> --symbols <its .sym, dSYM, unstripped ELF or PDB>
  check-fused --runners [--target-dir <dir>]
      Read every instruction of a linked image, and fail if one that rounds a product and a sum once
      isn't allowed by xtask/fused.toml: the simulation's by function, a library's by name. The whole
      table is printed for a system whose lists nobody has made yet. Needs an llvm-objdump: Xcode's, or
      `rustup component add llvm-tools`. `package` checks what it makes this way.
      --runners links each replay runner as a package links the game, and checks those: they hold what a
      replay runs of the simulation and nothing that draws, so nothing there passes as presentation's.
      --target-dir has them built there.
  steampipe [--packages <dir>] [--all]
      Write Steam's depots as SteamPipe scripts in <dir>/steam/ (default target/package/) from the
      windows, linux and macos packages there, built from one commit: an app build, a depot build
      for each package found, and depots.txt with each depot's files and launch option. The IDs
      are platform/steam.toml's (placeholders until the maintainer's). The scripts are read back
      as SteamPipe reads them: each depot maps its package's app, and holds its launch option's
      executable. --all fails unless all three desktops are there. Nothing is uploaded: the
      maintainer runs `steamcmd +login <account> +run_app_build <app build> +quit`.
  symbolicate [--package <dir>]... [--store <dir>] <report>...
      Read crash reports offline with the symbols kept beside each package (every package under
      target/package/ unless --package names them), found by each module's debug file and ID in
      package.json: a desktop minidump (<run>.dmp), a panic report (<run>.panic-<n>.txt, iOS's
      too), an Android signal record (<run>.native.txt) or tombstone (<run>.tombstone.pb).
      Shows the reporting thread only. A minidump with no requesting thread gives a summary
      without a stack. Windows panic text needs its companion minidump for native frames.
      Prints function, file and line for resolved frames, inlined calls included, with
      the paths a shipping build remaps (/sapphire, /cargo) mapped back to this machine's.
      The .sym files it makes are kept in <dir> (default target/symbols/), a Breakpad store.
  symbols [--package <dir>]... [--store <dir>]
      Write the Breakpad .sym of every module the packages shipped (every package under
      target/package/ unless --package names them) into <dir> (default target/symbols/), from
      the symbols kept beside each: the whole store, where symbolicate writes only what a crash
      names. A .sym the store has already is kept.
  editor [<file.moves.ron>] [--link <address:port>]
      Cook, build and open the combat timeline editor. It opens a window, for a person at the
      machine; `--capture <png>` draws a frame with none (docs/development-iteration.md).
  golden [--update | --exact] [--scene <name> | --shard <index>/<count>] [--scene-timeout <seconds>]
      Render the golden scenes with the sandbox's offscreen capture (640x360, no window)
      and compare them with tests/golden/<scene>.<backend family>.png using FLIP.
      --exact adds the M6 byte checks, drawing both members of any selected pair
      and writing target/golden/exact.txt.
      Failures leave .actual.png and .diff.png files under target/golden/. A scene with
      no golden for this backend family fails in CI and is skipped locally. --update
      writes this family's goldens instead. --shard renders slice <index> of <count>
      (from 1), split by the scenes' CI times on the backend family SAPPHIRE_GPU_BACKEND
      forces; CI splits the slow backends' scenes across runners with it. A scene that says
      `cook: mobile` draws the mobile cook, which the run cooks only then and only Metal
      draws: they are all in the last shard, and another backend leaves them out. A scene still
      running after --scene-timeout (default 900) is stopped and fails. Each scene's
      output is in target/golden/<scene>.log, and their times in timings.json there.
  golden-android --device <serial> --references <dir> --out <new dir>
      Install the dev sandbox with the mobile cook on a physical Android phone. Capture face
      and terrain on Vulkan with ASTC and compare against this device's reviewed references.
      Missing coverage or references fail. The command never updates references.
  counts [--update] [--differences <file>] [--walk <name>]... [--walk-timeout <seconds>]
      CI's scale lane (M5 X4): walk the benchmark district's tour (the ci preset, cooked beside
      the content as `bench-content --with-content` does, for desktop and for mobile: the phone
      tiers read the mobile cook) with the sandbox's walk bench at each tier's settings, dusk and night, drawing every seventh frame headlessly, and compare what each
      walk counted with tests/counts/district-ci.txt. It prints one line for each row that
      moved: the walk and row, what the table holds, what the walk saw, and which way. No time
      is read. --update rewrites the table's rows for the walks run, when a count moves on
      purpose; --walk runs one walk (desktop-high-dusk, ..., mobile-low-night), more than once
      for more. --differences <file> holds each walk to the table plus a GPU family's
      differences from it (CI's lavapipe lane: tests/counts/district-ci-vulkan-lavapipe.txt).
      Every walk runs with --compute-threads 3. Walks' logs and what they counted are in
      target/counts/.
  bench-scale prepare [--preset ci|budget|double]
  bench-scale plan|run|calibrate|report [--smoke] [--probes] [--sitting <n>]
      [--counts] [--baseline <dir>] [--reference <file>]
      The benches at scale (M5 Z1): every row exit tests 1, 2, 5, 6 and 7 measure, and the packages'
      costs on and off beside exit test 3, on each tier,
      run from bench/scale.ron by sapphire_testkit scale, all under target/bench-scale/<commit>/.
      prepare cooks both cooks of content/ (past ci, with the kinds part, as bench-content does) and
      of the preset's district (the manifest's, budget: check the disk first), with its cells' levels
      and without (D6's pair), puts each content and district together, builds the release dev sandbox and records
      the crowds' replays. plan prints the sittings (each at most ten minutes, a pair's sides
      alternating), the minutes by tier and what is left. run runs the next sitting not yet done
      (--preset checks the prepared preset, --sitting <n> that one, --sittings <a>-<b> those under one hold, waiting before each for a
      load under 8, --counts the runs that read counts alone) and is resumable: a timed
      sitting only under `slot --all --load 8` on a quiet machine. report writes report.md, each
      tier's rows beside their budgets and beside --baseline's logs (B4's), a verdict for each exit
      test and tier, and fails on a failed verdict or on what is missing or differs between rounds. --smoke requests up to 200 frames at 320x180 per phase and finishes whole replay laps in
      smoke/, which proves the batch runs and parses and measures nothing. --probes plans, runs and
      reports M6's probes (M6 B9, bench/probes.ron) in place of the batch, from the same prepare, into
      probes/ (probes-smoke/ with --smoke); their report says what each run settles, not verdicts.
      report --reference bench/reference.ron (M6 B10) judges each budgeted row on the Mac Studio
      too, at its line times its factor, and reads factor not measured until B0 fills it.
      calibrate (M6 Z3), once the plan's calibrating sittings ran (each tier and kind's first, put
      first), writes logs/load-limits.ron: a load limit a tier and kind, max(8, the highest end + 2),
      to which run and report hold each unit's end and each later unit's start; without it ends warn.
      A sitting that started busy stays uncalibrated; --with <unit> adds a unit voided twice by its end.
  bench-scale device --platform ios-sim|android [--tier <name>]... [--smoke] [--dry-run]
      The manifest's runs with `devices` on the iOS Simulator or the Android emulator (M5 Z2):
      bundles the release dev sandbox with the mobile cook and the device's preset's district
      (the manifest's `devices`, ci) beside it, boots a private simulator or the headless emulator,
      installs it, walks each unit (on the tiers --tier names, or all) into logs/ beside the Mac's
      as <run>.<tier>.<device>.r<n>.log, prints the device's verdicts by counts, failing on a fail,
      and shuts the device down. Only one device may be up: run it under the device slot.
      --dry-run bundles and stops. `bench-scale launch` is its launcher, for the testkit.
  phone-session --platform ios|ios-sim|android [--device <id>] [--out <dir>] [--quick] [--dry-run]
                [--identity <name> --profile <file>]
      The phone session (M6 X3, docs/m6-exit-run.md): every reading M6 owes a phone, in order, from
      bench/phone-session.ron. Bundles the release dev sandbox with the mobile cook and the ci
      district, installs it fresh on the phone --device names (ios: signed with --identity and
      --profile) or on a private simulator or the headless emulator it boots, copies the committed
      replays there, runs B9's phone arms and X3's, the thirty-minute sittings and the windows, reads
      the device, and writes report.md: each reading with what it decides and what it feeds, those a
      simulator can't take marked so. Into target/phone-session/<commit>/<platform>[-quick]/ unless
      --out. --quick runs the arms at 200 frames and each sitting a minute. Run it under the device
      slot. `phone-session tool` is its tool, for the testkit.
  store-shots [--scene-timeout <seconds>]
      Draw the stores' screenshots into target/store-shots/<store>/<size>/<language>/, which is
      never committed: golden scenes of the game in play, by the goldens' sandbox capture, at each
      size docs/store/<store>.md's Screenshots table names (Apple's iPhones and 13-inch iPad, Play's
      phone and tablet, Steam's desktop and the Deck's 1280x800), each as that screen shows the
      menus and the HUD, in English and Japanese. Captures' logs are in target/store-shots/logs/.
  link <command> [options]
      Live link (spec §5.29): build the desktop tool and run it against a running dev build
      (`--features dev`), with this workspace's cooked content:
        status               the device's app, cook, frame time, assets and their generations
        cvar <name> <value>  set a cvar
        push [<file>...]     push packs (only the assets the device lacks are sent), RON
                             documents and WGSL sources; with no files, the packs of the
                             device's cook in target/content/<cook>/
        capture <png>        write the next frame the device draws to <png>
        watch [<doc>...]     push what changes: packs after `cargo xtask content --cook
                             <cook> [--watch]`, the renderer's WGSL sources, the default day, the
                             light rig and screen effect presets, and the RON documents named
      Each command says how long the device took to answer.
      --addr <host:port> is the device (default 127.0.0.1:7811: desktop, the iOS Simulator,
      `iproxy` and `adb forward`); --listen <host:port> waits for a device that dials, behind
      `adb reverse` (the app's `--live-link connect=<addr>`).
  playtest --platform <platform> [--features <list>] [--crash-capture] [--dry-run]
      [--identity <name> --profile <file> --device <name>] [-- <app args>]
      Build the game (game_app) for release with its `playtest` feature, which keeps a session of
      each time someone plays under the player's directory (`sessions/`), then install and launch
      it as `run` does. No store build has the feature (xtask/layers.toml).
      --crash-capture makes the QA build that also catches its own crashes (minidumps, signal
      records, tombstones, `--crash`), as a playtest's otherwise doesn't. On Android it installs
      beside the game, under the bundle ID with `.qa` added.
  playtest pull --platform <platform> [--from <dir>] [--device <id>] [--no-replay]
      [--crash-capture]
      Copy every session from the device to target/playtest/<platform>/sessions/, and replay each
      run in it to the device's checksums; a failure names the first tick that differs.
        desktop, macos  the player's directory here, or --from (a --save-dir)
        ios-sim         the booted simulator, or --device <UDID>
        android         ANDROID_SERIAL's device or the one connected, or --device <serial>,
                        through `run-as` (a playtest build is debuggable); --crash-capture
                        for the QA build's
        ios             --device <name or UDID>, through devicectl
  playtest report <session dir>
      Replay a session's runs here and read them out per encounter: time, damage taken and falls,
      dodges, perfect dodges and counters, presses a second and idle time, frame times and heat,
      and each mark with the command that draws its moment. Prints it, and writes report.ron
      beside the session.
  replay [--update] [--replay <name>]
      Run the recorded combat replays in tests/replays/ with no window or GPU (spec §9, gates 2
      and 4): each must reach this architecture's checksums (checksums.<arch>.txt) with no heap
      allocation in the fixed step. A failure names the first tick that differs. --update takes
      this architecture's new values, leaving every other architecture's file alone: then review
      what moved, as with a golden. If the moves or another table changed, it stamps the new hash
      only into the replays that still give the same fight, and names the others. For that, run
      this once before the change: a run that passes keeps the fights in target/replays/fights/.
      target/replays/ always holds this architecture's file as it should be.
  replay --record <name> --scenario <name> --script <name> [--ticks <n>] [--seed <n>]
      Record a new tests/replays/<name>.sreplay from a registered script, and this architecture's
      checksums for it.
  script-api [--check]
      Make crates/sapphire_script's wrappers and sapphire.d.luau from its api.toml, or fail if what's
      checked in isn't what it makes (spec §5.24).
  replay --list
      List the scenarios, scripts and replays.
  help
      Show this message.

Options:
  --app <package>
                 run, bundle: the app, a workspace package with a table in
                 platform/identity.toml (default: sapphire_sandbox, the only app `golden` runs).
                 `package` packages game_app, and takes none.
  --locked       Pass --locked to every cargo command xtask runs, and fail the content
                 cook on a source without a committed .meta sidecar (CI).
  --incremental  desktop, macos: build the app optimized, with no LTO and incrementally (the
                 tools profile), so a one-line edit rebuilds in seconds, not minutes.
  --features <list>
                 Build the app with these Cargo features (comma-separated), such as `dev`
                 for the debug overlay.
  --exe <path>   Use a prebuilt executable of the app instead of building one
                 (desktop, macos, ios-sim and ios). Match the build's --app and --features
                 for NOTICES.txt. See docs/m6-handoff.md for the optional build record.
  --dry-run      Build and bundle, then print the launch commands instead of running them.
  --show         ios-sim: also show the simulator in Simulator.app.
  --identity <name or SHA-1>, --profile <file.mobileprovision>
                 ios: the Apple Development signing identity (`security find-identity -v
                 -p codesigning`) and a development provisioning profile covering the
                 bundle identifier and the device.
  --device <name or UDID>
                 ios: the device to run on (`xcrun devicectl list devices`).

Android environment:
  ANDROID_HOME      SDK location (default: ~/Library/Android/sdk, ~/Android/Sdk on Linux).
  ANDROID_NDK_HOME  NDK r28+ (default: the newest NDK in the SDK).
  JAVA_HOME         JDK 17+ for Gradle (default: `java` in PATH).
  ANDROID_SERIAL    The device to use when several are connected.";

fn main() -> ExitCode {
    // SAFETY: nothing has started a thread yet.
    unsafe { release::take_key() };
    // SAFETY: as above.
    unsafe { platforms::take_upload_passwords() };
    let mut args = cli::Args::new(std::env::args().skip(1));
    workspace::set_locked(args.flag("--locked"));
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(mut args: cli::Args) -> anyhow::Result<()> {
    let Some(command) = args.command() else {
        bail!("no command given\n\n{USAGE}");
    };
    match command.as_str() {
        "check-layers" => {
            args.finish(false)?;
            layers::run()
        }
        "check-wgsl" => {
            args.finish(false)?;
            check_wgsl::run(check_wgsl::RULES)
        }
        "check-wgsl-const" => {
            args.finish(false)?;
            check_wgsl::run(check_wgsl::CONST)
        }
        "verify-m6-handoff" => {
            let tag = args.required::<String>("--tag")?;
            args.finish(false)?;
            handoff::run(&tag)
        }
        "test-parallel" => {
            args.finish(false)?;
            test_parallel::run()
        }
        "content" => {
            let cook = args.value::<Cook>("--cook")?.unwrap_or(Cook::Desktop);
            let report = args.flag("--report");
            let cache_max = args.value::<String>("--cache-max")?;
            let watch = args.flag("--watch");
            args.finish(false)?;
            let flags = content::CookFlags { report, cache_max: cache_max.as_deref() };
            if watch {
                return content::watch::run(cook, flags);
            }
            let cooked = content::cook_reporting(cook, flags)?;
            eprintln!("cooked content for {cook} into {}", cooked.dir.display());
            Ok(())
        }
        "content-check" => {
            let cook = args.value::<Cook>("--cook")?.unwrap_or(Cook::Desktop);
            let files = args.files()?;
            content::check(cook, &files)
        }
        "bench-content" => {
            let preset = args.value::<bench::Preset>("--preset")?;
            let cook = args.value::<Cook>("--cook")?;
            let with_content = args.flag("--with-content");
            args.finish(false)?;
            let (preset, cook) = (preset.unwrap_or(bench::Preset::Ci), cook.unwrap_or(Cook::Desktop));
            if with_content && !bench::has_kinds(preset) {
                if cook == Cook::Editor {
                    bail!(
                        "--with-content puts the ci district beside a desktop or mobile cook, not the editor's"
                    );
                }
                let together = bench::with_content(content::cook(cook)?)?;
                eprintln!("put the content and the ci district together in {}", together.dir.display());
                return Ok(());
            }
            if with_content {
                let together = bench::with_content_for(preset, cook)?;
                eprintln!(
                    "put the content with the {} kinds and the district together for {cook} in {}",
                    preset.name(),
                    together.dir.display()
                );
                return Ok(());
            }
            let cooked = bench::cook(preset, cook)?;
            eprintln!("cooked the {} benchmark for {cook} into {}", preset.name(), cooked.dir.display());
            if bench::has_kinds(preset) {
                let kinds = bench::cook_kinds(preset, cook)?;
                eprintln!(
                    "cooked the content with the {} kinds for {cook} into {}",
                    preset.name(),
                    kinds.dir.display()
                );
            }
            Ok(())
        }
        "release" => {
            let cook = args.required::<Cook>("--cook")?;
            let out = args.required::<PathBuf>("--out")?;
            let release = release::Release::from_args(&mut args)?
                .context("a release needs --release-version, --expires and --min-build")?;
            args.finish(false)?;
            if cook == Cook::Editor {
                bail!("the editor's cook ships nowhere, so it has no release");
            }
            let cooked = content::cook(cook)?;
            let manifest = release::publish(&cooked.dir, &out, &release)?;
            eprintln!("released {cook} content as {}", manifest.display());
            Ok(())
        }
        "release-key" => {
            let rest = args.rest();
            let [action, file] = rest.as_slice() else {
                bail!("release-key takes `new <file>` or `public <file>`");
            };
            release::key(action.parse()?, std::path::Path::new(file))
        }
        "bundle" => {
            let package = app_package(&mut args)?;
            let (platform, options) = platform_options(&mut args)?;
            args.finish(false)?;
            platforms::bundle(platform, &App::load(&package)?, &options).map(drop)
        }
        "run" => {
            let package = app_package(&mut args)?;
            let (platform, mut options) = platform_options(&mut args)?;
            options.show = args.flag("--show");
            options.dry_run = args.flag("--dry-run");
            let app_args = args.finish(true)?;
            platforms::run(platform, &App::load(&package)?, &options, &app_args)
        }
        "package" => {
            let target = args.required::<PackageTarget>("--platform")?;
            let out = args.value::<PathBuf>("--out")?.unwrap_or_else(platforms::default_package_dir);
            let dev = args.flag("--dev");
            let release = release::Release::from_args(&mut args)?;
            args.finish(false)?;
            let packaged = platforms::package(target, &out, dev, release.as_ref())?;
            eprintln!("packaged into {}", packaged.display());
            Ok(())
        }
        "check-shipped" => {
            let must_leak = args.value::<String>("--must-leak")?;
            let artifacts = args.files()?;
            let artifacts: Vec<_> = artifacts.iter().map(PathBuf::as_path).collect();
            match must_leak {
                None => platforms::shipped::check(&artifacts).map(drop),
                Some(rules) => {
                    let rules: Vec<_> = rules.split(',').map(|rule| rule.trim().to_owned()).collect();
                    platforms::shipped::check_refused(&artifacts, &rules)
                }
            }
        }
        "check-fused" if args.flag("--runners") => {
            let target_dir = args.value::<PathBuf>("--target-dir")?;
            args.finish(false)?;
            platforms::fused::check_runners(target_dir.as_deref())
        }
        "check-fused" => {
            let symbols = args.required::<PathBuf>("--symbols")?;
            match &args.files()?[..] {
                [image] => {
                    let again = format!("check-fused {} --symbols {}", image.display(), symbols.display());
                    platforms::fused::check(image, &symbols, &again)
                }
                _ => bail!("check-fused takes one executable or library"),
            }
        }
        "steampipe" => {
            let packages =
                args.value::<PathBuf>("--packages")?.unwrap_or_else(platforms::default_package_dir);
            let all = args.flag("--all");
            args.finish(false)?;
            let (written, checked) = platforms::steampipe(&packages, all)?;
            eprint!("{checked}");
            eprintln!("wrote SteamPipe's scripts into {} and read them back", written.display());
            Ok(())
        }
        "symbolicate" => {
            let mut packages = Vec::new();
            while let Some(package) = args.value::<PathBuf>("--package")? {
                packages.push(package);
            }
            if packages.is_empty() {
                packages = made_packages()?;
            }
            let store = args.value::<PathBuf>("--store")?.unwrap_or_else(platforms::default_symbol_store);
            let reports = args.files()?;
            if reports.is_empty() {
                bail!("symbolicate needs a report to read\n\n{USAGE}");
            }
            platforms::symbolicate(&packages, &store, &reports)
        }
        "symbols" => {
            let mut packages = Vec::new();
            while let Some(package) = args.value::<PathBuf>("--package")? {
                packages.push(package);
            }
            let store = args.value::<PathBuf>("--store")?.unwrap_or_else(platforms::default_symbol_store);
            args.finish(false)?;
            if packages.is_empty() {
                packages = made_packages()?;
            }
            platforms::write_symbol_store(&packages, &store)
        }
        "link" => link::run(args.rest()),
        "patch" => patch::run(args.rest()),
        "editor" => editor::run(args.rest()),
        "golden" => {
            let exact = args.flag("--exact");
            let update = args.flag("--update");
            let scene = args.value::<String>("--scene")?;
            let shard = args.value::<String>("--shard")?;
            let scene_timeout = args.value::<u64>("--scene-timeout")?;
            args.finish(false)?;
            golden::run(&golden::Golden {
                update,
                exact,
                scene: scene.as_deref(),
                shard: shard.as_deref(),
                scene_timeout,
            })
        }
        "golden-android" => {
            let serial = args.required::<String>("--device")?;
            let references = args.required::<PathBuf>("--references")?;
            let out = args.required::<PathBuf>("--out")?;
            args.finish(false)?;
            golden_android::run(&serial, &references, &out)
        }
        "counts" => {
            let update = args.flag("--update");
            let mut walks = Vec::new();
            while let Some(walk) = args.value::<String>("--walk")? {
                walks.push(walk);
            }
            let walk_timeout = args.value::<u64>("--walk-timeout")?;
            let differences = args.value::<PathBuf>("--differences")?;
            args.finish(false)?;
            counts::run(&counts::Counts {
                update,
                differences: differences.as_deref(),
                walks: &walks,
                walk_timeout,
            })
        }
        "bench-scale" => bench_scale::run(args),
        "phone-session" => phone_session::run(args),
        "store-shots" => {
            let scene_timeout = args.value::<u64>("--scene-timeout")?;
            args.finish(false)?;
            store_shots::run(scene_timeout)
        }
        "script-api" => {
            let check = args.flag("--check");
            args.finish(false)?;
            script_api::run(check)
        }
        "playtest" => playtest::run(&playtest::Command::parse(args)?),
        "replay" => {
            let command = replay::Command::parse(&mut args)?;
            args.finish(false)?;
            replay::run(&command)
        }
        "help" | "--help" | "-h" => {
            eprintln!("{USAGE}");
            Ok(())
        }
        other => bail!("unknown command `{other}`\n\n{USAGE}"),
    }
}

/// Every package made under the default directory, which `symbolicate` reads symbols from unless told.
fn made_packages() -> anyhow::Result<Vec<PathBuf>> {
    let dir = platforms::default_package_dir();
    let entries = std::fs::read_dir(&dir)
        .map_err(|error| anyhow::anyhow!("no packages in {}: {error}; pass --package", dir.display()))?;
    let mut packages: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("package.json").is_file())
        .collect();
    packages.sort();
    Ok(packages)
}

/// The app `run` or `bundle` builds.
fn app_package(args: &mut cli::Args) -> anyhow::Result<String> {
    Ok(args.value::<String>("--app")?.unwrap_or_else(|| SANDBOX.to_owned()))
}

fn platform_options(args: &mut cli::Args) -> anyhow::Result<(Platform, Options)> {
    let platform = args.required::<Platform>("--platform")?;
    let features = args.value::<String>("--features")?.unwrap_or_default();
    let options = Options {
        release: args.flag("--release"),
        incremental: args.flag("--incremental"),
        features: features.split(',').map(str::trim).filter(|f| !f.is_empty()).map(str::to_owned).collect(),
        exe: args.value::<PathBuf>("--exe")?,
        identity: args.value::<String>("--identity")?,
        profile: args.value::<PathBuf>("--profile")?,
        device: args.value::<String>("--device")?,
        ..Options::default()
    };
    Ok((platform, options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> cli::Args {
        cli::Args::new(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn the_app_is_the_sandbox_unless_named() {
        assert_eq!(app_package(&mut args("--platform android")).unwrap(), SANDBOX);
        for line in ["--app game_app --platform android", "--platform android --app=game_app"] {
            let mut args = args(line);
            assert_eq!(app_package(&mut args).unwrap(), "game_app");
            assert_eq!(args.required::<String>("--platform").unwrap(), "android");
            args.finish(false).unwrap();
        }
        let error = app_package(&mut args("--platform android --app")).unwrap_err();
        assert_eq!(error.to_string(), "--app needs a value");
    }

    /// Past `--` it's the app's argument, not this one's.
    #[test]
    fn an_app_argument_named_app_stays_the_apps() {
        let mut args = args("--platform android -- --app other");
        assert_eq!(app_package(&mut args).unwrap(), SANDBOX);
        args.required::<String>("--platform").unwrap();
        assert_eq!(args.finish(true).unwrap(), ["--app", "other"]);
    }

    #[test]
    fn file_arguments_end_option_parsing_at_the_first_separator() {
        assert!(args("path --oops").files().is_err());
        assert_eq!(
            args("first -- --locked -- --last").files().unwrap(),
            ["first", "--locked", "--", "--last"].map(PathBuf::from)
        );
    }

    /// Goldens are the sandbox's scenes on the sandbox's flags.
    #[test]
    fn golden_takes_no_app() {
        let error = run(args("golden --app game_app")).unwrap_err();
        assert_eq!(error.to_string(), "unexpected argument `--app`");
    }
}
