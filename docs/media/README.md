# Media

The images on the [README](../README.md), and how each was made. Every screenshot is a frame the engine drew. The sandbox rendered them offscreen on Metal at the Desktop-High tier (Mobile-High for the phone's), at 2560×1440 (3200×1372 for the hero). Each was then resized to 1800 or 1200 px wide and saved as a JPEG. Nothing was painted over but the labels on the grids of four. All were taken from 0.3.0's code but the hero, the day and the aurora. Those three are from 7845aeac, and 0.3.0 draws them the same to the eye.

To render one again, from the repository root:

```bash
cargo xtask content --cook desktop
cargo build --release -p sapphire_sandbox --locked
SAPPHIRE_CONTENT_DIR=$PWD/target/content/desktop/ target/release/sapphire_sandbox --capture <file>.png --size 2560x1440 <arguments below>
```

The nature zone is the benchmark's, generated and never shipped. For its two pictures, cook it with `cargo xtask bench-content --with-content` and point `SAPPHIRE_CONTENT_DIR` at `$PWD/target/bench/ci/with-content/desktop/`.

- **Ambient occlusion:** the tier's own. The goldens pin it off with `--ao off`, and these don't.
- **UI scale:** an offscreen capture draws the UI at one pixel per point. So `--ui-scale 2` and `--display-scale 2` give the menus and the HUD the size they'd have on a 2× display.

| File | Arguments | Shows |
|---|---|---|
| `hero.jpg` | `--size 3200x1372 --capture-ticks 90 --look-dev street --time-of-day 21 --tier desktop-high --capture-frames 32` | The lantern street at 21:00 |
| `feature-face.jpg` | `--capture-ticks 90 --look-dev face --time-of-day 17.5 --tier desktop-high --capture-frames 32` | Anime face shading: the SDF face shadow, eye and hair highlights, outlines |
| `feature-day.jpg` | `--capture-ticks 90 --look-dev wide --time-of-day <13, 18.5, 19.75, 23> --tier desktop-high --capture-frames 32` | One camera at four hours, labelled in Oxanium |
| `feature-combat.webp` | `--size 960x540 --capture-ticks 300 --cues --arena --replay tests/replays/arena-skirmish.sreplay --time-of-day 17.5 --tier desktop-high --blade on --capture-frames 300 --capture-every 2` | The skirmish at golden hour. Ticks 20 to 230, every second frame, resized to 800 px and encoded with `img2webp -loop 0 -lossy -q 50 -m 6 -kmin 9 -kmax 18 -d 33` |
| `feature-story.jpg` | `--capture-ticks 251 --tier desktop-high --game continue --progress tests/saves/ward-gate.progress.ron --game-forward --game-language ja --display-scale 2` | The game as it ships: the court gate's cutscene, the warden's line subtitled in Japanese, with Skip and Pause |
| `feature-game.jpg` | `--capture-ticks 90 --look-dev hero --time-of-day 18 --tier desktop-high --capture-frames 32 --ui-game title --ui-locale ja --ui-scale 2` | The title menu in Japanese, with the version in its corner |
| `feature-mobile.jpg` | `--capture-ticks 460 --cues --hud live --arena --replay tests/replays/arena-boss.sreplay --time-of-day 10 --tier mobile-high --blade on --capture-frames 32 --capture-step 1 --display-scale 2` | The boss fight on the touch HUD, a blow's danger zone on the ground. The Mobile-High tier, on the desktop cook |
| `feature-nature.jpg` | `--zone nature --shedding off --zone-walk forest:2 --time-of-day 10 --capture-ticks 480 --tier desktop-high --capture-frames 32` | The generated nature zone's forest path |
| `feature-weather.jpg` | `--zone nature --shedding off --zone-walk falls --time-of-day 15 --capture-ticks 90 --tier desktop-high --capture-frames 32`, with `--weather-state clear --weather dry`, `--weather-state storm --weather 1,1`, `--weather-state snow --weather 0.2,0,0.8,0,0.2` and `--weather-state sandstorm --weather 0,0,0,0.7,0` | The same zone's falls in four weathers, labelled in Oxanium |
| `gallery-aurora.jpg` | `--capture-ticks 90 --look-dev sky --time-of-day 23 --tier desktop-high --capture-frames 32` | The square at night, under the aurora |
| `gallery-effects.jpg` | `--capture-ticks 120 --look-dev hero --time-of-day 21 --tier desktop-high --capture-frames 16 --capture-step 1 --vfx duel` | The duel's sword arc, sparks, flares and glints |
| `gallery-impact.jpg` | `--capture-ticks 50 --cues --arena --replay tests/replays/arena-captain.sreplay --time-of-day 10 --tier desktop-high --capture-frames 32 --capture-step 1 --blade on` | A heavy hit's speed lines |
| `sapphire-icon.png` | | Sapphire's icon, the maintainer's artwork. The app icon's master is [`platform/icon/icon.png`](../../platform/icon/icon.png) |
| `architecture.svg` | | The crate layers, drawn by hand from [`xtask/layers.toml`](../../xtask/layers.toml); update it when a crate moves |
