# The M2 exit run

M2 ends when its four exit tests are answered ([m2-plan.md](m2-plan.md) §1): one character against one enemy feels right on a gamepad and on touch, a saved move plays on the next attempt with no restart, replays are deterministic, and Mobile-Low holds 30 fps thermally throttled. This file is the procedure for all four, for someone coming back to this cold. Agents have run everything that needs no window and no phone, and "Rehearsal" at the end says what ran. **Nobody has played this fight.**

| Exit test | Who answers it | Needs | Takes | Where it stands |
|---|---|---|---|---|
| 1. Feel, gamepad | The maintainer | A gamepad | 30 minutes for review 3, 90 for all three | Not judged. A scripted fight has run in a Mac window, and nobody has played in one |
| 1. Feel, touch | The maintainer | A phone | 20 minutes | Not judged. Played by synthetic touches on an emulator |
| 2. Iteration | Anyone | A phone for its second half | 10 minutes | Holds on the desktop, an emulator and a simulator. A phone is owed |
| 3. Determinism | CI | Nothing | 1 minute by hand | Holds on every pull request |
| 4. Budget | Anyone | A phone | 25 minutes, unattended | Mac numbers only ([engine-spec.md](engine-spec.md) §3.5) |

**The shortest path:** connect a gamepad, run review 3 below (30 minutes), and read [m2-go-no-go.md](m2-go-no-go.md). Review 3 is the plan's real go/no-go check, and everything else can wait for it.

## Exit test 1: a fight on a gamepad

```bash
mkdir -p target
cargo xtask run --platform desktop --incremental --features dev -- --arena --fight 2>&1 | tee target/review.log
```

That cooks, builds, opens a window and starts a fight. In a window `--fight` turns on the cues, the live HUD, the sword and combat's bindings. It starts over 4 s after someone falls. On launch the pointer is captured, the cursor hides and the mouse turns the camera: "The pointer and focus" below says how to get it back. A first build takes about 4 minutes. `dev` is what brings hot reload, live link and the overlay, and what an edit below needs. `--incremental` is an optimized build with no LTO, so an edit to code rebuilds in seconds, not minutes, for about 0.3 ms more CPU in a frame on the same fight ("What changes what"). `--release` is what the numbers elsewhere were taken on, and plays the same fight to the same checksum.

If the pad isn't seen (`cargo xtask run` starts a bare binary), try `--platform macos`, which starts an app bundle and points it at the same cook. **Not run as written:** an agent here may not open a window. An outside reviewer ran a scripted fight in a native Mac window, through a hand-made app wrapper, so the window's loop has run, but no pad, mouse look or focus pause has. I3 ran the same loop on an emulator and a simulator, and found a panic there that a debug window would have hit, fixed since. If it misbehaves, that's the first finding: keep the log.

### Controls

From [combat_bindings.ron](../crates/sapphire_controls/combat_bindings.ron), by a button's position. The layout is Zenless Zone Zero's, written from memory, so say if it's wrong.

| Verb | What it does here | Pad | Keyboard and mouse |
|---|---|---|---|
| Move | 2 m/s at half tilt, 6 m/s from 0.9 of a tilt | Left stick | W A S D |
| Look | Turn the view. It drifts back behind you | Right stick | Mouse, arrow keys |
| Zoom | The camera's distance | None | Wheel |
| Light | The three-hit string, and the dash attack out of a dodge | West (X, Square) | J, left button |
| Dodge | A leap back. The first 100 ms are the perfect dodge | South (A, Cross) | Left Shift |
| Skill | Two hits, safe to start | North (Y, Triangle) | E |
| Lock-on | A press turns it on, and the next off. While on, the camera holds the line to the enemy | Right stick press | L, middle button |
| Jump | The controller's jump | Left shoulder | Space |
| Swap | With `--party` only. The HUD's health trail starts over for whoever comes in | Right shoulder | Tab |
| Heavy | Bound, with no move on it yet | East (B, Circle) | K, right button |
| Ultimate | The cinematic chop. It costs a full energy meter, which this fight starts with | Right trigger | Q |
| Start over | A new fight now | D-pad down | R |
| Pause | Stops the steps, shows a veil and a two-bar mark, and frees the cursor | Start | Esc, P |
| Resume | From the pause. It takes the pointer again | Start, East | Esc, P |
| Leave | Opens the pause, and a second press in the pause leaves | Back | Backspace |

In `dev` builds the `` ` `` key toggles the overlay, whose combat panel has the intent buffer, the move's windows and a timeline. `--debug-overlay=combat` starts with it on.

### The pointer and focus

A fight someone's playing in a desktop's window holds the pointer, so the mouse goes on turning the camera past the screen's edges and a click can't land outside.

- **Getting the pointer back:** Esc or P pauses, shows a veil and a two-bar mark, and frees the cursor. Esc or P resumes and captures it again. Backspace opens the pause too, and Backspace in the pause leaves. Cmd-Q quits at any time, and the window's close button works once paused.
- **Going elsewhere:** Cmd-Tab or clicking away pauses a played fight. Coming back with a click does nothing: no swing, no resume, and the cursor stays free until Esc or P. A button held through Esc doesn't swing as the fight resumes, and the next press does.
- **`--script`** neither captures the pointer nor pauses on focus loss, so a scripted fight goes on behind other windows and its checksum holds. The same goes for a replay and a recording a script drives.
- **The overlay:** the pointer is free while it's up.
- **Launched without focus:** a fight runs with no capture and no pause until it's focused.

**Check these by hand, because only a real window can show them.** Tests hold what decides all of this with no window, and what SDL 3.4.18 does with it comes from reading its source:

- How the mouse feels at the look scale of −0.008 radians a point ([combat_bindings.ron](../crates/sapphire_controls/combat_bindings.ron)).
- No jump on the first motion after capture or resume.
- The cursor's warp to the centre, and its return on release.
- `FocusLost` and `FocusGained` around Cmd-Tab, minimize and clicking away. The log's `pause paused=true` says a pause began.
- A MacBook trackpad's fingers staying out of the HUD's zones. A desktop shows the on-screen stick and buttons only once a finger has landed, so if they appear when a finger rests on the pad, desktops need to ignore touches.
- How the veil looks. `--hud live --hud-paused` with `--capture` draws it with no window.
- When those machines exist: Windows raw input, and X11 and Wayland relative mode.

### What to write down

- The pad's model, and the `quality tier` line from the log.
- For each review below, each question's answer in your own words. "The hit feels late" is enough. Numbers aren't needed: the table under "What changes what" turns words into fields.
- Anything you wanted to change and couldn't, and how long each change you did make took. That's what the off-ramp asks about.
- `target/review.log`. Each hit, each fight's result and any error is in it, and `frame stats` every 2 s.
- Anything wrong on the list under "The pointer and focus".

## The feel reviews (Z2)

M2's phases are all built, so **the three reviews can run in one sitting**, in this order, in about 90 minutes. The plan spaced them out so a bad answer could stop the work behind it. That's gone, because the work is done, so each still comes before the next only because its answer changes how to read the next. If there's time for only one, run review 3.

Each uses the command above. Save edits as you go: `git diff` is the session's record, and `git checkout <file>` undoes one. A saved document carries over a relaunch: the next `cargo xtask run` cooks it, and rebuilds what compiles it in (the camera, the cues, the screen effects, the day, and the warrior's moves and brain).

To fight something that hardly fights back, for reviews 1 and 2: set `patience: (min: 3600, max: 3600)` in [warrior.enemy.ron](../content/combat/enemy/warrior.enemy.ron)'s brain and `health: 5000` in [warrior.moves.ron](../content/combat/enemy/warrior.moves.ron), and run the command again, since the brain is compiled in. It stands off, takes hits and swings about once a minute (3,600 ticks is the most a document allows). Undo both with `git checkout` before review 3.

### Review 1: moving and the camera (30 minutes)

The plan's question: **run around the square on a gamepad. Do moving and the camera feel good?**

Try: run the square's whole floor, stop dead, reverse, run into the pavilion's posts and along a wall, walk by half tilt, jump. Circle the enemy with your thumb off the right stick. Lock on and circle again. Run behind the tree and the stalls so the view has to find you. **Then try changing `run_speed` while you fight:** in [player.moves.ron](../content/combat/player/player.moves.ron)'s `movement`, make it 7.5 and save. The next step moves by it, with no restart.

Pillars: 1 (responsive), 5 (camera), 6 (alive: hair and the look in motion).

- Does the character go where the thumb says, at once? Does stopping feel planted?
- Do the walk and the run look like someone walking and running? (O2 calls the walk plain and the run over-split in the legs.)
- Does the camera keep both fighters in frame without jerking or clipping? What to expect: with a stall or a wall behind you the view turns on its own, softly, to find room, about a second after it needs to and never under your thumb, and an enemy standing between you and the camera does the same. In the open it never turns by itself. Corners and the stalls' backs are where it's still poor: against a stall with the enemy across it, it holds a view that shows only you for up to 3 s rather than swing, and running between the kit tree's canopy at (13, 5) and the east row puts the eye at your chest, looking at the enemy, for up to 3 s. Does the turn feel like the camera helping, or like the camera taking over? Would you rather it did less?
- Does the hair follow? Does it hold its shape on the run? (`--springs off` shows the difference.)

### Review 2: attacks against a dummy (30 minutes)

The plan's questions: **do timing and impact feel good? Is motion quality good enough to judge by?**

Try: light, light, light at your own pace and as fast as you can. Cancel each cut with a dodge. Dodge, then light for the dash attack. Skill from a stand, and out of the string's second hit. Land hits from each side. `R` starts over. `--debug-draw combat` on the command line draws the hit volumes against the pose.

Pillars: 2 (readable), 3 (impact), 4 (cancels and dodges), 6.

- Does a press swing now? Does the string flow as fast as you press, and not faster?
- Can you read wind-up, strike and recovery on each move?
- Does a hit land everywhere at once: the freeze, the spark, the shake, the sound and the rumble?
- **Is the motion good enough to judge the fight by?** The player's moves are poses solved from targets, with no animator. O3's own read: the finisher and the skill's coil are strongest, the dodge is weakest and `light_2`'s anticipation is weak. It also said the dash attack's hit wanted a trail: every cut has one now, so say whether that's enough. The dash attack is a thrust, so its trail is a thin bright line and a low crescent rather than a wide sweep. If this fails, say so, because the plan's answer is an animator or a bought pack, not tuning (§6, §7).
- Do the trails help you read a cut, or get in the way? Are they too bright by a face, too long, or too thin on the warrior's swings?
- Do the sound and rumble suit each hit? Nobody has heard or felt them, and every number is a guess.

### Review 3: the fight, and tuning it (30 minutes): the real go/no-go check

The plan's question: **fight the enemy, and try tuning a move yourself.** `git checkout` the dummy first.

Fight for ten minutes. Win and lose. Dodge its overhead on purpose, which is the telegraphed one: a perfect dodge slows the world and a press answers with the dash attack. Then change something you didn't like, by the routes below, and play the next attempt. Going to your editor pauses the fight, and Esc or P ends the pause. Do at least one change by hand in a text editor and one in the timeline editor.

Pillars: all of 1 to 6.

- Is it fun? Would you keep playing? What's missing first?
- Does the dodge-and-counter rhythm land the way the reference does? ([m2-plan.md](m2-plan.md) §2 names Zenless Zone Zero.)
- Is the enemy fair and readable? Does it read as a threat? (The brain in `warrior.enemy.ron`'s `brains` is a first guess. Mashing light still wins in 13–15 s with 220–280 of 300 health left, on a script G6 ran and didn't keep. Armour on the swipe is the next lever.)
- **Did tuning feel slow?** This is the question the off-ramp hangs on. Say which change took longest, and whether it was the engine or the finding out what to change. The spec's words: "if tuning still feels slow".

Then go on to [m2-go-no-go.md](m2-go-no-go.md).

## What changes what

Every row below ran against a running offscreen fight on 2026-11-02, except where it says it can't. Times are from the rehearsal on 410cf24b unless a row says otherwise (release `dev`, Apple M5, load average 11–30).

**How each route reaches a running fight:**

| Route | What you do | Time to see it | What says it worked |
|---|---|---|---|
| **Save** | Save the file | About 0.13 s, plus waiting for the next attempt. A fighter's `movement` waits for no attempt: 136 ms to the next step | The log's `… reloaded`, then `the next attempt plays the new moves` for a move and `the next step moves by the new numbers` for `movement` |
| **Push** (a phone) | `cargo xtask link push <file>` | The tool's `(in N ms)`, 6–26 ms here, plus the next attempt | The tool's reply |
| **Cook** | Save, then `cargo xtask content` | 0.8–1.5 s for the cook, then about 0.15 s | The log's `asset swapped in` |
| **Restart** | Stop, and run the command again, which cooks | 1.3–2.4 s to a fight with no window, plus a cook's 1–2 s if anything changed | A new fight |
| **Rebuild** | Stop, and run the command again, which builds | 3.6–4.2 s for a one-line edit under `--incremental`, of which 2.1 s is the build (measured on `run_speed` in `profile.rs`, when that was still code). That build is 1.4–5.5 s by what's edited. Under `--release` it's 76–152 s | A new fight |

A move in progress finishes on what it started with. A bad document changes nothing, and the log, or `link push`'s non-zero exit, names the move and the track. That includes a misspelt field (`cancles:` is refused by name, and doesn't compile as a move with no such track), a root key or knockback past 1,000 m, a shape under 1 mm, and a `movement` number past what a character can use (`run_speed: 600` is refused by file and name, saying its limits). A cook that started before your last save doesn't undo it: where the app has the file, what lands is the file over the cook's tables. `cargo xtask link status` lists each document's edits and what each fighter is playing, with its revision and windows.

### Moves

[player.moves.ron](../content/combat/player/player.moves.ron), and [warrior.moves.ron](../content/combat/enemy/warrior.moves.ron) for the enemy. The file's comments and the timeline editor name every field. All **Save**, but for the enemy's brain, in [warrior.enemy.ron](../content/combat/enemy/warrior.enemy.ron)'s `brains`: the simulation compiles that in, so it's a **Rebuild**.

| If this is wrong | Change |
|---|---|
| A hit lands too early or late | The hitbox's `from` and `to`. **This moves the hit, not the blade:** a move plays its clip tick for tick, so to move what's seen, re-pose it (below) |
| The phases read wrong | `startup`, `active`, `recovery`, which must keep adding up to the clip's length. A length is refused by name, because only a cook can change it |
| A hit feels weak or strong | `attack`'s `hitstop`, `knockback`, `finish_freeze`, `cue` |
| The next cut won't come when pressed, or comes too soon | `cancels`' `from`, `to` and `allow` |
| A press gets lost, or fires late | `intents`' `buffer` and `priority` |
| It homes in too much or too little | `warps`' `max_distance`, `max_turn`, `keep` |
| The dodge saves too much or too little | `invulnerable`, `perfect_dodge`'s `from` and `to`, its `volume`'s size |
| The perfect dodge's slowdown | `perfect_dodge`'s `slow_motion` (`per_mille` must divide 1,000,000) and `counter`'s `ticks` and `allow` |
| Damage and how long a fight lasts | `attack`'s `damage` and `poise`, `fighter`'s `health`, `poise`, `poise_refill` |
| What a hit does to someone | `fighter`'s `reactions`, and those moves' own numbers (`flinch`, `stagger`, `knockdown`, `dazed`; for the warrior `stagger_light`, `stagger_heavy`, `knockdown`) |
| It's too slow or too quick to get going, to stop or to turn | `fighter`'s `movement`: `run_speed`, `walk_speed`, `acceleration`, `deceleration`, `turn_rate_degrees`. The next step moves by them. Far from the run clip's 5.9 m/s, the feet slide until `locomotion`'s `samples` and `rate` in the character's graph follow |
| A jump is wrong | `movement`'s `jump_speed`, `gravity`, `air_acceleration`, `max_fall_speed`, `coyote_ticks`. A character in the air finishes that arc under the new gravity, unless that's so light the arc would clear the walls, and its new jump speed waits for its next jump. A jump may reach 2.5 m, and a run and a jump together may be thrown 4 m up by a curb: past that it's refused, saying to raise `gravity` |
| What the feet take, or what it bumps into | `movement`'s `slope_limit_degrees`, `step_height`, `ground_snap`, `stance_radius`, `max_slide_speed`, and its capsule's `height`, `radius`, `skin`, around feet that stay where they stand |
| The enemy moves wrong | The same `movement`, in `warrior.moves.ron`. Its brain's `pace`, in `warrior.enemy.ron`, says how far it tilts the stick (Rebuild) |
| The enemy is too quick, or too slow to come | `warrior.enemy.ron`'s `patience`, `rest`, `recover`, `spacing`, `pace` (Rebuild) |
| It picks the wrong attack | `warrior.enemy.ron`'s `attacks`: `weight`, `reach`, `against`, `recent` (Rebuild) |
| It's easy to interrupt | `armour: [(from: 0, to: 24, threshold: 20)]` on the move. The swipe has none, and that's why mashing wins |

### Everything else

| If this is wrong | Change | Route |
|---|---|---|
| Camera distance, height, how much it leads | [default_camera.ron](../crates/sapphire_camera/default_camera.ron): `combat.framing`'s `distance`, `pivot_bias`, `max_lead`, `safe_frame`, `fov_y`. `lock_on` the same | Save |
| The camera lags or snaps | The same file's `*_half_life`s, and `look`'s `max_turn_rate`, `idle_delay` | Save |
| The camera at walls | The same file's `collision` | Save |
| The camera turning by itself | The same file's `clearing`: `tolerance` and `better_by` for how much it takes (raise them for fewer turns), `settle` for how often, `half_life` and `top_speed` for how fast, `after_look` for how long your thumb keeps it, and `reach: 0` turns it off | Save |
| A shake | The same file's `shakes.presets`: `duration`, `frequency`, `rotation`, `translation`. Held to 0.05 rad and 0.05 m in sum | Save |
| What a hit fires | [default_cues.ron](../crates/sapphire_cues/default_cues.ron), a row by cue and weight: `effects`, `sounds`, `shake`, `screen` | Save |
| Rumble | The same rows' `rumble: (low, high, seconds)` | Save. Only a pad can judge |
| A screen effect's look | [default_screen_effects.ron](../crates/sapphire_world/default_screen_effects.ron): `light_hit`, `medium_hit`, `heavy_hit`, `poise_break`, `finish`, `perfect_dodge`, `skill_flash` | Save |
| The light and hour | [lookdev_day.ron](../content/lookdev/lookdev_day.ron), and `--time-of-day <hours>` on the command | Save |
| A cut's blend, a reaction's blend, walk and run blending | [character.animgraph.ron](../content/lookdev/character/character.animgraph.ron): `combat`'s `decay`, `exit`, each move's `decay`, `locomotion`'s `samples`, `smoothing`, `rate`, `transitions`. It takes effect at the next state's start | Save or push (134 ms and 7 ms, on 7a28c828) |
| The same on the enemy | [warrior.animgraph.ron](../content/combat/enemy/warrior.animgraph.ron), the same fields | Save or push (12 ms) |
| A move's pose, and what's seen when | [moves.py](../tools/motion/moves.py), by [its README](../tools/motion/README.md): `--write`, read a sheet with `sheet.py`, then cook. A cook rebakes the move's tables | Cook |
| Walk, run, strafe or a reaction's clip | The pack's sidecars under [kaykit_character_animations](../content/third_party/kaykit_character_animations/): a `retarget:` entry's `adjust`, `gain`, `follow` | Cook |
| A material | `content/combat/enemy/`, `content/lookdev/character/materials/` | Cook |
| How a sound plays | [content/audio/](../content/audio/)`<name>.cue.ron`: `volume_db`, `pitch`, `attenuation`, `sounds` | Restart: the mixer holds what it decoded at launch |
| Which sound a hit plays | `default_cues.ron`'s `sounds`, by a cue's ID. A cue already loaded is a Save. One that wasn't loaded at launch is refused live, keeping what fires, because only the table's cues load then, so it's a Restart | Save or Restart |
| Sparks and how a trail looks | [default_effects.ron](../crates/sapphire_vfx/default_effects.ron): `blade_trail` and `warrior_trail` for a trail's `lifetime`, `width`, `color`, `alpha` and `core`. It's the `--vfx` show's too, which reads what it compiled in. A save ends every effect playing, and a trail starts again at the next cut. Names the cue table fires can't go, and are refused | Save |
| When a trail runs | `CUTTING_SPEED` and `FOLLOW_TICKS` in [trails.rs](../game/game_combat/src/trails.rs). It follows the blade on its own: a cooked pose moves it for the next playing, while a hitbox's `from` and `to` only say which of a move's fast runs of ticks is a cut | Rebuild |
| Whether the warrior's blade has a trail | Rename `warrior_trail` in `default_effects.ron`: with no effect of that name it plays none, and the same goes for the player's `blade_trail` | Save |
| Stick dead zones, look speed, bindings | [combat_bindings.ron](../crates/sapphire_controls/combat_bindings.ron): `DeadZone`, `Scale` | Save |
| Hair's swing and limits | [default_character_motion.ron](../crates/sapphire_anim/default_character_motion.ron): `root_inertia`, `anchor_inertia`, `swing_limit`, `bend_limit` | Save |
| HUD layout | [default_hud.ron](../crates/sapphire_ui/default_hud.ron). `--hud live --hud-scale <n>` and `--hud live --hud-insets l,t,r,b` on the command | Save |
| HUD colours, a damage number's size and outline | [default_hud.ron](../crates/sapphire_ui/default_hud.ron)'s `look` | Save |
| How a damage number pops, rises and fades | The `DAMAGE_*` constants in [hud.rs](../crates/sapphire_ui/src/hud.rs) | Rebuild |
| Touch layout, stick radius | [default_hud.ron](../crates/sapphire_ui/default_hud.ron): `stick`, and each button's `hit` | Save |

### Keeping what you tuned

- **Save edits are in the working tree.** Commit them, or `git checkout` them.
- **After tuning the player's moves,** rewrite the simulation's cooked copy and the replays: `SAPPHIRE_BAKE_MOVES=1 cargo test -p sapphire_pipeline --test player_moves the_simulations_copy`, then `cargo xtask replay --update`. A test fails saying so if it's forgotten. A `dev` build's fight already starts from a newer cook, so nothing looks wrong until then.
- **Any tuning of a fight's moves or the warrior, its `movement` included, moves replays' checksums:** `cargo xtask replay --update`, read what moved, and commit. x86-64's come from CI's artifact ([development-iteration.md](development-iteration.md), "Filling in x86-64's checksums"), so it costs two CI rounds.

### The timeline editor

With a fight running in another terminal, on the default port:

```bash
cargo xtask editor content/combat/player/player.moves.ron
```

Its first build takes about a minute. It opens a window, and **nobody has opened it**. Drag a window's ends or body, or a cue, tick by tick. Space plays from the frame you're on, with the real simulation and a dummy. Cmd+S saves and pushes, and the side panel shows what it replaced or what the device refused. [development-iteration.md](development-iteration.md), "The timeline editor", has every key and the list of what no test can show. With no file named, or one that won't open, its list holds the repository's documents, and picking from that list with edits open asks first. If it won't open, the text file and a save do the same job. With no window: `cargo run -p sapphire_editor -- <file> --capture <png> --move light_1 --tick 8 --content target/content/desktop`.

### A recorded session joins the replay suite

Each review should end with its session kept: Z2 asks for them, because a session someone played is a regression test no script writes.

1. **Record it on committed moves,** in the same way the fight runs, with a file name of your own:

   ```bash
   cargo xtask run --platform desktop --incremental --features dev -- --arena --record target/review-3.sreplay --scenario arena-fight
   ```

   One fight, and it doesn't start over; quitting writes it. A name already there isn't replaced: the session takes the next free one (`review-3-2.sreplay`), and the log says so. **A recording ends its file at the first live edit** and the fight goes on, because a replay can only answer for what it recorded. So tune first, commit, then record. That means undoing the dummy too: a session on its numbers replays only while they're in the tree, so CI refuses it. A session recorded with edits you haven't rewritten into the simulation's copy won't replay (`MovesChanged`).
2. **Check it:** the log's `recorded a replay … checksum=<x>` must equal what a headless run reaches:

   ```bash
   mkdir -p /tmp/session && cp target/review-3.sreplay /tmp/session/
   cargo build --release -p sapphire_replay
   target/release/sapphire_replay check --update --dir /tmp/session --out /tmp/session/out
   ```

   It prints `ends at <x>`. A difference is a determinism bug and the most important thing the session can find, so keep the file and the log. The exception is a line first saying `stamped the new move data's hash`: the moves changed after the recording, `--update` went on with today's, and the two can't agree. Rewrite the simulation's copy (above) and record again.
3. **Add it:** copy it to `tests/replays/<name>.sreplay`, run `cargo xtask replay --update`, and commit both. CI then fails on Linux and Windows until x86-64's checksums are filled in (above).

## A touch fight on a phone

What follows was rehearsed on a headless Android emulator and an iOS simulator (I3, [m2-plan.md](m2-plan.md)). No phone has run it. Everything that needed a person's hands was played by real multi-touch events on the emulator, and the list at the end is what only a phone can show. The commands are as they were run then: a phone refuses `--arena --fight` without `--party`, and a recording of `arena-fight`, since M6 C8 and until [C046](m7/designs/m7-m6-carryover.md#c046).

### Android

`cargo xtask` finds `adb` itself, but this page's own `adb` lines need it on your `PATH`, and it wasn't on this Mac's: `export PATH="$PATH:$HOME/Library/Android/sdk/platform-tools"`.

With the phone in developer mode, plugged in, and `adb devices` listing it:

```bash
JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home \
  cargo xtask run --platform android --release --features dev -- --arena --fight
```

That cooks, builds, installs and launches it, and streams the app's log until it ends. The fight starts over 4 s after someone falls. For a session that's kept and can be checked afterwards, end the command with `-- --arena --record fight.sreplay --scenario arena-fight` instead: a recording is a single fight, so it doesn't start over, and quitting ends it.

A recording's name isn't replaced if it's already there: the session takes the next free one (`fight-2.sreplay`), and the log says so. One trap: the launcher's icon starts the app with no arguments, so that's the sandbox's own scene and not a fight: rerun the command. Adding `--dry-run` to it prints the `adb shell am start … --es sapphire.args <base64>` line that starts the fight with no install.

Back opens the pause: a tap ends it, and Back again leaves. A pause shows a veil and a two-bar mark here as on a desktop.

### iPhone

```bash
cargo xtask run --platform ios --release --features dev --identity <identity> --profile <mobileprovision> --device <device> -- --arena --fight
```

The same `--arena --record fight.sreplay --scenario arena-fight` records here.

`xcrun devicectl list devices` names the device, and [m1-exit-run.md](m1-exit-run.md)'s "iPhone" section has the signing and where `iproxy` comes from. An iPhone has no Back, so there's no pause by touch and no way out but the system's: go home and swipe the app away. A recording is kept each time the app goes to the background, because iOS never tells an app it was killed there.

### Fetching and checking a recording

```bash
mkdir -p /tmp/fight
adb exec-out run-as dev.sapphire.sandbox cat cache/fight.sreplay > /tmp/fight/fight.sreplay
cargo build --release -p sapphire_replay
target/release/sapphire_replay check --update --dir /tmp/fight --out /tmp/fight/out
```

On an iPhone, take it from the app's container with `xcrun devicectl device copy from`, under `Library/Caches/Sapphire/Sapphire Sandbox/` (not tried: there's been no iPhone to try it on). The app logs `recorded a replay … checksum=<x>` at a clean quit and `kept the recording so far … checksum=<x>` in the background, and the checker prints `ends at <x>`: they must be the same. A difference is a determinism bug, and the most important thing the session can find, so keep the file and the log, unless the checker first says `stamped the new move data's hash` ("A recorded session joins the replay suite" says what that means).

### What to look for

The log says what the fight did, so a session can be read back after it's played:

| Line | What it says |
|---|---|
| `hit landed tick=… attacker=… target_actor=… damage=… outcome=…` | Each hit, once. Actor 1 is the player |
| `a fight ended fight=… ticks=… fell_at=… player_health=… enemy_health=… checksum=… allocations=0` | A fight's result. `allocations` must stay 0 on iOS. Android's counts are per process, so other threads show there: the headless replay's count is the one that holds |
| `hud button …`, `hud touch …`, `tick actions …` (`dev` builds) | What a button did, where the stick sat, what a step read |
| `frame stats … pacing=… thermal=…` | Every 2 s. Mobile-Low's target is 30 fps, with 0 missed in a quiet stretch |
| `audio stats … xruns=…` | `played` rises with the fight, and `xruns` should stay 0 |

Play these, in this order, in one session:

1. Walk with the stick: the character goes where the thumb points, as the view sees it, and keeps doing so after dragging the view around.
2. Hold the stick and tap attack, then dodge, then skill: each tap is one move. Holding a button is one press, not a string.
3. Drag anywhere that isn't a control: the view turns. Keep the stick and attack going through it, with three fingers on the glass.
4. Slide a thumb off attack and back: it keeps its button until it lifts.
5. Win a fight and lose one. With a thumb still on the stick when the next starts, the character walks on and a held attack doesn't swing until it's pressed again.
6. Go home mid-fight and come back: it picks up where it stopped. So does pulling down the notification shade or taking a call, with both thumbs down as it happens, and no input is stuck afterwards.
7. Turn the phone to the other landscape. On Android, Back, Back: the log ends in `quit presented=…` and `main returned status=0`.
8. If there's a Bluetooth pad: its first press takes the on-screen controls away, a finger brings them back, and only the pad that's in use rumbles on a hit.

On a `dev` build, after `adb forward tcp:7811 tcp:7811` (`iproxy 7811:7811` for an iPhone), `cargo xtask link capture <png>` takes a frame of the running app, and `cargo xtask link cvar debug.lose_device true` loses the GPU device to see the fight rebuild and carry on. Two fingers held still for a second in the open toggle the overlay (never two thumbs on the controls).

### What only a phone can show

An emulator's touches arrive as exact coordinates in perfect time, so none of these has been judged:

- **The layout and its sizes.** Whether the stick and buttons fall under real thumbs on a real phone, whether attack can be mashed without missing, whether the buttons are too close to dodge without looking, and what they look like at arm's length. They're I2's numbers, unchanged here.
- **The stick's feel:** its 52-point radius, a thumb's resting drift and how far a thumb actually travels, and the 2 m/s walk against the 6 m/s run a full push gives.
- **Latency to a thumb:** a press to a swing on the screen, in a 30 fps fight. The emulator's frame timing says nothing about a phone.
- **The view's drag rate:** 0.006 radians a point, I2's number. A drag up looks up while a pad's stick up looks down.
- **The pause's tap under a real thumb:** `tap_slop` is 10 points, and gestures now measure points on Android too, where a window coordinate is a pixel. On the emulator, at 2.625×, a tap that drifts 25 px ends a pause and one that drifts 28 px doesn't; before, one of 14 px didn't. How far a real thumb drifts in a tap, and so whether 10 points is enough, needs a thumb.
- **Haptics and sound:** there are no phone haptics, by choice. Whether a fight reads without them, how cues sound through a phone's speaker, and iOS's Ambient session with the player's music on and the silent switch.
- **Real interruptions:** a real call, an alarm, the iOS control center and the Android gesture navigation's edge swipes, whose touches the OS takes back in its own timing. The emulator proved `CANCEL` and the shade, and the simulator can't inject touches at all.
- **Heat and memory:** a fight throttled after 15 minutes against Mobile-Low's budgets (below), and whether a phone with little memory raises warnings mid-fight.
- **A phone's GPU drivers:** every run so far drew through Metal or MoltenVK on an M5, so an Adreno, Mali or A-series compile or a real device loss hasn't been seen. `debug.lose_device` is the same path, by a different cause.

## Exit test 2: a saved change on the next attempt

The test: a saved change to a move's timing plays on the next attempt with no restart, in under 2 s from save on the desktop and under 5 s on a phone over live link.

**What's being timed:** from the save to the first frame of a following attempt on the new data. A move in progress finishes first, so part of any number is waiting for the next press. The script below presses every half second, so up to half a second of each number is that wait. A person pressing when ready waits for nothing but themselves. The log's line names whichever of the fighter's moves starts first on the new data: in the rehearsal's 124 rounds `light_1` 86 times, and `light_2`, `light_3` or a knockdown otherwise. From that line on every start reads the edit, so a script may need a press or two more to reach the move you edited.

**The edit:** `light_1` in `content/combat/player/player.moves.ron`, moved 2 ticks later: `startup: 7` to `9`, `recovery: 23` to `21`, and `light_1_hit`'s `from: 7, to: 11` to `from: 9, to: 13`. Undo it to make the next round's edit. Any change is one round; the same bytes are no edit.

### On a desktop

With no window, which is how it's been measured, and which nothing about a window changes:

```bash
cargo xtask run --platform desktop --release --features dev -- \
  --offscreen --size 1280x720 --arena --fight --script attempts
```

Save the file. The log says:

```
moves of player.moves.ron, as revision 1; its clips' motion stays as last cooked, which only a cook changes reloaded
the next attempt plays the new moves document="player.moves.ron" mv="light_1" revision=1 actor=1 tick=151 since_ms=164.5
```

Save to attempt is about 0.13 s (the watcher's debounce and the frame it lands on) plus `since_ms`. `cargo xtask link status` shows the fighter's revision and windows.

Over live link, the phone's path on a desktop:

```bash
mkdir -p /tmp/tune && cp content/combat/player/player.moves.ron /tmp/tune/
# edit /tmp/tune/player.moves.ron, then:
cargo xtask link push /tmp/tune/player.moves.ron
```

The tool prints `(in N ms)`. N plus the log's `since_ms` is the number.

### On a phone

Start a fight that presses by itself, or play one yourself, on a `dev` build:

```bash
JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home \
  cargo xtask run --platform android --release --features dev -- --arena --fight --script attempts --tier mobile-low
```

```bash
cargo xtask run --platform ios --release --features dev --identity <identity> --profile <mobileprovision> --device <device> -- \
  --arena --fight --script attempts --tier mobile-low
```

Then, in another terminal, after `adb forward tcp:7811 tcp:7811` or `iproxy 7811:7811`:

```bash
cargo xtask link status
cargo xtask link push content/combat/player/player.moves.ron
```

`cargo xtask link watch content/combat/player/player.moves.ron` pushes each save, which is the real loop. A document needs no cook, so a phone's cooked pack stays as it is, and a phone keeps its edits only until it restarts: a relaunch through `cargo xtask run` cooks the saved file in.

A change that needs a cook (a pose, a material): `cargo xtask content --cook mobile`, then `cargo xtask link push`, which sends only what changed. Add both to the number.

### What to record

Device, OS, tier and the build's commit. For 20 rounds on a fight that's been edited at least once (warm), and 4 rounds each on a fresh launch's first edit (cold):

- the tool's `(in N ms)` and the log's `since_ms`, and their sum;
- their median, 90th percentile and most;
- `frame stats`' `worst_ms` through the rounds, because an edit shouldn't stall a frame;
- anything refused.

**Pass:** the most of the warm rounds and of the cold rounds is under 5 s on a phone, and 2 s on a desktop.

## Exit test 3: replays

The test: every combat replay reaches its recorded checksum for the runner's architecture on all three desktop OSes, with no heap allocation inside the fixed step (spec §9, gates 2 and 4).

**CI enforces it.** The `Replays` job in [ci.yml](../.github/workflows/ci.yml) runs `cargo --locked xtask --locked replay` on `ubuntu-24.04`, `windows-2025` and `macos-26` on every pull request, and it's required. Linux and Windows compare against one x86-64 file, which is what proves they agree, and macOS against the arm64 file. `Lint` holds the simulation's tree free of SDL, wgpu and the banned math.

By hand, in about a minute from cold and under 0.2 s once built:

```bash
cargo xtask replay
```

It ends `11 replays reach their checksums on aarch64`, each line with its ticks, final checksum, allocations in the step and its mean and longest step. A failure names the first tick that differs. A step that allocated fails too.

- `cargo xtask replay --list` names what's there.
- `cargo xtask replay --replay arena-fight-won` runs one.
- `cargo xtask content`, then `cargo test -p sapphire_sandbox --test replays -- --ignored --test-threads=1` runs them beside the renderer.
- To check a recording from anywhere, see "A recorded session joins the replay suite" and "Fetching and checking a recording".

**Moved on purpose:** `cargo xtask replay --update`, read what moved, commit, and fill in x86-64's from CI ([development-iteration.md](development-iteration.md)). **Moved on Windows alone:** a determinism bug, never a value to update.

## Exit test 4: Mobile-Low, throttled

The test: Mobile-Low holds 30 fps while thermally throttled, after 15 minutes of combat (spec §3). Nothing short of a phone answers it. Spec §3.5 has the same fight on an Apple M5, which says the work is all there and nothing grows.

**What thermal state means.** A phone can't hold its peak clocks. As it heats, the OS lowers CPU and GPU clocks to protect the battery and the hand holding it, so a frame that fits when cold can miss when hot. §3's budgets are for the hot phone. The OS says how far along it is. On iOS, `thermalState`: `nominal`, `fair`, `serious` (the OS is reducing performance) and `critical`. On Android, thermal status from `NONE` through `LIGHT`, `MODERATE`, `SEVERE` and `CRITICAL`, to `EMERGENCY` and `SHUTDOWN`. The app reads it once a second and logs one scale in `frame stats` (Android's, since M4 T1): `thermal=Nominal`, `Light` (iOS's `fair`), `Moderate`, `Severe` (iOS's `serious`), `Critical` (and past) or `Unknown`, then, where the OS has them, Android's headroom and hint session and iOS's Low Power Mode. Before M4 the scale was `Nominal`, `Fair`, `Serious` and `Critical`, as the rehearsal below logged it.

### Running it

Battery charged, screen brightness at maximum, plugged in over USB, which is what the log needs and which adds heat, on a table with no case. Note the room's temperature.

```bash
mkdir -p target
JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home \
  cargo xtask run --platform android --release -- --arena --fight --party --script fight-back --tier mobile-low 2>&1 | tee target/soak.log
```

```bash
mkdir -p target
cargo xtask run --platform ios --release --identity <identity> --profile <mobileprovision> --device <device> -- \
  --arena --fight --party --script fight-back --tier mobile-low 2>&1 | tee target/soak.log
```

A script fights over and over, unattended, with everything on: real moves on both fighters, IK, springs, the sword, cues through the real mixer, the HUD. Leave it for 25 minutes, then stop it (Android: `adb shell am force-stop dev.sapphire.sandbox`, and the tool then exits 1, as it does for any killed process; iPhone: swipe it away). No `dev` feature, so it's what a player would run. This command hasn't run on a phone. Without `--party` the Android one ran on an emulator for 8.5 minutes ("Rehearsal"), and no iPhone has run the iOS one. Since M6 C8 cut the phones' skeletons, a phone refuses that fight, whose bodies are posed in the step ([C046](m7/designs/m7-m6-carryover.md#c046)), so it's the party's here, as in the phone session's 30 minutes.

Don't touch it: a fight on a script is a slightly harder load than a person's, since it never stops fighting.

### What to read

From `target/soak.log`:

- **`frame stats`, every 2 s:** `fps`, `worst_ms`, `pacing=… N on time, N missed, N doubled`, `thermal`, `live_bytes`, and the stages `sim_ms`, `extract_ms`, `render_ms`.
- **`a fight ended …`:** `checksum` is the same every fight. Comparing it with a Mac's waits for [C046](m7/designs/m7-m6-carryover.md#c046)'s run on a phone. A line with `fell_at=None` is a fight a quit cut short, so its checksum is wherever that fight had got to.
- **`quality tier`:** `mobile-low`.
- **Memory:** Android, `adb shell dumpsys meminfo dev.sapphire.sandbox | grep -E 'TOTAL|Graphics'` at 5 and at 25 minutes. iPhone: Xcode's memory gauge, if it's attached (not tried). Budget 1.6 GB (spec §3.1). On the Mac it's 350 MB.
- **A low-memory warning, an audio `xruns` count above 0, anything at `WARN`:** record them.
- **GPU passes, once, not during the soak:** `--features dev --debug-overlay=stats` and `cargo xtask link capture <png>` shows §3.3's rows, against a GPU frame of 26 ms.

### Pass and fail

These lines are this file's reading of "holds", which the plan doesn't define. Over the **last 10 minutes** of the 25, with the phone at `thermal=Severe` or hotter:

- **Pass:** no 2 s window under 28 fps, at most 1% of frames missed (`missed` over `on time`), `live_bytes` and the meminfo total flat, and no fight's checksum differs.
- **Fail:** 30 fps isn't held by those lines. The answer is then in which stage grew: `render_ms` or a GPU frame near 33 ms, against spec §3.5's table, and it decides the ladder in spec §6.3 (dynamic resolution, optional passes).
- **Not throttled:** if `thermal` never reaches `Severe` in 25 minutes, that's a result, and the phone passes only as far as it went: record the highest state, say so, and run again warmer (charging from a wall socket, in the sun, under a cover, or after 15 minutes of `--tier mobile-high`). At a cold state the test hasn't asked its question. Mobile-Low at 30 fps may simply not heat some phones, which would itself be good news, and a reason to rerun at Mobile-High.

A crash ends the run, and the log's last lines and the OS's crash report are the finding.

### What to record

Phone model, OS, build commit, room temperature, on charge or not. A line every 5 minutes: fps range, worst `worst_ms`, missed, thermal state, `live_bytes`, meminfo. The minute `thermal` first reached each level, the fights played and the checksum. On both reference phones, per spec §3.5: an iPhone 12 and a Snapdragon 865-class phone.

## Rehearsal

Run on 2026-11-02 on an Apple M5 (24 GB, macOS 27.0.1, AC power), with other agents building beside it, on 410cf24b, which is before WA-3's clocks and the review's fixes. The second table says what ran on 7a28c828, the review's top, and the third what ran on `main` at 69d58dc2 once the outside review's fixes had landed: the same procedures, taken again. "Load" is the 1-minute load average. Builds are release `dev` unless a row says otherwise. The emulator is a private headless `sapphire_api36` and the simulator a private iPhone one, deleted afterwards. **Both draw on this Mac's GPU, and neither says what a phone does.** Nobody played anything: every press came from a script or a synthetic touch.

### What ran

| Exit test | What | Saw |
|---|---|---|
| 3 | `cargo xtask replay`, with `--list` and `--replay arena-fight-won` | 11 replays, 19,318 ticks, every checksum, no allocation. Mean step 2.3–4.6 µs and longest 69–255 µs over two runs |
| 3 | `cargo --locked xtask --locked replay` and `cargo test -p sapphire_sandbox --test replays -- --ignored --test-threads=1` | Both pass |
| 3 | An offscreen recording checked by hand (`--offscreen --arena --record … --scenario arena-fight --script …`, then `sapphire_replay check`) | 1,189 ticks. Log and checker agree on `2ab1ca4951fd2875` |
| 1, 3 | A fight by real multi-touch on the emulator, recorded (`--arena --record z3-touch.sreplay --scenario arena-fight --tier mobile-low`), fetched with `run-as` and checked on the Mac | 2,621 ticks, 156 button events, 31 hits. Back, Back left it cleanly (`main returned status=0`). Device and Mac both `458467478718ac11`, no allocation. Copied into `tests/replays/`, `cargo xtask replay --update` took it and all 12 passed. Taken out again, so it isn't in the suite |
| 2 | A real save of `player.moves.ron` on the Mac, Desktop-Low at 1280×720, `--offscreen --arena --fight --script attempts` | Warm over 25 rounds: median 487 ms, p90 765, most 1,183. Fresh process's first edit, over 4: median 556, most 585. `since_ms` median 359. Load 11–17, longest frame 39 ms |
| 2 | `link push` to the same | Warm: median 436 ms, p90 887, most 1,338. First edit: median 223, most 508. Tool 6–26 ms. Load 15–26, longest frame 49 ms |
| 2 | T2's path: a real save of `slice.moves.ron` under `--offscreen --record … --scenario duel --script attempts` | Warm over 20 rounds: median 378 ms, p90 461, most 585. Fresh process's first edit, over 3: median 351, most 398. Load 4–8, longest frame 12 ms |
| 2 | `link push` to the emulator, Mobile-Low, `adb forward` to a private port | Over 20 rounds: median 259 ms, p90 704, most 906 (the first edit after launch). Tool median 28 ms, most 51. 30 fps |
| 2 | `cargo xtask link watch content/combat/player/player.moves.ron` on the emulator | Save to attempt 517, 270, 489 and 504 ms |
| 2 | `link push` to the simulator, Mobile-Low, on a private port | Over 16 rounds: median 357 ms, p90 657, most 843. Tool median 21 ms, most 41. Load 110–190. `link capture` of 2622×1206 took 361 ms |
| 2 | A cook, then a push, on the emulator (`cargo xtask content --cook mobile`, `link push`, the enemy's graph) | 1.35 s and 0.13 s, 1.0 KB sent |
| 1, 2 | Every Save and Cook row of "What changes what", on a running fight at 640×360 | The times in those tables. Load 20–30 |
| 1 | `cargo xtask bundle --platform macos --incremental --features dev` | Builds and bundles. Not launched, since that opens a window |
| 2 | The desktop's commands as written, with a private address: `cargo xtask run … --offscreen --size 1280x720 --arena --fight --script attempts`, then `cargo xtask link status`, `push /tmp/tune/player.moves.ron` and `capture` | Quality tier Desktop-High. Push 16 ms, `since_ms` 415. Capture 145 ms |
| 2 | A restart: `cargo xtask run --platform desktop --incremental --features dev -- --offscreen --size 640x360 --tier desktop-low --arena --fight --script fight-back`, from the command to a `status` reply, nothing changed | 1.3–1.8 s, and 2.0–2.4 s under `--release`. A window adds whatever it adds. The fight ended on the same checksum as `--release`'s, `0dfb07dd0da45a9c`. Load about 8 |
| 2 | A rebuild, the same command after `run_speed: 6.0` became `6.5` in `profile.rs`, when it was code | 3.6–4.2 s from the command to a `status` reply. The fight's checksum moved to `65ed657c12a51555`, and went back when the edit was undone. Load about 7 |
| 2 | That edit since it moved into a document: a real save of `run_speed` in `player.moves.ron`, Desktop-Low at 1280×720, `--offscreen --arena --fight --script laps`, write to the log's `the next step moves by the new numbers` | Median 136 ms, p90 144, most 149 over 25 saves that flipped 6.0 and 8.5 while running, and 135–139 ms as a fresh process's first edit. About 100 ms of it is hot reload's debounce, and take to step is a median of 14.6 ms. The first step logs a speed of 7.5 m/s either way, one tick's change from the old number. Longest frame 23.6 ms. Load 6–7 |
| 2 | One-line edits to what the sheet calls Rebuild, the build alone | `--incremental`: 1.4 s (the HUD's margin), 1.7 s (a spring's limit), 2.1 s (run speed), 2.8 s (a function in the renderer), 4.1 and 5.5 s (a function added to `sapphire_core` and to `sapphire_math`, 19 and 22 crates). Load about 10. A plain debug build: 1.3–2.1 s on doc comments and small edits. `--release`: 76–152 s with 4 build jobs, load 17–33. First builds after a cook: 130 s, 94 s and 147 s with 4 jobs |
| 2 | One whole fight on those three builds (`--bench 1 --tier desktop-low --size 1920x1080 --arena --replay tests/replays/arena-fight-won.sreplay --cues --hud live --blade on --time-of-day 10`), alternating, least of 3 rounds after a discarded one | CPU frame p50 0.54 ms `--release`, 0.82 ms `--incremental`, 1.44 ms debug. GPU frame p50 5.14, 4.90 and 8.30 ms, p99 7.94, 7.10 and 14.99 ms. Load 7–13 |
| 4 | Its Android command as written, no `dev`, on the emulator | 8.5 minutes, 19 fights, one checksum (`0dfb07dd0da45a9c`), no allocation in a step. `live_bytes` 21.35–21.43 MB, PSS 168.7 MB, `thermal=Nominal` throughout. Load reached 328 and fps fell as low as 4.4 for it, then came back to 30, so it times nothing. The tool exits 1 at `force-stop`, as it should for a killed process |
| 4 | Its script on the simulator (a `dev` bundle from `cargo xtask bundle --platform ios-sim --release --features dev`) | 3 fights, the same checksum as the emulator and the Mac. 30 fps on the display link, `live_bytes` 23.0 MB, `thermal=Nominal` |
| 4 | `cargo xtask bundle --platform ios --release`, signed ad hoc, which checks everything but the signing | Builds and bundles. No device installs it |
| 4 | The thermal reading, by `adb shell cmd thermalservice override-status 3`, then `reset` | `thermal=Serious`, then back. The simulator and an unforced emulator read `Nominal`, and an iPhone's real states are unproven |
| 1 | `--debug-draw combat --cues --hud live`, `--springs off`, `--debug-overlay=combat`, `--party --script party-swap`, `--time-of-day 19.75`, each offscreen with a capture | All ran, and the pictures show what they should |
| 1 | The dummy recipe under `--script fight-back` | After 75 s the player has 240 of 300 and the warrior 3,886 of 5,000 |
| 1 | `sapphire_editor content/combat/player/player.moves.ron --capture <png>` | The timeline and the clay figure draw on the real moves. On the CPU, with no window |

### What ran on the review's tree (7a28c828)

Offscreen at 640×360, `--incremental`, Desktop-Low, load about 5. These ran before a rebase, on a commit that differs from 7a28c828 by one test's calls and x86-64's checksums.

| What | Saw |
|---|---|
| A save of `character.animgraph.ron` in `--arena --fight --script attempts` | Reloaded in 134 ms: `character's animation graph, from the next state's start` |
| A push of the same | Exit 0 in 7 ms, with the same reply |
| A push of `warrior.animgraph.ron` | Then exit 1, refused by name. Since the review's leftovers, exit 0 in 12 ms: `enemy's animation graph, from the next state's start` |
| A save of `warrior.animgraph.ron` | Then nothing, in 4 s. Since the leftovers, reloaded with the same line |
| A save of `player.moves.ron` with `cancles:` | Refused in 123 ms, naming the line, the field and `MoveDocument` |
| `--capture … --arena --hud live --hud-paused --capture-ticks 30` | The veil and the two-bar mark in the frame's middle, read from the picture |
| `--script fight-back`, one fight | The same checksum as on 410cf24b, `0dfb07dd0da45a9c` |
| `cargo xtask replay` | 11 replays pass, on the `fight` and `party-swap` checksums the review moved |

A last check of this page against the code ran the first command with `--dry-run` on a clean checkout, with 3 build jobs: it cooked, built and printed the launch in 4 min 23 s and changed no tracked file, and that's how `tee` was found to keep nothing while `target/` doesn't exist.

### What ran on main at 69d58dc2

Run on 2026-11-03 on the same M5, after the outside review's 48 fixes and the optimization work, with six or more other agents building beside it. Load ran from 4.5 to 670 through the day, and each row says what it was. Builds and rounds are as in the first table, and files were saved and put back the same way, by a harness kept outside the tree. Rounds were spaced at random. To tell the tree from the machine, 410cf24b was exported, built with its own target directory and benched in alternation with this one.

| Exit test | What | Saw |
|---|---|---|
| 3 | `cargo xtask replay`, five times and five more | 11 replays, 19,318 ticks, every checksum, no allocation, all ten. The first five, load 40–119: mean step 2.9–8.7 µs, longest 70–7,870 µs, 0.07–0.11 s of steps in all. The second five, load about 56: mean 3.0–104 µs, longest 37–73 ms on three different replays, 0.24–0.49 s of steps |
| 3 | `cargo --locked xtask --locked replay` and `cargo test -p sapphire_sandbox --test replays --locked -- --ignored --test-threads=1` | Both pass. CI's Linux and Windows `Replays` passed at this commit, and its macOS jobs were cancelled after 15 minutes without a result, so macOS's word is this Mac's |
| 3 | An offscreen recording checked by hand, as in the first table | 1,200 ticks. Log and checker agree on `2daca18247149e94`. Longest step 66 µs |
| 1, 3 | A fight by real multi-touch on the emulator, recorded, fetched with `run-as` and checked on the Mac | 1,626 ticks, 100 button events, 31 hits. Back, Back left it cleanly (`main returned status=0`). Device and Mac both `2089106aef403899`, no allocation. Not added to the suite |
| 2 | A real save of `player.moves.ron` on the Mac, Desktop-Low at 1280×720, `--offscreen --arena --fight --script attempts`, moving `light_1`'s `hitstop` | Warm over 50 rounds in two runs: median 497 ms, p90 879, most 1,133. Fresh process's first edit, over 8: median 519, most 824. `since_ms` median 364. The first move on the new data was the edited one in 27 of 58. Load 6–12, longest frame 38 ms |
| 2 | `link push` to the same | Warm over 50: median 397 ms, p90 976, most 1,052. First edit, over 8: median 445, most 854. Tool 5–27 ms, median 12. Load 7–10, longest frame 55 ms |
| 2 | `link push` to the emulator, Mobile-Low, `adb forward` to a private port | Over 20 rounds: median 420 ms, p90 742, most 966. Tool median 29 ms, most 58. 30 fps, longest frame 100 ms. Load 34–38 |
| 2 | `link watch` on `player.moves.ron` on the emulator | Save to attempt 186, 641, 251, 199, 322 and 399 ms. Load about 35 |
| 2 | `link push` to the simulator, Mobile-Low, on a private port | Over 16 rounds: median 289 ms, p90 778, most 878. Tool median 22 ms, most 37. Load 361–476. `link capture` of 2622×1206 took 404 ms |
| 2 | A cook, then a push, on the emulator (`cargo xtask content --cook mobile`, `link push`, the enemy's graph) | 0.72–0.92 s and 0.13–0.17 s, 1.0 KB sent, after a first cook that had the cooker to rebuild. Load 33–35 |
| 1, 2 | The save and cook rows of "What changes what" that have a time, on a running fight at 640×360 | `default_camera.ron` median 127 ms (123–135), `character.animgraph.ron` 125 (114–136), `warrior.animgraph.ron` 122 (115–142), each of 7. Pushes of the graphs 2–18 and 1–16 ms. `cancles:` refused in 132 (114–142), naming the line, the field and `MoveDocument`. A material, a graph and a pose: a cook of 0.63–0.75 s, then `asset swapped in` 124–166 ms later. Load 4.5–7.4 |
| 2 | A restart, the command from the first table to a `status` reply, nothing changed | `--incremental` 1.38–1.58 s, and one of 8.4 in 5. `--release` 1.46–1.55 s. Load about 24 |
| 2 | The same command after a one-line edit (`swing_limit` in `sapphire_anim`, since `run_speed` is a document now) | 4.3–4.6 s, and one of 10.4 in 4. Load 24–27 |
| 2 | `run_speed` in `player.moves.ron`, as in the first table | Median 142 ms, p90 152, most 164 over 50 saves in two runs, and 132–154 ms as a fresh process's first edit, over 8. Take to step a median of 12.9 ms. The first step logs 7.5 m/s while running, one tick's change. Longest frame 39 ms. Load 7–13 |
| 2 | One-line edits, the build alone, with 3 jobs, three of each | `--incremental`: 1.8–2.1 s (a spring's limit), 3.3–3.6 s (a line in the sandbox's HUD), 3.8–4.0 s (a function in the renderer), 5.2–6.7 s (a function added to `sapphire_core`, 24 crates), 10.8–11.4 s (a function added to `sapphire_math`, 29 crates). Load 25–45. `--release`, a spring's limit, four times: 85–154 s. Load 17–30 |
| 2 | One whole fight on three `dev` builds, `--release`, `--incremental` and debug (`--bench 1 --tier desktop-low --size 1920x1080 --arena --replay tests/replays/arena-fight-won.sreplay --cues --hud live --blade on --time-of-day 10`), alternating, least of 3 rounds after a discarded one | CPU frame p50 0.94 ms, 0.94 ms and 2.28 ms. GPU frame p50 7.48, 7.70 and 8.59 ms, p99 10.64, 11.12 and 15.55 ms. Load 34–75, and the machine's GPU was busy: the same tier read 4.2 ms in a quieter set. All three, and a `--release` build with no `dev`, end this replay on `7c587273e63e74a9` |
| 4 | Its Android command as written, no `dev`, on the emulator | 8.5 minutes, 20 fights, one checksum (`f316c16f9817df40`), no allocation in a step. `live_bytes` 21.36–21.45 MB, PSS 167 MB at 5 minutes and 174 at 8.5, `thermal=Nominal`. Load reached 670 and fps fell as low as 2.0 for it, then came back to 30, so it times nothing |
| 4 | Its script on the simulator (a `dev` bundle from `cargo xtask bundle --platform ios-sim --release --features dev`) | 3 fights, the same checksum as the emulator and the Mac. 30 fps on the display link, `live_bytes` 23.0 MB, `thermal=Nominal`. Load 360–670 |
| 4 | `cargo xtask bundle --platform ios --release`, and `--platform macos --incremental --features dev` | Both build and bundle. Neither launched |
| 4 | The thermal reading, by `adb shell cmd thermalservice override-status 3`, then `reset` | `thermal=Serious`, then back |
| 4 | Spec §3.5's fight bench and soak | Spec §3.5 has them. `arena-fight-won` took 20 rounds of each desktop tier and 25 of each mobile one, and the soak ran twice |
| 1 | `--debug-draw combat --cues --hud live`, `--springs off`, `--debug-overlay=combat`, `--party --script party-swap`, `--time-of-day 19.75`, each with a capture | All exit 0 and write their pictures |
| 1 | `sapphire_editor content/combat/player/player.moves.ron --capture <png>` | Exit 0 |

**Not taken again:** the dummy recipe's health after 75 s, T2's `slice.moves.ron` duel path, the second table's rows that have no time, and the fuzz run the go/no-go page cites, whose harness is gone.

**The two trees.** `fight-back` ends on `f316c16f9817df40` here against `0dfb07dd0da45a9c` before: the camera's new colliders moved every arena checksum (cef661e5). Between 410cf24b's binary and this one, alternating at load 16–33: CPU frame p50 1.07 to 0.83 ms on Desktop-Low and 0.84 to 0.76 on Mobile-Low, `record` 841 to 608 µs and 600 to 520, allocations 799.3 to 745.6 and 483.0 to 480.8, Mobile-High's prepasses 0.29 to 0.14 ms, and no GPU frame that moves past what either binary does by itself. A `--replay`'s new `Combat` went the other way, a median of 6.9 to 8.8 ms and about 600 more allocations.

### What didn't run, and why

- **Any desktop window,** because agents may not open one. So `cargo xtask run --platform desktop` and `--platform macos` without `--offscreen`, `--arena --record` in a window, the pointer's capture, the pause on losing focus, the veil on a real window, the overlay's keys and everything in the three reviews.
- **A gamepad, rumble, sound.** No pad is attached, and nobody can listen.
- **`cargo xtask editor`,** whose window nobody has opened.
- **A phone,** which doesn't exist here. So `cargo xtask run --platform ios`, `iproxy`, `devicectl`, Xcode's gauges, and any thumb on the touch controls.
- **A 25-minute soak.** The emulator's 8.5 minutes show the route works, and an emulator doesn't heat.
- **A touch on iOS.** `simctl` can't inject one, so the simulator's script pressed for it.

### What it found

- **Nothing read the OS's thermal state,** so exit test 4 had nothing to read on an iPhone. `Platform::thermal_state` is new, and `frame stats` now carries `thermal` and `live_bytes`.
- **A fight's graphs had no document route.** On 410cf24b the docs and the tool's usage said a saved graph reached a running fight, and it reached only `--graph`'s show. The tuning review found the same thing and gave the character's graph a route, and `warrior.animgraph.ron` has one since the review's leftovers.
- **`patience` stops at 3,600 ticks,** so the dummy swings about once a minute, and doesn't stand idle for good as a first draft of this file said.
- **A timing script locks onto `attempts`' beat.** The first harness pushed at a fixed spacing and read 195 ms every round. Rounds here are spaced at random, so they sample the wait.
- **`link watch` pushed a named document twice** when the device listed it too. For moves the second was "the same moves", and harmless, but a graph, the camera's tuning and the cue table have no such check, so one save counted as two edits in `link status`. It's watched once since the review's leftovers.
- **The attempt line doesn't always name the edited move.** It names the first move to start on the new data, 86 times in 124 rounds the edited one. The numbers here are to that line.
- **Fights after an edit end on another checksum,** because they start from the edit, and a relaunch goes back to the cook. Compare checksums only across fights with no edit.
- **A one-line edit took 76–152 s under `--release`,** with its thin LTO and no incremental compilation. `cargo xtask run --incremental` is new, and the sheet's commands use it.
- **A timing harness's saves reach everything that watches that checkout.** The retake's second soak ran beside its emulator rounds, and took their edits of `warrior.animgraph.ron`: three fights ended on other checksums for it, which is the rule above and not a divergence. Give a soak its own checkout, or don't save beside one.
- **A round's GPU p50 says more about the machine than the tree on the mobile tiers.** On the retake's day Mobile-Low's rounds read 1.4–3.8 ms and 410cf24b's 2.7–3.1 beside them, against 1.35 on a quieter day, while each tick's least across rounds came back to where it was. Read the worst moments' table, or pair a base binary, before believing a GPU row moved.
- **The fight's first step allocates, outside the simulation.** `step_allocations` reads 3 on a first fight's first tick and 25 on a later fight's, on both trees, and `sim_allocations`, R6's count, stays 0. Not chased.
