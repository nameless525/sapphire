//! The game's show over `zone-trip`'s replay, frame by frame, from outside the crates (M3 W4), booted as the
//! game's window boots it (M4 H2): the wipe covers the screen from before the zone changes until the new zone's
//! first cells are in, nothing of either zone shows through it and nothing in it flickers ([`Seen::check_covered`]),
//! the first trip held long enough for it to show how far the load has got. And nothing's built on a frame that the
//! load didn't, or built or waited for on a frame at all. Then a game's flow on `ground-trip`
//! goes back to the title while its trip's wipe covers, and the title's run stands only once the trip's over,
//! where its scenario starts, rather than being carried through the rest of the trip (M3 Z3f), the stage taken
//! back there by a trip of its own under the same wipe (M3 G1b). And a game's run restarted in the hub after its
//! trip there goes home the same way, its run waiting at its first tick until the stage is there (M3 G1b).
//! And a game sent to the background while its trip swaps the zone (M6 Z3), whose scene the pause's screen holds
//! (M6 F7), draws the hub it comes back to as one whose renderer never holds.
//! In the hub its porter shakes hands with whoever stops in front of them, and the run is the same without (M7 I6).
//! And a run in a yard of crates and barrels (M7 D3b) starts over, and is left for one elsewhere and come back to, while a
//! stack of them falls: each is drawn where the ground has it, from the first frame of whichever run it's in.
//! Each trip brings its zone's look (M5 M6): the hub's day, rigs and probe grid in it, and the stage's day and
//! no grid again in the proving ground, which names the look-dev day. And each brings its zone's ground, which feet,
//! falls, the camera and sounds ask.
//!
//! The platform's loop must own the process's main thread, so this test supplies its own `main`
//! (`harness = false`). It needs a GPU and cooked content: `cargo xtask content`, then
//! `cargo test -p game_app --features dev --test zone_trip -- --ignored`. CI's `App tests` job runs it on lavapipe.
//! With `SAPPHIRE_HITCH_TIMED=1`, as `zero_hitches` takes it, a boot screen's frame over twice the tier's
//! interval fails it too: a release build on Metal, alone on the machine (M4 Z3e). Asked to run timed without
//! `--ignored`, it fails rather than skip (M4 H8).

#![allow(clippy::print_stdout, reason = "the trips' frames, for a look at CI's log")]

mod drive;

use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use game_app::{GameApp, GameShow};
use game_combat::combat::CombatOption;
use game_combat::documents::FightDocuments;
use game_combat::fight::fight_stage;
use game_combat::fight::trip::TripPhase;
use game_flow::boot::Boot;
use game_flow::document::FlowDocument;
use game_flow::flow::{FlowCommand, FlowState, Run};
use game_flow::game::{FlowContent, Game, GameSetup};
use game_ui::menus::{MenuDocument, PlayerSettings};
use game_ui::wipe::SLOW_AFTER;
use sapphire_gameplay::replay::RunStart;
use sapphire_gameplay::{ActorView, Prop};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_platform::{
    App, AppControl, AppInitError, AppMetadata, Event, GamepadAxis, GamepadButton, GamepadEvent, GamepadId,
    GamepadType, Platform, Timestamp,
};
use sapphire_render::quality::{QualitySettings, TierId};
use sapphire_rhi::wgpu;
use sapphire_stage::scene::joined::{Ending, HANDSHAKE, HoldBook, HoldNews};
use sapphire_stage::{
    CaptureTextures, Content, Readback, RenderMesh, RenderTransform, Stage, StageDesc, headless_gpu,
};
use sapphire_time::Stopwatch;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const WIDTH: u32 = 160;
const HEIGHT: u32 = 90;
/// How long a frame is on the view's clock, which the wipe's runs on.
const FRAME: Duration = Duration::from_millis(16);
/// How many frames the first trip's wipe covers at least: past [`SLOW_AFTER`], whatever the machine's shader cache
/// holds. The second's is as short as its load.
const LONG_COVER: usize = 80;
/// Past the replay's second entry, at tick 240, and the trip after it.
const TICKS: u64 = 260;
/// `ground-trip` in the proving ground, which its cart yard's clearing wins.
const FLOW: &str = r#"(type: "sapphire::game::FlowDocument", version: 1, data: (
    scenario: "ground-trip",
    zone: "e8c21831-7d98-4a79-b592-912b806cf3e2",
    beats: [(when: Cleared("5d3a9e21-7c44-4b0e-9f16-0a8ce3b7d214"), then: Victory)],
    music: (title: "waiting", victory: "cleared", defeat: "waiting"),
    holds: (banner: 2.0, defeat: 3.0, victory: 5.0),
))"#;
/// The hour of the hub's day's one key, and of its probe grid's.
const HUB_HOUR: f32 = 19.75;
/// Longer than a tier's renderer takes to build off the frame, even on lavapipe.
const MOST_CHANGE: Duration = Duration::from_secs(600);
/// More frames than a trip and a restart's wipe take.
const MOST_FRAMES: u32 = 2_000;

/// Draws the stage's next frame into a new texture and reads it back.
fn frame(stage: &mut Stage<GameShow>) -> Result<Vec<u8>, AppInitError> {
    let target = stage.target(WIDTH, HEIGHT, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let readback = Readback::new(&stage.gpu, WIDTH, HEIGHT);
    stage.render_capture_frame(&view, 1.0, Some(&readback))?;
    stage.check_gpu()?;
    readback.read(&stage.gpu).map_err(AppInitError::msg)
}

fn tick(stage: &Stage<GameShow>) -> u64 {
    stage.show.shown.fight.combat.as_ref().expect("a fight stands").simulation().tick()
}

/// The wipe's state, as of its last frame.
fn wipe_state(stage: &Stage<GameShow>) -> String {
    let wipe = stage.show.shown.wipe.as_ref().expect("a fight that travels has a wipe");
    wipe.tree().state().unwrap_or_default().to_owned()
}

/// Whether the stage has the hub's look (M5 M6): its one-key day and its grid of that key on the renderer,
/// or the proving ground's, the look-dev day of ten keys and no grid.
fn hub_look(stage: &Stage<GameShow>) -> bool {
    let keys = stage.scene.time_of_day().timeline().keys().len();
    let hours = stage.content.probe_hours();
    let on_renderer = stage.renderer.stats().ambient.grid;
    match (keys, hours, on_renderer) {
        (1, [HUB_HOUR], true) => true,
        (10, [], false) => false,
        _ => panic!(
            "neither zone's look: {keys} keys, a grid of {hours:?}, one on the renderer: {on_renderer}"
        ),
    }
}

/// The scenery everyone on the stage asks about, by its revision, which has to be that of the zone it's in: as many
/// colliders as the simulation meets there, each the same, and the same floor under where the player stands.
fn ground_of_its_zone(stage: &Stage<GameShow>) -> u64 {
    let ground = stage.scene.ground();
    let combat = stage.show.shown.fight.combat.as_ref().expect("a fight stands");
    let simulation = combat.simulation();
    let zone = stage.scene.zone_on_stage();
    let met = simulation.physics();
    let same =
        ground.scenery().map(|view| (view.id, view.pose)).eq(met.statics().map(|view| (view.id, view.pose)));
    assert!(same, "in {zone:?} the stage stands on {} colliders of another place", ground.scenery().count());
    let over = simulation.actor(combat.cast()[0]).expect("the player stands").position + Vec3::Y;
    let floor = ground.floor_below(over, 64.0);
    assert!(floor.is_some() && floor == met.floor_below(over, 64.0), "in {zone:?}, under {over}: {floor:?}");
    ground.scenery_revision()
}

/// A frame drawn while the wipe said it covered the screen.
struct Covered {
    pixels: Vec<u8>,
    /// How far the wipe showed the load to be, if it did, and the pixels it has for that: across, then down.
    progress: Option<(f32, [Range<u32>; 2])>,
}

impl Covered {
    /// The stage's last frame.
    fn new(stage: &Stage<GameShow>, pixels: Vec<u8>) -> Self {
        let tree = stage.show.shown.wipe.as_ref().expect("a fight that travels has a wipe").tree();
        let corner = tree.find("loading").expect("the wipe's corner for it");
        let progress = tree.is_visible(corner).then(|| {
            // The wipe lays out 720 points high on any target.
            let place = tree.screen_rect(corner);
            let scale = HEIGHT as f32 / 720.0;
            let span = |from: f32, to: f32| (from * scale).floor() as u32..(to * scale).ceil() as u32;
            let warm_up = stage.content.warm_up();
            let done = if warm_up.warming { warm_up.fraction() } else { 1.0 };
            (done, [span(place.min.x, place.max.x), span(place.min.y, place.max.y)])
        });
        Self { pixels, progress }
    }

    /// The pixels that differ from `other`'s, across and down.
    fn differing<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = (u32, u32)> + 'a {
        let pixels = |frame: &'a Self| frame.pixels.as_chunks::<4>().0;
        let pairs = pixels(self).iter().zip(pixels(other));
        let differ = pairs.enumerate().filter(|(_, (a, b))| a != b);
        differ.map(|(at, _)| (at as u32 % WIDTH, at as u32 / WIDTH))
    }
}

/// What one trip looked like, frame by frame.
#[derive(Default)]
struct Seen {
    covered: Vec<Covered>,
    /// The zone changed under one of them.
    swapped_covered: bool,
    /// Frames while the simulation was held.
    held: u32,
    /// The real time its frames took, and the longest of them (M4 H2's measure of a trip's hold).
    took: Duration,
    longest: Duration,
    /// The mesh pool's capacity as the wipe started, the most it and the buffers it gave back held at once, and its
    /// capacity and floor as the arrival ended, on the trip's first frame uncovering (M5 D9).
    pool_before: u64,
    pool_peak: u64,
    pool_after: Option<(u64, u64)>,
}

impl Seen {
    /// Nothing of either zone shows while the wipe covers, and nothing flickers. So every frame it covers is the same
    /// picture, but for how far the load has got: that's there from the frame the wipe has covered for
    /// [`SLOW_AFTER`], and on every one from then on. It changes no pixel outside the wipe's corner for it, and none
    /// at all while the load gets no further. At this size that's its word: its bar is under a pixel high, and
    /// `game_ui`'s tests of the wipe hold that.
    fn check_covered(&self, trip: usize) {
        let first = &self.covered[0];
        for (index, frame) in self.covered.iter().enumerate() {
            let covered_for = (index + 1) as f64 * FRAME.as_secs_f64();
            assert_eq!(
                frame.progress.is_some(),
                covered_for >= SLOW_AFTER,
                "trip {trip}: whether the load's progress shows, covered for {covered_for:.3} s"
            );
            let corner = frame.progress.as_ref().map(|(_, corner)| corner);
            let within = |(x, y): &(u32, u32)| {
                corner.is_some_and(|[across, down]| across.contains(x) && down.contains(y))
            };
            let stray = frame.differing(first).find(|at| !within(at));
            assert_eq!(stray, None, "trip {trip}: a pixel of covered frame {index} isn't the first's");
            if let Some((done, _)) = &frame.progress {
                assert!(frame.differing(first).next().is_some(), "trip {trip}: no progress in frame {index}");
                let before = &self.covered[index - 1];
                if before.progress.as_ref().is_some_and(|(was, _)| was == done) {
                    let flicker = frame.differing(before).next();
                    assert_eq!(
                        flicker, None,
                        "trip {trip}: covered frame {index} flickers, still {done} done"
                    );
                }
            }
        }
    }

    /// How many of the covered frames showed how far the load had got.
    fn showing_progress(&self) -> usize {
        self.covered.iter().filter(|frame| frame.progress.is_some()).count()
    }
}

fn mib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / f64::from(1 << 20))
}

/// The tier changed to the other desktop one at a pause after the trips (M4 H4): its renderer is built for the
/// zone they brought, with no probe grid of the hub they left, so nothing it draws is built on the frame.
fn tier_change_after_the_trips(stage: &mut Stage<GameShow>) -> Result<(), AppInitError> {
    let to = match stage.quality.active().id {
        TierId::DesktopHigh => TierId::DesktopLow,
        _ => TierId::DesktopHigh,
    };
    assert!(stage.content.zone_probe_grid().is_none(), "the trips end in the proving ground, with no grid");
    stage.quality.set_settings(QualitySettings { tier: Some(to), ..stage.quality.settings() });
    // A dev override of the encoder cap (M6 J3's `--max-encoders`), which the stage's own change must keep.
    stage.override_max_encoders(Some(2));
    stage.show.controls.set_paused(true);
    let waited = Stopwatch::start();
    while stage.quality.active().id != to {
        assert!(waited.elapsed() < MOST_CHANGE, "{to}'s renderer never came");
        stage.prepare_tier_change();
        if stage.show.holds_still() {
            let _ = stage.take_tier_change();
        }
        frame(stage)?;
    }
    let changed = waited.elapsed();
    assert_eq!(stage.graph.max_encoders(), 2, "the stage's tier change kept the encoder override");
    stage.override_max_encoders(None);
    assert_eq!(stage.graph.max_encoders(), stage.quality.tier().max_encoders, "and without it, {to}'s cap");
    for _ in 0..4 {
        frame(stage)?;
    }
    stage.show.controls.set_paused(false);
    let pipelines = stage.renderer.stats().pipelines;
    let on_frame = (pipelines.first_use_builds, pipelines.frame_thread_builds, pipelines.frame_waits);
    assert_eq!(on_frame, (0, 0, 0), "the change after the trips: {}", stage.renderer.first_use_report());
    println!("zone_trip: the change to {to} after the trips came in {:.0} ms", changed.as_secs_f64() * 1e3);
    Ok(())
}

/// Whether `SAPPHIRE_HITCH_TIMED=1` asks for a timed run, as `zero_hitches` takes it.
fn timed() -> bool {
    std::env::var("SAPPHIRE_HITCH_TIMED").is_ok_and(|raw| raw == "1")
}

/// Does it all in `init`, and the first frame exits.
struct OutsideCaller;

impl App for OutsideCaller {
    const METADATA: AppMetadata = AppMetadata {
        name: "Game Zone Trip Test",
        organization: "Sapphire",
        identifier: "dev.sapphire.game_zone_trip_test",
        version: GameApp::METADATA.version,
    };

    fn init(platform: &mut Platform) -> Result<Self, AppInitError> {
        let gpu = Arc::new(headless_gpu()?);
        let documents = FightDocuments::read(platform.content()).map_err(AppInitError::msg)?;
        let screens = MenuDocument::read(platform.content()).map_err(AppInitError::msg)?;
        let show = GameShow::new(documents, screens, PlayerSettings::default())?;
        let replay = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/zone-trip.sreplay");
        let option = CombatOption::Replay { path: replay, to_end: false };
        let boot = Boot::start(platform.host(), gpu, FORMAT, QualitySettings::default(), show, &option)?;
        let (mut stage, report) = boot.run_offscreen((WIDTH, HEIGHT), false)?;
        // Exit test 1 (M4 H2): from the boot screen's first frame, nothing was built on a frame or waited for.
        let booted = report.pipelines;
        assert_eq!((booted.frame_thread_builds, booted.frame_waits), (0, 0), "{report:?}");
        println!(
            "zone_trip: booted in {} frames, {:.0} ms; longest frame {:.1} ms ({}); {} pipelines warmed off the frame",
            report.frames,
            report.warm.as_secs_f64() * 1e3,
            report.longest_frame.as_secs_f64() * 1e3,
            report.longest_in,
            booted.warmed_off_frame,
        );
        // Exit test 1's limit for a load screen's frame (M4 Z3e): the arena's town stood with the fight's first part
        // held one 45 ms on an M5.
        assert!(
            !timed() || report.longest_frame <= report.interval_limit,
            "a frame of the boot screen took {:?} in its {} step, over {:?}",
            report.longest_frame,
            report.longest_in,
            report.interval_limit,
        );
        assert!(stage.show.shown.wipe.is_some(), "a fight that goes between zones has a wipe");
        // Play waits on the title for the fades the boot left to warm there (M4 C7), which no frame builds.
        let mut waited = 0;
        while stage.show.play_waits() {
            assert!(waited < 100_000, "the title's fades never built");
            frame(&mut stage)?;
            waited += 1;
        }
        stage.show.open_fight();

        let mut trips: Vec<Seen> = Vec::new();
        let mut zone = stage.scene.zone_on_stage();
        let mut ground = ground_of_its_zone(&stage);
        let mut frames = 0;
        // Frames after the first trip, in the hub it brought, with the hub's look (M5 M6).
        let mut in_hub = 0;
        while tick(&stage) < TICKS {
            stage.step();
            stage.show.drive_view(FRAME);
            let phase = stage.show.shown.fight.show.trip_phase();
            let covered_before = wipe_state(&stage) == "covered";
            let drawing = Stopwatch::start();
            let pixels = frame(&mut stage)?;
            let took = drawing.elapsed();
            frames += 1;
            assert!(frames < 20_000, "it never got to tick {TICKS}");
            let on_stage = stage.scene.zone_on_stage();
            let stats = stage.renderer.stats();
            if let Some(phase) = phase {
                if phase == TripPhase::Covering && trips.last().is_none_or(|seen| !seen.covered.is_empty()) {
                    trips.push(Seen { pool_before: stats.mesh_pool_capacity, ..Seen::default() });
                    // The first stays covered as one does with a tier change on its way.
                    stage.show.shown.fight.show.hold_trip_for_tier(trips.len() == 1);
                }
                let seen = trips.last_mut().expect("one's under way");
                seen.pool_peak = seen.pool_peak.max(stats.mesh_pool_capacity + stats.mesh_pool.retired);
                if phase == TripPhase::Uncovering {
                    // The arrival's just over.
                    seen.pool_after.get_or_insert((stats.mesh_pool_capacity, stats.mesh_pool.floor));
                }
                if phase.holds_simulation() {
                    seen.held += 1;
                }
                seen.took += took;
                seen.longest = seen.longest.max(took);
                if covered_before && wipe_state(&stage) == "covered" {
                    seen.covered.push(Covered::new(&stage, pixels));
                    if seen.covered.len() == LONG_COVER {
                        stage.show.shown.fight.show.hold_trip_for_tier(false);
                    }
                    seen.swapped_covered |= on_stage != zone;
                } else {
                    assert_eq!(
                        on_stage, zone,
                        "the zone changed on a frame the wipe didn't cover ({phase:?})"
                    );
                }
            } else {
                assert_eq!(on_stage, zone, "the zone changed with no trip");
            }
            // The first trip brings the hub, the second the proving ground.
            if phase.is_none() && !trips.is_empty() {
                let in_the_hub = trips.len() == 1;
                assert_eq!(hub_look(&stage), in_the_hub, "the look of the zone on stage, {on_stage:?}");
                in_hub += u32::from(in_the_hub);
            }
            // The scenery changes with the zone, and with nothing else.
            let scenery = stage.scene.ground().scenery_revision();
            assert_eq!(scenery != ground, on_stage != zone, "from {zone:?} to {on_stage:?} ({phase:?})");
            if phase.is_none() {
                ground_of_its_zone(&stage);
            }
            (zone, ground) = (on_stage, scenery);
        }
        assert!(in_hub > 0, "frames in the hub after its trip");
        assert!(!hub_look(&stage), "the proving ground's look after the trip out of the hub");

        assert_eq!(trips.len(), 2, "two entries by tick {TICKS}");
        for (index, seen) in trips.iter().enumerate() {
            assert!(seen.swapped_covered, "trip {index}: the zone changed under the wipe");
            assert!(seen.covered.len() >= 2, "trip {index}: {} frames covered", seen.covered.len());
            seen.check_covered(index);
            // M5 D9: the pool gave back the zone it left under the wipe, and stood at its floor as the arrival
            // ended.
            let (after, floor) = seen.pool_after.expect("it arrived");
            assert_eq!(after, floor, "trip {index}: the mesh pool ended above its floor");
            println!(
                "zone_trip: trip {index}'s mesh pool: {} MiB before, {} MiB after (its floor), at most {} MiB with \
                 the buffers it gave back",
                mib(seen.pool_before),
                mib(after),
                mib(seen.pool_peak),
            );
        }
        assert!(trips[0].showing_progress() > 0, "{} frames covered on purpose", trips[0].covered.len());
        let last = stage.show.shown.fight.show.last_trip().expect("it went");
        assert!(last.error.is_none(), "{last:?}");
        assert!(last.warm, "the hub had the proving ground coming: {last:?}");
        stage.show.shown.fight.check().map_err(AppInitError::msg)?;
        let first_uses = stage.renderer.stats().pipelines.first_use_builds;
        assert_eq!(first_uses, 0, "a trip built what the load didn't: {}", stage.renderer.first_use_report());
        // Exit test 1 (M4 H1, H2): the hub's prefetch warmed the proving ground up off the frame, and no frame
        // waited for it.
        let pipelines = stage.renderer.stats().pipelines;
        let on_frame = (pipelines.frame_thread_builds, pipelines.frame_waits);
        assert_eq!(on_frame, (0, 0), "a frame built or waited: {}", stage.renderer.first_use_report());
        println!(
            "zone_trip: {frames} frames, trips held {:?} frames and covered {:?}, of which {:?} showed the load's \
             progress; their frames took {:?} ms, the longest {:?} ms",
            trips.iter().map(|seen| seen.held).collect::<Vec<_>>(),
            trips.iter().map(|seen| seen.covered.len()).collect::<Vec<_>>(),
            trips.iter().map(Seen::showing_progress).collect::<Vec<_>>(),
            trips.iter().map(|seen| seen.took.as_millis()).collect::<Vec<_>>(),
            trips.iter().map(|seen| format!("{:.1}", seen.longest.as_secs_f64() * 1e3)).collect::<Vec<_>>(),
        );
        tier_change_after_the_trips(&mut stage)?;
        to_the_title_mid_trip(platform)?;
        restart_after_a_trip(platform)?;
        suspended_mid_trip(platform)?;
        the_hubs_porter_shakes_hands(platform)?;
        crates_stay_in_their_zone(platform)?;
        Ok(Self)
    }

    fn event(&mut self, _: &mut Platform, _: &Event) -> AppControl {
        AppControl::Continue
    }

    fn iterate(&mut self, _: &mut Platform) -> AppControl {
        AppControl::Exit
    }
}

fn flow_state(stage: &Stage<GameShow>) -> FlowState {
    stage.show.game().expect("a game's show").flow().state()
}

/// A frame of a game's show with no window: a step, the view and a picture.
fn play(stage: &mut Stage<GameShow>) -> Result<(), AppInitError> {
    stage.step();
    stage.show.drive_view(FRAME);
    frame(stage)?;
    Ok(())
}

/// A game's run that goes through the proving ground's exit, and the pause's way back to the title while the
/// trip's wipe covers the screen, before the hub's swapped in: the title's run waits for the trip to end, so
/// it stands at its scenario's start, in no zone it travelled to, and steps from its first tick.
fn to_the_title_mid_trip(platform: &mut Platform) -> Result<(), AppInitError> {
    let gpu = headless_gpu()?;
    let documents = FightDocuments::read(platform.content()).map_err(AppInitError::msg)?;
    let screens = MenuDocument::read(platform.content()).map_err(AppInitError::msg)?;
    let desc = fight_stage(StageDesc::new(platform.host(), &gpu, FORMAT, QualitySettings::default()));
    let mut content = Content::new(platform.host(), desc.character, desc.sky)?;
    let flow = FlowContent {
        document: FlowDocument::from_ron(FLOW).map_err(AppInitError::msg)?,
        registered: Vec::new(),
    };
    let game = Game::new(flow, GameSetup::default()).map_err(AppInitError::msg)?;
    let mut show = GameShow::new(documents, screens, PlayerSettings::default())?.with_game(game);
    let first = show.opening_run().expect("a game's run");
    let combat = show.shown.fight.prepare_stock_combat(&first, &mut content)?;
    let mut stage = Stage::new_with_content(gpu, desc, content)?.with_show(show);
    let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
    show.stand(combat, scene, content, renderer, gpu, quality.active().id)?;
    let ground = stage.scene.zone_on_stage();
    assert!(ground.is_some(), "the run stands in its zone");
    stage.show.choose(FlowCommand::NewGame);
    assert_eq!(flow_state(&stage), FlowState::Playing);
    for _ in 0..10 {
        play(&mut stage)?;
    }

    // Out through the ground's exit, to the hub, which nothing's fetched ahead: back to the title as soon
    // as the trip's wipe covers, while the hub's still to come.
    let Stage { show, scene, content, .. } = &mut stage;
    show.shown.fight.take_exit(scene, content, "to_proving_hub").map_err(AppInitError::msg)?;
    let mut frames = 0;
    while !(wipe_state(&stage) == "covered"
        && stage.show.shown.fight.show.trip_phase().is_some_and(TripPhase::holds_simulation)
        && stage.scene.zone_on_stage() == ground)
    {
        assert!(frames < MOST_FRAMES, "the trip's wipe never covered before the swap");
        play(&mut stage)?;
        frames += 1;
    }
    stage.show.choose(FlowCommand::Pause);
    stage.show.choose(FlowCommand::ToTitle);
    // The trip out ends in the hub; the title's run stands under the restart's wipe, and the stage goes home by a
    // trip of its own, which that wipe already covers: every frame a trip holds is covered, so nothing flashes
    // between the restart and the trip home, and the zone changes only under it.
    let (mut frames, mut home, mut out_over) = (0, 0, false);
    let mut zone = stage.scene.zone_on_stage();
    while !matches!(flow_state(&stage), FlowState::Title { .. })
        || stage.show.shown.fight.show.trip_phase().is_some()
    {
        assert!(frames < MOST_FRAMES, "never back at the title: {:?}", flow_state(&stage));
        let phase = stage.show.shown.fight.show.trip_phase();
        out_over |= phase.is_none();
        let covered_before = wipe_state(&stage) == "covered";
        play(&mut stage)?;
        frames += 1;
        if let Some(phase) = phase.filter(|phase| phase.holds_simulation()) {
            assert_eq!(wipe_state(&stage), "covered", "a trip holds under the wipe ({phase:?})");
            if out_over {
                home += 1;
            }
        }
        let on_stage = stage.scene.zone_on_stage();
        if on_stage != zone {
            assert!(
                covered_before && wipe_state(&stage) == "covered",
                "the zone changed uncovered ({phase:?})"
            );
        }
        zone = on_stage;
    }
    assert_eq!(flow_state(&stage), FlowState::Title { stood: Run::Saved });
    assert!(home > 0, "the stage went home by a trip");
    assert_eq!(stage.scene.zone_on_stage(), ground, "the title's run stands where its scenario starts");
    let last = stage.show.shown.fight.show.last_trip().expect("it went");
    assert!(last.error.is_none() && Some(last.zone) == ground, "{last:?}");
    let combat = stage.show.shown.fight.combat.as_ref().expect("the title's run stands");
    let sim = combat.simulation();
    assert_eq!(sim.current_zone(), None, "the title's run is where its scenario starts, not on a trip");
    assert_eq!(sim.tick(), 0, "and hasn't stepped");
    let first_uses = stage.renderer.stats().pipelines.first_use_builds;
    assert_eq!(first_uses, 0, "the trips built what the loads didn't: {}", stage.renderer.first_use_report());
    let pipelines = stage.renderer.stats().pipelines;
    let waited = pipelines.frame_waits;
    assert_eq!(waited, 0, "a frame waited for the hub's pipelines: {}", stage.renderer.first_use_report());
    println!("zone_trip: back to the title mid-trip in {frames} frames, and home in {home}");
    Ok(())
}

/// One frame: the steps, then the frame drawn and read back.
struct Drawn {
    /// Where the trip had got before the frame.
    phase: Option<TripPhase>,
    /// The wipe covered the screen before the frame and after it.
    covered: bool,
}

fn step_and_draw(stage: &mut Stage<GameShow>) -> Result<Drawn, AppInitError> {
    let phase = stage.show.shown.fight.show.trip_phase();
    let covered_before = wipe_state(stage) == "covered";
    play(stage)?;
    Ok(Drawn { phase, covered: covered_before && wipe_state(stage) == "covered" })
}

/// A run of `ground-trip` on its stage, and what started it.
fn stand_a_run(
    platform: &mut Platform,
    holds: HoldBook,
) -> Result<(Stage<GameShow>, CombatOption), AppInitError> {
    let gpu = headless_gpu()?;
    let documents = FightDocuments::read(platform.content()).map_err(AppInitError::msg)?;
    let documents = FightDocuments { holds, ..documents };
    let screens = MenuDocument::read(platform.content()).map_err(AppInitError::msg)?;
    let desc = fight_stage(StageDesc::new(platform.host(), &gpu, FORMAT, QualitySettings::default()));
    let mut content = Content::new(platform.host(), desc.character, desc.sky)?;
    let mut show = GameShow::new(documents, screens, PlayerSettings::default())?;
    let option = CombatOption::Run {
        scenario: "ground-trip".to_owned(),
        start: RunStart::default(),
        script: None,
        keep: None,
    };
    let combat = show.shown.fight.prepare_stock_combat(&option, &mut content)?;
    let mut stage = Stage::new_with_content(gpu, desc, content)?.with_show(show);
    let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
    show.stand(combat, scene, content, renderer, gpu, quality.active().id)?;
    stage.show.open_fight();
    Ok((stage, option))
}

/// A game's run out through the proving ground's exit into the hub, then restarted there as a game's flow
/// restarts one, with no wipe of the flow's over it: the new run stands in the proving ground, and the stage
/// goes back there by a trip of its own, under the trip's wipe, the run waiting at its first tick.
fn restart_after_a_trip(platform: &mut Platform) -> Result<(), AppInitError> {
    let (mut stage, option) = stand_a_run(platform, HoldBook::shipped())?;
    let ground = stage.scene.zone_on_stage().expect("the run stands in the proving ground");

    let Stage { show, scene, content, .. } = &mut stage;
    show.shown.fight.take_exit(scene, content, "to_proving_hub").map_err(AppInitError::msg)?;
    // How long the trip out held, in real time, warming the hub up, which nothing fetched ahead (M4 H2): its
    // wipe holds until the hub's pipelines are built, frames going on meanwhile.
    let (mut frames, mut held, mut longest) = (0, 0, Duration::ZERO);
    let trip = Stopwatch::start();
    while let Some(phase) = stage.show.shown.fight.show.trip_phase() {
        let frame = Stopwatch::start();
        play(&mut stage)?;
        longest = longest.max(frame.elapsed());
        held += u32::from(phase.holds_simulation());
        frames += 1;
        assert!(frames < MOST_FRAMES, "the trip out never ended");
    }
    let warmed = stage.show.shown.fight.show.last_trip().is_some_and(|trip| trip.warm);
    println!(
        "zone_trip: the trip to the hub took {frames} frames, {held} held, in {:.0} ms, longest {:.1} ms; \
         warm ahead: {warmed}",
        trip.elapsed().as_secs_f64() * 1e3,
        longest.as_secs_f64() * 1e3,
    );
    let pipelines = stage.renderer.stats().pipelines;
    let on_frame = (pipelines.frame_thread_builds, pipelines.frame_waits);
    assert_eq!(on_frame, (0, 0), "the trip built or waited: {}", stage.renderer.first_use_report());
    let hub = stage.scene.zone_on_stage();
    assert!(hub.is_some_and(|hub| hub != ground), "the stage went to the hub: {hub:?}");

    let Stage { show, scene, content, .. } = &mut stage;
    let fight = &mut show.shown.fight;
    let combat = fight.prepare_stock_combat(&option, content)?;
    fight.start_run(combat, scene, content).map_err(AppInitError::msg)?;
    assert_eq!(fight.show.trip_phase(), Some(TripPhase::Covering), "the restart takes the stage home");

    let mut zone = hub;
    let (mut held, mut swapped_covered) = (0, false);
    while let Some(phase) = stage.show.shown.fight.show.trip_phase() {
        let drawn = step_and_draw(&mut stage)?;
        frames += 1;
        assert!(frames < MOST_FRAMES, "the trip home never ended");
        let on_stage = stage.scene.zone_on_stage();
        if phase.holds_simulation() {
            held += 1;
            assert_eq!(tick(&stage), 0, "the run waits at its first tick for the stage ({phase:?})");
        }
        if on_stage != zone {
            assert!(drawn.covered, "the zone changed on a frame the wipe didn't cover ({:?})", drawn.phase);
            swapped_covered = true;
        }
        zone = on_stage;
    }
    assert!(swapped_covered, "the stage went home under the wipe");
    assert_eq!(stage.scene.zone_on_stage(), Some(ground), "the restarted run's stage is its own zone");
    let last = stage.show.shown.fight.show.last_trip().expect("it went");
    assert!(last.error.is_none() && last.zone == ground, "{last:?}");
    for _ in 0..10 {
        play(&mut stage)?;
    }
    let combat = stage.show.shown.fight.combat.as_ref().expect("the run stands");
    assert!(combat.simulation().tick() > 0, "the run goes on once the stage is home");
    assert_eq!(combat.simulation().current_zone(), None, "the run's in the zone it started in");
    let first_uses = stage.renderer.stats().pipelines.first_use_builds;
    assert_eq!(
        first_uses,
        0,
        "the trip home built what the loads didn't: {}",
        stage.renderer.first_use_report()
    );
    println!("zone_trip: a restart in the hub went home in {held} held frames");
    Ok(())
}

/// How many props the yard's document has.
const YARD: usize = 9;

/// Where the stage has the yard's props, by name: on its ground and drawn there, each by one mesh.
fn yard_on_stage(stage: &mut Stage<GameShow>, names: &[u64]) -> Vec<Mat4> {
    let ground = stage.scene.ground();
    assert_eq!(ground.props_refused(), 0);
    let mut near = 0;
    let places: Vec<Mat4> = (names.iter())
        .filter_map(|&name| ground.prop_named(name, &mut near))
        .map(|prop| Mat4::from_rotation_translation(prop.pose.rotation, prop.pose.position))
        .collect();
    let world = stage.scene.world_mut();
    let mut drawn = world.query::<(&RenderMesh, &RenderTransform)>();
    for place in &places {
        let there =
            drawn.iter(world).filter(|(_, transform)| transform.0.abs_diff_eq(*place, 1.0e-5)).count();
        assert_eq!(there, 1, "a mesh where the ground has it, at {}", place.w_axis);
    }
    places
}

/// When each mesh at `places` was put in, as the ECS counts.
fn came_in(stage: &Stage<GameShow>, places: &[Mat4]) -> Vec<String> {
    let world = stage.scene.world();
    let at = |place: &Mat4| {
        let there = world.iter_entities().find(|entity| {
            entity.contains::<RenderMesh>()
                && entity.get::<RenderTransform>().is_some_and(|at| at.0.abs_diff_eq(*place, 1.0e-5))
        });
        let ticks = there.and_then(|entity| entity.get_change_ticks::<RenderMesh>());
        format!("{:?}", ticks.expect("drawn there").added)
    };
    places.iter().map(at).collect()
}

/// `yard-trip`'s replay: out of the cooper's yard and over to the hub while the yard's stack comes down. It's started over in
/// the hub, which takes the stage home, and again in the yard with the stack on its way down. The yard's props are drawn
/// where the run has them while the stage shows the yard, and none in the hub.
fn crates_stay_in_their_zone(platform: &mut Platform) -> Result<(), AppInitError> {
    let gpu = headless_gpu()?;
    let documents = FightDocuments::read(platform.content()).map_err(AppInitError::msg)?;
    let screens = MenuDocument::read(platform.content()).map_err(AppInitError::msg)?;
    let desc = fight_stage(StageDesc::new(platform.host(), &gpu, FORMAT, QualitySettings::default()));
    let mut content = Content::new(platform.host(), desc.character, desc.sky)?;
    let mut show = GameShow::new(documents, screens, PlayerSettings::default())?;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/yard-trip.sreplay");
    let option = CombatOption::Replay { path, to_end: false };
    let combat = show.shown.fight.prepare_stock_combat(&option, &mut content)?;
    let props = combat.simulation().props();
    let names: Vec<u64> = props.iter().map(|prop| prop.name.expect("the document's").as_u64()).collect();
    let place = |prop: &Prop| Mat4::from_rotation_translation(prop.now.rotation, prop.now.position);
    let laid: Vec<Mat4> = props.iter().map(place).collect();
    assert_eq!(names.len(), YARD);
    let mut stage = Stage::new_with_content(gpu, desc, content)?.with_show(show);
    let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
    show.stand(combat, scene, content, renderer, gpu, quality.active().id)?;
    stage.show.open_fight();
    let yard = stage.scene.zone_on_stage();
    let near = |one: &[Mat4], other: &[Mat4]| {
        one.len() == other.len() && one.iter().zip(other).all(|(a, b)| a.abs_diff_eq(*b, 1.0e-3))
    };
    let simulated = |stage: &Stage<GameShow>| -> Vec<Mat4> {
        let combat = stage.show.shown.fight.combat.as_ref().expect("a fight stands");
        combat.simulation().props().iter().map(place).collect()
    };
    // Plays until the run is at `until` and the stage is where it is. How many frames showed the yard's props where they were
    // laid, how many on their way, each where the run has it, and how many the hub, with none.
    let until = |stage: &mut Stage<GameShow>, until: u64| -> Result<[u32; 3], AppInitError> {
        let (mut seen, mut frames) = ([0; 3], 0);
        while tick(stage) < until || stage.show.shown.fight.show.trip_phase().is_some() {
            play(stage)?;
            frames += 1;
            assert!(frames < MOST_FRAMES, "the trip never ended");
            let there = yard_on_stage(stage, &names);
            let kind = if stage.scene.zone_on_stage() != yard {
                assert_eq!(there.len(), 0, "at tick {}, elsewhere", tick(stage));
                2
            } else {
                assert!(near(&there, &simulated(stage)), "at tick {}, in the yard", tick(stage));
                usize::from(!near(&there, &laid))
            };
            seen[kind] += 1;
        }
        Ok(seen)
    };
    let again = |stage: &mut Stage<GameShow>| -> Result<(), AppInitError> {
        let Stage { show, scene, content, .. } = stage;
        let fight = &mut show.shown.fight;
        let combat = fight.prepare_stock_combat(&option, content)?;
        fight.start_run(combat, scene, content).map(drop).map_err(AppInitError::msg)
    };

    // Out with the stack on its way down.
    let out = until(&mut stage, 300)?;
    assert!(out.iter().all(|&frames| frames > 0), "{out:?}");
    assert_ne!(stage.scene.zone_on_stage(), yard, "the stage went after the run");
    // Over again from there: the run is in the yard at once, and the stage once the wipe covers it.
    again(&mut stage)?;
    let home = until(&mut stage, 245)?;
    assert!(home.iter().all(|&frames| frames > 0), "{home:?}");
    assert_eq!(stage.scene.zone_on_stage(), yard);
    // Over again right there, with no trip. Those that lay elsewhere by then go out and come in again, since another run's
    // props didn't move there, and moving they'd be smeared over the way. Those still where they were laid aren't sent.
    let on_its_way = yard_on_stage(&mut stage, &names);
    let before = came_in(&stage, &on_its_way);
    again(&mut stage)?;
    assert!(stage.show.shown.fight.show.trip_phase().is_none());
    frame(&mut stage)?;
    let back = yard_on_stage(&mut stage, &names);
    assert!(near(&back, &laid), "a run that starts over");
    let after = came_in(&stage, &back);
    let moved: Vec<bool> = on_its_way.iter().zip(&back).map(|(a, b)| !a.abs_diff_eq(*b, 0.1)).collect();
    assert!(moved.contains(&true), "the stack was on its way");
    for ((moved, before), after) in moved.into_iter().zip(before).zip(after) {
        assert!(!moved || before != after, "one that was elsewhere came in anew: {before:?}, {after:?}");
    }
    println!("zone_trip: {YARD} props were drawn where they are, by frames {out:?}, {home:?}");
    Ok(())
}

/// What [`suspend_mid_trip`] saw.
struct Suspended {
    /// Each frame from the first the run plays on in, with what it drew: instances, draws and skinned instances.
    frames: Vec<(Vec<u8>, [u64; 3])>,
    /// The frames the trip waited under its wipe until it ended, those before the pause among them.
    waited: u32,
    /// The frames that held the scene at a pause in the fight, those of them that prepared nothing of the world,
    /// and the same of the still pause in the hub.
    fight: [u32; 2],
    hub: [u32; 2],
    /// The run's step at the end, and its state's checksum.
    stands: (u64, u64),
    /// The hub's reflection probes, and the compositions made of them.
    probes: (u32, u64),
}

/// The longest the hub may take to come under a pause.
const MOST_WAIT: Duration = Duration::from_secs(120);

/// Frames a still pause is watched for.
const PAUSED: u32 = 24;

/// A still pause's frames, no step run, as the app runs none while paused: how many held the scene, and how many
/// of those prepared nothing of the world.
fn still_pause(stage: &mut Stage<GameShow>) -> Result<[u32; 2], AppInitError> {
    let mut counts = [0; 2];
    for _ in 0..PAUSED {
        stage.show.drive_view(FRAME);
        frame(stage)?;
        let hold = stage.renderer.stats().hold;
        counts[0] += u32::from(hold.held);
        counts[1] += u32::from(hold.held && hold.unprepared);
    }
    Ok(counts)
}

/// The player comes back from the pause, its screens closed and the steps on again, as the app's next frame reads
/// it, `seconds` in.
fn resume(stage: &mut Stage<GameShow>, seconds: u64) {
    stage.show.controls.set_paused(false);
    stage.show.follow_input(Timestamp::from_nanos(seconds * 1_000_000_000));
    assert!(!stage.show.controls.is_paused(), "the run goes on");
}

/// A run paused in the fight, then out through the proving ground's exit, the app sent to the background while the
/// trip waits under its wipe for the hub, and back once the hub's in, on a renderer that holds the scene or not.
/// On `tier`, which has no temporal history, so a frame is what it draws and not what came before it, its textures
/// whole, so how long they took to load doesn't show; and `after` frames played once the trip has ended.
fn suspend_mid_trip(
    platform: &mut Platform,
    tier: TierId,
    holds: bool,
    after: u32,
) -> Result<Suspended, AppInitError> {
    let gpu = headless_gpu()?;
    let documents = FightDocuments::read(platform.content()).map_err(AppInitError::msg)?;
    let screens = MenuDocument::read(platform.content()).map_err(AppInitError::msg)?;
    let player = QualitySettings { tier: Some(tier), ..QualitySettings::default() };
    let mut desc = fight_stage(StageDesc::new(platform.host(), &gpu, FORMAT, player));
    assert!(!desc.settings.temporal, "a tier with no history");
    desc.settings.hold_scene = holds;
    let mut content = Content::new(platform.host(), desc.character, desc.sky)?;
    let mut show = GameShow::new(documents, screens, PlayerSettings::default())?;
    let option = CombatOption::Run {
        scenario: "ground-trip".to_owned(),
        start: RunStart::default(),
        script: None,
        keep: None,
    };
    let combat = show.shown.fight.prepare_stock_combat(&option, &mut content)?;
    let mut stage = Stage::new_with_content(gpu, desc, content)?.with_show(show);
    let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
    show.stand(combat, scene, content, renderer, gpu, quality.active().id)?;
    stage.capture_textures = CaptureTextures::Whole;
    stage.show.open_fight();
    let ground = stage.scene.zone_on_stage();
    let composed = stage.renderer.stats().ambient.compositions;
    for _ in 0..10 {
        play(&mut stage)?;
    }
    stage.show.leave_foreground();
    assert!(stage.show.controls.is_paused(), "someone's playing the run");
    let fight = still_pause(&mut stage)?;
    resume(&mut stage, 1);
    for _ in 0..10 {
        play(&mut stage)?;
    }

    let Stage { show, scene, content, .. } = &mut stage;
    show.shown.fight.take_exit(scene, content, "to_proving_hub").map_err(AppInitError::msg)?;
    let phase = |stage: &Stage<GameShow>| stage.show.shown.fight.show.trip_phase();
    let mut waited = 0;
    while phase(&stage) != Some(TripPhase::Swapping) {
        assert!(waited < MOST_FRAMES, "the trip's wipe never covered");
        play(&mut stage)?;
        waited += 1;
    }
    stage.show.leave_foreground();
    assert_eq!(stage.scene.zone_on_stage(), ground, "the hub's still to come");
    let at = tick(&stage);
    // In real time, since a held frame takes far less than one and the hub's load and builds take what they take.
    // All of it that a paused frame brings in: its reflection probes are composed by frames that draw, so with the
    // scene held the trip itself ends on the return, its wipe down until then.
    let waiting = Stopwatch::start();
    let came = |Stage { scene, content, .. }: &Stage<GameShow>| {
        let (meshes, kinds) = (content.meshes_given_back(), content.zone_field_kinds_in());
        scene.zone_on_stage() != ground
            && scene.zone_settled()
            && meshes
            && kinds
            && content.textures_at_plan()
    };
    while !came(&stage) {
        assert!(waiting.elapsed() < MOST_WAIT, "the hub never came under the pause: {:?}", phase(&stage));
        stage.show.drive_view(FRAME);
        frame(&mut stage)?;
        std::thread::sleep(Duration::from_millis(2));
    }
    // What still came in as it settled, then a still pause.
    still_pause(&mut stage)?;
    let hub = still_pause(&mut stage)?;
    assert_eq!(tick(&stage), at, "and no step ran");

    resume(&mut stage, 2);
    let mut frames = Vec::new();
    let mut ended = 0;
    while ended < after {
        assert!(frames.len() < MOST_FRAMES as usize, "the trip never ended");
        // While the trip still waits under its wipe, frames with no time in them, so both runs' clocks agree after.
        let arriving = phase(&stage).is_some_and(TripPhase::holds_simulation);
        if !arriving {
            stage.step();
        }
        stage.show.drive_view(if arriving { Duration::ZERO } else { Duration::from_millis(16) });
        let pixels = frame(&mut stage)?;
        let stats = stage.renderer.stats();
        assert!(!stats.hold.held, "the world draws again: {:?}", stats.hold);
        if arriving {
            waited += 1;
            assert!(waited < MOST_FRAMES, "the hub never came whole on the return");
            continue;
        }
        let drew = [stats.instances, stats.draws, stats.skinning.instances].map(u64::from);
        frames.push((pixels, drew));
        ended += u32::from(phase(&stage).is_none());
    }
    let last = stage.show.shown.fight.show.last_trip().expect("it went");
    assert!(last.error.is_none(), "{last:?}");
    let combat = stage.show.shown.fight.combat.as_ref().expect("the run stands");
    let stands = (combat.simulation().tick(), combat.simulation().checksum());
    let ambient = stage.renderer.stats().ambient;
    let probes = (ambient.reflection_probes, ambient.compositions - composed);
    Ok(Suspended { frames, waited, fight, hub, stands, probes })
}

/// The app sent to the background in the middle of a trip (M4 S6), while its wipe covers and the hub's still to
/// come: the hub swaps in under the pause, whose screen holds the scene (M6 F7), and every frame from the return on
/// is the one a renderer that never holds draws, to the byte (see the comparison). On Mobile-High, whose ground reads
/// the hub's reflection probes, that's once the sky cube has turned to the hub's sky and the probes composed before
/// it had are composed again. And a still pause costs nothing of the world, in the fight and in the hub with its
/// crowd.
fn suspended_mid_trip(platform: &mut Platform) -> Result<(), AppInitError> {
    for (tier, after) in [(TierId::MobileLow, 10), (TierId::MobileHigh, 60)] {
        suspended_mid_trip_on(platform, tier, after)?;
    }
    Ok(())
}

fn suspended_mid_trip_on(platform: &mut Platform, tier: TierId, after: u32) -> Result<(), AppInitError> {
    let held = suspend_mid_trip(platform, tier, true, after)?;
    let drawn = suspend_mid_trip(platform, tier, false, after)?;
    println!(
        "zone_trip: suspended mid-trip on {tier}; of {PAUSED} paused frames, held and unprepared: {:?} in the fight, {:?} \
         in the hub; the trip's own frames: {} held, {} drawn; the hub's probes and their compositions: {:?} held, \
         {:?} drawn",
        held.fight, held.hub, held.waited, drawn.waited, held.probes, drawn.probes
    );
    assert_eq!((drawn.fight, drawn.hub), ([0; 2], [0; 2]), "its renderer never holds");
    assert!(held.fight[0] >= PAUSED - 2 && held.fight[1] >= held.fight[0] - 1, "{:?}", held.fight);
    assert_eq!(held.hub, [PAUSED; 2], "a still pause prepares nothing of the world");
    assert_eq!(held.stands, drawn.stands, "the run is where it was");
    assert_eq!(held.frames.len(), drawn.frames.len());
    for (index, (held, drawn)) in held.frames.iter().zip(&drawn.frames).enumerate() {
        assert_eq!(held.1, drawn.1, "frame {index} from the return: instances, draws and skinned instances");
        // To the byte, on either tier (M6 line 51). The renderer that never holds draws every frame under the pause,
        // the held one none, and what they turn over frames (the sky cube's faces, a face a frame or every other, and
        // the probe grid's relight, a quarter a frame) is drawn only while the sky moves: under the still pause the
        // one catches up and rests, and the other, on its first frame after the hold, draws and relights all that's
        // due at once. Both come back caught up, and once the run steps again both turn from +X and the first
        // quarter on the same ticks. Before, the two rotations never rested or started over, so they turned out of
        // step and every frame was up to a code apart in a few bytes (line 50's reproduction).
        let differ = held.0.iter().zip(&drawn.0).filter(|(a, b)| a != b).count();
        assert_eq!(
            differ, 0,
            "frame {index} from the return is the one a renderer that never holds draws: bytes apart"
        );
    }
    Ok(())
}

/// Where the hub's porter stands (`east_post`), and which way they face.
const PORTER: (Vec3, f32) = (Vec3::new(8.0, 0.0, 7.5), 227.0);

const SHIPPED_HOLDS: &str = include_str!("../../../crates/sapphire_stage/default_holds.ron");

/// The tick at which the player sets out for the porter, well after the trip to the hub.
const SETS_OUT: u64 = 300;

fn player(stage: &Stage<GameShow>) -> ActorView {
    let combat = stage.show.shown.fight.combat.as_ref().expect("the run stands");
    combat.simulation().actor(combat.cast()[0]).expect("the player stands")
}

/// Pushes the pad's stick `way` across the ground. A stage that's only stepped has told the controls of no camera, so
/// they go by one that looks along +Z.
fn push_stick(stage: &mut Stage<GameShow>, way: Vec3) {
    for (axis, value) in [(GamepadAxis::LeftX, -way.x), (GamepadAxis::LeftY, -way.z)] {
        pad(stage, GamepadEvent::Axis { axis, value });
    }
    stage.show.controls.update(now(stage));
}

/// A pad's clock, which goes by the run's ticks.
fn now(stage: &Stage<GameShow>) -> Timestamp {
    Timestamp::from_nanos((tick(stage) + 1) * FRAME.as_nanos() as u64)
}

fn pad(stage: &mut Stage<GameShow>, event: GamepadEvent) {
    let (gamepad, timestamp) = (GamepadId::from_raw(1), now(stage));
    stage.show.handle_event(&Event::Gamepad { timestamp, gamepad, event });
}

/// What a visit to the porter came to.
#[derive(Default)]
struct Visit {
    /// The run's checksum after each step from [`SETS_OUT`] on.
    run: Vec<u64>,
    /// What became of the hold, and in which of those steps.
    news: Vec<(usize, HoldNews)>,
    /// When the player stopped in front of them, and when they set off again.
    stood: Range<usize>,
}

impl Visit {
    /// A step with a picture of it.
    fn step(&mut self, stage: &mut Stage<GameShow>) -> Result<(), AppInitError> {
        play(stage)?;
        self.run.push(stage.show.shown.fight.combat.as_ref().expect("it stands").simulation().checksum());
        self.news.extend(stage.scene.hold_events().iter().map(|event| (self.run.len(), event.what)));
        Ok(())
    }

    /// Goes to the hub, walks up to its porter, stands there for five seconds, walks off and strikes, with the hub's
    /// `people` or without them, who shake hands as `book` says.
    fn pay(platform: &mut Platform, people: bool, book: HoldBook) -> Result<Self, AppInitError> {
        let (least, most) = book.apart(HANDSHAKE).expect("the porter's greeting");
        let (mut stage, _) = stand_a_run(platform, book)?;
        stage.scene.set_ambient_on(people);
        pad(&mut stage, GamepadEvent::Added { kind: GamepadType::Standard });
        let Stage { show, scene, content, .. } = &mut stage;
        show.shown.fight.take_exit(scene, content, "to_proving_hub").map_err(AppInitError::msg)?;
        while tick(&stage) < SETS_OUT {
            play(&mut stage)?;
        }
        assert_eq!(stage.show.shown.fight.show.trip_phase(), None, "the trip's over");
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.finish_ambient(content, renderer, gpu);
        assert_eq!(scene.ambient_stats().people > 0, people);

        let mut visit = Self::default();
        let (porter, yaw) = PORTER;
        let faces = Quat::from_rotation_y(yaw.to_radians()) * Vec3::Z;
        // To a place in front of them, then turned to them.
        let place = porter + faces * least.midpoint(most);
        let mut turns = false;
        loop {
            let player = player(&stage);
            let (to, facing) = (place - player.position, Quat::from_rotation_y(player.yaw) * Vec3::Z);
            turns |= to.with_y(0.0).length() < 0.1;
            if turns && facing.dot(-faces) > 0.97 {
                break;
            }
            let way = if turns { -faces * 0.3 } else { to.with_y(0.0).normalize() * 0.4 };
            push_stick(&mut stage, way);
            visit.step(&mut stage)?;
            assert!(visit.run.len() < 1_000, "at {} on the way to {place}", player.position);
        }
        push_stick(&mut stage, Vec3::ZERO);
        visit.stood.start = visit.run.len();
        for _ in 0..300 {
            visit.step(&mut stage)?;
        }
        visit.stood.end = visit.run.len();
        push_stick(&mut stage, faces);
        for _ in 0..120 {
            visit.step(&mut stage)?;
        }
        push_stick(&mut stage, Vec3::ZERO);
        pad(&mut stage, GamepadEvent::Button { button: GamepadButton::West, down: true });
        stage.show.controls.update(now(&stage));
        let mut strikes = false;
        for _ in 0..60 {
            visit.step(&mut stage)?;
            strikes |= player(&stage).moves.current.is_some();
        }
        assert!(strikes, "the blade's in hand again");
        Ok(visit)
    }
}

/// The hub's porter shakes the hand of whoever stops in front of them, once, and lets go though they still stand there
/// (M7 I6). The run knows nothing of it: to the tick it's the one of a hub without people. With another book they greet in
/// another way.
fn the_hubs_porter_shakes_hands(platform: &mut Platform) -> Result<(), AppInitError> {
    let visit = |platform: &mut Platform, people, book| {
        let visit = Visit::pay(platform, people, book)?;
        println!("zone_trip: the porter's hand: {:?}, the player there in {:?}", visit.news, visit.stood);
        Ok::<_, AppInitError>(visit)
    };
    let with = visit(platform, true, HoldBook::shipped())?;
    // Where the handshake was, the book has the hand on the shoulder.
    let renamed = SHIPPED_HOLDS.replacen("\"handshake\"", "\"was_handshake\"", 1);
    let other = HoldBook::from_ron(&renamed.replacen("\"hand_on_shoulder\"", "\"handshake\"", 1));
    let other = visit(platform, true, other.map_err(AppInitError::msg)?)?;
    // One hand goes all of that way, so it lies there for less of the two seconds than hands that meet halfway.
    for (greeted, lasts) in [(&with, 110..=130), (&other, 80..=110)] {
        let [(begun, HoldNews::Begun), (ended, HoldNews::Ended(Ending::LetGo))] = greeted.news[..] else {
            panic!("not a greeting from its begin to its end: {:?}", greeted.news)
        };
        let took = begun - greeted.stood.start;
        assert!((30..=90).contains(&took), "half a second, and as long as a hand takes: {took} ticks");
        let held = ended - begun;
        assert!(lasts.contains(&held), "two seconds or a little less: {held} ticks");
        assert!(ended + 100 < greeted.stood.end, "and they stood there long enough to be offered another");
    }
    let without = visit(platform, false, HoldBook::shipped())?;
    assert!(without.news.is_empty(), "{:?}", without.news);
    assert!(with.run == without.run, "the hub's checksums are the same with and without the handshake");
    Ok(())
}

fn main() -> ExitCode {
    if timed() && !std::env::args().any(|argument| argument == "--ignored") {
        eprintln!(
            "zone_trip: SAPPHIRE_HITCH_TIMED=1 asks for a timed run, which needs --ignored; nothing was played"
        );
        return ExitCode::FAILURE;
    }
    drive::main::<OutsideCaller>("zone_trip")
}
