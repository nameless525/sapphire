//! A terrain push end to end (M6 W14c): a dev sandbox offscreen on the benchmark's nature zone takes a
//! `TerrainEdit` through live link's client, as the editor sends a brush's frame, answers that it drew the tile,
//! and refuses an edit of another zone and one of another side, changing nothing. Its capture after the push differs
//! from the one before at the edited cell's ground and nowhere else: the edit tints every sample inside the cell
//! the player arrives on, so each pixel the push changed is that ground, redder than it was, east of the cell's
//! west edge, on which the player stands, but for the few far-off pixels that flicker between any two frames. A push
//! of cover that grows nothing inside the cell then places its grass again (M6 W14d's clause, carried by W14c's push):
//! the stage logs the chunks it marked to be placed again, more than none.
//!
//! It needs a `dev` build, a GPU and the `ci` benchmark cooked beside the content: `cargo xtask bench-content
//! --preset ci --with-content`, then `cargo test -p sapphire_sandbox --features dev --test terrain_link --
//! --ignored`. Without that cook, or on one the zone's format has moved past, it fails saying so. CI's app tests run
//! it on lavapipe.
#![cfg(feature = "dev")]

mod serve;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use sapphire_assets::pack::PackReader;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_livelink::protocol::{Capture, TerrainEdit, TileWrite, TileWrites};
use sapphire_livelink::{Client, LinkError};
use sapphire_time::Stopwatch;
use sapphire_zone::Zone;
use sapphire_zone::terrain::tile::channel_offsets;

/// How long a sandbox has to stand the zone and give the renderer its terrain, slowly on a CPU rasterizer.
const STARTUP: Duration = Duration::from_secs(300);
/// How long the zone has to finish streaming in once its terrain is drawn, and stand still
/// ([`App::stands_still`]): about 25 frames on Metal, many more seconds on a CPU rasterizer, so the bound is wide; it
/// costs nothing when the zone settles, and something that never stops moving still fails at it.
const SETTLE: Duration = Duration::from_secs(180);
/// The tint the edit paints over the cell: a strong red, which the layers' colour is multiplied by.
const RED: [u8; 4] = [255, 24, 24, 255];
/// The capture's size: small, so a CPU rasterizer draws a frame quickly.
const SIZE: (u32, u32) = (320, 180);
/// The most pixels two frames of the still zone differ by with nothing pushed, past the one-code flicker
/// ([`changed`]): none in seven pairs on Metal with the world's own effects off, whose ambient motes flickered a few
/// far-off pixels between green and yellow (up to 8 a pair, of 57,600, at line 47; a tinted cell changes some 17,000).
const FLICKER: usize = 12;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent).expect("apps/<app>").to_owned()
}

/// The shipped desktop cook with the `ci` benchmark's zones beside it (M5 X4), or a failure saying how to make it, as
/// `replays.rs`'s district does: a test asked for never passes on a cook that isn't there.
fn bench_content() -> PathBuf {
    let dir = workspace().join("target/bench/ci/with-content/desktop");
    assert!(
        dir.join("zone_nature.spack").is_file(),
        "no nature zone cooked beside the content in {}: run `cargo xtask bench-content --preset ci --with-content` \
         (it runs `cargo xtask content` first; CI's app tests lay it out from their bundle)",
        dir.display()
    );
    dir
}

/// The nature zone's cooked asset: its ID and bytes, from its pack or one of its parts.
fn nature_zone(content: &Path) -> Option<(AssetId, Vec<u8>)> {
    let mut packs: Vec<PathBuf> = fs::read_dir(content)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
                name.starts_with("zone_nature.") && name.ends_with(".spack") || name == "zone_nature.spack"
            })
        })
        .collect();
    packs.sort();
    packs.iter().find_map(|path| {
        let bytes = fs::read(path).ok()?;
        let reader = PackReader::new(&bytes).ok()?;
        let entry = reader.toc().entries().iter().find(|entry| entry.kind == AssetKind::Zone)?;
        Some((entry.id, reader.read(entry.id).ok()?.to_vec()))
    })
}

/// What the test needs of the zone: its ID, its tiles' side and the cell the player arrives on.
struct Nature {
    zone: AssetId,
    side: u32,
    cell: [i32; 2],
}

/// The nature zone as the cook in `content` has it, or why it can't be read: a cook at an older format among them, or
/// a zone that lost its terrain, its arrival or the arrival's tile.
fn nature(content: &Path) -> Result<Nature, String> {
    let (zone, bytes) = nature_zone(content).ok_or("no zone in the nature zone's packs")?;
    // The archive wants its bytes aligned: a fresh allocation of the asset's own is.
    let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::new();
    aligned.extend_from_slice(&bytes);
    let read = Zone::read(&aligned).map_err(|error| format!("the nature zone doesn't read: {error}"))?;
    let terrain = read.presentation.terrain.as_ref().ok_or("the nature zone has no terrain")?;
    let (side, spacing) = (terrain.side.to_native(), terrain.spacing.to_native());
    let arrival = (read.simulation.spawners.iter())
        .find(|spawner| spawner.spawns.as_str() == "player")
        .ok_or("no spawner of the player's in the nature zone")?;
    let size = (side - 1) as f32 * spacing;
    let at = |metres: f32| (metres / size).floor() as i32;
    let cell = [at(arrival.position[0].to_native()), at(arrival.position[2].to_native())];
    if !terrain.cells.iter().any(|tile| [tile.coord[0].to_native(), tile.coord[1].to_native()] == cell) {
        return Err(format!("the player arrives on cell {cell:?}, which has no tile"));
    }
    Ok(Nature { zone, side, cell })
}

/// The dev sandbox, offscreen on the nature zone, listening on a port of its own.
struct App {
    child: Child,
    /// Where it says it listens (`--live-link-address`), once it does.
    said: PathBuf,
    log: PathBuf,
}

impl App {
    fn start(content: &Path, log: PathBuf) -> Self {
        let file = fs::File::create(&log).expect("a log");
        // A port the OS hands it, said in a file beside the log once it listens, so no other run's tool meets it
        // (M6 line 51).
        let said = log.with_extension("address");
        let _ = fs::remove_file(&said);
        // As still as the zone stands: the hour pinned, no wind, no temporal antialiasing, a sky with no clouds,
        // none of the world's own effects (the ambient life's motes fly about the eye, M6 V9), and the passes the
        // `terrain-nature-*` goldens pin off.
        let child = Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"))
            .args(["--offscreen", "--size", &format!("{}x{}", SIZE.0, SIZE.1), "--frames", "72000"])
            .args(["--no-hot-reload", "--live-link", "listen=127.0.0.1:0", "--live-link-address"])
            .arg(&said)
            .args(["--zone", "nature"])
            .args([
                "--time-of-day",
                "10",
                "--tier",
                "desktop-high",
                "--aa",
                "off",
                "--wind",
                "0",
                "--ao",
                "off",
                "--world-effects",
                "off",
            ])
            .args(["--no-probe-grid", "--no-reflection-probes", "--no-fog-volumes", "--plain-sky"])
            .env("SAPPHIRE_LOG", "info,sapphire::stage::grass_push=debug")
            .env_remove("RUST_LOG")
            .env("SAPPHIRE_CONTENT_DIR", content)
            .arg("--quit-on-stdin-eof")
            .stdin(Stdio::piped())
            .stdout(file.try_clone().expect("the log"))
            .stderr(Stdio::from(file))
            .spawn()
            .expect("the sandbox starts");
        Self { child, said, log }
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn assert_running(&mut self) {
        if let Some(status) = self.child.try_wait().expect("the sandbox's status") {
            panic!("the sandbox exited with {status}:\n{}", self.log());
        }
    }

    fn connect(&mut self) -> Client {
        let started = Stopwatch::start();
        loop {
            if let Some(address) = fs::read_to_string(&self.said).ok().and_then(|text| text.parse().ok())
                && let Ok(mut client) = Client::connect(address)
                && client.status().is_ok()
            {
                return client;
            }
            self.assert_running();
            assert!(started.elapsed() < STARTUP, "it never answered:\n{}", self.log());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits until the zone's terrain is on the renderer: an edit of no tiles is taken, and changes nothing.
    fn terrain_drawn(&mut self, client: &mut Client, nature: &Nature) {
        let started = Stopwatch::start();
        loop {
            let empty = TerrainEdit { zone: nature.zone, side: nature.side, tiles: Vec::new() };
            match client.push_terrain(empty) {
                Ok(applied) => {
                    assert_eq!(applied.tiles, 0, "an edit of no tiles draws none");
                    return;
                }
                Err(LinkError::Refused(why))
                    if why.contains("isn't on the renderer") || why.contains("no zone") => {}
                Err(error) => panic!("the terrain never came: {error}\n{}", self.log()),
            }
            self.assert_running();
            assert!(started.elapsed() < STARTUP, "the terrain never came:\n{}", self.log());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits until the zone stands still, and gives the last of three frames a moment apart each differing from the
    /// one before by [`FLICKER`] pixels at most. The zone goes on streaming in after its terrain is drawn: the grass
    /// ring places its chunks nearest first, at most 8 started a frame, and the meadow's farthest (M6 G11) lie in a
    /// band across the frame's middle, in by about the 25th frame on Metal and later on a CPU rasterizer; two still
    /// pairs in a row, so a moment that placed only chunks out of view doesn't pass for the end. Something that moves
    /// with nothing pushed never stands still, and fails here.
    fn stands_still(&mut self, client: &mut Client) -> Vec<[u8; 4]> {
        let started = Stopwatch::start();
        let mut before = pixels(&client.capture().expect("a capture"));
        assert_eq!(before.len(), (SIZE.0 * SIZE.1) as usize);
        let mut still_pairs = 0;
        loop {
            std::thread::sleep(Duration::from_millis(300));
            let still = pixels(&client.capture().expect("a capture"));
            let moving = changed(&before, &still);
            still_pairs = if moving.len() <= FLICKER { still_pairs + 1 } else { 0 };
            if still_pairs == 2 {
                return still;
            }
            self.assert_running();
            assert!(
                started.elapsed() < SETTLE,
                "{} pixels moved with nothing pushed, {} s on: {moving:?}",
                moving.len(),
                SETTLE.as_secs()
            );
            before = still;
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        serve::stop(&mut self.child, &self.log);
        // The address goes with the app; its log stays for a failure to show.
        let _ = fs::remove_file(&self.said);
    }
}

/// Where `a` and `b` differ by more than a code value in a channel, as `(x, y)`: a frame of the renderer moves some
/// far-off pixels by one between any two, the push or not.
fn changed(a: &[[u8; 4]], b: &[[u8; 4]]) -> Vec<(u32, u32)> {
    (a.iter().zip(b).enumerate())
        .filter(|(_, (a, b))| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > 1))
        .map(|(index, _)| (index as u32 % SIZE.0, index as u32 / SIZE.0))
        .collect()
}

/// The capture's pixels, RGBA8, a row at a time.
fn pixels(capture: &Capture) -> Vec<[u8; 4]> {
    let decoder = png::Decoder::new(std::io::Cursor::new(&capture.png));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut buffer = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut buffer).expect("a frame");
    assert_eq!((info.color_type, info.bit_depth), (png::ColorType::Rgba, png::BitDepth::Eight), "RGBA8");
    buffer[..info.buffer_size()].as_chunks::<4>().0.to_vec()
}

/// Every sample strictly inside the cell, tinted `RED`: a run a row of the tint channel, none on the edges the
/// cell shares with its neighbours, so their tiles draw as they did.
fn tint_inside(nature: &Nature) -> TerrainEdit {
    let side = nature.side as usize;
    let tint = channel_offsets(nature.side)[1];
    let row: Vec<u8> = RED.repeat(side - 2);
    let writes = (1..side - 1)
        .map(|j| TileWrite { at: (tint + (j * side + 1) * 4) as u32, bytes: row.clone() })
        .collect();
    TerrainEdit {
        zone: nature.zone,
        side: nature.side,
        tiles: vec![TileWrites { cell: nature.cell, writes }],
    }
}

/// Every sample strictly inside the cell grown no cover: density 0, so the grass the cell grew is gone once the
/// chunks it meets are placed again (M6 W14d's clause, which W14c's push carries).
fn bare_inside(nature: &Nature) -> TerrainEdit {
    let side = nature.side as usize;
    let cover = channel_offsets(nature.side)[3];
    let row: Vec<u8> = [0, 0].repeat(side - 2);
    let writes = (1..side - 1)
        .map(|j| TileWrite { at: (cover + (j * side + 1) * 2) as u32, bytes: row.clone() })
        .collect();
    TerrainEdit {
        zone: nature.zone,
        side: nature.side,
        tiles: vec![TileWrites { cell: nature.cell, writes }],
    }
}

/// The chunks each logged push marked to be placed again, in order (the `grass_push` target's debug lines).
fn grass_placed_again(log: &str) -> Vec<u32> {
    (log.lines().filter(|line| line.contains("a terrain push places grass again")))
        .filter_map(|line| {
            line.split_whitespace().find_map(|word| word.strip_prefix("chunks=")?.parse().ok())
        })
        .collect()
}

#[test]
#[ignore = "needs a dev build, a GPU and the `ci` benchmark beside the cooked content (`cargo xtask bench-content --preset ci --with-content`)"]
fn a_terrain_push_draws_its_cell_and_refusals_change_nothing() {
    let content = bench_content();
    let nature = nature(&content).unwrap_or_else(|why| {
        panic!("{why}: cook it again with `cargo xtask bench-content --preset ci --with-content`")
    });
    let log = std::env::temp_dir().join(format!("sapphire_terrain_link_{}.log", std::process::id()));
    let mut app = App::start(&content, log.clone());
    let mut client = app.connect();
    app.terrain_drawn(&mut client, &nature);

    // The zone comes to stand all but still: two frames a moment apart differ by a few pixels at most, far off.
    let still = app.stands_still(&mut client);

    // Refused whole, changing nothing: another zone, and tiles of another side than the cook's.
    let mut elsewhere = tint_inside(&nature);
    elsewhere.zone = AssetId::from_text("7e44a1b0-0000-4000-8000-00000000c0de");
    match client.push_terrain(elsewhere) {
        Err(LinkError::Refused(why)) => assert!(why.contains("isn't the zone on stage"), "{why}"),
        other => panic!("another zone's edit wasn't refused: {other:?}"),
    }
    let mut other_side = tint_inside(&nature);
    other_side.side = (nature.side - 1) / 2 + 1;
    match client.push_terrain(other_side) {
        Err(LinkError::Refused(why)) => assert!(why.contains("samples a side"), "{why}"),
        other => panic!("an edit of another side wasn't refused: {other:?}"),
    }
    let refused = pixels(&client.capture().expect("a capture"));
    let moved = changed(&still, &refused);
    assert!(moved.len() <= FLICKER, "the refusals changed {} pixels: {moved:?}", moved.len());

    // The push: one tile drawn again, and on the next frame each pixel it changed is that cell's ground, redder,
    // but for a far-off flicker. The player stands on the cell's west edge facing along it, the camera behind, so
    // that edge runs up the frame's middle: no pixel left of it is the cell's.
    let applied = client.push_terrain(tint_inside(&nature)).expect("the push lands");
    assert_eq!(applied.tiles, 1, "{applied:?}");
    let after = pixels(&client.capture().expect("a capture"));
    let (mut redder, mut flicker) = (Vec::new(), Vec::new());
    for (x, y) in changed(&refused, &after) {
        let (was, now) = (refused[(y * SIZE.0 + x) as usize], after[(y * SIZE.0 + x) as usize]);
        // Redder: its green and blue fall, and its red against them rises (a far-off flicker between green and
        // yellow does one or the other, never both).
        let [(was_red, was_rest), (now_red, now_rest)] =
            [was, now].map(|pixel| (u32::from(pixel[0]), u32::from(pixel[1]) + u32::from(pixel[2])));
        if now_rest < was_rest && now_red * was_rest > was_red * now_rest {
            redder.push((x, y));
        } else {
            flicker.push((x, y, was, now));
        }
    }
    assert!(redder.len() > 1000, "the push reddened {} pixels", redder.len());
    assert!(
        flicker.len() <= FLICKER,
        "the push changed {} pixels it didn't redden: {flicker:?}",
        flicker.len()
    );
    let west = redder.iter().filter(|(x, _)| *x + 4 < SIZE.0 / 2).collect::<Vec<_>>();
    assert!(west.is_empty(), "pixels west of the cell reddened: {west:?}");
    let text = app.log();
    assert!(text.contains("live link took a terrain edit"), "{text}");

    // A push of cover: the cell grows no grass, so the grass ring places again each chunk the cell meets, through
    // the whole stage (W14d's clause). Read from the stage's log, not the capture: the player arrives in the
    // clearing, so the frame shows next to none of the cell's grass (one pixel moved on Metal).
    let marked = grass_placed_again(&text).len();
    let applied = client.push_terrain(bare_inside(&nature)).expect("the cover push lands");
    assert_eq!(applied.tiles, 1, "{applied:?}");
    let started = Stopwatch::start();
    let again = loop {
        let again = grass_placed_again(&app.log());
        if again.len() > marked || started.elapsed() > Duration::from_secs(60) {
            break again;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(
        again.len() > marked && again[marked..].iter().all(|chunks| *chunks > 0),
        "the cover push placed no grass again: {again:?}\n{}",
        app.log()
    );
    drop(app);
    let _ = fs::remove_file(log);
}
