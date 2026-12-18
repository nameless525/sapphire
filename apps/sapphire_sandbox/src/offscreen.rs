//! Offscreen modes: `--capture`, `--bench`, `--contact-sheet` and, in `dev` builds, `--offscreen`.
//!
//! They render the sandbox scene into an offscreen target instead of a window. `main` runs them
//! through `sapphire_platform::run_with` with `RunOptions { background: true }`, so the process
//! never takes focus either. That makes the real app checkable on a desktop someone is using:
//! [`capture`](crate::capture) writes a PNG (the hook for golden-image tests, spec §9) and
//! [`bench`](crate::bench) measures the per-frame CPU path, then each exits; `--offscreen`
//! (`serve.rs`) keeps drawing for hot reload and live link until stopped.
//!
//! Android's `SDL_main` runs them too, when the launching intent's arguments ask (M3 Z2b), under an
//! activity whose window nothing draws to: a replay reaches its checksums on the emulator that way.
//! A phone's relative paths go under its cache, as the windowed app's recordings do.

use std::sync::Arc;

use sapphire_platform::{App, AppControl, AppInitError, AppMetadata, DeviceClass, Event, Host, Platform};
use sapphire_render::RenderSettings;
use sapphire_render::debug_view::DebugView;
#[cfg(feature = "dev")]
use sapphire_render::graph::{FrameGraph, GraphExecutor, TextureId};
use sapphire_render::quality::TierId;
use sapphire_rhi::wgpu;

use crate::LOG_TARGET;
use crate::app::SandboxApp;
use crate::options::{EffectFlags, OffscreenMode, Options, SpringSchedule, SpringSearch};
#[cfg(feature = "dev")]
use crate::stats::Stages;
use game_combat::combat::{Combat, CombatOption};
use game_combat::fight::{Arena, Fight};
use game_combat::party_looks::PartyLooks;
use game_ui::hud::ShownFight;
use game_ui::menus::MenuDocument;
use sapphire_stage::lookdev::{LookDevDesc, LookDevSteps};
use sapphire_stage::scene::{self, LookDev, Scene, ZoneShow};
use sapphire_stage::{CaptureTextures, PlayableLook, StageDesc, headless_gpu};
#[cfg(feature = "dev")]
use sapphire_stage::{FRAME, FrameHooks, LoadingFrame, ToolFrame};
use sapphire_ui::Atlas;
use sapphire_world::streaming::{StreamPace, StreamSettings};

/// Offscreen targets are sRGB like the swapchain, so they match what the window shows.
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The GPU, renderer and scene an offscreen mode draws with, under the debug overlay in `dev` builds.
#[cfg(feature = "dev")]
pub(crate) type Stage = sapphire_stage::Stage<ShownFight, StageTools>;
/// The GPU, renderer and scene an offscreen mode draws with.
#[cfg(not(feature = "dev"))]
pub(crate) type Stage = sapphire_stage::Stage<ShownFight>;

/// The offscreen "app". A capture or bench does all its work in `init`, and the first frame
/// exits; `--offscreen` draws a frame each iteration until the process is told to quit.
pub struct OffscreenApp {
    #[cfg(feature = "dev")]
    serving: Option<crate::serve::Serving>,
}

impl App for OffscreenApp {
    const METADATA: AppMetadata = SandboxApp::METADATA;

    fn init(platform: &mut Platform) -> Result<Self, AppInitError> {
        let (mut options, unknown) = Options::parse(platform.args()).map_err(AppInitError::msg)?;
        options.refuse_unknown(&unknown).map_err(AppInitError::msg)?;
        if !unknown.is_empty() {
            tracing::warn!(target: LOG_TARGET, ?unknown, "ignoring unknown arguments");
        }
        // As the windowed app's: a phone's files are in its cache, where `adb push` through `run-as`
        // and `devicectl` reach them (M3 Z2b).
        if platform.system_info().device_class != DeviceClass::Desktop {
            options.files_under(platform.cache_dir());
        }
        let offscreen = options.offscreen.as_ref().ok_or_else(|| {
            AppInitError::msg("OffscreenApp needs --capture <png>, --bench <frames> or --offscreen")
        })?;
        let (width, height) = (offscreen.width, offscreen.height);
        match &offscreen.mode {
            OffscreenMode::Capture { path, ticks, .. } if let Some(start) = options.game => {
                let progress = options.progress.as_deref();
                let quality = options.quality_settings();
                let game = (
                    start,
                    progress,
                    options.game_forward,
                    options.game_language.as_deref(),
                    options.game_draw_from,
                    options.ui_version.clone().unwrap_or_else(|| crate::options::build_version().label()),
                );
                let frame = (*ticks, (width, height), options.display, options.game_photo);
                crate::capture::game(
                    platform,
                    path,
                    game,
                    frame,
                    (quality, options.shadow_cache, options.local_air, options.spring_wind),
                )?;
            }
            OffscreenMode::Capture { path, ticks, frames, every } => {
                let mut stage = stage(platform, &options)?;
                // A sequence's frames are as far apart as the tier's own (M6 W25).
                let frames = match every {
                    Some(every) => {
                        every.frames(frames.count, stage.quality.frame_rate()).map_err(AppInitError::msg)?
                    }
                    None => *frames,
                };
                let ticks = match (&stage.show.fight.combat, &options.combat) {
                    (Some(combat), Some(option)) => {
                        combat.capture_ticks(option, *ticks, frames).map_err(AppInitError::msg)?
                    }
                    _ => *ticks,
                };
                let through_trips = options.capture_through_trips
                    || matches!(options.combat, Some(CombatOption::Replay { to_end: true, .. }));
                crate::capture::run(
                    &mut stage,
                    path,
                    (ticks, through_trips),
                    (frames, options.draw_every, every.map(|every| every.ticks)),
                    width,
                    height,
                )?;
            }
            OffscreenMode::Bench { frames } => {
                crate::bench::run(platform, &options, *frames, width, height)?;
            }
            OffscreenMode::ContactSheet { path, cells, ticks, yaws } => {
                let mut stage = stage(platform, &options)?;
                let framing = crate::contact_sheet::Framing::new(width, height, options.zoom);
                let layout = crate::contact_sheet::Layout { cells: *cells, ticks, yaws };
                crate::contact_sheet::run(&mut stage, path, &layout, framing)?;
            }
            #[cfg(feature = "dev")]
            OffscreenMode::Serve => {
                let mut stage = stage(platform, &options)?;
                if let Some(combat) = &mut stage.show.fight.combat {
                    stage.hooks.dev.start_fight_from_cooks(combat, &stage.content);
                }
                let serving = crate::serve::Serving::new(stage, options.clone(), width, height)?;
                return Ok(Self { serving: Some(serving) });
            }
            #[cfg(not(feature = "dev"))]
            OffscreenMode::Serve => {
                return Err(AppInitError::msg(
                    "--offscreen serves hot reload and live link, which only `dev` builds have (`--features dev`)",
                ));
            }
        }
        // Every golden scene passes through here: CI's runners have no sound, and a run that draws
        // has no business opening a device.
        sapphire_stage::audio::stayed_shut(sapphire_audio::device_opens()).map_err(AppInitError::msg)?;
        Ok(Self {
            #[cfg(feature = "dev")]
            serving: None,
        })
    }

    fn event(&mut self, _platform: &mut Platform, event: &Event) -> AppControl {
        match event {
            // Ctrl-C or `kill`, which SDL reports as a quit. A recording gets written then.
            #[cfg(feature = "dev")]
            Event::Quit { .. } if self.serving.is_some() => {
                self.serving.as_mut().map_or(AppControl::Exit, crate::serve::Serving::finish)
            }
            Event::Quit { .. } => AppControl::Exit,
            _ => AppControl::Continue,
        }
    }

    fn iterate(&mut self, _platform: &mut Platform) -> AppControl {
        #[cfg(feature = "dev")]
        if let Some(serving) = &mut self.serving {
            return serving.frame();
        }
        AppControl::Exit
    }
}

/// The stage `options` ask for. Offscreen modes run on desktops only.
/// `--cutin-library`'s document, read and checked, or `None` for the shipped one.
pub(crate) fn cutin_library(
    options: &Options,
) -> Result<Option<sapphire_world::cutin::CutInLibrary>, AppInitError> {
    let Some(path) = &options.cutin_library else { return Ok(None) };
    let text = std::fs::read_to_string(path)
        .map_err(|error| AppInitError::msg(format!("--cutin-library {}: {error}", path.display())))?;
    sapphire_world::cutin::CutInLibrary::from_ron(&text)
        .map(Some)
        .map_err(|error| AppInitError::msg(format!("--cutin-library {}: {error}", path.display())))
}

pub(crate) fn stage(platform: &Platform, options: &Options) -> Result<Stage, AppInitError> {
    let mut stage = scene_stage(platform.host(), options)?;
    // `--max-encoders` (M6 J3), held by the stage across every tier it takes, for every offscreen mode that makes
    // this stage: a bench's probe, a capture, a serve. `--game` builds the game's own stage and refuses the flag.
    stage.override_max_encoders(options.max_encoders);
    tracing::info!(
        target: LOG_TARGET,
        tier = stage.quality.active().id.name(),
        max_encoders = stage.max_encoders(),
        "the most encoders a frame records into"
    );
    #[cfg(feature = "dev")]
    let tools = {
        let sapphire_stage::Stage { gpu, content, .. } = &mut stage;
        StageTools { dev: crate::dev::DevTools::new(gpu, FORMAT, options, platform, content)? }
    };
    #[cfg(not(feature = "dev"))]
    let tools = ();
    #[cfg(not(feature = "dev"))]
    if options.debug_overlay.is_some() {
        tracing::warn!(target: LOG_TARGET, "--debug-overlay needs a `dev` build (`--features dev`)");
    }
    Ok(stage.with_hooks(tools))
}

/// The scene `options` ask for, on a device of its own with no window, with nothing over its frames: what [`stage`]
/// puts the debug overlay and its tools over.
fn scene_stage(host: &Host, options: &Options) -> Result<SceneStage, AppInitError> {
    let mount_content = || options.mount_content(host);
    let mut content = None;
    let mut show = ShownFight::default();
    let tooling = options.offscreen.as_ref().is_some_and(|offscreen| {
        matches!(offscreen.mode, OffscreenMode::Serve | OffscreenMode::ContactSheet { .. })
    });
    let combat = options
        .combat
        .as_ref()
        .map(|option| {
            if !tooling
                && options.arena.is_some()
                && options.character() == options.playable_kind()
                && options.character_rig.is_none()
            {
                let pending = &mut content;
                show.fight.prepare_stock_combat_with(option, move || Ok(pending.insert(mount_content()?)))
            } else {
                Combat::new(option).map_err(AppInitError::msg)
            }
        })
        .transpose()?;
    if let (Some(_), Some(combat)) = (options.arena, &combat) {
        game_combat::arena::check_scenario(combat, options.party).map_err(AppInitError::msg)?;
    }
    if let (Some(combat), Some(option), Some(offscreen)) = (&combat, &options.combat, &options.offscreen)
        && let OffscreenMode::Capture { ticks, frames, .. } = offscreen.mode
    {
        combat.capture_ticks(option, ticks, frames).map_err(AppInitError::msg)?;
    }
    let content = content.map_or_else(mount_content, Ok)?;
    let gpu = Arc::new(headless_gpu()?);
    if let Some(offscreen) = &options.offscreen {
        let limits = gpu.device().limits();
        target_fits(offscreen.width, offscreen.height, limits.max_texture_dimension_2d)
            .map_err(AppInitError::msg)?;
        if matches!(offscreen.mode, OffscreenMode::Capture { .. } | OffscreenMode::ContactSheet { .. }) {
            crate::capture::readback_fits(offscreen.width, offscreen.height, limits.max_buffer_size)
                .map_err(AppInitError::msg)?;
        }
    }
    let mut desc = StageDesc::new(host, &gpu, FORMAT, options.quality_settings());
    desc.settings = desc.quality.fixed_size(options.render_settings(desc.quality.tier_settings()));
    desc.character = options.character();
    desc.sky = options.sky();
    desc.keep_character_mesh = options.keeps_character_mesh();
    if options.party {
        desc.uploads = Some(Box::<PartyLooks>::default());
    }
    desc.material_overrides = options.material_overrides();
    desc.skinned = options.skinned;
    desc.prewarm_packs =
        options.offscreen.as_ref().is_some_and(|run| matches!(run.mode, OffscreenMode::Bench { .. }));
    desc.first_zone = options.first_zone(combat.as_ref().map(Combat::scenario)).map_err(AppInitError::msg)?;
    desc.first_weather = options.first_weather().map_err(AppInitError::msg)?;
    // A capture builds what its load uploads as it goes, and none of that stalls a frame: what it logs as a first
    // use is what one of its frames built.
    let capture = options.offscreen.as_ref().is_some_and(|run| {
        matches!(run.mode, OffscreenMode::Capture { .. } | OffscreenMode::ContactSheet { .. })
    });
    desc.warm_load = capture;
    desc.inventory_without = options.inventory_without.clone();
    let history_only_capture = history_only_capture_allowed(options, desc.settings);
    let mut flags = Flags { options, host, combat, capture, history_only_capture };
    if let Some(shot) = options.look_dev {
        // The look-dev stage stands by its one path (M6 T15a), the other flags applied where it leaves them.
        let look = options.town_look.read().map_err(AppInitError::msg)?;
        let hour = options.time_of_day.unwrap_or(scene::DEFAULT_TIME_OF_DAY);
        let effect = options.effect.as_ref().map(EffectFlags::read).transpose().map_err(AppInitError::msg)?;
        let desc = LookDevDesc { shot, hour, look, fog_cards: !options.fog_off, effect, stage: desc };
        return sapphire_stage::lookdev::stand_with(gpu, desc, content, show, &mut flags);
    }
    let mut stage = sapphire_stage::Stage::new_with_content(gpu, desc, content)?.with_show(show);
    flags.made(&mut stage)?;
    let playable = game_combat::playable::look(&mut stage.content, options.playable_kind())
        .map_err(AppInitError::msg)?;
    flags.elsewhere(&mut stage, &playable)?;
    flags.blade(&mut stage, &playable)?;
    flags.at_hour(&mut stage)?;
    let sapphire_stage::Stage { scene, renderer, show, .. } = &mut stage;
    let mut declared = scene.declared_pipelines(&**show);
    flags.declared(&mut declared);
    renderer.prewarm(&declared);
    scene.prepare_clock_query();
    Ok(stage)
}

/// A stage of the sandbox's scenes, with nothing over its frames.
type SceneStage = sapphire_stage::Stage<ShownFight>;

/// Dresses the character's playable kind in its `look`th look (`--look`, M6 W19), counting from 1 in its
/// document's order; 0 is its own. A party's members drawn as the kind draw it too (`--party`,
/// `FightShow::follow_look`), so a swap keeps it, as the game's wardrobe does.
fn wear_look(stage: &mut SceneStage, look: usize) -> Result<(), AppInitError> {
    let kind = (stage.content.character_kind())
        .ok_or_else(|| AppInitError::msg("--look needs the character drawn as a playable kind"))?;
    let worn = match look.checked_sub(1) {
        None => None,
        Some(at) => {
            let looks = stage.content.playable(kind).map_or(&[][..], |playable| &playable.looks);
            let worn = looks.get(at).copied().ok_or_else(|| {
                AppInitError::msg(format!("--look {look}: the character's kind lists {} looks", looks.len()))
            })?;
            Some(worn)
        }
    };
    stage.wear(kind, worn)?;
    stage.show.fight.show.follow_look(&mut stage.scene, &stage.content, stage.character);
    Ok(())
}

/// The sandbox's flags over a stage as it stands, each at its point: once the stage is made; in the town or
/// elsewhere; at the hour; and in what it declares. `--look-dev` stands through the look-dev stage's one path
/// (`sapphire_stage::lookdev::stand_with`, M6 T15a), which leaves these points (`LookDevSteps`), and every other
/// scene takes them in the same order, so a flag applies where it did before the look-dev stand was one.
struct Flags<'a> {
    options: &'a Options,
    host: &'a Host,
    /// The fight, attached at the hour.
    combat: Option<Combat>,
    /// A capture's stage, or a contact sheet's.
    capture: bool,
    history_only_capture: bool,
}

impl Flags<'_> {
    /// Everything but the hour, the sky and the camera's options in a stage away from the look-dev town: the
    /// arena's fight and a zone.
    fn elsewhere(&mut self, stage: &mut SceneStage, playable: &PlayableLook) -> Result<(), AppInitError> {
        let options = self.options;
        let character = stage.character;
        let sapphire_stage::Stage { scene, content, renderer, gpu, quality, show, .. } = stage;
        let fight = &mut show.fight.show;
        if let Some(shot) = options.arena {
            // A fight's scenario says where it stands: the town's square, or a zone (M3 Q3).
            let scenario = self.combat.as_ref().map_or(game_combat::arena::FIGHT_SCENARIO, Combat::scenario);
            let place = game_combat::arena::FightPlace::of(scenario).map_err(AppInitError::msg)?;
            let (pose, figure) = sapphire_stage::lookdev::hold(content, playable, renderer, gpu)?;
            // `--zone-blocks` (M6 A16b): the zone's boxes in the town's square, on the zone's own colliders; with
            // `--zone-open` (M6 W5), every box in the zone itself, open about them, its water drawn as any zone's.
            let ground = if options.zone_blocks {
                let (ground, blocks) = game_combat::arena::zone_blocks(scenario, &place, options.zone_open)
                    .map_err(AppInitError::msg)?;
                scene.stand_blocks(sapphire_stage::studio::upload_block(renderer)?, blocks);
                ground
            } else {
                fight.load_fight_ground(&place, content, renderer, gpu)?
            };
            let world = ground.share();
            let enemy = fight.load_enemy(content, renderer, gpu)?;
            let held = fight.held_enemy(content)?;
            let in_zone = place.zone.filter(|_| !options.zone_blocks || options.zone_open);
            if let Some((stem, at)) = in_zone {
                let settings =
                    options.stream.settings(quality.active().id, renderer.settings()).ok_or_else(|| {
                        AppInitError::msg("a fight in a zone needs it open: not with --stream off")
                    })?;
                let zone = ZoneShow { stem, at, walk: None, settings, pose, figure };
                let arena = game_combat::fight::ZoneArena { shot, ground, enemy, held };
                fight.stand_in_zone(scene, zone, arena, content, renderer, gpu)?;
            } else {
                let town = content.town(renderer, gpu)?;
                let fog_cards = (!options.fog_off).then(|| content.fog_cards(renderer, gpu)).transpose()?;
                let look = LookDev { town, fog_cards, pose, figure };
                fight.spawn_arena(scene, Arena { shot, look, ground, enemy, held });
                if let Some(settings) = options.stream.settings(quality.active().id, renderer.settings()) {
                    scene.open_town_zone(content, settings, renderer, gpu)?;
                }
            }
            if let Some(combat) = &self.combat {
                let zone = in_zone.map(|(stem, _)| stem);
                fight.hold_timelines(combat.simulation(), zone, content, renderer, gpu)?;
            }
            // A party's members of other kinds, each drawn as itself (M5 C8).
            let party = game_combat::playable::party_of_scenario(scenario).map_err(AppInitError::msg)?;
            fight.load_party(party.as_ref(), content, renderer, gpu)?;
            if let Some(timeline) = options.timeline {
                let timeline = content.load_timeline(timeline, renderer, gpu)?;
                fight.play_timeline(timeline, sapphire_sequencer::Origin::default());
            }
            if let Some(meshes) = fight.party_meshes(content, character) {
                fight.set_party_meshes(scene, meshes);
            }
            if let Some(clip) = &options.clip {
                content.load_clip(
                    clip.resolve(&*content, playable).map_err(AppInitError::msg)?,
                    renderer,
                    gpu,
                )?;
                let mut player = sapphire_stage::lookdev::player(content, playable.kind)
                    .map_err(AppInitError::msg)?
                    .with_root_motion(false)
                    .with_springs_on(options.springs != Some(false));
                if let Some(ik) = &options.ik {
                    let look = ik.look.map(|look| (look, 0.0));
                    let solver = scene
                        .ik_on(world.clone(), look, content, player.pose())
                        .map_err(AppInitError::msg)?;
                    player = player.with_ik(solver);
                }
                scene.play_clip(player);
                set_motion_tier(scene, quality.active().id, options);
            }
            if options.combat.is_some() {
                content.load_graph(playable.kind, renderer, gpu)?;
                fight.load_enemy_graph(content, renderer, gpu)?;
                let player = sapphire_stage::lookdev::graph_driver(content, playable.kind)
                    .map_err(AppInitError::msg)?;
                let solver = scene
                    .ik_on(world.clone(), None, content, player.player.pose())
                    .map_err(AppInitError::msg)?;
                let enemy = fight.enemy_driver(content, world)?;
                fight.set_defeat_burst(&options.defeat_burst);
                fight.set_powered_reactions(!options.powered_reactions_off);
                fight.play_fighters(
                    scene,
                    player.with_springs_on(options.springs != Some(false)).with_ik(solver),
                    enemy,
                );
                set_motion_tier(scene, quality.active().id, options);
            }
        }
        if let Some((stem, at)) = &options.zone {
            let (pose, figure) = sapphire_stage::lookdev::hold(content, playable, renderer, gpu)?;
            let walk = options.zone_walk.as_ref().map(|(spline, speed)| (spline.as_str(), *speed));
            let settings = options
                .stream
                .settings(quality.active().id, renderer.settings())
                .ok_or_else(|| AppInitError::msg("--zone needs a zone to open: not with --stream off"))?;
            // A walk with a trip (M6 W1b) stands first where it trips from, and walks once it's arrived.
            let (stem, at, walk) = match &options.trip_from {
                Some((from, _)) => (from, "player_start", None),
                None => (stem, at.as_str(), walk),
            };
            scene.stand_in_zone(
                ZoneShow { stem, at, walk, settings, pose, figure },
                content,
                renderer,
                gpu,
            )?;
            // Its people, all there on the first frame, as its cells are.
            scene.finish_ambient(content, renderer, gpu);
            // The tier's motion, as a clip's and a graph's take it (M6 W1b): before, a zone walk ran Desktop-High's
            // springs, animation levels and ragdoll cap on every tier, its setup setting only the world's tier.
            set_motion_tier(scene, quality.active().id, options);
        }
        Ok(())
    }

    /// The player's sword in the character's hand, if it holds one: after the town or what stands elsewhere.
    fn blade(&mut self, stage: &mut SceneStage, playable: &PlayableLook) -> Result<(), AppInitError> {
        if self.options.blade() {
            let sapphire_stage::Stage { scene, content, renderer, gpu, show, .. } = stage;
            let fight = &mut show.fight.show;
            let sword = fight.load_sword(playable, content, renderer, gpu)?;
            fight.spawn_blade(scene, sword, content).map_err(AppInitError::msg)?;
        }
        Ok(())
    }
}

impl LookDevSteps<ShownFight> for Flags<'_> {
    /// The stage's own switches, how its textures reach its frames, and the samples and switches of its scene.
    fn made(&mut self, stage: &mut SceneStage) -> Result<(), AppInitError> {
        let options = self.options;
        stage.history_only_capture = self.history_only_capture;
        stage.cull_pose = options.debug_cull_from;
        // A capture sees every texture whole, as its load left it before textures streamed (M5 M4), unless told to
        // stream, and then sees them at the streamer's plan; a bench lets them stream in, as a game does, and
        // streams them by what its views draw (M5 M5) unless told not to, but for one under `--draw-every`, which
        // times nothing and whose count rows CI's scale lane holds exactly (M5 X4): what it counts mustn't wait on
        // when a read finishes, so it wants every texture whole unless told to stream.
        let bench =
            options.offscreen.as_ref().is_some_and(|run| matches!(run.mode, OffscreenMode::Bench { .. }));
        let counts_only = options.counts_only();
        let streams = match self.capture {
            true => options.texture_streaming == Some(true),
            false => options.texture_streaming.unwrap_or(bench && !counts_only),
        };
        stage.capture_textures = match (self.capture, streams) {
            (true, false) => CaptureTextures::Whole,
            (true, true) => CaptureTextures::Settled,
            (false, false) if counts_only => CaptureTextures::Whole,
            (false, _) => CaptureTextures::Stream,
        };
        // Nor what it streams on when a read lands or how long a frame's streaming took (M6 fix): a counting walk's
        // zone streams by steps, and what it asked for lands before the next frame's update. So does a capture's
        // sequence (M6 W25), in the order that gives.
        stage.content.set_stream_pace(match options.counts_by_steps() || options.captures_a_sequence() {
            true => StreamPace::Steps,
            false => StreamPace::Clock,
        });
        stage.content.set_texture_pool(options.texture_pool_mib.map(|mib| u64::from(mib) << 20));
        stage.content.set_texture_streaming(streams);
        stage.content.set_raise_staging(options.raise_staging.unwrap_or_default());
        stage.content.set_texture_lowers(options.texture_lowers.unwrap_or_default());
        // A capture's and a walk's grass is the same whatever the jobs pool's timing (M6 W15a): every update
        // waits for the chunks on the pool, timed in the CPU table's `grass wait`. A served stage, live as a
        // game, takes what's done.
        let serves = options.offscreen.as_ref().is_some_and(|run| matches!(run.mode, OffscreenMode::Serve));
        stage.content.set_grass_waits(!serves);
        stage.graph.set_serial(options.serial_passes);
        let character = stage.character;
        let sapphire_stage::Stage { scene, content, renderer, gpu, quality, show, .. } = stage;
        if let Some(scale) = options.effect_scale {
            show.fight.show.set_effect_scale(scale);
        }
        scene.set_spring_floor(options.spring_floor != Some(false));
        scene.set_spring_wind(options.spring_wind != Some(false));
        scene.set_spring_turns(options.spring_turns.unwrap_or(0));
        scene.set_anim_levels_on(options.anim_levels != Some(false));
        scene.set_anim_jobs(options.anim_jobs != Some(false));
        scene.set_ambient_on(options.ambient != Some(false));
        set_motion_tier(scene, quality.active().id, options);
        scene.set_world_effects(options.world_effects != Some(false));
        scene.set_shedding(options.shedding != Some(false));
        scene.set_caustics(options.caustics != Some(false));
        scene.set_precipitation(options.precipitation != Some(false));
        scene.set_stateless_motes(options.stateless_motes);
        scene.set_walk_camps(options.walk_camps);
        scene.set_storm_sky(options.storm_sky != Some(false));
        scene.set_wet_characters(options.wet_characters != Some(false));
        scene.set_river_flow(!options.river_still);
        scene.set_sky_optics(options.sky_optics != Some(false));
        scene.set_beams(options.beams != Some(false));
        scene.set_ambient_life(options.ambience);
        scene.set_cold_characters(options.cold_characters != Some(false));
        scene.set_footprints(options.footprints != Some(false));
        scene.set_floaters(!options.floaters_still);
        scene.set_floater_collisions(!options.floater_collisions_off);
        scene.set_wakes(!options.wakes_off);
        scene.set_wading(!options.wading_off);
        scene.set_froxels(options.froxels);
        scene.set_froxel_sun_share(options.froxel_sun_share);
        scene.set_froxel_lookups(options.froxel_lookups.unwrap_or(true));
        if let Some(rig) = &options.character_rig {
            scene.set_character_rig(rig).map_err(AppInitError::msg)?;
        }
        if options.lights {
            scene.spawn_demo_lights();
        }
        if options.street_lamp {
            scene.spawn_street_lamp();
        }
        if options.skinned {
            scene.set_stalk_mesh(sapphire_stage::skinned::upload_stalk(renderer)?);
        }
        if options.swatches {
            scene.spawn_swatches(sapphire_stage::swatches::upload_swatches(content, gpu, renderer)?);
        }
        if options.materials {
            scene.spawn_layer_samples(sapphire_stage::layers::upload_samples(content, gpu, renderer)?);
        }
        if options.two_sided {
            scene.spawn_garments(sapphire_stage::garments::upload_samples(renderer)?);
        }
        if options.glass {
            scene.spawn_glass(sapphire_stage::glass::upload_samples(renderer)?);
        }
        if let Some(layout) = options.faces {
            scene.spawn_face_rig(content.face_head(layout, renderer, gpu)?, layout);
        }
        if let Some(layout) = options.rim_rig {
            scene.spawn_rim_rig(layout, content.rim_rig_meshes(renderer)?);
        }
        if options.environment {
            scene.spawn_environment(content.courtyard(renderer, gpu)?);
            if !options.fog_off {
                scene.spawn_fog_cards(content.fog_cards(renderer, gpu)?);
            }
        }
        if let Some(view) = options.foliage {
            let mut meshes = content.foliage(renderer, gpu, view)?;
            // The field's stand goes into the foliage field where the tier draws one, as in a window
            // (M6 G2a; found by G3, whose proxies only the field casts).
            if view.is_stand() && renderer.settings().foliage_field.enabled {
                sapphire_stage::foliage::place_stand(renderer, &mut meshes).map_err(|error| {
                    AppInitError::msg(format!("the field's stand wasn't placed: {error}"))
                })?;
            }
            scene.spawn_foliage(view, meshes);
        }
        if options.probes {
            let arcade = content.probes(renderer, gpu)?;
            scene.spawn_arcade(arcade, content.probe_hours());
        }
        if options.outline_row {
            scene.spawn_outline_row(character);
        }
        if let Some(count) = options.shadow_party {
            scene.spawn_shadow_party(count, character);
        }
        if options.hard_edges {
            scene.spawn_hard_edges(content.hard_edges(renderer, gpu)?);
        }
        Ok(())
    }

    /// The held character's face, if one's asked for: before the town's zone opens.
    fn held(&mut self, stage: &mut SceneStage) -> Result<(), AppInitError> {
        if let Some(mut face) = self.options.face {
            let sapphire_stage::Stage { scene, content, renderer, gpu, .. } = stage;
            face.hear(content, renderer, gpu)?;
            scene.set_held_face(Some(face), content);
        }
        Ok(())
    }

    /// The town's zone as `--stream` says: as the tier streams it, at its limits, or not at all.
    fn stream(&mut self, tier: TierId, render: &RenderSettings) -> Option<StreamSettings> {
        self.options.stream.settings(tier, render)
    }

    /// What plays on the look-dev character, and what else stands in its town.
    fn in_town(&mut self, stage: &mut SceneStage, playable: &PlayableLook) -> Result<(), AppInitError> {
        let options = self.options;
        let sapphire_stage::Stage { scene, content, renderer, gpu, quality, show, .. } = &mut *stage;
        let fight = &mut show.fight.show;
        if let Some(clip) = &options.clip {
            content.load_clip(
                clip.resolve(&*content, playable).map_err(AppInitError::msg)?,
                renderer,
                gpu,
            )?;
            let mut player = sapphire_stage::lookdev::player(content, playable.kind)
                .map_err(AppInitError::msg)?
                .with_root_motion(!options.clip_in_place)
                .with_springs_on(options.springs != Some(false));
            if let Some(ik) = &options.ik {
                let block = sapphire_stage::studio::upload_block(renderer)?;
                let solver = scene.start_ik(ik, block, content, player.pose()).map_err(AppInitError::msg)?;
                player = player.with_ik(solver);
            }
            if let Some(bed) = options.ragdoll_drop {
                let block = sapphire_stage::studio::upload_block(renderer)?;
                let mut ragdoll = scene
                    .start_ragdoll_drop(bed, block, content, player.pose())
                    .map_err(AppInitError::msg)?;
                ragdoll.ask(bed.throw());
                player = player.with_ragdoll(ragdoll);
            }
            scene.play_clip(player);
            set_motion_tier(scene, quality.active().id, options);
        }
        if let Some(script) = options.graph {
            content.load_graph(playable.kind, renderer, gpu)?;
            let mut driver =
                sapphire_stage::lookdev::graph_driver(content, playable.kind).map_err(AppInitError::msg)?;
            if let Some(ik) = &options.ik {
                let block = sapphire_stage::studio::upload_block(renderer)?;
                let solver =
                    scene.start_ik(ik, block, content, driver.player.pose()).map_err(AppInitError::msg)?;
                driver = driver.with_ik(solver);
            }
            // Its defeat falls onto the bed (M6 A11), when no clip drops it.
            let fall = match options.ragdoll_drop.filter(|_| options.clip.is_none()) {
                Some(bed) => {
                    let block = sapphire_stage::studio::upload_block(renderer)?;
                    let pose = driver.player.pose();
                    Some(scene.start_ragdoll_drop(bed, block, content, pose).map_err(AppInitError::msg)?)
                }
                None => None,
            };
            scene.play_graph(
                driver.with_springs_on(options.springs != Some(false)),
                sapphire_stage::anim_graph::GraphShow::new(script),
            );
            if let Some(fall) = fall {
                scene.fall_on_defeat(fall);
            }
            scene.set_powered_reactions(!options.powered_reactions_off);
            set_motion_tier(scene, quality.active().id, options);
        }
        if let Some(model) = options.model {
            let held = sapphire_stage::lookdev::model::hold(content, renderer, gpu, model)?;
            sapphire_stage::lookdev::model::spawn(scene, held);
        } else if options.look_dev == Some(sapphire_stage::lookdev::Shot::Enemy) {
            let meshes = fight.load_enemy(content, renderer, gpu)?;
            let held = fight.held_enemy(content)?;
            fight.spawn_enemy(scene, meshes, held);
        }
        self.blade(stage, playable)
    }

    /// The day, the sky options, the starting view and the turntable's speed, then what plays over the scene and
    /// the fight, before what it draws is declared.
    fn at_hour(&mut self, stage: &mut SceneStage) -> Result<(), AppInitError> {
        let options = self.options;
        // The look the character's kind wears (M6 W19), before what's shown of it is placed and declared.
        if let Some(look) = options.look {
            wear_look(stage, look)?;
        }
        let sapphire_stage::Stage { scene, content, renderer, gpu, quality, show, .. } = stage;
        // Last of what stands, so `--view` holds whatever framing the scene chose.
        options.apply_to(scene).map_err(AppInitError::msg)?;
        let show = &mut **show;
        let ShownFight {
            fight: Fight { show: fight, .. },
            hud: shown_hud,
            screen: shown_screen,
            screen_holds,
            ..
        } = &mut *show;
        if let Some(vfx) = options.vfx {
            scene.play_vfx(vfx, vfx.budget(quality.active().id));
            scene.set_vfx_distortion(options.distortion != Some(false));
            // The `sheets` show's placeholders, from the shared pack (M6 N4b).
            if let Some(library) = scene.vfx_library_with_sheets() {
                let top = sapphire_stage::vfx::atlas_top(quality.active().id);
                if let Some(loaded) = content.load_effect_atlas(library, top, renderer, gpu)? {
                    scene.set_vfx_sheets(&loaded.sheets);
                }
            }
        }
        if options.cues {
            fight.set_cutins(!options.cutins_off);
            fight.set_cutins_full_frame(options.cutins_full);
            fight.set_cutin_library(cutin_library(options)?);
            let budget = sapphire_stage::vfx::budget(quality.active().id);
            if options.effect_sheets {
                // The placeholder map over the shipped library, its sheets from the shared pack (M6 N4b).
                let mut effects = sapphire_vfx::EffectLibrary::default_effects();
                sapphire_stage::vfx::lay_placeholder_sheets(&mut effects);
                // And the look's terms over them (M6 N5).
                if options.effect_terms {
                    sapphire_stage::vfx::lay_placeholder_terms(&mut effects);
                }
                // And banded light on its strips (M6 N6b).
                if options.strip_bands {
                    sapphire_stage::vfx::lay_banded_strips(&mut effects);
                }
                let top = sapphire_stage::vfx::atlas_top(quality.active().id);
                let loaded = content.load_effect_atlas(&effects, top, renderer, gpu)?;
                fight.play_cues_with(scene, budget, Some(effects)).map_err(AppInitError::msg)?;
                if let Some(loaded) = loaded {
                    fight.set_effect_sheets(&loaded.sheets);
                }
            } else if options.strip_bands {
                // The shipped library with its strips in banded light (M6 N6b), for `--vfx-ribbons on` to lay.
                let mut effects = sapphire_vfx::EffectLibrary::default_effects();
                sapphire_stage::vfx::lay_banded_strips(&mut effects);
                fight.play_cues_with(scene, budget, Some(effects)).map_err(AppInitError::msg)?;
            } else {
                fight.play_cues(scene, budget).map_err(AppInitError::msg)?;
            }
            fight.set_decals(options.decals != Some(false));
            fight.set_distortion(options.distortion != Some(false));
            #[cfg(feature = "dev")]
            fight.set_heavy_effects(options.effects_heavy);
            #[cfg(feature = "dev")]
            fight.set_ribbon_effects(options.vfx_ribbons);
            #[cfg(feature = "dev")]
            fight.set_mesh_particle_effects(options.vfx_mesh_particles);
            #[cfg(feature = "dev")]
            if let Some(lights) = options.vfx_lights {
                fight.set_lit_effects(lights);
            }
            #[cfg(feature = "dev")]
            if let Some(bends) = options.vfx_bends {
                fight.set_bending_effects(bends);
            }
        }
        // The stage after the hour, which places its pillars.
        if let Some(layout) = options.stage {
            scene.spawn_studio(layout, content.studio_meshes(renderer)?);
        }
        // Offscreen there are no touches: the HUD is its fixed frame, in either mode, unless it's
        // live and a fight's bars stand behind it.
        if let Some(hud) = options.hud {
            let fighting = options.arena.is_some() && options.combat.is_some();
            let mode = if fighting { hud.mode } else { game_ui::hud::HudMode::Fixed };
            let hud = game_ui::hud::HudOptions { mode, ..hud };
            let mut hud = game_ui::hud::FightHud::new(hud);
            hud.stand_for(options.display);
            *shown_hud = Some(hud);
        }
        if let Some(shown) = &options.ui_screen {
            let screens = MenuDocument::read(self.host.content()).map_err(AppInitError::msg)?;
            let atlas = shown_hud.as_ref().map_or_else(Atlas::paint, |hud| hud.atlas().clone());
            let (stack, inset) = shown.load(&screens, content, renderer, gpu, atlas)?;
            *shown_screen = Some(stack);
            *screen_holds = shown.holds(&screens);
            if inset {
                scene.spawn_showcase(scene.character(), 0);
            }
        }
        if let Some(sample) = options.display_text {
            let text = crate::display_text::DisplayText::load(sample, content, renderer, gpu)?;
            show.over = Some(Box::new(text));
        }
        // The screen effects it may push, `--post-effect`'s among them, the effects it plays, its sky and
        // its HUD show on their first frame.
        let contact_sheet = options
            .offscreen
            .as_ref()
            .is_some_and(|offscreen| matches!(offscreen.mode, OffscreenMode::ContactSheet { .. }));
        if let Some(combat) = self.combat.take().filter(|_| !contact_sheet) {
            show.fight.attach_prepared_combat(combat, scene, content)?;
        }
        // Each of the fight's kinds of enemy, drawn as itself (M3 B3b), before the prewarm sees them.
        show.fight.load_kinds(content, renderer, gpu)?;
        // Its zone trips under the wipe, if it goes between zones (M3 W4): once the fight's set.
        let atlas = show.hud.as_ref().map_or_else(Atlas::paint, |hud| hud.atlas().clone());
        game_ui::wipe::cover_trips(show, atlas, content, renderer, gpu, quality.active().id)?;
        Ok(())
    }

    /// What it declares, but `--inventory-without`'s entry: what proves a miss fails.
    fn declared(&mut self, inventory: &mut sapphire_render::PipelineInventory) {
        if let Some(entry) = &self.options.inventory_without {
            inventory.remove(entry);
        }
    }
}

/// The debug overlay and what it reads: drawn over the frame with `--debug-overlay`, hidden otherwise, with
/// hot reload and live link running before each frame's loading.
#[cfg(feature = "dev")]
pub(crate) struct StageTools {
    pub dev: crate::dev::DevTools,
}

#[cfg(feature = "dev")]
impl FrameHooks<ShownFight> for StageTools {
    const TOOLS: bool = true;

    fn before_fixed_step(&mut self, scene: &mut Scene) {
        self.dev.before_fixed_step(scene);
    }

    fn before_loading(&mut self, frame: LoadingFrame<'_, ShownFight>) {
        let LoadingFrame { content, renderer, gpu, scene, show } = frame;
        let mut host =
            crate::input::DocumentsHere { input: None, hud: show.hud.as_mut(), screen: show.screen.as_mut() };
        self.dev.reload(content, renderer, gpu, scene, &mut show.fight, &mut host);
    }

    fn overlay_visible(&self) -> bool {
        self.dev.overlay_visible()
    }

    fn after_steps(&mut self, show: &ShownFight, scene: &Scene) {
        self.dev.after_steps(show.fight.combat.as_ref(), scene);
    }

    fn tools(&mut self, frame: ToolFrame<'_, ShownFight>, executor: &mut GraphExecutor) {
        let ToolFrame { width, height, last_times, renderer, quality, gpu_timing, gpu, scene, content, show } =
            frame;
        let stages = last_times.map(|times| Stages {
            extract: times.extract,
            secondary_motion: scene.anim_stats().spring_time,
            render: times.render,
            ..Stages::default()
        });
        // Offscreen frames have no real length; the overlay is told each is a 60 Hz frame.
        // No display paces offscreen frames.
        self.dev.begin_frame(FRAME, stages.as_ref(), None);
        self.dev.advance_offscreen(FRAME);
        // Drawn as on a display 720 points high, so text stays legible at any size.
        let scale = (height as f32 / 720.0).max(1.0);
        let state = crate::dev::FrameState {
            window: sapphire_debug::WindowMetrics::offscreen(width, height, scale),
            render: renderer.stats(),
            quality,
            gpu_timing,
            gpu,
            input: None,
            scene,
            assets: content.stats(),
            texture_bytes: content.texture_bytes(),
            streaming: content.texture_streaming_stats(),
            audio: None,
            combat: show.fight.combat.as_ref(),
        };
        self.dev.update(state, executor);
    }

    fn record<'f>(&'f mut self, graph: &mut FrameGraph<'f>, target: TextureId) {
        self.dev.record(graph, target);
    }
}

/// Commit a successful replacement to the active show. Its callback sets the scene's motion tier,
/// so the sandbox's explicit spring overrides go on last. With streaming off no zone opens.
pub(crate) fn tier_changed(
    scene: &mut Scene,
    show: &mut ShownFight,
    tier: TierId,
    render: &RenderSettings,
    options: &Options,
) {
    use sapphire_stage::SceneShow;
    let stream = options
        .stream
        .settings(tier, render)
        .unwrap_or_else(|| sapphire_stage::scene::stream_settings(tier, render));
    show.tier_changed(scene, tier, stream);
    if let Some(quality) = motion_quality(tier, options) {
        scene.set_spring_quality(quality);
    }
}

/// Runs the scene's secondary motion and animation levels as `tier` does, with the options' springs
/// ([`motion_quality`]) where they say: in a window, offscreen and on a tier change alike.
pub(crate) fn set_motion_tier(scene: &mut Scene, tier: TierId, options: &Options) {
    scene.set_motion_tier(tier);
    if let Some(quality) = motion_quality(tier, options) {
        scene.set_spring_quality(quality);
    }
}

/// `tier`'s springs as the options change them, or `None` where they don't: the clothes' clearance solved
/// every `--spring-interval` ticks near the camera, close-ups too unless `--spring-close` gives a band to
/// solve every frame in (M6 B9, J1), springs entering as `--spring-entry` says (M6 J1), and the clearance
/// spreading a solve as `--spring-schedule` says (M6 J1b, J1c), and searching a strand's turns as
/// `--spring-search` says (M6 J1d).
fn motion_quality(tier: TierId, options: &Options) -> Option<sapphire_stage::animate::SpringQuality> {
    if options.spring_interval.is_none()
        && options.spring_close.is_none()
        && options.spring_entry.is_none()
        && options.spring_schedule.is_none()
        && options.spring_search.is_none()
    {
        return None;
    }
    let mut quality = sapphire_stage::animate::spring_quality(tier);
    if let Some(interval) = options.spring_interval {
        quality.clearance.interval = interval;
        quality.clearance.close = 0.0;
    }
    if let Some(close) = options.spring_close {
        quality.clearance.close = close;
    }
    if let Some(entry) = options.spring_entry {
        quality.entry = entry;
    }
    if let Some(SpringSchedule::Is(schedule)) = options.spring_schedule {
        quality.clearance.schedule = schedule;
    }
    if let Some(SpringSearch::Is(search)) = options.spring_search {
        quality.clearance.search = search;
    }
    Some(quality)
}

/// Whether a `--size` target fits this device. It has to be said here, before anything is drawn: past
/// `largest` wgpu only reports validation errors, which say less about why.
fn target_fits(width: u32, height: u32, largest: u32) -> Result<(), String> {
    if width.max(height) > largest {
        return Err(format!("--size {width}x{height}: this device's largest target is {largest} a side"));
    }
    Ok(())
}

/// TAA's persistent history gives the frame graph a root independent of the display target.
/// Dynamic resolution and debug modes observe work/timings beyond the final image, so retain
/// their complete frames. Use effective settings: `--aa` can override the tier.
fn history_only_capture_allowed(options: &Options, settings: RenderSettings) -> bool {
    settings.temporal
        && !options.dynamic_resolution
        && !options.serial_passes
        && options.debug_overlay.is_none()
        && options.debug_view.is_none_or(|view| view == DebugView::Off)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(args: &[&str]) -> Options {
        let args =
            std::iter::once("sandbox").chain(args.iter().copied()).map(str::to_owned).collect::<Vec<_>>();
        let (options, unknown) = Options::parse(&args).unwrap();
        assert!(unknown.is_empty(), "unexpected arguments: {unknown:?}");
        options
    }

    /// `--spring-interval` takes the close-up band off, so `1` is every tick on any tier, and
    /// `--spring-close` puts one back: the interval arms of J1's probe (M6 J1).
    #[test]
    fn the_spring_options_pace_the_tiers_clearance() {
        use sapphire_stage::animate::{ClearanceSchedule, ClearanceSearch, SpringEntry, spring_quality};
        let fight = ["--bench", "1", "--arena", "--replay", "a"];
        let quality = |tier, args: &[&str]| motion_quality(tier, &options(&[&fight[..], args].concat()));
        assert!(quality(TierId::DesktopHigh, &[]).is_none(), "the tier's own");
        let every = quality(TierId::DesktopHigh, &["--spring-interval", "1"]).unwrap();
        assert_eq!((every.clearance.interval, every.clearance.close), (1, 0.0));
        let band = quality(TierId::DesktopHigh, &["--spring-interval", "2", "--spring-close", "4"]).unwrap();
        assert_eq!((band.clearance.interval, band.clearance.close), (2, 4.0));
        assert_eq!(band, spring_quality(TierId::DesktopHigh), "Desktop-High's own band since M6 J1b");
        let low_band = quality(TierId::DesktopLow, &["--spring-interval", "4"]).unwrap();
        assert_eq!((low_band.clearance.interval, low_band.clearance.close), (4, 0.0));
        let low = spring_quality(TierId::MobileLow);
        let entered = quality(TierId::MobileLow, &["--spring-entry", "settle"]).unwrap();
        assert_eq!((entered.clearance, entered.entry), (low.clearance, SpringEntry::Settle));
        assert_eq!(low.entry, SpringEntry::Chain, "the phones solve the chain on a reset");
        // J1's schedule, the control of `fight-springs-worst` (M6 J1b), in `dev` builds alone.
        if cfg!(feature = "dev") {
            let shipped = quality(TierId::DesktopLow, &["--spring-schedule", "shipped"]).unwrap();
            let j1 = quality(TierId::DesktopLow, &["--spring-schedule", "j1"]).unwrap();
            assert_eq!(shipped, spring_quality(TierId::DesktopLow), "the tier's own");
            assert_eq!(j1.clearance.schedule, ClearanceSchedule::J1);
            let mut back = j1;
            back.clearance.schedule = ClearanceSchedule::Even;
            assert_eq!(back, shipped, "and nothing else");
            let split = quality(TierId::MobileLow, &["--spring-schedule", "split"]).unwrap();
            assert_eq!(split.clearance.schedule, ClearanceSchedule::SplitChain, "the chain over two ticks");
            let phone = quality(TierId::MobileLow, &["--spring-schedule", "shipped"]).unwrap();
            assert_eq!(phone, spring_quality(TierId::MobileLow), "Mobile-Low's own, the split, since M6 J1c");
            assert_eq!(phone, split, "and nothing else");
            let chain = quality(TierId::MobileLow, &["--spring-schedule", "chain"]).unwrap();
            assert_eq!(chain.clearance, spring_quality(TierId::MobileHigh).clearance, "the chain whole");
            // The search's arms (M6 J1d): every tier ships the bounded search.
            for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
                let shipped = quality(tier, &["--spring-search", "shipped"]).unwrap();
                assert_eq!(shipped, spring_quality(tier), "{tier:?}'s own");
                assert_eq!(shipped.clearance.search, ClearanceSearch::Bounded, "{tier:?}");
                for (arm, search) in [("full", ClearanceSearch::Full), ("check", ClearanceSearch::Checked)] {
                    let mut armed = quality(tier, &["--spring-search", arm]).unwrap();
                    assert_eq!(armed.clearance.search, search, "{tier:?}");
                    armed.clearance.search = ClearanceSearch::Bounded;
                    assert_eq!(armed, shipped, "{tier:?}: {arm}, and nothing else");
                }
            }
        } else {
            let args: Vec<String> = ["sandbox"]
                .iter()
                .chain(&fight)
                .chain(&["--spring-schedule", "j1"])
                .map(|arg| (*arg).to_owned())
                .collect();
            let refused = Options::parse(&args).expect_err("a shipped build refuses the schedule's arms");
            assert!(refused.contains("`dev`"), "refused for the build, not the fight: {refused}");
        }
    }

    #[test]
    fn a_target_past_the_devices_largest_is_refused_by_size() {
        assert_eq!(target_fits(16384, 16384, 16384), Ok(()));
        let refused = target_fits(16385, 4, 16384).expect_err("past it");
        assert!(refused.contains("16385x4") && refused.contains("16384"), "{refused}");
        assert!(target_fits(4, 16385, 16384).is_err());
    }

    #[test]
    fn history_only_requires_effective_taa_without_instrumentation() {
        let allowed = |args: &[&str], tier| {
            let options = options(args);
            history_only_capture_allowed(&options, options.render_settings(tier))
        };
        let taa = RenderSettings { temporal: true, ..RenderSettings::default() };
        let no_taa = RenderSettings { temporal: false, ..taa };
        assert!(allowed(&[], taa));
        assert!(!allowed(&[], no_taa));
        assert!(allowed(&["--aa", "taa"], no_taa), "explicit AA overrides the tier");
        assert!(!allowed(&["--aa", "msaa"], taa));
        assert!(!allowed(&["--aa", "off"], taa));
        for args in [
            &["--dynamic-resolution"][..],
            &["--serial-passes"],
            &["--debug-overlay"],
            &["--debug-view", "wireframe"],
        ] {
            assert!(!allowed(args, taa), "{args:?} must observe full frames");
        }
        assert!(allowed(&["--debug-view", "off"], taa));
    }
}
