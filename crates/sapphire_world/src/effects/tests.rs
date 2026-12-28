//! The world's effects on a synthetic zone whose every cell places one, streamed by a host that hands them over:
//! no GPU, and an uploader that accepts everything.

use std::sync::Arc;
use std::time::Duration;

use sapphire_assets::{AssetBudgets, AssetId, AssetServer, Handle, MemoryPackSource, Upload, UploadError};
use sapphire_synthetic_zone::SyntheticZone;
use sapphire_zone::water::{WaterSite, WaterSiteKind};
use sapphire_zone::{ArchivedCookedBeam, ArchivedCookedLight, CookedEffect, Zone, ZonePresentation};

use super::*;
use crate::streaming::{CellHost, InCell, StreamBudget, StreamPace, StreamSettings, Streamer};

const TICK: f32 = 1.0 / 60.0;
const SMALL: SyntheticZone = SyntheticZone::SMALL;
const ROOM: u32 = 9;
const PACK: &str = "zone_effects";
/// Far enough from the small zone that no cell's within any radius.
const FAR: [f32; 3] = [100_000.0, 0.0, 100_000.0];
/// Ticks for what a stopped `ember_drift` put out to play out: its embers live 2.1 s at most.
const PLAY_OUT: u32 = 150;

/// What the stage's host is to the world's effects: meshes and lights only counted, effects handed over.
struct Residency<'a> {
    effects: &'a mut WorldEffects,
    lights: u32,
}

#[derive(Debug)]
enum Placed {
    Drawn { light: bool },
    Effect(PlacedEffect),
}

impl CellHost for Residency<'_> {
    type Placed = Placed;

    fn place_mesh(&mut self, _: AssetId, _: Mat4, _: Option<InCell>) -> Placed {
        Placed::Drawn { light: false }
    }

    fn place_light(&mut self, _: &ArchivedCookedLight, _: Option<&ArchivedCookedBeam>) -> Placed {
        self.lights += 1;
        Placed::Drawn { light: true }
    }

    fn place_effect(&mut self, effect: &ArchivedCookedEffect) -> Placed {
        Placed::Effect(self.effects.place(effect, Mat4::from_translation(Vec3::new(0.0, 0.0, -5.0))))
    }

    fn place_scatter(&mut self, _: [i32; 2], _: &sapphire_zone::ArchivedScatterSet) -> Placed {
        Placed::Drawn { light: false }
    }

    fn remove(&mut self, placed: Placed) {
        match placed {
            Placed::Drawn { light } => self.lights -= u32::from(light),
            Placed::Effect(placed) => self.effects.release(placed),
        }
    }
}

/// A placed effect in each of the zone's cells, at its middle, embers looped; and one in the backdrop.
fn dress(presentation: &mut ZonePresentation) {
    let size = presentation.cell_size;
    let middle = |coord: [i32; 2]| [(coord[0] as f32 + 0.5) * size, 1.0, (coord[1] as f32 + 0.5) * size];
    let placed = |cell: Option<u32>, position: [f32; 3]| CookedEffect {
        cell,
        effect: "ember_drift".to_owned(),
        position,
        rotation: [0.0, 0.0, 0.0, 1.0],
        hours: None,
        looped: true,
    };
    presentation.effects.push(placed(None, [1.0, 1.0, 1.0]));
    let cells: Vec<[i32; 2]> = presentation.cells.iter().map(|cell| cell.coord).collect();
    for (index, coord) in cells.into_iter().enumerate() {
        presentation.effects.push(placed(Some(index as u32), middle(coord)));
    }
}

/// A river's sites in each of the zone's cells (M6 H3b), as the zone's cook places them: three rapids' and a
/// fall's foot about its middle, and no other effect.
fn dress_sites(presentation: &mut ZonePresentation) {
    let size = presentation.cell_size;
    let kinds =
        [WaterSiteKind::Rapids, WaterSiteKind::Rapids, WaterSiteKind::Rapids, WaterSiteKind::FallFoot];
    let cells: Vec<[i32; 2]> = presentation.cells.iter().map(|cell| cell.coord).collect();
    for (index, coord) in cells.into_iter().enumerate() {
        for (offset, kind) in kinds.into_iter().enumerate() {
            let position =
                [(coord[0] as f32 + 0.5) * size + offset as f32, 0.0, (coord[1] as f32 + 0.5) * size];
            let site = WaterSite { kind, position, strength: 0.5 };
            presentation.effects.push(site.cooked(Some(index as u32)));
        }
    }
}

fn server() -> AssetServer {
    server_dressed(dress)
}

fn server_dressed(dress: fn(&mut ZonePresentation)) -> AssetServer {
    let source = Arc::new(MemoryPackSource::new());
    source.insert(PACK, SMALL.dressed_room_pack(ROOM, Vec::new(), Vec::new(), dress).unwrap());
    let mut server = AssetServer::new(source, AssetBudgets::UNLIMITED);
    server.mount_now(PACK).unwrap();
    server
}

fn accept(_: Upload<'_>) -> Result<(), UploadError> {
    Ok(())
}

fn streamer(server: &mut AssetServer) -> Streamer<Placed> {
    let zone: Handle<Zone> = server.load(SyntheticZone::room_id(ROOM)).unwrap();
    server.finish(&zone, accept).unwrap();
    let settings = StreamSettings {
        activate: 64.0,
        load: 96.0,
        release: 128.0,
        budget: StreamBudget { entities: 1_000, micros: 1_000_000, grass_chunks: 8, pace: StreamPace::Clock },
        proxies: false,
        backdrop: true,
        far: true,
    };
    Streamer::new(zone, settings)
}

fn world() -> WorldEffects {
    WorldEffects::new(EffectLibrary::default_effects(), VfxBudget::WORLD_DESKTOP_HIGH)
}

/// The stage's frame: the server's, the streamer's, a step of the world's clock and the frame's effects.
struct Stage {
    server: AssetServer,
    streamer: Streamer<Placed>,
    effects: WorldEffects,
    lights: u32,
    frame: VfxFrame,
}

impl Stage {
    fn new() -> Self {
        let mut server = server();
        let streamer = streamer(&mut server);
        Self { server, streamer, effects: world(), lights: 0, frame: VfxFrame::default() }
    }

    /// A river's sites in every cell (M6 H3b), the world's effects within `budget`.
    fn with_sites(budget: VfxBudget) -> Self {
        let mut server = server_dressed(dress_sites);
        let streamer = streamer(&mut server);
        let effects = WorldEffects::new(EffectLibrary::default_effects(), budget);
        Self { server, streamer, effects, lights: 0, frame: VfxFrame::default() }
    }

    fn frame(&mut self, focus: [f32; 3]) {
        self.server.update();
        self.server.upload(accept);
        let mut host = Residency { effects: &mut self.effects, lights: self.lights };
        self.streamer.update(focus, &mut self.server, &mut host);
        self.lights = host.lights;
        self.effects.step(TICK);
        self.frame.clear();
        self.effects.append_frame(&mut self.frame, 1.0);
    }

    /// Frames at `focus` until streaming has nothing left to do, then [`PLAY_OUT`]'s more.
    fn settle(&mut self, focus: [f32; 3]) {
        for _ in 0..600 {
            self.frame(focus);
            let stats = self.streamer.stats();
            if stats.pending == 0 && stats.loading == 0 {
                break;
            }
            self.server.wait(Duration::from_millis(1));
        }
        assert_eq!(self.streamer.stats().pending, 0, "it stalled");
        for _ in 0..PLAY_OUT {
            self.frame(focus);
        }
    }

    /// Frames of the world's effects alone, streaming nothing.
    fn play(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.effects.step(TICK);
            self.frame.clear();
            self.effects.append_frame(&mut self.frame, 1.0);
        }
    }

    fn clear(&mut self) {
        let mut host = Residency { effects: &mut self.effects, lights: self.lights };
        self.streamer.clear(&mut host);
        self.lights = host.lights;
    }
}

/// The row's proof: a walk into the zone, across it and out again starts each cell's effect as its cell comes in
/// and stops it as the cell goes, the backdrop's playing throughout; what a stopped effect put out plays out, and
/// then it ends; and the zone's leaving stops the backdrop's too.
#[test]
fn placed_effects_start_and_stop_with_their_cells() {
    let mut stage = Stage::new();
    stage.settle(FAR);
    // Only the backdrop is in, so only its effect plays.
    let stats = stage.effects.stats();
    assert_eq!((stats.resident, stats.total_spawned, stats.vfx.effects), (1, 1, 1));
    assert!(stats.vfx.particles > 0 && !stage.frame.sprites.is_empty(), "its embers draw");
    let mut spawned = 1;
    let mut stopped = 0;
    let walk = [[16.0, 0.0, 16.0], [128.0, 0.0, 128.0], [240.0, 0.0, 240.0], [128.0, 0.0, 16.0], FAR];
    let mut cells_before = 0;
    for focus in walk {
        stage.settle(focus);
        let stats = stage.effects.stats();
        // A cell's light and its effect come and go together: the backdrop has an effect and no light.
        let cells = stage.lights;
        assert_eq!(stats.resident, cells + 1, "at {focus:?}");
        assert_eq!(stats.missing, 0);
        let came = stats.total_spawned - spawned;
        let went = stats.total_stopped - stopped;
        assert_eq!(i64::from(cells) - i64::from(cells_before), came as i64 - went as i64, "at {focus:?}");
        // Every effect resident plays, and only those: a stopped one's embers have had their time to play out.
        assert_eq!(stats.vfx.effects, stats.resident, "at {focus:?}");
        (spawned, stopped, cells_before) = (stats.total_spawned, stats.total_stopped, cells);
    }
    assert!(
        spawned > 10 && stopped > 10,
        "the walk brought cells in and took them out: {spawned}, {stopped}"
    );
    assert_eq!(stage.lights, 0, "back where it started");
    // A stopped effect's particles play out before it ends.
    stage.settle([16.0, 0.0, 16.0]);
    let resident = stage.effects.stats().resident;
    stage.frame(FAR);
    stage.frame(FAR);
    let leaving = stage.effects.stats();
    assert_eq!(leaving.resident, 1);
    assert!(leaving.vfx.effects > 1, "stopped, its embers still in the air: {leaving:?}");
    assert!(resident > 1);
    stage.clear();
    stage.play(PLAY_OUT);
    let gone = stage.effects.stats();
    assert_eq!(
        (gone.resident, gone.vfx.effects, gone.vfx.particles),
        (0, 0, 0),
        "the zone gone, nothing plays"
    );
    assert!(stage.frame.is_empty() && stage.frame.effects.is_empty(), "a frame left as it was");
}

/// H3b's proof: a river's sites fire as the world's effects only while their cells are resident, and stop as
/// they go; each is counted as a water site, and what plays at once is held to the world's cap on effects, the
/// rest counted dropped, never played past it.
#[test]
fn a_rivers_sites_fire_while_their_cells_are_resident_under_the_worlds_cap() {
    let budget = VfxBudget::WORLD_MOBILE_LOW;
    let cap = budget.max_effects;
    let mut stage = Stage::with_sites(budget);
    stage.settle(FAR);
    let stats = stage.effects.stats();
    assert_eq!((stats.water_sites, stats.water_sites_playing, stats.total_spawned), (0, 0, 0), "no cell in");
    // A corner's cells: four sites each, each playing its kind's effect, the library holding both.
    stage.settle([16.0, 0.0, 16.0]);
    let near = stage.effects.stats();
    assert!(near.water_sites >= 4 && near.water_sites.is_multiple_of(4), "{near:?}");
    assert_eq!(near.missing, 0, "the library holds the sites' effects");
    assert_eq!(near.water_sites, near.resident, "every placed effect here is a site");
    assert_eq!(near.water_sites_playing, near.water_sites.min(cap), "{near:?}");
    assert!(!stage.frame.sprites.is_empty(), "their spray draws");
    // Across the zone's middle, more sites are resident than the cap: those past it wait, counted dropped.
    stage.settle([128.0, 0.0, 128.0]);
    let middle = stage.effects.stats();
    assert!(middle.water_sites > cap, "{middle:?}");
    assert!(middle.water_sites_playing <= cap && middle.vfx.effects <= cap, "{middle:?}");
    assert!(middle.vfx.dropped_effects > 0, "those past the cap are counted: {middle:?}");
    // Gone again: every site stopped as its cell went, and what they put out played out (the spray lives 0.9 s, the
    // mist's sheets 4.2 s and its far haze 4.4 s: settling and the frames after it are 5 s at least).
    stage.settle(FAR);
    for _ in 0..PLAY_OUT {
        stage.frame(FAR);
    }
    let gone = stage.effects.stats();
    assert_eq!((gone.water_sites, gone.water_sites_playing, gone.vfx.effects), (0, 0, 0), "{gone:?}");
    assert_eq!(gone.total_spawned, gone.total_stopped, "each started one stopped");
}

/// A site past its tier's stop line keeps its slot but fires nothing, so it counts as a site and not as firing
/// (M6 H3b's counter under N10's levels), but for a fall's mist, which plays on thinned however far (M6 H8b); the eye
/// gone, every site plays whole and fires again.
#[test]
fn a_site_stopped_by_its_distance_isnt_counted_firing() {
    let mut effects = world();
    let stop = VfxBudget::WORLD_DESKTOP_HIGH.levels.stop;
    let site = |kind, x: f32| {
        let cooked = WaterSite { kind, position: [x, 0.0, 0.0], strength: 0.5 }.cooked(None);
        rkyv::to_bytes::<rkyv::rancor::Error>(&cooked).expect("writes")
    };
    let (near, far) = (site(WaterSiteKind::Rapids, 0.0), site(WaterSiteKind::Rapids, 4.0 * stop));
    let mist = site(WaterSiteKind::FallFoot, 4.0 * stop);
    effects.set_eye(Some(Vec3::ZERO));
    let placed = [
        effects.place(archived(&near), Mat4::IDENTITY),
        effects.place(archived(&far), Mat4::IDENTITY),
        effects.place(archived(&mist), Mat4::IDENTITY),
    ];
    let (stats, _) = run_frames(&mut effects, 60);
    assert_eq!(
        (stats.water_sites, stats.water_sites_playing, stats.vfx.effects, stats.vfx.stopped_effects),
        (3, 2, 3, 1),
        "all play, the far spray stopped, the far mist not: {stats:?}"
    );
    assert_eq!(stats.vfx.thinned_effects, 1, "the far mist plays thinned: {stats:?}");
    effects.set_eye(None);
    let (stats, _) = run_frames(&mut effects, 1);
    assert_eq!(
        (stats.water_sites, stats.water_sites_playing, stats.vfx.stopped_effects, stats.vfx.thinned_effects),
        (3, 3, 0, 0),
        "{stats:?}"
    );
    for placed in placed {
        effects.release(placed);
    }
    assert_eq!(run_frames(&mut effects, 1).0.water_sites, 0);
    // What each far site draws, alone (M6 H8b's review): the far mist every emitter on the stateless path, its haze,
    // droplets and far haze, at the thinned stride (2); the far spray nothing.
    let drawn = |site: &rkyv::util::AlignedVec| {
        let mut effects = world();
        effects.set_eye(Some(Vec3::ZERO));
        effects.place(archived(site), Mat4::IDENTITY);
        run_frames(&mut effects, 60).1
    };
    let spray = drawn(&far);
    assert!(spray.stateless.is_empty() && spray.sprites.is_empty(), "the far spray draws nothing");
    let thinned = drawn(&mist);
    let strides: Vec<u32> = thinned.stateless.iter().map(|instance| instance.stride()).collect();
    assert_eq!(strides, [2, 2, 2], "the far mist's three emitters, thinned");
    assert!(thinned.sprites.is_empty(), "none of the far mist on the CPU");
}

fn effect(name: &str, hours: Option<Hours>, looped: bool) -> rkyv::util::AlignedVec {
    let cooked = CookedEffect {
        cell: None,
        effect: name.to_owned(),
        position: [0.0, 1.0, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        hours,
        looped,
    };
    rkyv::to_bytes::<rkyv::rancor::Error>(&cooked).expect("writes")
}

fn archived(bytes: &[u8]) -> &ArchivedCookedEffect {
    rkyv::access::<ArchivedCookedEffect, rkyv::rancor::Error>(bytes).expect("reads")
}

/// A camp's `ember_drift` placed looped at `position`: endless CPU particles (M6 S1e's tests).
fn ember_camp(position: [f32; 3]) -> rkyv::util::AlignedVec {
    let cooked = CookedEffect {
        cell: None,
        effect: "ember_drift".to_owned(),
        position,
        rotation: [0.0, 0.0, 0.0, 1.0],
        hours: None,
        looped: true,
    };
    rkyv::to_bytes::<rkyv::rancor::Error>(&cooked).expect("writes")
}

/// The sprites `effects` writes into a frame, each by its position's, half width's and alpha's bits, sorted: what two
/// runs compare to the bit, whatever order the sprites were written in.
fn sprite_bits(effects: &mut WorldEffects) -> Vec<[u32; 5]> {
    let mut frame = VfxFrame::default();
    effects.append_frame(&mut frame, 1.0);
    let mut sprites: Vec<_> = frame
        .sprites
        .iter()
        .map(|sprite| {
            let [x, y, z] = sprite.position.to_array().map(f32::to_bits);
            [x, y, z, sprite.half_width.to_bits(), sprite.alpha.to_bits()]
        })
        .collect();
    sprites.sort_unstable();
    sprites
}

/// One with a window of hours starts only inside it and is stopped as it closes; one that isn't looped plays once
/// a stay, and again once its place comes back; one the library hasn't is counted and plays nothing.
#[test]
fn hours_loops_and_missing_effects() {
    let mut effects = world();
    let night = effect("ember_drift", Some(Hours { from: 20.0, to: 4.0 }), true);
    effects.set_hour(12.0);
    let placed = effects.place(archived(&night), Mat4::IDENTITY);
    let run = |effects: &mut WorldEffects, steps: u32| {
        let mut frame = VfxFrame::default();
        for _ in 0..steps {
            effects.step(TICK);
            frame.clear();
            effects.append_frame(&mut frame, 1.0);
        }
        effects.stats()
    };
    assert_eq!(run(&mut effects, 10).total_spawned, 0, "noon is outside its night");
    effects.set_hour(23.5);
    let stats = run(&mut effects, 10);
    assert_eq!((stats.total_spawned, stats.vfx.effects), (1, 1), "it starts as the night does");
    effects.set_hour(4.0);
    let stats = run(&mut effects, 1);
    assert_eq!((stats.total_stopped, stats.stopped), (1, 1), "stopped as the window closes");
    let stats = run(&mut effects, 240);
    assert_eq!((stats.vfx.effects, stats.total_spawned), (0, 1), "played out, and not started again");
    effects.release(placed);

    // A puff of dust, not looped: once a stay.
    let puff = effect("dust_puff", None, false);
    let placed = effects.place(archived(&puff), Mat4::IDENTITY);
    let stats = run(&mut effects, 240);
    assert_eq!((stats.total_spawned, stats.vfx.effects), (2, 0), "once, and over");
    effects.release(placed);
    effects.release(placed);
    let again = effects.place(archived(&puff), Mat4::IDENTITY);
    assert_eq!(run(&mut effects, 1).total_spawned, 3, "its place back, it plays again");
    effects.release(again);

    let missing = effect("no_such_effect", None, true);
    let placed = effects.place(archived(&missing), Mat4::IDENTITY);
    let stats = run(&mut effects, 10);
    assert_eq!(
        (stats.missing, stats.resident, stats.total_spawned),
        (1, 1, 3),
        "counted, and nothing played"
    );
    effects.release(placed);
    assert_eq!(run(&mut effects, 1).resident, 0);
}

/// What another system starts plays on the world's clock, at its place, and stops when it's told; the world's
/// clock alone moves it (that a hitstop holds combat's effects and not these is the stage's
/// `a_hitstop_holds_combats_effects_and_not_the_worlds`).
#[test]
fn a_system_spawns_an_effect_on_the_worlds_clock() {
    let mut effects = world();
    let embers = effects.find("ember_drift").expect("a shipped effect");
    assert!(effects.find("no_such_effect").is_none());
    let at = Placement::at(Vec3::new(3.0, 0.5, -2.0));
    let handle = effects.spawn(embers, at).expect("room for it");
    let mut frame = VfxFrame::default();
    effects.step(0.0);
    effects.append_frame(&mut frame, 1.0);
    assert!(frame.sprites.is_empty(), "the world's clock stood still");
    for _ in 0..30 {
        effects.step(TICK);
    }
    frame.clear();
    effects.append_frame(&mut frame, 1.0);
    assert!(!frame.sprites.is_empty() && effects.is_playing(handle));
    assert!(
        frame.effects.len() == 1
            && frame.sprites.iter().all(|sprite| sprite.position.distance(at.position) < 4.0)
    );
    effects.stop(handle);
    for _ in 0..240 {
        effects.step(TICK);
    }
    assert!(!effects.is_playing(handle), "stopped, it played out");
}

/// A placed effect that finds its world full is counted dropped once, not once a step it waits for room, and
/// starts when room comes.
#[test]
fn a_placed_effect_waiting_for_room_is_dropped_once() {
    let mut effects = world();
    effects.set_budget(VfxBudget { max_effects: 1, ..effects.budget() });
    let embers = effect("ember_drift", None, true);
    let first = effects.place(archived(&embers), Mat4::IDENTITY);
    let second = effects.place(archived(&embers), Mat4::from_translation(Vec3::X));
    let run = |effects: &mut WorldEffects, steps: u32| {
        let mut frame = VfxFrame::default();
        for _ in 0..steps {
            effects.step(TICK);
            frame.clear();
            effects.append_frame(&mut frame, 1.0);
        }
        effects.stats()
    };
    let stats = run(&mut effects, 60);
    assert_eq!((stats.vfx.effects, stats.total_spawned), (1, 1), "one plays");
    assert_eq!(stats.vfx.dropped_effects, 1, "and the other's counted once over its 60 steps' wait");
    effects.release(first);
    let stats = run(&mut effects, 240);
    assert_eq!(stats.total_spawned, 2, "it starts once there's room");
    assert_eq!(stats.vfx.dropped_effects, 1);
    effects.release(second);
}

/// A tier's change ends every effect of particles, and each placed one that loops starts again at the next step as
/// itself: no handle from before the change names an effect started after it (N9-1). Two placed in one order
/// and started in the other, the evening's in the world's second slot and the other's in its first, both play
/// again, and the evening's hours closing stops the evening's alone.
#[test]
fn a_tier_change_starts_each_placed_effect_again_as_itself() {
    let mut effects = world();
    let evening = effect("ember_drift", Some(Hours { from: 18.0, to: 20.0 }), true);
    let always = effect("ember_drift", None, true);
    effects.set_hour(12.0);
    let first = effects.place(archived(&evening), Mat4::IDENTITY);
    let second = effects.place(archived(&always), Mat4::from_translation(Vec3::X));
    let run = |effects: &mut WorldEffects, steps: u32| {
        let mut frame = VfxFrame::default();
        for _ in 0..steps {
            effects.step(TICK);
            frame.clear();
            effects.append_frame(&mut frame, 1.0);
        }
        effects.stats()
    };
    assert_eq!(run(&mut effects, 1).total_spawned, 1, "at noon the second place's starts");
    effects.set_hour(18.5);
    assert_eq!(run(&mut effects, 1).total_spawned, 2, "and the evening's as it comes");
    effects.set_hour(19.0);
    effects.set_budget(world_budget(TierId::MobileHigh));
    let stats = run(&mut effects, 1);
    assert_eq!((stats.spawned, stats.vfx.effects), (2, 2), "both start again");
    effects.set_hour(20.0);
    let stats = run(&mut effects, 240);
    assert_eq!(stats.total_stopped, 1, "the evening's alone stops");
    assert_eq!(stats.vfx.effects, 1, "and the other plays on");
    effects.release(first);
    effects.release(second);
}

/// A placed effect of ground decals alone plays on through a tier's change, still its place's: it doesn't start a
/// second time beside itself, and leaving takes it away.
#[test]
fn a_tier_change_keeps_a_placed_ground_decal_once() {
    let mut effects = world();
    let mark = effects.place(archived(&effect("telegraph_ground", None, true)), Mat4::IDENTITY);
    let (_, before) = run_frames(&mut effects, 2);
    effects.set_budget(world_budget(TierId::MobileLow));
    let (stats, after) = run_frames(&mut effects, 1);
    assert_eq!((stats.total_spawned, stats.vfx.effects), (1, 1));
    let fill = |frame: &VfxFrame| frame.decals.iter().map(|decal| decal.fill).collect::<Vec<_>>();
    let (before, after) = (fill(&before), fill(&after));
    assert!(before.len() == 1 && after.len() == 1 && after[0] > before[0], "{before:?} {after:?}");
    effects.release(mark);
    assert_eq!(run_frames(&mut effects, 120).0.vfx.effects, 0);
}

const TIERS: [TierId; 4] = [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow];

/// Steps `effects` `steps` ticks, a frame after each: the stats and the frame of the last.
fn run_frames(effects: &mut WorldEffects, steps: u32) -> (WorldEffectStats, VfxFrame) {
    let mut frame = VfxFrame::default();
    for _ in 0..steps {
        effects.step(TICK);
        frame.clear();
        effects.append_frame(&mut frame, 1.0);
    }
    (effects.stats(), frame)
}

/// N0's world limits, a tier's row each (M6 N10): CPU particles, effects, events a step and stateless instances.
#[test]
fn each_tiers_world_row_is_n0s_limits() {
    let rows = TIERS.map(|tier| {
        let VfxBudget { max_particles, max_effects, max_events, max_stateless, .. } = world_budget(tier);
        (max_particles, max_effects, max_events, max_stateless)
    });
    assert_eq!(rows, [(1024, 64, 64, 128), (768, 48, 48, 96), (512, 32, 32, 64), (256, 24, 16, 32)]);
}

/// On each tier the world at its cap refuses the next effect and counts it, holds its CPU particles at its cap
/// with the rest counted, and writes no stateless instance past its cap, counted; a tier's change re-budgets it,
/// so a world cut to Mobile-Low's row refuses what Desktop-High's took (M6 N10).
#[test]
fn each_tiers_world_refuses_past_its_caps_and_counts_it() {
    let library = EffectLibrary::default_effects();
    let embers = library.find("ember_drift").expect("a shipped effect");
    // Four copies of the shipped motes' stateless emitter in one effect, so the effects' cap leaves the instances'
    // within reach.
    let motes =
        library.effect(library.find("drift_motes").expect("a shipped effect")).expect("found").clone();
    let emitter = motes.emitters[0].clone();
    let copies =
        (0..4).map(|place| sapphire_vfx::EmitterDesc { name: format!("motes{place}"), ..emitter.clone() });
    let four = sapphire_vfx::Effect { name: "four_motes".to_owned(), emitters: copies.collect(), ..motes };
    let four = EffectLibrary::new(vec![four]).expect("valid");
    for tier in TIERS {
        let budget = world_budget(tier);
        let mut effects = WorldEffects::new(library.clone(), budget);
        for place in 0..budget.max_effects {
            let at = Placement::at(Vec3::new(place as f32, 0.0, 0.0));
            assert!(effects.spawn(embers, at).is_some(), "{tier:?}");
        }
        assert!(effects.spawn(embers, Placement::default()).is_none(), "{tier:?}: past its cap");
        let (stats, frame) = run_frames(&mut effects, 180);
        assert_eq!(stats.vfx.dropped_effects, 1, "{tier:?}");
        assert_eq!(stats.vfx.effects, budget.max_effects, "{tier:?}");
        assert_eq!(stats.vfx.particles, budget.max_particles, "{tier:?}: its particles at their cap");
        assert!(stats.vfx.dropped_particles > 0, "{tier:?}");
        assert_eq!(frame.sprites.len(), budget.max_particles as usize, "{tier:?}");
        let mut effects = WorldEffects::new(four.clone(), budget);
        let copies = budget.max_stateless.div_ceil(4) + 1;
        for _ in 0..copies {
            assert!(effects.spawn(EffectId(0), Placement::default()).is_some(), "{tier:?}");
        }
        let (stats, frame) = run_frames(&mut effects, 1);
        assert_eq!(frame.stateless.len(), budget.max_stateless as usize, "{tier:?}");
        assert_eq!(stats.vfx.stateless, budget.max_stateless, "{tier:?}");
        assert_eq!(stats.vfx.dropped_stateless, u64::from(copies * 4 - budget.max_stateless), "{tier:?}");
    }
    let mut effects = WorldEffects::new(library, world_budget(TierId::DesktopHigh));
    effects.set_budget(world_budget(TierId::MobileLow));
    assert_eq!(effects.budget(), VfxBudget::WORLD_MOBILE_LOW);
    for _ in 0..24 {
        assert!(effects.spawn(embers, Placement::default()).is_some());
    }
    assert!(effects.spawn(embers, Placement::default()).is_none(), "Mobile-Low's 24");
    assert_eq!(run_frames(&mut effects, 1).0.vfx.dropped_effects, 1);
}

/// A placed effect far from the eye plays stopped, and counts so; the eye coming near brings it back whole, by its
/// tier's distances (M6 N10).
#[test]
fn a_far_world_effect_stops_and_the_eye_coming_near_brings_it_back() {
    let mut effects = world();
    let embers = effects.find("ember_drift").expect("a shipped effect");
    effects.set_eye(Some(Vec3::ZERO));
    let handle = effects.spawn(embers, Placement::at(Vec3::new(500.0, 0.0, 0.0))).expect("room");
    let (stats, frame) = run_frames(&mut effects, 60);
    assert_eq!((stats.vfx.stopped_effects, stats.vfx.particles), (1, 0));
    assert!(frame.sprites.is_empty() && effects.is_playing(handle));
    let near = 500.0 - VfxBudget::WORLD_DESKTOP_HIGH.levels.thin / 2.0;
    effects.set_eye(Some(Vec3::new(near, 0.0, 0.0)));
    let (stats, frame) = run_frames(&mut effects, 60);
    assert_eq!((stats.vfx.thinned_effects, stats.vfx.stopped_effects), (0, 0));
    assert!(!frame.sprites.is_empty());
}

/// M6 N16, a fix after its review: a looped placement draws by its placement and the world's clock, never by the step
/// its cell streamed in at or the slot it took. `mist_bank` placed as the world begins, and placed a tick later after
/// another effect took the first slot, writes the same stateless instances, to the bit, at the same tick; seeded
/// from its slot and aged from its own start, the two captures of its golden drew other sheets one run in two.
#[test]
fn a_placement_laid_a_tick_later_draws_the_same() {
    let mist = effect("mist_bank", None, true);
    let seen = |late: bool| {
        let mut effects = world();
        if late {
            let other = effects.find("torch_flame").expect("shipped");
            effects.spawn(other, Placement::at(Vec3::new(4.0, 0.0, 0.0))).expect("room");
            effects.step(TICK);
        }
        effects.place(archived(&mist), Mat4::from_translation(Vec3::new(30.0, 0.0, -12.0)));
        for _ in u32::from(late)..240 {
            effects.step(TICK);
        }
        let mut frame = VfxFrame::default();
        effects.append_frame(&mut frame, 0.5);
        let instances = frame.stateless.clone();
        assert!(!instances.is_empty(), "the mist draws");
        instances
    };
    let (first, later) = (seen(false), seen(true));
    let strip = |instances: &[sapphire_look::StatelessInstance]| {
        instances.iter().map(|instance| instance.of_emitter(0)).collect::<Vec<_>>()
    };
    assert_eq!(strip(&first), strip(&later));
}

/// M6 S1e: a placement's CPU emitters draw from its key too, so neither the order its cell streamed in among others'
/// nor what the world spawned before it moves its particles. Two `ember_drift` placements laid in one step, in either
/// order, the second time after a system's `torch_flame` took the world's next stream, write the same sprites, to the
/// bit, 120 ticks on. Drawn from the world's sequence, the two swapped streams with their order: exit test 15's
/// aurora capture drew 511 or 506 world particles by the order the valley's mist banks streamed in at the load.
#[test]
fn placements_laid_in_another_order_draw_the_same_cpu_particles() {
    let camps = [ember_camp([4.0, 0.0, 0.0]), ember_camp([-6.0, 0.0, 3.0])];
    let seen = |swapped: bool| {
        let mut effects = world();
        if swapped {
            let torch = effects.find("torch_flame").expect("shipped");
            let torch = effects.spawn(torch, Placement::at(Vec3::new(40.0, 0.0, 0.0))).expect("room");
            effects.end(torch);
        }
        let order = if swapped { [1, 0] } else { [0, 1] };
        for camp in order {
            effects.place(archived(&camps[camp]), Mat4::IDENTITY);
        }
        for _ in 0..120 {
            effects.step(TICK);
        }
        sprite_bits(&mut effects)
    };
    let first = seen(false);
    assert!(first.len() > 100, "both camps' embers draw: {}", first.len());
    assert_eq!(first, seen(true));
}

/// M6 S1e: a step starts its placements in the order of their keys, so when the world's cap on particles binds, which
/// births it admits follows the placements, not the order their cells streamed in. Four `ember_drift` placements, each
/// about a hundred live embers, under a cap of 150, laid in one step in three orders, write the same sprites, to the
/// bit, 120 ticks on. Started in the order they were laid, the first laid took the first slot and its births came
/// first under the cap: Mobile-Low's 256 binds on the nature walks.
#[test]
fn placements_under_a_binding_cap_draw_the_same_whatever_their_order() {
    let camps = [[4.0, 0.0, 0.0], [-6.0, 0.0, 3.0], [1.0, 0.0, 8.0], [-2.0, 0.0, -7.0]].map(ember_camp);
    let budget = VfxBudget { max_particles: 150, ..VfxBudget::WORLD_DESKTOP_HIGH };
    let seen = |order: [usize; 4]| {
        let mut effects = WorldEffects::new(EffectLibrary::default_effects(), budget);
        for camp in order {
            effects.place(archived(&camps[camp]), Mat4::IDENTITY);
        }
        for _ in 0..120 {
            effects.step(TICK);
        }
        sprite_bits(&mut effects)
    };
    let first = seen([0, 1, 2, 3]);
    assert!(first.len() >= 140, "the cap binds: {}", first.len());
    assert_eq!(first, seen([3, 2, 1, 0]));
    assert_eq!(first, seen([2, 0, 3, 1]));
}

/// After M6 Z3's review: a looped placement's finite stateless emitter counts from its loop's start, so it draws every
/// loop. `rune_circle` placed looped, its `motes` a second's stateless burst, ten seconds on: in the first second of
/// each loop begun after it, some of its motes are alive on the CPU twin. Aged by the world's clock, they were all past
/// their last cycle once that clock passed about two seconds, and the circle drew alone.
#[test]
fn a_looped_placements_finite_stateless_emitter_draws_every_loop() {
    let circle = effect("rune_circle", None, true);
    let mut effects = world();
    effects.place(archived(&circle), Mat4::IDENTITY);
    for _ in 0..600 {
        effects.step(TICK);
        effects.append_frame(&mut VfxFrame::default(), 1.0);
    }
    let (mut loops, mut since, mut lit) = (0, None, 0);
    for _ in 0..360 {
        effects.step(TICK);
        let mut frame = VfxFrame::default();
        effects.append_frame(&mut frame, 1.0);
        if effects.stats().spawned > 0 {
            loops += 1;
            since = Some(0);
        }
        let Some(ticks) = since.as_mut() else { continue };
        *ticks += 1;
        if (10..60).contains(ticks) {
            let alive = frame.stateless.iter().any(|instance| {
                let emitter = frame.stateless_emitters[instance.emitter() as usize].emitter;
                (0..emitter.slots()).any(|slot| emitter.particle(instance, slot).alive)
            });
            lit += u32::from(alive);
        }
    }
    assert!(loops >= 2, "it loops: {loops}");
    assert!(
        lit >= 50 * (loops - 1),
        "its motes are alive in each loop's first second: {lit} frames of {loops} loops"
    );
}

/// After M6 Z3's review: which placed effects Mobile-Low thins however near is the effect's own field, read from its
/// file, so an author's mist needs no code. `shore_mist` marked so draws its instances thinned on Mobile-Low's world,
/// beside the shipped `mist_bank`; unmarked, and on Desktop-High's world marked, it draws whole.
#[test]
fn a_placed_effect_marked_thinned_draws_thinned_on_mobile_low() {
    let shipped = EffectLibrary::default_effects();
    let mark = |marked: bool| {
        let effects = shipped.effects().iter().cloned().map(|mut effect| {
            if effect.name == "shore_mist" {
                effect.thinned_on_mobile_low = marked;
            }
            effect
        });
        EffectLibrary::new(effects.collect()).expect("valid")
    };
    let strides = |library: EffectLibrary, budget: VfxBudget, name: &str| {
        let mut effects = WorldEffects::new(library, budget);
        effects.place(archived(&effect(name, None, true)), Mat4::IDENTITY);
        let (_, frame) = run_frames(&mut effects, 240);
        let strides: Vec<u32> = frame.stateless.iter().map(|instance| instance.stride()).collect();
        assert!(!strides.is_empty(), "{name} draws");
        strides
    };
    let thinned = |strides: Vec<u32>| strides.iter().all(|&stride| stride > 1);
    let whole = |strides: Vec<u32>| strides.iter().all(|&stride| stride == 1);
    assert!(thinned(strides(mark(true), VfxBudget::WORLD_MOBILE_LOW, "shore_mist")), "marked, on Mobile-Low");
    assert!(whole(strides(mark(false), VfxBudget::WORLD_MOBILE_LOW, "shore_mist")), "unmarked");
    assert!(
        whole(strides(mark(true), VfxBudget::WORLD_DESKTOP_HIGH, "shore_mist")),
        "marked, on Desktop-High"
    );
    assert!(thinned(strides(shipped, VfxBudget::WORLD_MOBILE_LOW, "mist_bank")), "the shipped mist bank");
}

#[test]
fn returning_to_a_loop_draws_its_history_once() {
    let mist = effect("mist_bank", Some(Hours { from: 9.0, to: 15.0 }), true);
    let play = |leave, close, offset| {
        let mut effects = world();
        let first = effects.place(archived(&mist), Mat4::IDENTITY);
        for _ in 0..20 {
            effects.step(1.0);
        }
        if leave {
            effects.release(first);
        }
        if close {
            effects.set_hour(16.0);
        }
        effects.step(1.0);
        effects.set_hour(12.0);
        if leave {
            effects.place(archived(&mist), Mat4::from_translation(offset));
        }
        run_frames(&mut effects, 1).1.stateless
    };
    let always = play(false, false, Vec3::ZERO);
    assert_eq!(always.len(), 1);
    assert_eq!(play(true, false, Vec3::ZERO), always);
    assert_eq!(play(false, true, Vec3::ZERO), always);
    assert_eq!(play(true, false, Vec3::X).len(), 2);
}
