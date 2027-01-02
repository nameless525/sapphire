//! Command-line options.

use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use sapphire_assets::rig::ExpressionPreset;
use sapphire_core::Name;
use sapphire_math::Vec3;
use sapphire_render::AfterResolvePasses;
use sapphire_render::quality::{
    LadderState, OcclusionSetting, OptionalPass, OptionalPasses, QualitySettings, QualityTier, Switch, TierId,
};
use sapphire_render::{
    BeamFogVolumes, CascadeCache, CascadeRefit, CasterCulling, CharacterCleanups, CharacterSwitches,
    ColorVision, CoverLattice, CoverSurfaceSettings, CullPose, CullingMode, CullingThresholds, DebugView,
    DeckShadow, DrawRuns, EffectScale, FAR_PROXY_LINE, FieldSettings, FieldVertex, FogVolumeSettings,
    FogVolumeSkip, FoliageSettings, FoliageWeather, GrassTrailSettings, HalfPrecision, HullShadow,
    IceSurfaceSettings, InsetSettings, LateFogVolumes, LevelSettings, LevelsMode, LightLatch, LightPath,
    LocalAir, MIN_RENDER_SCALE, MainDepth, MaterialDrive, MaterialRead, Msaa, OceanSettings, PostVariants,
    PrecipitationKinds, PrecipitationSettings, PressRefill, RainSurfaceSettings, RenderSettings,
    ResolveOutputs, ShadowSettings, ShadowSwitches, SheetStreaks, ShelterRead, SkySettings,
    SnowPressSettings, Supersample, TemporalUpscaler, Upscaler, WaterSettings, Weather, Wind,
};
use sapphire_ui::Insets;
use sapphire_world::ambience::AmbienceArm;
use sapphire_world::streaming::{StreamBudget, StreamSettings};
use sapphire_world::tod::CharacterShadeKey;
use sapphire_world::tod::weather::{WeatherBlend, WeatherDocument};
use sapphire_world::weather::lightning::Strike;
use sapphire_world::weather::{WeatherSetup, WeatherSystem};

use crate::screen::{DialoguePreview, ScreenOptions};
use game_combat::arena::ArenaShot;
use game_combat::combat::{CaptureFrames, CombatOption};
use game_combat::combat_views::CombatViews;
use game_flow::flow::FlowCommand;
use game_ui::hud::{HudMode, HudOptions};
use sapphire_render::RaiseStaging;
use sapphire_stage::LaidWeather;
use sapphire_stage::anim_graph::GraphScript;
use sapphire_stage::animate::{ClearanceSchedule, ClearanceSearch, SpringEntry};
use sapphire_stage::audio::CueOption;
use sapphire_stage::debug_shapes::DebugDrawDemo;
use sapphire_stage::faces::{FaceLayout, MaterialOverrides};
use sapphire_stage::foliage::{self, DEFAULT_WIND, FoliageView};
use sapphire_stage::lookdev::{self, Shot};
use sapphire_stage::rims::RimLayout;
use sapphire_stage::scene::{self, CharacterLods, Fade, Scene};
use sapphire_stage::studio::StudioLayout;
use sapphire_stage::vfx::VfxShow;
use sapphire_stage::{SeaDraw, TextureLowers, ZoneGround};

pub(crate) const USAGE: &str = "\
Usage: sapphire_sandbox [options]

Modes (offscreen modes never open a window):
  --capture <file.png>       Capture a scene and exit
  --bench <frames>           Benchmark a scene offscreen
  --offscreen               Run the scene without a window
  --contact-sheet <move> <file.png>  Capture animation samples

Common options:
  --help, -h                Print this help and exit before platform initialization
  --version                 Print the version and exit before platform initialization
  --frames <count>          Exit after this many frames
  --platform-smoke          With --frames, press on blue, background on white, return and press on red
  --size <width>x<height>    Offscreen image size
  --live-link <how>         Live link: off, <addr>, listen=<addr> or connect=<addr> (dev). The window
                            and --offscreen listen on 127.0.0.1:7811 unless told; --capture, --bench
                            and --contact-sheet only where told, so no tool on the machine reaches them
  --capture-every <ticks>    With --capture and --capture-frames, also writes one frame in <ticks>
                            as <name>-NNNNN.png, by tick, at the tier's frame rate (Mobile-Low's 30,
                            a frame every 2 ticks) unless --capture-step says. A zone's streaming
                            settles between frames, so nothing comes in late; a place still appears
                            whole as it comes within reach
  --tier <tier>             desktop-high, desktop-low, mobile-high or mobile-low
  --compute-threads <n>     The job system's compute threads (at least 1), not the machine's
  --worker-class on|off     The job system's workers' classes (on), or none, as before M6 J3
  --max-encoders <n>        At most n command encoders a frame (1-16), in place of the tier's (dev)
  --aa off|msaa|taa         Antialiasing override
  --render-scale <0.25..1>   Render scale override
  --upscaler <which>        Phone tiers' upscaler override: bilinear, edge, or metal-fx (dev)
  --shafts on|off           Light shafts override
  --adaptation on|off       Eye adaptation override (captures: off unless on)
  --glare on|off            Glare override (captures: off unless on)
  --received-maps <0..4>    Received character shadows read from maps, not the tier's
  --inset-supersample 1|1.5|2 Insets' and cut-ins' supersample override
  --cutin-supersample 1|1.5|2 Cut-ins' supersample override, over --inset-supersample
  --cutin-filter on|off     Whether a 1x cut-in is filtered along its edges (dev)
  --spring-interval <ticks> Ticks between the clothes' clearance solves, not the tier's
  --spring-close <meters>   Out to where the clothes' clearance solves every frame
  --spring-entry seed|chain|settle How springs enter: seeded, the chain solved, or settled
  --spring-schedule shipped|j1|chain|split The clearance's spread: the tier's, J1's, the phones' chain whole or split (dev)
  --spring-search shipped|full|check The clearance's search: bounded, every turn measured whole, or both compared (dev)
  --spring-wind on|off      Whether hair and cloth lean into the wind field's air
  --light-latch off|<frames> The shadows' latch on the key light's steps, not the tier's
  --shadow-refit whole|split|balanced
                            A held cascade's refit drawn whole or over two frames, its halves
                            balanced or not, not the tier's
  --caster-cull fit|view    The fresh cascades' casters culled by their fits or to the
                            receivers in view, not the tier's
  --look-dev <scene>        Select a look-development scene
  --model <mesh>[:<clip>[@<tick>]][+<preset>]  Preview asset IDs on --look-dev enemy
  --shafts-look <strength>,<length>[,<r>,<g>,<b>]  Override light shafts, length in frame heights
  --debug-cull-from <x>,<y>,<z>,<yaw>,<pitch>  Offscreen cull pose with --debug-view levels|textures|culling|runs
  --game title|new-game|continue  Capture the game with --capture
  --progress <file.ron>     Start --game with saved progress (required for continue)
  --game-forward            Hold forward in --game until a timeline plays
  --game-language en|ja     Set the language for --game
  --day <file>              The look-dev town's day (a partial one over it), from this document
  --light-rigs <file>       The look-dev town's light rigs, from this document
  --effect <name>@<seconds> One effect still at a time in front of the look-dev character (offscreen)
  --effect-library <file>   The effects library --effect names, in place of the shipped one
  --effect-place ground|hit Where --effect plays: on the paving (ground) or at a blade's hit
  --world-effects on|off    Whether the world's own effects step and draw (on), the bench's arm without them
  --shedding on|off         Whether the zone's trees shed leaves and petals (on), the frame before them with off
  --field-cast-masks on|off A field chunk's level change restales the kept cascades it reaches (on), or every one
  --caustics on|off         The sun's caustics on and under water, and the wobble there (the tier's: on), or neither
  --precipitation on|off    Whether the weather's precipitation falls (on), or nothing falls with off (roofs kept)
  --precipitation-kinds all|rain-snow  Every kind with far sheets and curl (all), or W6's rain and snow alone
  --sheet-streaks table|hash  The far sheets' streaks from the kind's table or hashed (the tier's), the same frame
  --storm-sky on|off        Whether the weather's storm sky draws (on), the plain sky with off
  --wet-characters on|off   Whether the weather wets and dusts the characters (on), or every one dry (off)
  --sky-optics on|off       Whether the sky's rainbow, halo, aurora and moon phase draw (on), the plain sky with off
  --sky-deck-skip on|off    Whether the sky skips its layers under a whole storm deck (on), the same frame either way
  --moon-phase <0..1>       The moon's phase in place of the day's: its cycle's share from full (0.5 new)
  --beams on|off            Whether lights' beams draw (on), none with off (M6 V10, dev builds)
  --cold-characters on|off  Whether the characters breathe and frost in the cold (on), or neither (off)
  --froxels on|off          Froxel fog in every zone (on) or none (off), on the desktops; else as the zone says
  --froxel-sun-share <0..1> Froxel fog's sun share (the fog's in-scatter the sun lights) in place of the zone's
  --froxel-lookups on|off   Whether effects and rain over froxel fog look its grid up (on), or not (off)
  --cover on|off            Whether snow, sand and frost lie on the world's surfaces (on), or none (off)
  --footprints on|off       Whether feet leave prints on ground that takes them (on), or none (off)
  --replay <file>           Play a recorded simulation
  --record <file>           Record a simulation
  --scenario <name>         Scenario for a recording or fight
  --script <name>           Script driving a recording or fight
  --fight                   Run a scripted fight
  --zone-blocks             Stand a replay's zone in the arena as its colliders' boxes (offscreen runs only)

Measuring the character pixel (dev builds; never a shipping look):
  --measure-no-rim               No depth-offset rim
  --measure-no-local-lights      No local lights on characters
  --measure-light-cap <n>        At most n local lights a character pixel
  --measure-one-received-slot    Another character's shadow from the first slot alone
  --measure-no-hull-shadow       Outline hulls take no shadow
  --measure-unlit-hulls          Outline hulls unlit
  --hull-shadow one|both         Hulls' shadow: one read, or the path before P2
  --character-cleanups on|off    Character shader's cleanups, or the paths before P3
  --measure-material-read <how>  two-levels, fractional or whole
  --measure-control-unbound      Control maps never read
  --measure-no-wet-characters    The character shader's weather branch compiled out
  --probe-cell-classes on|off    Probe lookup by cell class, or as before E3
  --probe-show spread|all        Reflection probes shown under a cover: spread, or whole at once
  --shelter-read gather|loads    The shelter map's filter: one gather, or four loads as before V5d
  --reflection-reshow <frames>   Show the zone's reflection probes again every n frames (--bench)
  --measure-pixels               Count character, hull, flat upscale and SSR pixels
  --measure-probe-paths          Count the probe grid's per-pixel lookups by path
  --measure-no-shadow-receiving  Receivers read no cast shadow; every map still draws
  --measure-one-shadow-tap       The cascades read in one tap, not the tent
  --measure-shadow-paths         Count the cascade lookups by path
  --measure-sky-deck             Count the sky's pixels and those under a whole storm deck
  --shadow-classify on|off       Cascade lookups classified before the tent, or not (the tier's)
  --measure-occlusion            Count the main view's draws the depth hides
  --measure-unfolded-overlays    Interface and lines in own passes when upscaled
  --resolve-outputs <how>        inline, or separate: TAA's mask pass and the copy
  --after-resolve-passes <how>   one, or split: a render pass for each family after the resolve
  --character-prepass <how>      separate (two passes, before F4) or shared
  --half-precision <arm>         off, upscaler, character or both: programs in half
  --temporal-upscaler <which>    taau, or metal-fx: MetalFX's temporal scaler in TAA's place
  --far-proxies on|off           Far cells drawn as their proxies past 64 m, or never (the tier's)
  --foliage-field on|off         Plants placed in the foliage field drawn by it (the tier's), or not
  --terrain draw|meshes          A zone's ground as its terrain (default) or as cell meshes
  --terrain-broad on|off         Terrain's broader sample against a layer's repeat (the tier's), or none
  --terrain-broad-slope on|off   Terrain's slope rule from the broad slope (the tier's), or each vertex's normal
  --terrain-object-lights on|off|<n> Terrain's local lights on the per-object path (the tier's), none,
                                 or at most n (1 to 4) a quarter
  --terrain-wet on|off           The rain's wet on terrain in a wet frame (the tier's), or none
  --tree-proxies on|off|<m>      Field trees cast their canopy proxies into the cascades from the tier's
                                 distance, from <m> metres (0: every cascade), or their cards (off)
  --grass on|off                 A zone's grass placed about the camera (the tier's ring), or none
  --field-spot-casters on|off    Field plants cast into spot lights' shadows (the tier's), or not
  --tree-impostors on|off        Far field trees drawn as impostors (the tier's), or at their coarsest level
  --cap-impostors on|off         Trees past the field's draw cap drawn as impostors (the tier's), or left out
  --far-trees on|off             A zone's trees past its cells drawn (the tier's), or none
  --impostor-sink on|off         Impostor trees' cards sunk by their ground's error (the tier's), or not
  --impostor-prepass on|off      Impostor trees drawn in the scene prepass (the tier's), or the main view alone
  --field-crossfade on|off       Field level switches crossfade by dither (the tier's), or pop
  --field-vertex <how>           The field's vertex work: shipped, lean (the tiers'), or a half alone (trail, runs)
  --vines on|off                 The vines wall strokes hang drawn (the tier's), or none
  --grass-edge on|off            Ring grass takes the ground's colour toward the ring's edge (on), or not
  --grass-levels on|off          Ring grass far out draws fewer, wider blades and thins at the edge, or not (the tier's)
  --far-land on|off              A zone's backdrop placed (on: the nature zone's far ring and outcrops), or not
  --foliage-palette <n>          Every field kind draws its materials' palette n, not the zone's choice
  --foliage-weather on|off       Snow and wet on foliage in a weathered frame (the tier's), or none
  --effect-sheets on|off         Fight's sparks and dust as N4a's placeholder sheets
  --effect-terms on|off          Those sheets on twos and the dust in banded light (needs the sheets)
  --fog-volumes 0|4|most         A zone's fog volumes a frame: none, four, or the tier's (most)
  --late-fog-volumes all|off|<families>  The draws after the resolve that take them: effects,rain,beams (or beams-dim)
  --fog-volume-skip off|rays|view  Fog volumes a ray skips: out of view or missed (view), missed (rays), or none
  --ripples on|off               Rain's rings in puddles, or none (the tier's: on)
  --darkness on|off              Fog volumes' darkness, its lifting lights and the carried light (on)
  --far-sheets on|off            The weather's far sheets behind its drops (the tier's: on), or none
  --precipitation-sheets <how>   fused (one draw, the tier's) or quads: the far sheets after the resolve
  --ice on|off                   Frozen water drawn as ice (the tier's: on), or not drawn
  --cloud-shadows on|off         The storm deck's shadow on the world, or none (the tier's)
  --water-look on|off            The water's calming ripples, moving foam, streaks and wet bank, or none of them
  --water-bank on|off            The water's wet bank, its margin's copy, with the look (the tier's), or the look without it
  --water-sheet on|off           A fall's sheet over its face, with the look (on), or the look without it
  --water-refraction on|off      The bed bent through the water from a half-sized copy, or not (the tier's)
  --rain-on-water on|off         Rain's rings and the storm's whitecaps on water, or neither (the tier's: on)
  --rain-meets-water on|off      Rain ending at the water's surface and none under it, or falling through (on)
  --ssr on|off                   Screen-space reflections, or none (the desktop tiers': on)
  --planar-reflection on|off     Characters mirrored in water, or none (Mobile-High's: on)

The texture streamer (dev builds; M6 J4, J4c):
  --raise-staging frame|worker   Write a raise's staging on the frame's thread, or a worker (worker)
  --texture-lowers lazy|pool     Lower textures on M5's schedule, or only for the pool (pool; M6 J4c)

The renderer's draw list (dev builds; M6 J6b):
  --draw-list patch|rebuild      Patch the draw list for each change, or rebuild it whole (patch)

See Arguments for scene, capture, benchmark, animation, HUD and development options
(cargo doc -p sapphire_sandbox --open).";

pub(crate) fn is_help_flag(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

/// This build as the sandbox is one: the workspace's version, and never a build number, since `cargo xtask
/// package` makes only the game (0.1.0).
pub(crate) fn build_version() -> game_ui::version::BuildVersion<'static> {
    game_ui::version::BuildVersion { version: env!("CARGO_PKG_VERSION"), build: None }
}

/// `--version`'s line: `Sapphire Sandbox 0.3.0`.
pub(crate) fn version_line() -> String {
    use sapphire_platform::App as _;
    build_version().line(crate::SandboxApp::METADATA.name)
}

/// The flags that select an offscreen mode; see [`Offscreen`].
pub(crate) const CAPTURE_FLAG: &str = "--capture";
pub(crate) const BENCH_FLAG: &str = "--bench";
pub(crate) const OFFSCREEN_FLAG: &str = "--offscreen";
pub(crate) const CONTACT_SHEET_FLAG: &str = "--contact-sheet";
/// Shows the debug overlay from the start (`dev` builds), with its default panels or those
/// listed: `--debug-overlay=stats,graph`.
const DEBUG_OVERLAY_FLAG: &str = "--debug-overlay";

/// What `--game` takes: its own flags, the capture's, the quality settings and overrides it hands on, and what
/// bears on the process and not the frame. It refuses every other.
const GAME_FLAGS: [&str; 29] = [
    "--game",
    "--progress",
    "--game-forward",
    "--game-language",
    "--game-draw-from",
    "--game-photo",
    "--ui-version",
    CAPTURE_FLAG,
    "--capture-ticks",
    "--size",
    "--display-scale",
    "--no-touch-controls",
    "--tier",
    "--render-scale",
    "--dynamic-resolution",
    "--shadows",
    "--ao",
    "--adaptation",
    "--glare",
    "--shed",
    "--shadow-cache",
    "--local-air",
    "--spring-wind",
    "--no-audio",
    "--no-hot-reload",
    "--live-link",
    "--live-link-address",
    COMPUTE_THREADS_FLAG,
    WORKER_CLASS_FLAG,
];

/// The flag naming the job system's compute threads.
const COMPUTE_THREADS_FLAG: &str = "--compute-threads";

/// The flag that starts the job system's workers in their classes or without (M6 J3).
const WORKER_CLASS_FLAG: &str = "--worker-class";

/// Whether `args` start the job system's workers in their classes (`--worker-class on`, the default) or as they
/// started before M6 J3 (`off`), read before the job system starts as [`compute_threads_requested`] is: an error for
/// another value. The last one given wins, as the full parse's does.
pub(crate) fn worker_classes_requested(args: &[String]) -> Result<bool, String> {
    let mut classed = true;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let raw = match arg.split_once('=') {
            Some((WORKER_CLASS_FLAG, value)) => value,
            _ if arg == WORKER_CLASS_FLAG => {
                args.next().ok_or_else(|| format!("{WORKER_CLASS_FLAG} needs a value"))?.as_str()
            }
            _ => continue,
        };
        classed = match raw {
            "on" => true,
            "off" => false,
            other => return Err(format!("{WORKER_CLASS_FLAG} expects on or off, got {other:?}")),
        };
    }
    Ok(classed)
}

/// The compute threads `args` ask for with `--compute-threads <n>` (or `--compute-threads=<n>`), read before the
/// job system starts, as [`is_offscreen_flag`] is before SDL: `None` without the flag, an error for a value that
/// isn't a whole number of at least 1. The last one given wins, as the full parse's does.
pub(crate) fn compute_threads_requested(args: &[String]) -> Result<Option<NonZeroU32>, String> {
    let mut threads = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let raw = match arg.split_once('=') {
            Some((COMPUTE_THREADS_FLAG, value)) => value,
            _ if arg == COMPUTE_THREADS_FLAG => {
                args.next().ok_or_else(|| format!("{COMPUTE_THREADS_FLAG} needs a value"))?.as_str()
            }
            _ => continue,
        };
        threads = Some(number(raw, COMPUTE_THREADS_FLAG)?);
    }
    Ok(threads)
}

/// Read early mode flags in exactly the positions the parser treats as flags. These
/// arguments exclude the executable. A malformed value is diagnosed by normal startup.
#[derive(Default)]
pub(crate) struct Startup {
    pub help: bool,
    pub version: bool,
    pub offscreen: bool,
    /// `--offscreen` itself, which draws until it's told to quit.
    pub serves: bool,
}

impl Startup {
    pub fn read(args: &[String]) -> Self {
        let mut startup = Self::default();
        let _ = Options::parse_args(args, Some(&mut startup));
        startup
    }
}

/// Whether `arg` selects an offscreen mode, as `--capture`, `--bench`, `--offscreen`,
/// `--contact-sheet` or their `--flag=value` forms. `main` checks this before SDL starts, so the windowed app never opens
/// for one.
pub(crate) fn is_offscreen_flag(arg: &str) -> bool {
    let name = arg.split_once('=').map_or(arg, |(name, _)| name);
    name == CAPTURE_FLAG || name == BENCH_FLAG || name == OFFSCREEN_FLAG || name == CONTACT_SHEET_FLAG
}

/// `--spring-schedule`'s arms: how a fight's clothes' clearance spreads a solve (M6 J1b, J1c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringSchedule {
    /// The tier's own.
    Shipped,
    /// This one, whatever the tier's.
    Is(ClearanceSchedule),
}

/// `--spring-search`'s arms: how a fight's clothes' clearance searches a strand's turns (M6 J1d).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringSearch {
    /// The tier's own.
    Shipped,
    /// This one, whatever the tier's.
    Is(ClearanceSearch),
}

/// What `--debug-draw` draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DebugDraw {
    /// A fixed test of the debug draw path.
    Demo(DebugDrawDemo),
    /// These views of the fight `--replay` or `--record` runs, which the fight's `draw_views` draws.
    Views(CombatViews),
    /// The traversal view of that fight (M6 A20, [`game_combat::traversal_views`]): `dev` builds alone have it.
    #[cfg(feature = "dev")]
    Traversal,
    /// The view of holds, of whoever takes hold of each other (M7 I7, [`sapphire_stage::hold_views`]): `dev` builds alone
    /// have it.
    #[cfg(feature = "dev")]
    Holds,
}

impl DebugDraw {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "volumes" => Ok(Self::Views(CombatViews::VOLUMES)),
            "colliders" => Ok(Self::Views(CombatViews::COLLIDERS)),
            "combat" => Ok(Self::Views(CombatViews::ALL)),
            #[cfg(feature = "dev")]
            "traversal" => Ok(Self::Traversal),
            #[cfg(not(feature = "dev"))]
            "traversal" => Err(
                "--debug-draw traversal draws the traversal probes, which only `dev` builds have (`--features dev`)"
                    .to_owned(),
            ),
            #[cfg(feature = "dev")]
            "holds" => Ok(Self::Holds),
            #[cfg(not(feature = "dev"))]
            "holds" => Err(
                "--debug-draw holds draws who holds whom, which only `dev` builds do (`--features dev`)".to_owned(),
            ),
            _ => DebugDrawDemo::parse(value).map(Self::Demo).ok_or_else(|| {
                format!(
                    "--debug-draw expects shapes, lines:<count>, volumes, colliders, combat, traversal or holds (the \
                     last two in `dev` builds), got {value:?}"
                )
            }),
        }
    }

    /// Whether this draws a view of a fight, which needs one.
    fn needs_a_fight(self) -> bool {
        match self {
            Self::Demo(_) => false,
            Self::Views(_) => true,
            #[cfg(feature = "dev")]
            Self::Traversal => true,
            // Two shake hands in look-dev too.
            #[cfg(feature = "dev")]
            Self::Holds => false,
        }
    }
}

/// How the town's zone streams (`--stream`, M3 W2). Nothing it says reaches a simulation, which is what
/// `the_town_streaming_changes_nothing_the_checksums_see` holds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum StreamChoice {
    /// As the tier's class of device does.
    #[default]
    Tier,
    /// `off`: the zone isn't opened, so the town has no cells.
    Off,
    /// `<entities>:<metres>`: that many entities a frame, and an activation radius.
    Limits { entities: u32, activate: f32 },
}

impl StreamChoice {
    fn parse(text: &str) -> Result<Self, String> {
        if text == "off" {
            return Ok(Self::Off);
        }
        let limits = text.split_once(':').and_then(|(entities, activate)| {
            let activate =
                activate.parse::<f32>().ok().filter(|metres| metres.is_finite() && *metres >= 0.0)?;
            Some(Self::Limits { entities: entities.parse().ok()?, activate })
        });
        limits.ok_or_else(|| format!("--stream expects off or <entities>:<metres>, got {text:?}"))
    }

    /// The settings on `tier`, if the zone opens, its cells' proxies streamed where `render`, the renderer's
    /// settings, draws far cells as them (M6 J7b, [`scene::stream_settings`]).
    pub fn settings(self, tier: TierId, render: &RenderSettings) -> Option<StreamSettings> {
        let settings = scene::stream_settings(tier, render);
        match self {
            Self::Tier => Some(settings),
            Self::Off => None,
            Self::Limits { entities, activate } => Some(StreamSettings {
                activate,
                load: activate + 16.0,
                release: activate + 32.0,
                budget: StreamBudget { entities, ..settings.budget },
                ..settings
            }),
        }
    }
}

/// `--day` and `--light-rigs`: the documents the look-dev town runs on in place of its own (M6 T15a).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TownLookFiles {
    pub day: Option<PathBuf>,
    pub light_rigs: Option<PathBuf>,
}

impl TownLookFiles {
    /// The town's look with these documents read in place of its own, or `None` if neither is named. A document
    /// that can't be read, or isn't valid, says which and why.
    pub fn read(&self) -> Result<Option<scene::TownLook>, String> {
        if *self == Self::default() {
            return Ok(None);
        }
        let text = |flag: &str, path: &Path| {
            std::fs::read_to_string(path).map_err(|error| format!("{flag} {}: {error}", path.display()))
        };
        let mut look = scene::TownLook::default();
        if let Some(path) = &self.day {
            look.take_day(
                sapphire_world::tod::TodTimeline::from_ron(&text("--day", path)?)
                    .map_err(|error| format!("--day {}: {error}", path.display()))?,
            );
        }
        if let Some(path) = &self.light_rigs {
            look.rigs = sapphire_world::light_rig::LightRigLibrary::from_ron(&text("--light-rigs", path)?)
                .map_err(|error| format!("--light-rigs {}: {error}", path.display()))?;
        }
        Ok(Some(look))
    }
}

/// `--effect`, `--effect-library` and `--effect-place`: the effect the look-dev stage shows still (M6 T14).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EffectFlags {
    /// The effect's name in its library.
    pub name: String,
    /// Ticks of the fixed step since it started.
    pub ticks: u32,
    /// The library's document, or `None` for the shipped one.
    pub library: Option<PathBuf>,
    pub place: sapphire_stage::vfx::EffectPlace,
}

impl EffectFlags {
    /// `<name>@<seconds>`, at the nearest tick.
    fn parse(raw: &str) -> Result<Self, String> {
        let wrong = |why: String| format!("--effect expects <name>@<seconds>, got {raw:?}: {why}");
        let (name, seconds) = raw.rsplit_once('@').ok_or_else(|| wrong("no @".to_owned()))?;
        if name.is_empty() {
            return Err(wrong("no name".to_owned()));
        }
        let seconds: f32 = seconds.parse().map_err(|_| wrong(format!("{seconds:?} isn't a number")))?;
        let ticks = sapphire_stage::vfx::EffectAt::ticks_of(seconds).map_err(wrong)?;
        Ok(Self { name: name.to_owned(), ticks, ..Self::default() })
    }

    /// The effect as the look-dev stage takes it, its library read: a document that can't be read, isn't valid or
    /// hasn't the effect says which and why.
    pub fn read(&self) -> Result<sapphire_stage::vfx::EffectAt, String> {
        let library = match &self.library {
            None => sapphire_vfx::EffectLibrary::default_effects(),
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|error| format!("--effect-library {}: {error}", path.display()))?;
                sapphire_vfx::EffectLibrary::from_ron(&text)
                    .map_err(|error| format!("--effect-library {}: {error}", path.display()))?
            }
        };
        if library.find(&self.name).is_none() {
            return Err(format!("--effect {}: the library has no such effect", self.name));
        }
        Ok(sapphire_stage::vfx::EffectAt {
            library: std::sync::Arc::new(library),
            effect: self.name.clone(),
            place: self.place,
            ticks: self.ticks,
        })
    }
}

/// Options parsed from the process arguments. The default is no options: everything from the
/// quality tier and the scene.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Options {
    /// Exit after this many presented frames.
    pub frame_limit: Option<u64>,
    /// Exercise the window through a background trip and two presses.
    pub platform_smoke: bool,
    /// `--seconds <n>`: the window exits successfully once this long has passed on the real clock, whatever its
    /// frame rate (M6 X3: the phone session's sittings, thirty minutes at whatever rate the phone holds).
    pub time_limit: Option<std::time::Duration>,
    /// `--aa off|msaa|taa`: the antialiasing technique instead of the quality tier's, for
    /// comparisons and golden images.
    pub aa: Option<Antialiasing>,
    /// `--msaa off|2|4|8`: override the quality tier's (or `--aa`'s) sample count.
    pub msaa: Option<Msaa>,
    /// `--lights`: place the demo lights around the character.
    pub lights: bool,
    /// `--street-lamp`: a warm spot light high in front of the character, flagged to cast a shadow
    /// (M5 L16), for the spot shadows' golden scenes.
    pub street_lamp: bool,
    /// `--light-path clustered|per-object`: override the quality tier's.
    pub light_path: Option<LightPath>,
    /// `--tier <tier>`: the player's quality tier instead of the device's.
    pub tier: Option<TierId>,
    /// `--render-scale <0.25..1>`: the player's base render scale instead of the tier's.
    pub render_scale: Option<f32>,
    /// `--upscaler bilinear|edge|metal-fx` (M5 L14): `bilinear` keeps the fused pass's bilinear read of a frame
    /// below scale 1 on a phone tier, in place of its edge upscaler and sharpen, as the goldens from before it pin;
    /// `edge` is the tier's own. `metal-fx` (`dev` builds, M6 W17b) puts MetalFX's spatial scaler in the edge
    /// upscale's place, with the tier's sharpen after it, for the timed sitting's kill line (`bench/probes.ron`'s
    /// `metal-fx-spatial`); the edge upscaler where the device has no MetalFX. A desktop tier has no edge
    /// upscaler, so none changes anything there.
    pub upscaler: Option<UpscalerFlag>,
    /// `--shafts on|off` (M5 L13): light shafts on a tier that has them, or none, as the goldens from before them
    /// pin; the tier's without it. `on` can't give a tier without them any.
    pub shafts: Option<Switch>,
    /// `--adaptation on|off` (M6 V4): eye adaptation on a tier that has it, or the authored exposure alone. A capture
    /// (`--capture`, `--contact-sheet`) keeps the authored exposure unless it says `on`, so every golden from before
    /// draws as it did; every other mode takes the tier's. `on` can't give a tier without it any.
    pub adaptation: Option<Switch>,
    /// `--glare on|off` (M6 V15): glare's arms on a tier that has them, or none. A capture (`--capture`,
    /// `--contact-sheet`) draws none unless it says `on`, so every golden from before draws as it did; every other
    /// mode takes the tier's. `on` can't give a tier without it any.
    pub glare: Option<Switch>,
    /// `--shafts-look <strength>,<length>[,<r>,<g>,<b>]`: light shafts for look-dev (M5 L13), over whatever the
    /// day's keys ask, as a day's shafts key says them; the tint is white without its three.
    pub shafts_look: Option<sapphire_render::LightShafts>,
    /// `--dynamic-resolution`: let dynamic resolution lower the render scale.
    pub dynamic_resolution: bool,
    /// `--shadows on|off`: the player's shadow setting; the tier's without it.
    pub shadows: Option<Switch>,
    /// `--ao off|capsule|full`: the player's ambient occlusion setting (M1 W5); the tier's
    /// without it.
    pub ambient_occlusion: Option<OcclusionSetting>,
    /// `--shed <pass>`, repeatable: optional passes the tier goes without (M4 T0).
    pub shed: OptionalPasses,
    /// `--stage floor|pillar|plinth`: a floor under the character, and a pillar shadowing it or
    /// a stone plinth in place of its pedestal.
    pub stage: Option<StudioLayout>,
    /// `--skinned`: place the skinned stalk beside the character.
    pub skinned: bool,
    /// `--time-of-day <hours>`: the hour the scene starts at, `0 ≤ hours < 24`, instead of the
    /// default day's 10:00.
    pub time_of_day: Option<f32>,
    /// `--day-length <seconds>`: run the day, one every this many seconds of world time.
    pub day_length: Option<f32>,
    /// `--character-rig <preset>`: the character light rig preset the character is lit by,
    /// instead of the default (`gameplay`). The scene checks the name against its presets.
    pub character_rig: Option<String>,
    /// `--shade-hue <r>,<g>,<b>,<share>`: key characters' shadow sides to keep this linear RGB
    /// hue by this share of their light, all day (M1 C8), into the day the scene runs on.
    pub shade_hue: Option<CharacterShadeKey>,
    /// `--camera-rim <share>`: give every light rig preset a camera rim taking this share of the
    /// rim's gating, 0 to 1 (M1 C8), whatever the weather (M6 W24).
    pub camera_rim: Option<f32>,
    /// `--swatches`: place the anime character shader swatches beside the character.
    pub swatches: bool,
    /// `--materials`: place the material layer samples on the character's right (M1 C7).
    pub materials: bool,
    /// `--two-sided`: place the two-sided garment samples on the character's left (M1 C8).
    pub two_sided: bool,
    /// `--hair-shadow-softness <meters>`: soften every face material's bangs' shadow to an edge
    /// this wide (M1 C8).
    pub hair_shadow_softness: Option<f32>,
    /// `--hair-transmission <strength>`: light every hair material through by this strength
    /// against a back light (M1 C8).
    pub hair_transmission: Option<f32>,
    /// `--fade <0..1>`: draw the characters at this opacity, through the proximity fade's
    /// dither (M1 C7).
    pub fade: Option<f32>,
    /// `--proximity-fade`: fade the characters as the camera nears their bodies (M1 C7).
    pub proximity_fade: bool,
    /// `--dissolve <0..1>`, `--emission-scale <scale>` and `--flash <r>,<g>,<b>`: what the
    /// characters' materials are driven by (M5 L11).
    pub drive: MaterialDrive,
    /// `--glass`: place the see-through and glass samples on the character's left (M5 L11).
    pub glass: bool,
    /// `--faces [--face-layout <layout>]`: show the face look-dev rig instead of the character,
    /// in this layout (`lights` without `--face-layout`; the layouts are `FaceLayout::NAMES`:
    /// lights, hair, highlights, turn, gi, gi-clamped, eyes, eyes-turned, gaze, blink, backlit and
    /// edges).
    pub faces: Option<FaceLayout>,
    /// `--rim-rig angles|backlit|folded`: show the rim look-dev rig instead of the character
    /// (M1 C5; `folded`, M1 C8).
    pub rim_rig: Option<RimLayout>,
    /// `--environment`: place the character in the courtyard, the environment shader's test
    /// scene.
    pub environment: bool,
    /// `--foliage grove|backlit|ground|field|proxies`: plant the foliage samples in the courtyard (which it
    /// implies) and show them so (M1 W6).
    pub foliage: Option<FoliageView>,
    /// `--wind <strength>`: the wind's strength, 0 (calm) to 4, instead of `--foliage`'s breeze
    /// of 1.
    pub wind: Option<f32>,
    /// `--wind-volumes <0..8>`: that many of the grove's local wind volumes
    /// (`sapphire_stage::foliage::wind_volumes`, M6 Y1); none without it. Foliage takes them where
    /// the tier's `local_air` says, or `--local-air`.
    pub wind_volumes: usize,
    /// `--wind-volumes-follow`: those volumes ride on the camera, about the ground under it, so a walk's nearest
    /// plants stand in them every frame (M6 Y1c, `Scene::set_wind_volumes_follow`): the `wind-volumes` probe's
    /// worst arm. Any build.
    pub wind_volumes_follow: bool,
    /// `--local-air off|vertex|root`: whether and where foliage sways in the wind field's local air
    /// (`FoliageSettings::local_air`), instead of the tier's.
    pub local_air: Option<LocalAir>,
    /// `--grass-trail on|off`: whether grass reacts to bodies and blasts (M6 W15b, `RenderSettings::grass_trail`),
    /// the `grass-trail` probe's two arms; any build, so a golden from before it can pin it off. `None`, the
    /// default, is the tier's (on).
    pub grass_trail: Option<bool>,
    /// `--snow-press on|off`: whether bodies press deep snow (M6 V8a, `RenderSettings::snow_press`, made only where
    /// the load may lay a cover) and the snow draws their trenches (V8b), the `snow-press` probe's two arms; any
    /// build. `None`, the default, is the tier's (on but on Mobile-Low).
    pub snow_press: Option<bool>,
    /// `--press-refill rect|whole`: what the press's refill takes each frame (M6 V8d, `SnowPressSettings::refill`),
    /// its rectangle or the whole square as before V8d, in place of the tier's (`whole`, since the rectangle's kill
    /// line at line 78): the same press bit for bit, the `snow-press-lean` and `day-snowy-night` probes' arms. Any
    /// build.
    pub press_refill: Option<PressRefill>,
    /// `--probes`: the courtyard with its arcade, lit by the ambient probe grid baked for both
    /// (M1 W5). Implies `--environment`.
    pub probes: bool,
    /// `--look-dev wide|hero|sky|street|face|enemy|body|full|down`: the look-dev town (M1 X1) with the VRM
    /// character standing in it, seen from that shot; `enemy` adds the enemy (M2 O4). A scene of its own rather
    /// than a `--stage` layout: it replaces the character and the ground the other scenes put under
    /// it, so it excludes `--stage`,
    /// `--environment` (and `--probes`, which implies it) and `--foliage`, and the scenes that
    /// frame more of the mannequin (`--outline-row`, `--faces`, `--rim-rig`, `--hard-edges`).
    pub look_dev: Option<Shot>,
    /// `--day <file>` and `--light-rigs <file>`: the look-dev town's day and light rigs read from these documents
    /// in place of its own (M6 T15a): what an edited day or library looks like, as the editor's look pane shows it.
    /// A partial day (a biome's) lies over the town's day instead ([`scene::TownLook::take_day`]). Needs
    /// `--look-dev`.
    pub town_look: TownLookFiles,
    /// `--effect <name>@<seconds>`, `--effect-library <file>` and `--effect-place ground|hit`: one effect of a
    /// library, the shipped one unless it names another, still at a time in front of the look-dev character (M6 T14,
    /// [`sapphire_stage::vfx::EffectAt`]), as the editor's effects pane shows it. Needs `--look-dev` and an offscreen
    /// mode, and not `--vfx` or `--cues`, whose effects it would replace.
    pub effect: Option<EffectFlags>,
    /// `--hud fixed|live`, `--hud-insets`, `--hud-scale`, `--hud-paused` and `--hud-energy`: the combat HUD over the scene
    /// (M2 I2).
    pub hud: Option<HudOptions>,
    /// `--ui-game`, `--ui-locale`, `--ui-scale`, `--ui-pseudo`, `--ui-plain`, `--ui-time`, `--ui-walk`,
    /// `--ui-turn`, `--ui-spin`, `--ui-dialogue`, `--ui-text` and `--ui-subtitle`: one of the game's screens
    /// over the scene (M3 U7, C3, Q2b, M4 A2).
    pub ui_screen: Option<ScreenOptions>,
    /// `--display-text latin|japanese`: a title in the display face at four sizes over the frame
    /// (M3 U8, `display_text.rs`).
    pub display_text: Option<crate::display_text::DisplaySample>,
    /// `--game title|new-game|continue` (with `--capture`): the game's own show, its flow on the content's, from
    /// its title or past it as that row would (M3 G1, `game_flow::capture`). Keeps no save.
    pub game: Option<GameStart>,
    /// `--progress <file.ron>` (with `--game`): the save the game starts over, a `Progress` document, kept in a
    /// scratch directory for the capture's length: what a continue continues.
    pub progress: Option<PathBuf>,
    /// `--game-forward` (with `--game`): the keyboard holds the stick forward once the run stands, until a
    /// timeline plays, so a continue facing a gate walks into its cutscene (M3 Q4).
    pub game_forward: bool,
    /// `--game-language <code>` (with `--game`): the player's chosen language, of the game's, in place of
    /// English.
    pub game_language: Option<String>,
    /// `--game-draw-from <frame>` (with `--game`): the first frame drawn at the capture's size; those before
    /// it are drawn a tenth as wide and high (`GameCapture::draw_from`), so a golden on a software rasterizer
    /// pays for few pixels until its last camera cut.
    pub game_draw_from: u32,
    /// `--game-photo` (with `--game`): photo mode opens over the paused fight before the capture's last frame
    /// (M6 W18, `GameCapture::photo`), which shows its screen over the world.
    pub game_photo: bool,
    /// `--ui-version <label>` (with `--ui-game` or `--game`): the title's version label in place of this build's,
    /// as a golden pins it (0.1.0). Empty shows none.
    pub ui_version: Option<String>,
    /// `--display-scale <pixels per point>` and `--no-touch-controls` (with `--game` or `--hud`): the screen an
    /// offscreen frame stands for, a phone's or a desktop's, as the store screenshots draw them (M4 S5). The
    /// default draws as captures always have: a point a pixel, on a touch screen.
    pub display: game_ui::hud::OffscreenDisplay,
    /// `--clip <name>`: plays that clip on the look-dev character instead of holding it (M2 N2).
    /// Needs `--look-dev` or `--arena`, where it plays in place, since the simulation owns the root.
    pub clip: Option<lookdev::ClipName>,
    /// `--clip-in-place`: leaves the clip's root motion out, so the character stays where a close
    /// shot framed it. Needs `--clip`.
    pub clip_in_place: bool,
    /// `--model <mesh>[:<clip>[@<tick>]][+<preset>]`: a skinned model by its asset ID, standing where
    /// the enemy shot's warrior does and in its place, at scale 1, in its rest pose or the clip's pose
    /// at that tick (M3 C2, [`lookdev::model`]): a new enemy, looked at before anything plays it. With
    /// `+<preset>`, a model cooked from a VRM shows that expression and its springs settle (M5 B3).
    /// Needs `--look-dev`.
    pub model: Option<lookdev::model::Model>,
    /// `--face <preset>[:<weight>]` and `--face-mouth <openness>`: the held character's face, through its
    /// face layer (M5 C5): a VRM expression preset at a weight, 1 if it doesn't say, and a mouth open by 0 to 1
    /// as a voice's would be; or `--face-said <sound>@<ms>` for the mouth a voice sound's cooked curve says
    /// that far in (M6 A24); and `--face-curve <preset>[:<weight>]`, a preset as a timeline's face curve drives
    /// it, which leaves the mouth to the line (M6 A23); and `--face-custom <name>[:<weight>]`, one of the rig's
    /// custom expressions so (M6 A21). Needs `--look-dev` and nothing playing the character.
    pub face: Option<lookdev::HeldFace>,
    /// `--blade on|off`: the player's sword in the character's right hand (M2 O3). On for
    /// `--look-dev body` and `--fight`, off anywhere else unless it says, so no older scene draws one.
    /// Needs `--look-dev` or `--arena`. See [`Self::blade`].
    pub blade: Option<bool>,
    /// `--springs on|off`: whether the character's spring bones run under its clip or graph (M2 N5). On
    /// unless it says off, and a character holding still has none. Needs `--clip` or `--graph`.
    pub springs: Option<bool>,
    /// `--spring-floor on|off`: whether springs and cloth lie on the ground the feet's IK probes find
    /// (M5 C2). On unless it says off; a golden from before it pins it off. Needs `--clip`, `--graph` or
    /// `--arena`.
    pub spring_floor: Option<bool>,
    /// `--spring-wind on|off`: whether hair and cloth lean into the frame's wind field, by each chain's wind
    /// response (M6 Y3). On unless it says off; off is the path from before the wind, to the bit, which a
    /// golden from before it pins and `fight-springs-wind`'s calm arm runs. Needs `--clip`, `--graph`,
    /// `--arena`, `--zone` or `--game`.
    pub spring_wind: Option<bool>,
    /// `--spring-interval <ticks>`: the ticks between solves of a character's clothes' clearance near the
    /// camera, close-ups too, in place of the tier's (`ClearanceQuality::interval` and `close`, M6 B9: J1's
    /// probe priced Desktop-High's at 2 against 1, which is every tick and Desktop-High's before M6 J1b).
    /// Presentation only, as the springs are. The tier's unless it says. Needs `--arena`.
    pub spring_interval: Option<u32>,
    /// `--spring-close <meters>`: out to where a fight's clothes' clearance solves every frame, after
    /// `--spring-interval` (`ClearanceQuality::close`, M6 J1): `--spring-interval 2 --spring-close 4` is
    /// `ClearanceQuality::DESKTOP_HIGH`, the band J1's probe priced against every tick and Desktop-High's own
    /// since M6 J1b. Needs `--arena`.
    pub spring_close: Option<f32>,
    /// `--spring-entry seed|chain|settle`: how a fight's characters' springs enter (`SpringEntry`, M6 J1):
    /// seeded, as the desktops do; seeded with the chain solved on a reset's frame, as the phones do; or
    /// settled by solving the clothes' clearance whole, as before J1, for J1's probe of the entry's frame.
    /// Presentation only. The tier's unless it says. Needs `--arena`.
    pub spring_entry: Option<SpringEntry>,
    /// `--spring-schedule shipped|j1|chain|split` (`dev` builds): how a fight's clothes' clearance spreads a
    /// solve over its interval (`ClearanceSchedule`, M6 J1b, J1c): as the tier ships; as J1 did, to the bit,
    /// for `fight-springs-worst`'s control; with the phones' chain whole on the entry's tick (`Even`, every
    /// tier's but Mobile-Low's); or over the entry's tick and the next with the shirt's strands first
    /// (`SplitChain`, Mobile-Low's), for `fight-springs-chain`. Presentation only. Shipped unless it says.
    /// Needs `--arena`.
    pub spring_schedule: Option<SpringSchedule>,
    /// `--spring-search shipped|full|check` (`dev` builds): how a fight's clothes' clearance searches a
    /// strand's turns (`ClearanceSearch`, M6 J1d): as the tier ships, measuring once and only what can win;
    /// every turn measured whole, as J1c searched, for `fight-springs-search`'s control; or both on every
    /// update, counting any update whose two differ in a bit (`clearance search misses`, which must read 0),
    /// an untimed check. Every arm draws the same frames. Shipped unless it says. Needs `--arena`.
    pub spring_search: Option<SpringSearch>,
    /// `--anim-levels on|off`: whether a fight's crowd is posed less often far off and not at all out of
    /// sight (M5 C1). On unless it says off. Needs `--arena`.
    pub anim_levels: Option<bool>,
    /// `--anim-jobs on|off`: whether a fight's crowd is posed in jobs or one after another (M5 C1). On
    /// unless it says off. Needs `--arena`.
    pub anim_jobs: Option<bool>,
    /// `--ambient on|off`: whether a zone's ambient characters stand about and walk (M5 C10). On unless it
    /// says off; a golden from before them in a zone that has them pins it off.
    pub ambient: Option<bool>,
    /// `--world-effects on|off`: whether the world's own effects, a zone's placed ones among them, step and draw
    /// (M6 N9, `Scene::set_world_effects`). On unless it says off: the bench's arm that prices them.
    pub world_effects: Option<bool>,
    /// `--shedding on|off`: whether the zone's trees shed their leaves and petals (M6 G5, `Scene::set_shedding`).
    /// On unless it says off: off is the frame before them, which older scenes of a zone whose trees shed pin and
    /// the `falling-leaves` probe prices them against.
    pub shedding: Option<bool>,
    /// `--caustics on|off`: the sun's caustics through the water and under it, with the picture's wobble while the
    /// camera is under (M6 H4, `WaterSettings::caustics` and `Scene::set_caustics`). The tier's unless it says off:
    /// off is the frame before them, which older scenes that show water pin and the `water-caustics` probes price
    /// them against.
    pub caustics: Option<bool>,
    /// `--precipitation on|off`: whether the weather's precipitation falls, every kind (M6 W6 and Y5,
    /// `Scene::set_precipitation`).
    /// On unless it says off: off takes what falls (the drops, the characters' share and the prints' fill) and
    /// keeps the shelter, which older scenes that rain pin and the `precipitation` probe prices them against.
    pub precipitation: Option<bool>,
    /// `--precipitation-kinds all|rain-snow`: which kinds fall and how (M6 Y5, `PrecipitationSettings::kinds`).
    /// `all`, the default, draws hail and dust, the tier's far sheets and its curl; `rain-snow` is W6's draw to the
    /// instruction, which older scenes that rain or snow pin and the `storm-precipitation` probe prices Y5 against.
    /// Not `dev`-gated, so a shipped golden can pin it.
    pub precipitation_kinds: Option<PrecipitationKinds>,
    /// `--sheet-streaks table|hash`: where the weather's far sheets take their streaks' draws (M6 Y5e,
    /// `PrecipitationSettings::sheet_streaks`), from the kind's table or hashed at every pixel, in place of the tier's
    /// (hashed on every tier since the table's kill line, line 78): the `precip-sheets-storm` and `day-storm` probes'
    /// arms, the same frame to the byte either way. Not `dev`-gated, so a capture can pin it.
    pub sheet_streaks: Option<SheetStreaks>,
    /// `--storm-sky on|off`: whether the weather's storm sky draws (M6 Y4, `Scene::set_storm_sky`). On unless it
    /// says off: off draws the sky through its plain variants, which older scenes with a storm pin and the
    /// `storm-sky` probe prices the deck and its cells against. Not `dev`-gated, so a shipped golden can pin it.
    pub storm_sky: Option<bool>,
    /// `--wet-characters on|off`: whether the weather wets the characters, dusts them with snow and soaks them
    /// below a waterline (M6 W9, `Scene::set_wet_characters`). On unless it says off: off draws every character
    /// dry, the frame before it exactly, which older scenes whose weather falls on a character pin. The branch
    /// itself stays compiled in; `--measure-no-wet-characters` (dev) compiles it out
    /// (`CharacterSwitches::no_wet_characters`), which the `wet-characters` probe's `off` arms add.
    pub wet_characters: Option<bool>,
    /// `--sky-optics on|off`: whether the sky's optics draw (M6 V11, `Scene::set_sky_optics`): the rainbow, the
    /// halo, the aurora and the moon's phase. On unless it says off: off draws the sky through its plain variants
    /// with a full moon, which older scenes whose air or day would show one pin and the `aurora-night` probe
    /// prices them against. Not `dev`-gated, so a shipped golden can pin it.
    pub sky_optics: Option<bool>,
    /// `--sky-interval <frames>`: the sky cube's face drawn every so many frames, 1 to 60 (M6 W4b,
    /// `SkySettings::cube_interval`), in place of the tier's (2 on Desktop-High since W4b's step and on Mobile-Low, 1 on Desktop-Low and Mobile-High):
    /// the `sky-rate` probe's arms, 1 and 2 on Desktop-High. Not `dev`-gated, so a capture can pin it.
    pub sky_interval: Option<u32>,
    /// `--deck-shadow hashed|baked|table`: how the receivers read the storm deck's body under its shadow (M6 Y4b,
    /// `ShadowSettings::deck`), hashed per pixel, from its window baked about the camera or from the lattice's table
    /// (M6 Y4c), in place of the tier's:
    /// the `deck-shadow` probe's arms. Not `dev`-gated, so a capture can pin it. Nothing on a tier that casts no
    /// cloud shadows.
    pub deck_shadow: Option<DeckShadow>,
    /// `--sky-deck-skip on|off`: whether the sky skips its layers under a whole storm deck (M6 W4c,
    /// `SkySettings::deck_skip`), in place of the tier's (on on every tier): the `sky-deck-skip` probe's arms, the
    /// same frame to the byte either way. Not `dev`-gated, so a capture can pin it.
    pub sky_deck_skip: Option<bool>,
    /// `--moon-phase <0..1>`: the moon's phase in place of the day's (M6 V11, `Scene::set_moon_phase`), the share
    /// of its cycle from full: a quarter waning, a half new, three quarters waxing.
    pub moon_phase: Option<f32>,
    /// `--beams on|off`: whether lights' beams draw (M6 V10, `Scene::set_beams`, `Content::without_beams`). On
    /// unless it says off: off declares and draws none, the arm the `night-lamps` probe prices them against.
    pub beams: Option<bool>,
    /// `--cold-characters on|off`: whether the cold shows on the characters, their breath among the world's
    /// effects and frost on their dusting in `Cold` and `Freezing` air (M6 Y7, `Scene::set_cold_characters`). On
    /// unless it says off: off is the frame before it exactly, which older scenes whose cold air holds a character
    /// pin, and the `cold-characters` probe prices them against. Not `dev`-gated, so a shipped golden can pin it.
    pub cold_characters: Option<bool>,
    /// `--footprints on|off`: whether feet leave prints on ground whose kind takes one (M6 V7,
    /// `Scene::set_footprints`). On unless it says off: off lists no stamp, the frame before them exactly, the arm
    /// the `footprints` probe prices the full pool against and what older scenes whose characters walk such ground
    /// pin. Not `dev`-gated, so a shipped golden can pin it.
    pub footprints: Option<bool>,
    /// `--froxels on|off`: froxel fog in every zone or in none (M6 V14a, `Scene::set_froxels`,
    /// `Content::set_froxels`), on a tier with it (the desktops'); unsaid, as each zone's presentation says. Not
    /// `dev`-gated, so a shipped golden can light it in a zone that doesn't opt in, and the `froxel-fog` probe's arms.
    pub froxels: Option<bool>,
    /// `--froxel-sun-share <0..1>`: the share of the fog's in-scatter the froxel grid lights by the sun through the
    /// shadow cascades, in place of the zone's (M6 V14a, `Scene::set_froxel_sun_share`); unsaid, the zone's (0 in a
    /// zone that doesn't opt in). Not `dev`-gated, so the shafts' golden can give it in a scene no zone opts in.
    pub froxel_sun_share: Option<f32>,
    /// `--froxel-lookups on|off`: whether the effects and the rain over froxel fog's grid look it up (M6 V14b,
    /// `Scene::set_froxel_lookups`); unsaid, they do. Not `dev`-gated: the `froxel-lookups` probe's `lookups-off` arm.
    pub froxel_lookups: Option<bool>,
    /// `--spring-turns <n>`: the character takes turns with `n - 1` others, as a party member off the field
    /// does, in the tier's rotation (M5 C2), to see a waiting character's chains. Needs `--clip` or `--graph`.
    pub spring_turns: Option<u32>,
    /// `--playable <name>`: the look-dev character draws as the playable kind this build holds as
    /// `<name>.playable.ron`, rather than the heroine (M5 C4): Aster is `hero`. Needs `--look-dev`.
    pub playable: Option<sapphire_assets::AssetId>,
    /// `--look <n>`: the character's kind wears its `n`th look (M6 W19), counting from 1 in the order its
    /// document lists them (`Playable::looks`); 0 is its own. Needs `--capture`, `--bench` or `--contact-sheet`:
    /// a window wears none, and `--offscreen`'s serve remakes the renderer at a tier change, which draws the
    /// kind's own.
    pub look: Option<usize>,
    /// `--arena`: the combat stage (M2 O5, [`game_combat::arena`]), the look-dev town's square as a place
    /// to fight, framed by this shot (`--arena-shot`). A scene of its own, as `--look-dev` is: it
    /// excludes what that excludes, and `--look-dev` too.
    pub arena: Option<ArenaShot>,
    /// `--timeline <uuid>`: plays this timeline's presentation from the first frame (M3 Q1), its shots
    /// through the director and in the arena's own space. Needs `--arena`, on the director's shot.
    pub timeline: Option<sapphire_assets::AssetId>,
    /// `--zone-blocks`: a replay's zone stands in the town's square as stone blocks, its box colliders, the fight
    /// on the zone's own colliders (M6 A16b, [`game_combat::arena::zone_blocks`]): look-dev only, for a zone code
    /// builds (the traversal course), which has no meshes. Needs `--arena` and `--replay` of a scenario in a zone.
    pub zone_blocks: bool,
    /// `--zone-open`, with `--zone-blocks` (M6 W5): the zone itself opens about its blocks rather than the town's
    /// square, its ground's boxes and its pool's floor drawn too, and its water, sky, light and probes as any zone's:
    /// the course's pool draws its water, for the surface swim's golden.
    pub zone_open: bool,
    /// `--party`: the arena's fight is a party's (M2 G7), so the player draws whoever's on the field, in
    /// that member's recolor (`game_combat::party_looks`). Needs the `party` scenario, which `--fight` then plays.
    pub party: bool,
    /// `--graph`: the animation graph on the look-dev character, from this script (M2 N3).
    pub graph: Option<GraphScript>,
    /// `--ik on|off` (off by default), `--ik-ground flat|step|slope`, `--ik-look x,y,z|orbit`: solves IK
    /// over the clip or the graph (M2 N4, [`sapphire_stage::ik`]), the character standing on that ground and
    /// looking there. Needs `--clip` or `--graph`. On `--arena` its ground is the arena's colliders.
    pub ik: Option<sapphire_stage::ik::IkOptions>,
    /// `--ragdoll-drop floor|step|wall`: the look-dev character falls as a ragdoll as its clip starts (M6
    /// A10, [`sapphire_stage::ragdolls`]): onto IK's paving, onto IK's step, or back against a wall. Needs
    /// `--look-dev`, and `--clip` or `--graph defeat` (whose defeat falls, M6 A11), and stands on its own
    /// bed, so not with `--ik on`.
    pub ragdoll_drop: Option<sapphire_stage::ragdolls::RagdollBed>,
    /// `--cloud-cover <0..1>`: both cloud layers' coverage instead of time of day's; 0 is a
    /// clear sky.
    pub cloud_cover: Option<f32>,
    /// `--plain-sky`: the sky's gradient alone, with no discs, glows, stars or clouds.
    pub plain_sky: bool,
    /// `--weather <wetness>,<puddles>[,<snow>,<sand>,<ice>]` or `--weather dry`: the frame's weather in place of the
    /// zone's and its day's (M5 L4; the last three M6 Y8's, the shares the editor's weather pane shows at a scrub
    /// point), each a share from 0 to 1; `dry` is all 0, what a scene from before wet surfaces pins in a zone with
    /// weather. `dry` clears the state's keyed frost too, so it lays no cover ([`Self::weather_dry`], M6 V5);
    /// shares keep it.
    pub weather: Option<Weather>,
    /// `--weather dry` as the keyword, which lays no frost either (M6 V5, `Scene::set_frost`).
    pub weather_dry: bool,
    /// `--weather-state <state>` or `--weather-state <from>:<to>@<weight>`: the weather's states, by name, in
    /// place of the plan's, a story flag's and a cutscene's (M6 W8a): one state, or a transition `weight` of
    /// the way from one to the other.
    pub weather_state: Option<WeatherStateArg>,
    /// `--weather-plan <file>`: a weather plan written as a document of its own, laid over the zone's and the
    /// stage's own (M6 Y9, `Scene::set_tool_weather_plan`); its `states` are read from its own directory.
    pub weather_plan: Option<PathBuf>,
    /// `--strike <seconds>,<bearing>,<metres>`: a lightning strike laid beside the weather's (M6 W8b,
    /// `Scene::strike`), falling when the world's clock reaches `seconds`.
    pub strike: Option<Strike>,
    /// `--sea calm|storm|<share>`: every water body's waves at this share of a storm's (M6 H1a), 0 (`calm`, flat) to 1
    /// (`storm`), in place of the weather's `sea`: the water's goldens and the arms of the waves' timed probe.
    pub sea: Option<f32>,
    /// `--no-reflection-probes`: no zone's reflection probes loaded (M5 L3), so glossy surfaces reflect the
    /// sky alone, as in the scenes captured before them.
    pub no_reflection_probes: bool,
    /// `--no-probe-grid`: no zone's probe grid loaded (M6 B4), so the environment and characters take the
    /// hemisphere's ambient, as in a zone without one: the benchmark district's grid-off arm, and what its runs
    /// from before it had a grid pin.
    pub no_probe_grid: bool,
    /// `--no-fog-volumes`: no zone's fog volumes drawn (M6 V2), so its fog is the height fog's alone and no
    /// pipeline takes their constants: what the nature zone's scenes from before them pin.
    pub no_fog_volumes: bool,
    /// `--water off|on` (a development build's): whether zones' water surfaces load and draw (M6 W3b), on by
    /// default; off is the water probe's arm without them.
    pub no_water: bool,
    /// `--ocean grid|plane|off` (a development build's): how zones' seas draw (M6 H1b), `None` as they ship (the
    /// grid); `Some(None)` draws none. The grid's timed probe's arms.
    pub ocean: Option<Option<SeaDraw>>,
    /// `--shore-waves on|off` (a development build's): whether the sea draws its coast's shore waves and swash
    /// (M6 H2, `OceanSettings::shore`), `None` as the tier says (on, on every tier); off, it draws as open water to
    /// its shore, as before H2. The shore waves' timed probe's arms.
    pub shore_waves: Option<bool>,
    /// `--stream`: how the town's zone streams.
    pub stream: StreamChoice,
    /// `--fog off`: no fog (M1 W3): time of day's fog left out of every frame, and no fog cards
    /// in the courtyard. `--fog on` is the default.
    pub fog_off: bool,
    /// `--plain-post`: post as it was before its compositing layers (M1 P2), with no diffusion
    /// glow, character bloom, gradient layers, lens flare, vignette tint or sharpening.
    pub plain_post: bool,
    /// `--view-culling on|frustum|off`: how the views cull (review RA-O01, M5 D3), for
    /// comparisons. `frustum` keeps the frustum and drops the tier's distance and size tests;
    /// `off` culls nothing. Unset, the tier's (`on`).
    pub view_culling: Option<CullingMode>,
    /// `--lods on|off|<level>`: how static draws and the characters that may draw coarser choose
    /// their levels of detail (M5 D4, D5), for comparisons. `off` draws every one at level 0, as
    /// before levels were chosen; a number holds every one that may change level at that level (or
    /// its mesh's coarsest). Unset, `on` at the tier's bias.
    pub lods: Option<LevelsMode>,
    /// `--character-lods on|off|hero`: who may draw coarser (M5 D5): as the stage marks them (the
    /// default), no character (to count what characters' levels save while static draws keep
    /// theirs), or the scene's own character too (the hero's model as a crowd's would draw).
    pub character_lods: CharacterLods,
    /// `--cull-thresholds <distance>,<pixels>,<texels>`: the distance and size culling's
    /// thresholds instead of the tier's (M5 D3), for the walks that choose them: meters (0 for
    /// none), output pixels across and a cascade's texels across.
    pub culling: Option<CullingThresholds>,
    /// `--draw-runs off|shadows|every|every-opaque`: which views form instanced runs (M5 D2), for the
    /// bench's before and after: none, the shadow views alone, every view that sorts its world's
    /// surfaces (`every`, the tier's), or that and the main view's buildings (`every-opaque`, which
    /// moves a few pixels on Metal).
    pub draw_runs: Option<DrawRuns>,
    /// `--texture-streaming on|off`: stream textures by what the views draw (M5 M5), or want every texture a
    /// material binds whole, as before. Unset, a window and `--bench` stream and a capture doesn't; a capture
    /// told `on` streams, and captures once every texture is at the streamer's plan
    /// (`sapphire_stage::CaptureTextures::Settled`).
    pub texture_streaming: Option<bool>,
    /// `--texture-pool <MiB>`: the streamer's pool instead of the tier's `texture_pool_mib`.
    pub texture_pool_mib: Option<u32>,
    /// `--capsule-bins on|off`: the characters' capsules by cluster (M5 L18,
    /// `RenderSettings::capsule_bins`), on by default; off walks the plain loops with 16 capsules
    /// a list, for comparisons.
    pub capsule_bins: Option<bool>,
    /// `--main-depth own|prepass`: where the main pass takes its depth from (M5 D10,
    /// `RenderSettings::main_depth`), in place of the tier's and its GPU's: its own, or the scene prepass's,
    /// testing `Equal` with the stencil's tie bit (M6 F5), which composes with `--draw-runs`. `prepass` holds
    /// only with temporal AA and one sample (the desktop tiers); elsewhere it is `own`, and the log says so
    /// once, as the renderer's does on a device without 32-bit depth and a stencil.
    pub main_depth: Option<MainDepth>,
    /// The anime character pixel's measurement switches (M6 B6, `RenderSettings::character_switches`), one
    /// `--measure-*` flag each, in `dev` builds alone: see the crate docs' "Measuring the character pixel".
    pub character_switches: CharacterSwitches,
    /// `--measure-pixels` (`dev` builds): count the character and hull pixels and the edge upscaler's flat groups
    /// (M6 B6, `RenderSettings::measure_pixels`), and screen-space reflections' marched pixels, hits and
    /// fallbacks (M6 W10), for a counted run, never a timed one.
    pub measure_pixels: bool,
    /// `--measure-occlusion` (`dev` builds): count the main view's draws no sample of which survives the
    /// frame's depth (M6 J7, `RenderSettings::measure_occlusion`), for a counted run, never a timed one.
    pub measure_occlusion: bool,
    /// `--measure-unfolded-overlays` (`dev` builds): on a frame that upscales along edges, the interface and debug
    /// draw keep passes of their own rather than drawing in the sharpen's (M6 F1,
    /// `RenderSettings::measure_unfolded_overlays`), so a timed run reads the phones' `gpu ui` row and the upscaler
    /// without them.
    pub measure_unfolded_overlays: bool,
    /// `--resolve-outputs inline|separate` (`dev` builds): how temporal AA's resolve lays out its frame (M6 F6,
    /// `RenderSettings::resolve_outputs`): `separate` keeps the responsive mask's pass and the effects' copy of the
    /// frame from before F6, so a timed run prices them; the default is the shipping frame.
    pub resolve_outputs: ResolveOutputs,
    /// `--after-resolve-passes one|split` (`dev` builds): how the draws after temporal AA's resolve lay out their
    /// render passes (M6 Y5c, `RenderSettings::after_resolve_passes`): `split` keeps a pass for each of froxel fog's
    /// composite, the effects, the rain and the beams, as before Y5c, so a timed run prices the merge and reads each
    /// family's GPU row; `one`, the default, is the shipping frame.
    pub after_resolve_passes: AfterResolvePasses,
    /// `--character-prepass separate|shared` (`dev` builds): `separate` draws the characters in a character prepass
    /// of their own and again in the scene prepass, as before M6 F4 (`RenderSettings::measure_separate_prepasses`),
    /// so a timed run prices F4's one pass against the two; `shared`, the default, is the shipping frame.
    pub separate_prepasses: bool,
    /// `--effects-view-test on|off` (`dev` builds): `off` draws every live effect whatever the main view sees, as
    /// before M6 E1 (`RenderSettings::effects_view_test`), so a timed run prices the test and the skip it makes;
    /// `on`, the default, is the shipping frame. The frame is the same to the byte either way.
    pub effects_view_test_off: bool,
    /// `--hold-under-menus on|off` (`dev` builds): `off` draws the world under a modal screen every frame, as
    /// before M6 F7 (`RenderSettings::hold_scene`), so a timed run prices the hold; `on`, the default, holds the
    /// last frame drawn under the screen, the shipping frame.
    pub hold_off: bool,
    /// `--draw-list patch|rebuild` (`dev` builds): `rebuild` rebuilds the scene's draw list whole for every change
    /// and uploads all its records, a mesh upload included, as before M6 J6b (`RenderSettings::patch_draw_list`),
    /// so a timed run prices the patch; `patch`, the default, patches it in place. The frame is the same to the byte
    /// either way.
    pub draw_list_rebuild: bool,
    /// `--half-precision off|upscaler|character|both` (`dev` builds): which programs build in half precision (M6 P7,
    /// `RenderSettings::half_precision`) in place of the tier's, every tier's being `off`: the edge upscale, the
    /// anime character's colour assembly, or both, on a device with `shader_f16`. `off` is the shipping frame, byte
    /// for byte; the arms are for the timed sitting's kill lines and the goldens' comparison.
    pub half_precision: Option<HalfPrecision>,
    /// `--temporal-upscaler taau|metal-fx` (`dev` builds): which temporal upscaler runs in temporal AA's resolve's
    /// place (M6 W17a, `RenderSettings::temporal_upscaler`) in place of the tier's, every tier's being `taau`:
    /// MetalFX's temporal scaler where the device has it, else TAAU with a warning. For the timed sitting's kill
    /// line (`bench/probes.ron`'s `metal-fx-4k`); `taau` is the shipping frame.
    pub temporal_upscaler: Option<TemporalUpscaler>,
    /// `--probe-cell-classes off` (`dev` builds): the probe grid's lookup and relight as they were before M6 E3,
    /// without the cell classes (`RenderSettings::probe_cell_classes`), that package's arm; `on`, the default and
    /// every tier's, reads through them.
    pub probe_cell_classes_off: bool,
    /// `--shelter-read gather|loads` (`dev` builds): how the readers of the shelter map take its filter's four texels
    /// (M6 V5d, `RenderSettings::shelter_read`): `loads` four loads as before V5d, that package's arm; `gather`, the
    /// default and every tier's, one gather. The frame is the same to the byte under both.
    pub shelter_read: ShelterRead,
    /// `--probe-show all` (`dev` builds): every reflection probe set composed whole on the frame it's shown, as
    /// compositions were before M6 E4 (`RenderSettings::spread_probe_shows`), that package's arm; `spread`, the
    /// default and every tier's, composes a set shown under a cover over frames.
    pub probe_show_all: bool,
    /// `--reflection-reshow <frames>` (`dev` builds, with `--bench`): the zone's reflection probes hidden and shown
    /// again under a cover every so many frames (M6 E4's timed unit, in place of a trip: the zones a trip reaches
    /// have at most two probes, within the bound), so a timed phase holds show frames.
    pub reflection_reshow: Option<NonZeroU32>,
    /// `--measure-probe-paths` (`dev` builds): count the probe grid's per-pixel lookups by path (M6 E3,
    /// `RenderSettings::measure_probe_paths`), for a counted run, never a timed one; apart from
    /// `--measure-pixels`, since the path rides in scene colour's alpha, which those counters read.
    pub measure_probe_paths: bool,
    /// `--measure-no-shadow-receiving`, `--measure-one-shadow-tap` and `--measure-shadow-paths` (`dev` builds): the
    /// sun's shadow receiving priced apart from drawing the maps, the cascades read in one tap in place of the
    /// tent, and the cascade lookups counted by path (M6 S3, `RenderSettings::shadow_switches`); the last for a
    /// counted run, never a timed one, apart from `--measure-probe-paths`, which rides the same alpha.
    pub shadow_switches: ShadowSwitches,
    /// `--measure-sky-deck` (`dev` builds): count the main view's sky pixels and those in quads a storm deck covers
    /// whole (M6 W4c, `RenderSettings::measure_sky_deck`), for a counted run, never a timed one: the sky marks them
    /// in scene colour's alpha, which no surface's paths share. With MSAA (Mobile-High) its counts are off at the
    /// sky's edges, where the resolve averages the marks.
    pub measure_sky_deck: bool,
    /// `--shadow-classify on|off` (`dev` builds): whether the cascade lookups classify against their cascade's
    /// bounds before the tent (M6 S3, `ShadowSettings::classify`), the `shadow-receiving` probe's `classified`
    /// arm. `None`, the default, is the tier's.
    pub shadow_classify: Option<bool>,
    /// `--far-proxies on|off` (`dev` builds): `on` draws a zone cell wholly past the far line as its proxy and
    /// streams the proxies in (M6 J7b, `CullingThresholds::far_proxies`), at the tier's line or the row's
    /// [`FAR_PROXY_LINE`] where the tier has none; `off` streams and draws none, the path before J7b. `None`, the
    /// default, is the tier's.
    pub far_proxies: Option<bool>,
    /// `--foliage-field on|off` (`dev` builds): whether the foliage field draws the plants placed in it (M6 G2a,
    /// `FieldSettings::enabled`), the bench's `field` and `entities` arms. `None`, the default, is the tier's (on).
    pub foliage_field: Option<bool>,
    /// `--terrain draw|meshes` (`dev` builds): a zone with terrain draws its ground as its terrain (`draw`, the
    /// default) or as the meshes its tiles name as their stand-ins (the benchmark's cell meshes of the same
    /// land), with no terrain on the renderer (`meshes`):
    /// the measure m6-plan's W13 row asks for first (M6 W13a, `sapphire_stage::ZoneGround`).
    pub terrain: ZoneGround,
    /// `--terrain-broad on|off` (`dev` builds): whether terrain samples each layer again, broader and turned,
    /// against its repeat (M6 W13c, `TerrainSettings::broad`), the `terrain-broad` probe's two arms. `None`, the
    /// default, is the tier's (on but on Mobile-Low).
    pub terrain_broad: Option<bool>,
    /// `--terrain-broad-slope on|off` (`dev` builds): whether terrain's slope rule reads the ground's broad slope
    /// (M6 W21, `TerrainSettings::broad_slope`) or each vertex's own normal, the `terrain-look` probe's two arms.
    /// `None`, the default, is the tier's (on, every tier).
    pub terrain_broad_slope: Option<bool>,
    /// `--terrain-object-lights on|off` (`dev` builds): whether, on the per-object light path (the phones'), each
    /// quarter terrain draws takes its own light list and its pixels walk it (M6 W13d,
    /// `TerrainSettings::object_lights`), the `terrain-object-lights` probe's two arms. `None`, the default, is the
    /// tier's: on, but off on Mobile-Low since M6 W13e's step.
    pub terrain_object_lights: Option<bool>,
    /// `--terrain-object-lights <1-4>` (`dev` builds): on, with at most that many lights a quarter in place of the
    /// tier's (M6 W13e, `TerrainSettings::object_light_cap`, 4 on every tier).
    pub terrain_object_light_cap: Option<u32>,
    /// `--terrain-wet on|off` (`dev` builds): whether a wet frame darkens terrain, drawing it through its covered
    /// pipelines (M6 W24, `TerrainSettings::wet`), or not at all (`off`, the `terrain-wet` probe's `off` arm); either
    /// clears the wet without shelter (`TerrainSettings::wet_open`). `None`, the default, is the tier's: the open
    /// wet on every tier since M6 W24b's step (the probe's `on` arm).
    pub terrain_wet: Option<bool>,
    /// `--tree-proxies on|off|<metres>` (`dev` builds): whether a field kind with a canopy proxy casts it in the
    /// cascades in its leaves' place (M6 G3, `FieldSettings::proxies`), the `tree-proxies` probe's three arms. `None`,
    /// the default, is the tier's (on); a number is on too.
    pub tree_proxies: Option<bool>,
    /// `--tree-proxies <metres>`: how far off a cascade's slice must begin for the proxies to cast into it (M6 line
    /// 51, `FieldSettings::proxy_distance`); 0 casts them into every cascade, as G3 built them. `None`, the tier's.
    pub tree_proxy_distance: Option<u32>,
    /// `--grass on|off` (`dev` builds): whether a zone's grass is placed about the camera, out to the tier's ring
    /// (M6 W15a, `FieldSettings::grass_ring`), or none, the `grass-ring-forest` probe's two arms. `None`, the default,
    /// is the tier's (on).
    pub grass: Option<bool>,
    /// `--field-spot-casters on|off` (`dev` builds): whether the foliage field's plants cast into the spot
    /// lights' shadow tiles (M6 G2d, `FieldSettings::spot_casters`), the `field-spot-lights` probe's two arms.
    /// `None`, the default, is the tier's (on).
    pub field_spot_casters: Option<bool>,
    /// `--tree-impostors on|off` (`dev` builds): whether a field tree with an impostor atlas draws impostors in
    /// its coarsest level's place (M6 W16, `FieldSettings::impostors`), the `tree-impostors` probe's two arms.
    /// `None`, the default, is the tier's (on).
    pub tree_impostors: Option<bool>,
    /// `--cap-impostors on|off` (`dev` builds): whether the field's cap draws a tree it has no room for as its
    /// impostors (M6 G2f, `FieldSettings::cap_impostors`), the `mobile-low-far-trees` probe's two arms. `None`, the
    /// default, is the tier's (on).
    pub cap_impostors: Option<bool>,
    /// `--far-trees on|off` (`dev` builds): whether a zone's far trees draw where their cells' sets aren't held (M6
    /// W16c, `FieldSettings::far_trees`), the `tree-impostors` probe's arm without them. `None`, the default, is the
    /// tier's (on).
    pub far_trees: Option<bool>,
    /// `--impostor-sink on|off` (`dev` builds): whether an impostor tree's card sinks by its ground's error (M6 W16d,
    /// `FieldSettings::impostor_sink`), the `far-trees-sink` probe's arm pricing it. `None`, the default, is the tier's
    /// (on).
    pub impostor_sink: Option<bool>,
    /// `--impostor-prepass on|off` (`dev` builds): whether impostor trees draw in the scene prepass (M6 W28a,
    /// `FieldSettings::impostor_prepass`), so a frame drawing them may test `Equal` against its depth (only
    /// where its main pass may). `None`, the default, is the tier's (on).
    pub impostor_prepass: Option<bool>,
    /// `--field-crossfade on|off` (`dev` builds): whether a field chunk's level switch crossfades by dither
    /// (M6 G2c, `FieldSettings::crossfade`), the `field-crossfade` probe's two arms. `None`, the default, is
    /// the tier's: on on the desktops, off on the phones.
    pub field_crossfade: Option<bool>,
    /// `--vines on|off` (`dev` builds): whether the field draws the vines a zone's wall strokes hang (M6 G10,
    /// `FieldSettings::vines`), the `hanging-plants` probe's two arms. `None`, the default, is the tier's (on).
    pub vines: Option<bool>,
    /// `--field-cast-masks on|off`: whether a field chunk's change of casting level leaves stale only the kept
    /// cascades it reaches (M6 W28c, `FieldSettings::cast_masks`), or every one, as before; the
    /// `nature-field-cast-masks` probes' two arms. Any build, so a golden from before it can pin it off: in the
    /// wind, a cascade it keeps holds its plants' sway as last drawn. `None`, the default, is the tier's (on).
    pub field_cast_masks: Option<bool>,
    /// `--field-vertex shipped|lean|<halves>` (`dev` builds): the field's vertex work (M6 W28e,
    /// `FieldSettings::vertex`): as shipped, lean (the tiers': the trail's reads and the run tables), or a comma list of
    /// the halves on alone (`trail`, `runs`); the `nature-field-vertex` probes' arms. `None`, the default, is the
    /// tier's (lean).
    pub field_vertex: Option<FieldVertex>,
    /// `--grass-edge on|off` (`dev` builds): whether the grass ring's blades take the ground's colour toward its
    /// edge (M6 G4b, `FieldSettings::grass_edge`), the edge's timed arms. `None`, the default, is the tier's (on).
    pub grass_edge: Option<bool>,
    /// `--grass-levels on|off` (any build, so a golden can pin it): whether the grass ring draws its far clumps with
    /// fewer, wider blades and thins its edge rather than shrinking it (M6 G11c, `FieldSettings::grass_levels`), the
    /// `grass-levels` probe's arms. `None`, the default, is the tier's (off on every tier).
    pub grass_levels: Option<bool>,
    /// `--far-land on|off` (`dev` builds): whether a zone's backdrop is placed (M6 W22: the nature zone's far ring and
    /// its outcrops), the `nature-land` probe's two arms. `None`, the default, places it.
    pub far_land: Option<bool>,
    /// `--foliage-palette <n>` (`dev` builds): every field kind draws palette `n` of its materials, 0 to 3, in
    /// place of its zone's choice (M6 G4b, `FieldSettings::palette`): the `forest-palettes` golden's.
    pub foliage_palette: Option<u8>,
    /// `--foliage-weather on|off` (`dev` builds): whether foliage takes the frame's snow and wet (M6 G4,
    /// `FoliageSettings::weather`), the `foliage-weather` probe's two arms. `None`, the default, is the tier's.
    pub foliage_weather: Option<bool>,
    /// `--effect-sheets on|off` (`dev` builds): `on` lays the placeholder map
    /// (`sapphire_stage::vfx::PLACEHOLDER_SHEETS`) over the library `--cues` fires (M6 N4b), so the fight's sparks
    /// and dust show N4a's painted sheets through their atlas in place of their shapes, with nothing else changed:
    /// the `effect-sheets` probe's sheets against shapes. `off`, the default, fires the shipped library, which
    /// names no sheet.
    pub effect_sheets: bool,
    /// `--effect-terms on|off` (`dev` builds): `on` lays the look's terms (M6 N5,
    /// `sapphire_stage::vfx::lay_placeholder_terms`) over `--effect-sheets on`'s map: each emitter it paints held on
    /// twos, and the dust's puffs in banded light. The arm of the kill line's probe that prices the terms against the
    /// sheets alone. `off`, the default, lays none.
    pub effect_terms: bool,
    /// `--stateless on|off` (`dev` builds): `on` lays the shipped stateless motes (`drift_motes`) about the camera
    /// in the world's own effects (M6 N8b, `Scene::set_stateless_motes`), a stated dev placement, so a walk whose
    /// zone places none has stateless particles to draw: the `stateless` probe's on against off. `off`, the
    /// default, lays none.
    pub stateless_motes: bool,
    /// `--walk-camps on|off` (`dev` builds): `on` stands lamps with beams and camps' embers along the zone walk (M6
    /// V17, `Scene::set_walk_camps`), a stated dev placement, so a walk through fog volumes draws them where the zone
    /// places neither: the `late-fog-volumes` probe's and the `fog-volume-effects` goldens'. `off`, the default, lays
    /// none.
    pub walk_camps: bool,
    /// `--fog-volumes 0|4|most` (`dev` builds): how many of a zone's fog volumes a frame takes, under the tier's
    /// count (M6 V2's measure, on the nature zone's `valley` walk): `most` is the tier's own, as `None`, the
    /// default, is; 0 draws none, though the fogged programs keep the constants a zone with volumes declared.
    pub fog_volumes: Option<usize>,
    /// `--late-fog-volumes all|off|<families>` (`dev` builds): which of the draws after the resolve take the fog
    /// volumes (M6 V17, `FogVolumeSettings::after_resolve`), `<families>` any of `effects`, `rain` and one of `beams`
    /// and `beams-dim` (dimmed, not thickened), by commas: the arms the `late-fog-volumes` probe prices; the tier's
    /// when unsaid.
    pub late_fog_volumes: Option<LateFogVolumes>,
    /// `--fog-volume-skip off|rays|view` (`dev` builds): which fog volumes a ray skips where it can't reach them (M6
    /// W28b, `RenderSettings::fog_volume_skip`): `off` none, every ray walking every volume as before it; `rays`
    /// those a ray passes wide of; `view`, the tier's when unsaid, those the main view can't see too. The arms the
    /// `nature-fog-volume-skip` probe prices; the frame is the same to the byte under each.
    pub fog_volume_skip: Option<FogVolumeSkip>,
    /// `--ripples on|off` (`dev` builds): `off` rings no puddle in the rain (M6 W7, `RainSurfaceSettings::ripples`
    /// at 0), the arm the `ripples` probe prices the tier's rings against; `on` is the tier's, the default.
    pub ripples_off: bool,
    /// `--water-refraction on|off` (`dev` builds): `off` takes no refraction copy and bends no bed (M6 W4,
    /// `WaterSettings::refraction` off), the arm the `water-refraction` probe prices the desktops' copy against; `on`
    /// is the tier's, the default.
    pub water_refraction_off: bool,
    /// `--water-look on|off` (a `dev` build): whether the water draws its look as it ships (M6 H8a,
    /// `WaterSettings::look`), or without its calming ripples, moving foam, streaks and wet bank: the `water-look`
    /// probe's arm.
    pub water_look_off: bool,
    /// `--water-bank on|off` (a `dev` build): whether the water's look draws its wet bank, the copy of each body's
    /// margin (M6 H8a), or the look without it (M6 H8c, `WaterSettings::bank`): the `water-look-coast` probe's
    /// `bank-off` arm, which prices the copy alone. `on` is the tier's, which on Mobile-High has no copy (H8c's step).
    pub water_bank_off: bool,
    /// `--water-sheet on|off` (a `dev` build): whether the water's look draws a fall's sheet over its face (M6 H8b), or
    /// the look without it (M6 H8d, `WaterSettings::sheet`): the `water-look-falls` probe's `sheet-off` arm, which
    /// prices the sheet alone.
    pub water_sheet_off: bool,
    /// `--rain-on-water on|off` (`dev` builds): `off` rings no water in the rain and breaks no whitecaps in a storm
    /// (M6 H6, `WaterSettings::rain_rings` at 0 and `whitecaps` off), the arm the `rain-on-water` probe prices the
    /// tier's two override constants against; `on` is the tier's, the default.
    pub rain_on_water_off: bool,
    /// `--rain-meets-water on|off` (`dev` builds): `off` lets drops fall through the water and draws them with the
    /// camera under it, as before M6 H6b (`PrecipitationSettings::water` off), the arm the `rain-meets-water` probe
    /// prices drops ending at the surface against; `on` is every tier's, the default.
    pub rain_meets_water_off: bool,
    /// `--ssr on|off` (`dev` builds): `off` traces no screen-space reflections (M6 W10,
    /// `RenderSettings::screen_reflections` off), the arm the `ssr` probe prices the desktop tiers' trace against;
    /// `on` is the tier's, the default, and gives a tier without them none.
    pub ssr_off: bool,
    /// `--planar-reflection on|off` (`dev` builds): `off` mirrors no characters in water (M6 W11,
    /// `RenderSettings::planar_reflection` off), the arm the `planar-characters` probe prices Mobile-High's mirror
    /// against; `on` is the tier's, the default, and gives a tier without it none.
    pub planar_reflection_off: bool,
    /// `--effects-heavy on|off` (`dev` builds, with `--cues`): `on` lays the combat library's heaviest effects on
    /// every fighter each step until three quarters of any of combat's caps is taken (M6 N10,
    /// `FightShow::set_heavy_effects`), a stated dev load, so the fight's effects, particles and events stand near
    /// their caps: `fight-effects-heavy`'s unit. `off`, the default, lays none.
    pub effects_heavy: bool,
    /// `--vfx-ribbons on|off` (`dev` builds, with `--cues`): `on` lays the shipped strips on the first fighters (M6 N6,
    /// `FightShow::set_ribbon_effects`), a stated dev load: `energy_ribbon` at each one's middle and `arc_beam` to the
    /// next one's, so the fight's ribbon points stand under load: the `ribbons-beams` probe's on against off.
    /// `off`, the default, lays none.
    pub vfx_ribbons: bool,
    /// `--strip-bands on|off` (`dev` builds, with `--vfx-ribbons on`): `on` lays banded light on every strip of the
    /// fight's library (M6 N6b, `sapphire_stage::vfx::lay_banded_strips`), so the strips `--vfx-ribbons` lays draw
    /// through the banded variant's ribbon path: the `banded-strips` probe's arm against `off`, the default, which
    /// draws them emissive.
    pub strip_bands: bool,
    /// `--vfx-lights on|off` (`dev` builds, with `--cues`): lays the shipped `fireball_glow` on one more of the first
    /// fighters than the tier's cap on effects' lights holds, laid again as each burns out (M6 N13,
    /// `FightShow::set_lit_effects`), a stated dev load, and draws their lights (`on`) or takes them out of the frame
    /// (`off`): the `effect-lights` probe's arms, differing in the lights alone. None, the default, lays none.
    pub vfx_lights: Option<bool>,
    /// `--vfx-bends on|off` (`dev` builds, with `--cues`): lays the shipped `heat_haze` on one more of the first
    /// fighters than the tier's cap on particles' bends has room for (M6 N13, `FightShow::set_bending_effects`), a
    /// stated dev load, and draws their bends (`on`) or takes them out of the frame (`off`): the `sprite-bends`
    /// probe's arms, differing in the bends alone. None, the default, lays none.
    pub vfx_bends: Option<bool>,
    /// `--river-flow on|off` (`dev` builds): `off` draws every water body still (M6 H3b, `Scene::set_river_flow`):
    /// no ripples riding a current, no rapids' foam, no falls; the `river-falls-close` probe's arm against `on`, the
    /// default, a river running.
    pub river_still: bool,
    /// `--darkness off` (`dev` builds): no fog volume's darkness drawn, no light lifting it and no carried light
    /// (M6 V3's measure, on the nature zone's `cave` walk): `on`, the default, is the shipping pixel.
    pub darkness_off: bool,
    /// `--ambience on|off|cap` (`dev` builds): `off` lays none of the zone's ambient life (M6 V9,
    /// `Scene::set_ambient_life`), and `cap` lays the tier's whole `ambient_motes` of whatever kinds play, the
    /// `ambient-life` probe's arms that price its motes. `on`, the default, lays what the zone's ambience names.
    pub ambience: AmbienceArm,
    /// `--far-sheets on|off` (`dev` builds): `off` draws no far sheet behind the weather's drops (M6 Y5,
    /// `PrecipitationSettings::far_sheets` at 0), the arm the `storm-precipitation` probe prices the tier's sheets
    /// against; `on` is the tier's, the default.
    pub far_sheets_off: bool,
    /// `--precipitation-sheets fused|quads` (`dev` builds): `quads` draws the weather's far sheets after the resolve
    /// each as a quad of its own, as before M6 Y5c (`PrecipitationSettings::fused_sheets` off), the arm the
    /// `precip-sheets` probe prices the fused draw against; `fused`, the default, is the tier's.
    pub precipitation_quads: bool,
    /// `--ice on|off` (`dev` builds): `off` draws no frozen body (M6 V6, `IceSurfaceSettings::ice` off, which builds
    /// no ice pipeline), the arm the `ice-pond` probe prices the tier's ice against; `on` is the tier's, the default.
    pub ice_off: bool,
    /// `--cover on|off`: `off` lays no snow, sand or frost on the environment's surfaces (M6 V5,
    /// `CoverSurfaceSettings::cover` off), the arm the `weather-cover` probe prices the tier's cover against and
    /// what the captures from before the cover pin; `on`, the tier's, is the default.
    pub cover_off: bool,
    /// `--cover-lattice window|hash`: where the snow and sand patches take their lattice's values (M6 V5e,
    /// `CoverSurfaceSettings::lattice`), from the window about the camera or hashed a pixel, the same pixels, in place
    /// of the tier's (`window` on Mobile-High, `hash` on the other tiers since the window's kill line, line 78): the
    /// arms that price the window on the `weather-cover` and `day-snowy-night` probes. Not `dev`-gated, so a capture
    /// can pin it.
    pub cover_lattice: Option<CoverLattice>,
    /// `--cloud-shadows on|off` (`dev` builds): whether every receiver takes the storm deck's shadow (M6 V12,
    /// `ShadowSettings::clouds`), the `cloud-shadows` probe's two arms; `off` builds the receivers as Mobile-Low's
    /// are, without it. `None`, the default, is the tier's.
    pub cloud_shadows: Option<bool>,
    /// `--vfx-mesh-particles on|off` (`dev` builds, with `--cues`): `on` lays the shipped mesh particles on the first
    /// fighters (M6 N7, `FightShow::set_mesh_particle_effects`), a stated dev load: `ice_shards` at each one's middle
    /// and `petal_burst` at its feet, as many as the tier's cap holds: the `mesh-particles` probe's on against off.
    /// `off`, the default, lays none.
    pub vfx_mesh_particles: bool,
    /// `--floaters on|off` (`dev` builds): `off` holds every floater of the zone at its rest pose (M6 H5,
    /// `Scene::set_floaters`): no twin samples, nothing moved; the `floaters` probe's arm against `on`, the default,
    /// the tier's nearest riding the waves.
    pub floaters_still: bool,
    /// `--floater-collisions on|off` (`dev` builds): `off` rides every floater as M6 H5 alone, through each other,
    /// the ground and bodies in the water (M6 H5b, `Scene::set_floater_collisions`), against `on`, the
    /// default.
    pub floater_collisions_off: bool,
    /// `--wakes on|off` (`dev` builds): `off` leaves the water unmarked by swimmers (M6 W5, `Scene::set_wakes`): no
    /// ring events, no wake and no splash; the `swim-wakes` probe's arm against `on`, the default.
    pub wakes_off: bool,
    /// `--wading on|off` (`dev` builds): `off` leaves the water unmarked by characters on their feet in it (M6 H6b,
    /// `Scene::set_wading`): no ring about their legs, no wake and no splash stepping or landing in; the
    /// `water-interaction` probes' arm against `on`, the default.
    pub wading_off: bool,
    /// `--character-shadows own`: characters receive no other character's shadow (M5 L12), each
    /// casting only onto the world, for comparisons. `--character-shadows others`, the tier's, is
    /// the default.
    pub own_shadows_only: bool,
    /// `--received-maps <0..4>`: the most of the other characters' shadows a character receives that
    /// read the caster's map (M6 P1, `ShadowSettings::received_maps`), the rest its capsule, instead of
    /// the tier's; 4 on Desktop-High is the frame before the cap, for the probe's before.
    pub received_maps: Option<u32>,
    /// `--spot-shadows off`: no spot light casts a shadow (M5 L16, `ShadowSettings::spots` 0), so
    /// the shaders compile their local lights' loops as before spot shadows. `on`, the tier's, is
    /// the default.
    pub no_spot_shadows: bool,
    /// `--shadow-cache turns|kept|held`: how the cascades are kept from frame to frame (M5 D8,
    /// `ShadowSettings::cache`) instead of the tier's; `turns` draws each on its turn whatever it
    /// holds, as before, for the bench's before and the golden scenes from before it that move.
    pub shadow_cache: Option<CascadeCache>,
    /// `--light-latch off|<frames>`: the fewest frames between two steps of the key light the shadows
    /// take (M6 S1, `ShadowSettings::light_latch`), instead of the tier's; `off` takes every step on its
    /// frame, as before the latch, for the probe's before. The tier's bound in slope steps stays, or
    /// the shipped tiers' (`LightLatch::STEPS`) where the tier has none.
    pub light_latch_frames: Option<u32>,
    /// `--shadow-refit whole|split|balanced`: how a held cascade takes a new fit (M6 S1b, `ShadowSettings::refit`)
    /// instead of the tier's; `whole` draws its map again on its frame, as before, for the `cascade-refit`
    /// probe's before, and `balanced` splits the foliage field's and terrain's casters too (M6 S1f).
    pub shadow_refit: Option<CascadeRefit>,
    /// `--caster-cull fit|view`: what the cascades drawn fresh cull their casters to (M6 S1g,
    /// `ShadowSettings::caster_cull`) instead of the tier's; `fit` culls by their fits alone, as before, for the
    /// `caster-cull` probes' before.
    pub caster_cull: Option<CasterCulling>,
    /// `--sharpening <0..1>`: the player's sharpening instead of the `post.sharpening` cvar's.
    pub sharpening: Option<f32>,
    /// `--focus <distance>,<sharp>,<near>,<far>,<blur>`: depth of field held at a fixed focus for look-dev (M5 L8),
    /// in metres and a fraction of the picture's height, as a timeline's focus key says them.
    pub focus: Option<sapphire_render::Focus>,
    /// `--soft-backdrop <blur>`: every inset's backdrop softened by `blur` (above 0, at most 0.02 of the
    /// picture's height) where the tier has soft backdrops (M5 L8).
    pub soft_backdrop: Option<f32>,
    /// `--post-effect <preset>[@<seconds>]`, repeatable: screen effect presets pushed at the start
    /// (M1 P3), each playing from its start, or held that many seconds into it (for captures and
    /// benches). The scene checks the names against its presets.
    pub post_effects: Vec<(String, Option<f32>)>,
    /// `--effect-scale <flashes>:<motion>`: the player's flashes (`normal` or `reduced`) and camera motion (0 to
    /// 1) on the fight's screen effects (M4 A2, A3; `FightShow::set_effect_scale`). None draws them as authored.
    pub effect_scale: Option<EffectScale>,
    /// `--vfx arc|hit|dust|duel|mesh-*|decal-*|distort-*|forces|events|sheets|banded-dust|ribbon-beam|
    /// mesh-particles|light|sprite-bend|strip-banded`: plays effects at fixed ticks (M2 E2, M5 L5, L6, L7, M6 N2, N3,
    /// N4b, N5, N6, N7, N13, N6b).
    pub vfx: Option<VfxShow>,
    /// `--view <yaw>,<pitch>`: the orbit camera's starting angles in degrees instead of the
    /// framing's (yaw orbits right from in front of the character; negative pitch looks up).
    pub view: Option<(f32, f32)>,
    /// `--spin <radians per second>`: the turntable's speed instead of its default.
    pub spin: Option<f32>,
    /// `--fov <degrees>`: the camera's vertical field of view instead of 43°, keeping the
    /// framing (a narrow lens from farther away).
    pub fov: Option<f32>,
    /// `--zoom <factor>`: the camera's starting distance as a factor of the framing's.
    pub zoom: Option<f32>,
    /// `--outline-row`: place more of the character behind it, out to past the outline cutoff
    /// (M1 C4).
    pub outline_row: bool,
    /// `--shadow-party <1..3>`: make the character one of a party of that many standing toward the
    /// sun, seen from the sun's side, each shadowing the next (M5 L12).
    pub shadow_party: Option<usize>,
    /// `--hard-edges`: show the hard-edged outline sample instead of the character (M1 C4).
    pub hard_edges: bool,
    /// `--outline-distance <scale>`: the scale on outlines' LOD cutoffs (`r.outline_distance`)
    /// instead of 1; 0 draws none, for profiling.
    pub outline_distance: Option<f32>,
    /// `--rung <n>`: hold the tier's thermal ladder `n` rungs down (`r.rung`, M4 T2) instead of following
    /// heat and dynamic resolution's pressure.
    pub rung: Option<usize>,
    /// `--debug-view <view>`: the renderer's debug view (`r.debug_view`, M1 F5) instead of off.
    pub debug_view: Option<DebugView>,
    /// `--debug-cull-from <x>,<y>,<z>,<yaw>,<pitch>`: a scale debug view's cull pose (M5 X1), meters and
    /// degrees: the frame culls, chooses its levels and fits its shadows from there while the passes
    /// draw from the camera. Only with a scale view.
    pub debug_cull_from: Option<CullPose>,
    /// `--color-vision <dichromacy>`: the colour-vision debug view (`r.color_vision`, M4 A5) instead of
    /// off.
    pub color_vision: Option<ColorVision>,
    /// `--debug-draw <what>`: turn debug draw on and draw this (M2 T1).
    pub debug_draw: Option<DebugDraw>,
    /// `--cue <name> [--cue-repeat <seconds>]`: play this cue on the real audio device (M2 E1).
    pub cue: Option<CueOption>,
    /// Render offscreen instead of opening a window.
    pub offscreen: Option<Offscreen>,
    /// `--replay`, `--record` or `--fight`: a combat simulation beside the scene (M2 D2, G6).
    pub combat: Option<CombatOption>,
    /// `--cues`: fire that simulation's cues, as a game does (M2 E3).
    pub cues: bool,
    /// `--decals on|off`: whether the cues' ground decals draw (M5 L7): on unless it says off, which the
    /// goldens from before decals pin. Needs `--cues`.
    pub decals: Option<bool>,
    /// `--distortion on|off`: whether effects' bends draw (M5 L6), the cues' or a `--vfx` show's: on unless it
    /// says off, which the goldens from before bends pin. Needs `--cues` or `--vfx`. A tier without bends draws
    /// none either way.
    pub distortion: Option<bool>,
    /// `--inset-supersample 1|1.5|2`: the insets' and cut-ins' supersample in place of the tier's
    /// (`InsetSettings::supersample` and `cutin_supersample`, M6 B9 and E2: E2's probe prices the desktops' 2
    /// against 1.5 and 1).
    pub inset_supersample: Option<Supersample>,
    /// `--cutin-supersample 1|1.5|2`: the cut-ins' alone (`InsetSettings::cutin_supersample`, M6 E2), over
    /// `--inset-supersample`'s.
    pub cutin_supersample: Option<Supersample>,
    /// `--cutin-filter on|off` (`dev` builds, M6 E2): whether a cut-in drawn at 1× is filtered along its edges
    /// (`InsetSettings::cutin_filter`), in place of the tier's, for E2's probe of the 1× arm.
    pub cutin_filter: Option<bool>,
    /// `--cutins off`: the cues play no cut-in (M5 L10), as goldens from before them pin.
    pub cutins_off: bool,
    /// `--cutins full`: the cues' cut-ins drawn across the whole frame, whatever their panels' shapes.
    pub cutins_full: bool,
    /// `--cutin-library <ron>`: a `CutInLibrary` document the cues' cut-ins come from instead of the shipped
    /// one, to frame and light a cut-in without a build.
    pub cutin_library: Option<PathBuf>,
    /// `--bench-trace <csv>`: a bench of a fight writes every frame here (M2 Z1, `fight_bench.rs`), and under
    /// `--draw-every` its one phase's, a frame that ran no graph counting nothing drawn (M5 B5). A counting
    /// walk (`--zone-walk` with `--draw-every`) writes every frame it measures, without times, a lost frame's
    /// passes counting nothing (`DrawnCounts`, M5 X4).
    pub bench_trace: Option<PathBuf>,
    /// `--draw-every <n>`: every frame steps, animates, prepares and records, and only every `n`th runs its
    /// graph, the first among them, losing the rest as a frame whose surface was lost. It's for a long run on a
    /// software GPU, where drawing is what costs: the renderer is still beside every frame, and nothing the
    /// simulation sees changes. With `--offscreen` or `--capture`, whose own frame always draws; or with
    /// `--bench` of a fight or a zone, which plays once or walks its frames, checks the load's inventory and
    /// times nothing (M3 K1): every pipeline is built before a graph runs, so one that isn't counts. A walk's
    /// bench logs what the frames it drew submitted, as a bench's count rows (M5 X4).
    pub draw_every: Option<NonZeroU32>,
    /// `--bench-pace <frames a second>`: a counting walk's frames paced at that rate (M5 Z2), each starting no
    /// sooner than a frame's time after the last began, as a game's do at its tier's frame rate, so a wait for a
    /// texture's level, counted in frames, lasts a frame's time each and the loads behind it run at a game's
    /// speed. With `--bench` of `--zone-walk` and `--draw-every`; it times nothing.
    pub bench_pace: Option<NonZeroU32>,
    /// `--bench-overlap` (M6 B7): a timed bench waits after each frame's submit for the frame graph's submission
    /// two frames back, not for everything submitted, so the CPU records frame N while the GPU still runs N - 1
    /// and N - 2, as a shipped frame overlaps them behind a swapchain; its GPU phase then logs `bench overlap`, the
    /// queue's age on the GPU's clock and whether the frames were CPU- or GPU-limited (`bench::overlap`). Off, the
    /// bench waits for the GPU every frame, as it always has. With `--bench` of anything timed: not with
    /// `--draw-every`, which times nothing, or `--serial-passes`, which waits after every pass.
    pub bench_overlap: bool,
    /// `--bench-ticks <first>-<last>`: a fight's bench reads only the frames drawn at those ticks of the fight,
    /// both counted (M6 B5), as a cut-in's are while it plays: every row, timed or counted, and the GPU reading's
    /// frame counts. The rest are left out as their own reason (`fight excluded`, `outside`), as a restart's frame
    /// is. The whole fight is still read where the sitting is judged, not the ticks: the GPU reading's slow shares
    /// and display lock, which a cut-in's 50 frames hold too few slow ones to show, and the `fight phase` line's
    /// summaries. With `--bench` of a fight that's timed: a replay or a script, not with `--draw-every`, nor with
    /// `--bench-overlap`, whose reading takes the whole fight's queue.
    pub bench_ticks: Option<std::ops::RangeInclusive<u64>>,
    /// `--compute-threads <n>`: the job system's compute pool runs `n` threads, not one a physical core but the
    /// main thread's (M5 X4's lane: a counted walk's worker count is the walk's, so its animation jobs are the
    /// scene's and not the machine's). Read before the job system starts ([`compute_threads_requested`]), so any
    /// run may take it; held here so the full parse knows the flag.
    pub compute_threads: Option<NonZeroU32>,
    /// `--worker-class off`: the job system's workers start as they did before M6 J3, with no start hooks, so
    /// none takes a class and Android's hint session names the frame thread alone (`lib.rs`'s `worker_starts`):
    /// J3's probe's arm against the classes. The bench's own thread takes its class either way. Read before the
    /// job system starts ([`worker_classes_requested`]); held here so the full parse knows the flag.
    pub unclassed_workers: bool,
    /// `--max-encoders <n>` (`dev` builds, M6 J3): the most command encoders a frame's graph records into, in
    /// place of the tier's `max_encoders` on every tier it takes, so a probe prices the tier's cap against
    /// another (the phones' 4 and 3 against the desktops' 6).
    pub max_encoders: Option<u32>,
    /// `--capture-through-trips`, with `--replay` and `--capture-ticks` (M5 M6): each tick a capture counts is
    /// one of the replay's, a step a zone trip holds losing a frame, and more while the trip waits on its load,
    /// and stepping again, as a capture of a replay's end steps; so a capture can land after a trip, in the zone
    /// it brought, the same however long the load took.
    pub capture_through_trips: bool,
    /// `--zone <stem>[:<spawner>]`: the zone stage (M3 C1): the character at a spawner of the zone cooked from
    /// `<stem>.zone.ron`, `player_start` unless named, under the zone's day and light rigs.
    pub zone: Option<(String, String)>,
    /// `--zone-walk <spline>[:<metres a second>]`: the zone stage's character walks that rail of the zone's, at
    /// the game's run speed unless told.
    pub zone_walk: Option<(String, f32)>,
    /// `--trip-from <stem>@<frame>` (`dev` builds, M6 W1b): a counting walk stands first in the zone whose source's
    /// stem is `<stem>`, at its `player_start`, and at the bench's frame `<frame>` (a step a frame, its warm-up's
    /// among them) travels by the stage's own trip path (`Scene::prefetch_zone`, `arrive_in_zone`) into `--zone`'s
    /// zone, arriving at `--zone`'s spawner, and walks `--zone-walk`'s rail there. So a trip into a zone is counted
    /// with no zone gaining an exit. Needs `--bench` with `--draw-every`, `--zone` and `--zone-walk`.
    pub trip_from: Option<(String, u64)>,
    /// `--mount <pack>`, repeatable: mounts that pack beside the ones the scene mounts itself (M5 C10), as the
    /// bench district's crowd, whose cast is the proving hub's, needs `zone_proving_hub`.
    pub mount: Vec<String>,
    /// `--inventory-without <entry>`: a bench leaves this entry out of what it prewarms, by the name a miss gives
    /// it: `mesh` and a key, `post`, `effects`, `skinning`, `ui`, `sky` or `ambient` (M3 K1). A bench of a fight
    /// then fails naming what it had to build, and a bench of the zone stage says so.
    pub inventory_without: Option<String>,
    /// `--watch-document <path>` (`dev` builds, repeatable): hot reload watches this file as well, as the
    /// document of its file's name: a tuner's copy of a fight's moves, say (M2 T2).
    pub watch_documents: Vec<PathBuf>,
    /// `--serial-passes`: offscreen, submit each frame graph pass on its own and wait for the
    /// GPU after it, logging each at debug level, so a GPU crash, hang or device loss names its
    /// pass (`GraphExecutor::set_serial`). Slow; for debugging, and under `--bench` for timing
    /// each pass alone (M6 B2).
    pub serial_passes: bool,
    /// `--debug-overlay[=panels]`: the overlay starts shown, with these panels (empty: the
    /// default ones). Only `dev` builds have it.
    pub debug_overlay: Option<String>,
    /// `--no-hot-reload`: watch no files. Only `dev` builds watch any.
    pub no_hot_reload: bool,
    /// `--no-audio`: the window opens no audio device, so a zone's ambience, a fight's cues and `--cue` are heard
    /// by nobody and mixed by nothing (M6 X3: a phone session's windowed sittings on the iOS Simulator, which
    /// plays through this Mac's speakers). A capture, a bench and `--offscreen` never open one anyway.
    pub no_audio: bool,
    /// `--combat-input`: the windowed app's input is combat's bindings alone.
    pub combat_input: bool,
    /// `--live-link <mode>`: how live link takes connections, instead of the run's own way
    /// (`Self::live_link_choice`). Only `dev` builds have it.
    pub live_link: Option<LiveLinkOption>,
    /// `--live-link-address <file>`: writes the address live link listens at, its port as bound, to this file
    /// once it listens (M6 T19), so a link on `listen=127.0.0.1:0` takes a port the OS hands it and whoever
    /// started the app learns which. Only `dev` builds have it.
    pub live_link_address: Option<PathBuf>,
    /// `--quit-on-stdin-eof`: `--offscreen` quits, as a quit request does, once its standard input ends (M6 T19),
    /// so a game the editor started goes when the editor does, however it goes. Only `dev` builds have it.
    pub quit_on_stdin_eof: bool,
    /// `--offline-audio`: `--offscreen` plays `--cue`'s cue through the real mixer into its offline output (M6 U12b):
    /// no device opens and nothing is heard, but the mixer runs, so live link reports its audio and a pushed cue
    /// reaches it. Only `dev` builds have it.
    pub offline_audio: bool,
    /// `--defeat-burst <tick>[,<tick>...]`: every enemy standing that neither holds a fall nor lies as one
    /// fell falls as a ragdoll at the first frame on or past each of the fight's `tick`s, defeated or not,
    /// each once a run (M6 A11): what drops ragdolls at a tier's cap in a fight that plays too few defeats
    /// to, those past it refused and counted, and a later burst what falls once the first have come to
    /// rest. Each enemy a burst asks is marked fallen, refused or not, so one refused that is defeated later
    /// plays its authored defeat. With `--arena` and a fight. Only `dev` builds have it. Empty for none.
    pub defeat_burst: Vec<u64>,
    /// `--powered-reactions on|off`: whether a fight's enemies, and the look-dev character's heavy hit under
    /// `--ragdoll-drop`, hold their heavy-hit reactions on powered ragdolls (M6 A12). On unless a `dev` build
    /// says off, which plays them as their graphs have them, A8's path to the bit: what the person's
    /// side-by-side compares. Only `dev` builds take it.
    pub powered_reactions_off: bool,
    /// `--raise-staging frame|worker` (`dev` builds, M6 J4): whether a texture's raise writes its staging on
    /// the frame's thread (`frame`, the path before J4) or on an IO worker across frames (`worker`, the
    /// default). Unset is the default.
    pub raise_staging: Option<RaiseStaging>,
    /// `--texture-lowers lazy|pool` (`dev` builds, M6 J4c): whether the streamer lowers a texture the views read
    /// more coarsely on M5's schedule (`lazy`, the path before J4c) or only for the pool, keeping its levels while the
    /// pool has room (`pool`, the default). Unset is the default.
    pub texture_lowers: Option<TextureLowers>,
}

/// How live link takes connections (`--live-link`), in `dev` builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiveLinkOption {
    /// `off`.
    Off,
    /// `<addr>` or `listen=<addr>`: listen there. An address beyond loopback (`0.0.0.0:7811`)
    /// opts into taking pushes from the network.
    Listen(SocketAddr),
    /// `connect=<addr>`: dial a tool listening there (behind `adb reverse`).
    Connect(SocketAddr),
}

/// How live link takes connections in a run, `--live-link` read against what the run is (M6 line 51).
#[cfg(feature = "dev")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiveLinkChoice {
    /// As `--live-link` says.
    Given(LiveLinkOption),
    /// Not said, in a run a person drives (the window, `--offscreen`): listening on the loopback interface at the
    /// default port, 127.0.0.1:7811, where `cargo xtask link` and the editor's window dial.
    Loopback,
    /// Not said, in a run that draws or times something and exits (`--capture`, `--bench`, `--contact-sheet`): no
    /// link, so no other process's tool (an editor's test, another checkout's run, a person's editor) reaches what
    /// a golden draws or a bench times.
    Unasked,
}

impl std::str::FromStr for LiveLinkOption {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let address = |text: &str| {
            text.parse().map_err(|_| {
                format!(
                    "--live-link expects off, <addr>, listen=<addr> or connect=<addr> with an address and port \
                     such as 127.0.0.1:7811, got {text:?}"
                )
            })
        };
        match text.split_once('=') {
            _ if text == "off" => Ok(Self::Off),
            Some(("listen", rest)) => address(rest).map(Self::Listen),
            Some(("connect", rest)) => address(rest).map(Self::Connect),
            _ => address(text).map(Self::Listen),
        }
    }
}

/// A mode that renders into an offscreen target, without creating a window or taking focus.
/// Desktop only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Offscreen {
    pub mode: OffscreenMode,
    /// `--size WxH`, default 1920x1080.
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OffscreenMode {
    /// `--capture <png> [--capture-ticks N] [--capture-frames F [--capture-step S]]`: simulate
    /// to tick `ticks`, render `frames` frames and write the last to `path` (see
    /// [`CaptureFrames`]). With `--capture-every` (M6 W25) the frames play at the tier's rate, `every` says which are
    /// written beside `path` too, and a zone's streaming settles between them ([`crate::capture`]).
    Capture { path: PathBuf, ticks: u32, frames: CaptureFrames, every: Option<KeepEvery> },
    /// `--bench <frames>`: run the per-frame CPU path `frames` times and log its cost.
    Bench { frames: u32 },
    /// `--contact-sheet <clip> <png> [--sheet-cells N] [--sheet-ticks a,b,..] [--sheet-views a,b,..]
    /// [--size <cell>]`: the clip on the look-dev character at evenly spaced ticks or those named,
    /// seen from the front and the side or the yaws named, as one image (see
    /// [`crate::contact_sheet`]).
    ContactSheet { path: PathBuf, cells: u32, ticks: Vec<u32>, yaws: Vec<i32> },
    /// `--offscreen` (`dev` builds): draw the scene at up to 60 frames a second, one fixed step
    /// each, until the process is stopped or `--frames` have been drawn, applying hot reload's
    /// changes and live link's pushes, and answering live link's captures. The desktop's way to
    /// run what a device runs, without a window.
    Serve,
}

/// A contact sheet owns these arguments. Keep presence until the mode is known, including
/// an explicit default cell count or a clip supplied independently with `--clip`.
#[derive(Default)]
struct SheetArgs {
    output: Option<(lookdev::ClipName, PathBuf)>,
    cells: Option<u32>,
    ticks: Vec<u32>,
    views: Vec<i32>,
}

impl SheetArgs {
    fn resolve(
        self,
        options: &mut Options,
        other_mode: bool,
        recording: bool,
    ) -> Result<Option<OffscreenMode>, String> {
        let Some((clip, path)) = self.output else {
            if self.cells.is_some() || !self.ticks.is_empty() || !self.views.is_empty() {
                return Err(format!(
                    "--sheet-cells, --sheet-ticks and --sheet-views need {CONTACT_SHEET_FLAG}"
                ));
            }
            return Ok(None);
        };
        if recording {
            return Err(format!("{CONTACT_SHEET_FLAG} plays a clip and cannot --record a fight"));
        }
        if other_mode {
            return Err(format!(
                "{CONTACT_SHEET_FLAG} is a mode of its own: drop {CAPTURE_FLAG}, {BENCH_FLAG} and {OFFSCREEN_FLAG}"
            ));
        }
        if options.look_dev.is_some() || options.view.is_some() {
            return Err(format!("{CONTACT_SHEET_FLAG} has its own cameras: drop --look-dev and --view"));
        }
        if options.clip.as_ref().is_some_and(|other| other != &clip) {
            return Err(format!("{CONTACT_SHEET_FLAG} and --clip name different clips"));
        }
        let range = crate::contact_sheet::ZOOM_RANGE;
        if let Some(zoom) = options.zoom.filter(|zoom| !range.contains(zoom)) {
            let (least, most) = range.into_inner();
            return Err(format!("{CONTACT_SHEET_FLAG}: --zoom expects {least} to {most}, got {zoom}"));
        }
        options.clip = Some(clip);
        crate::contact_sheet::pin_defaults(options);
        Ok(Some(OffscreenMode::ContactSheet {
            path,
            cells: self.cells.unwrap_or(crate::contact_sheet::DEFAULT_CELLS),
            ticks: self.ticks,
            yaws: self.views,
        }))
    }
}

impl OffscreenMode {
    /// Whether live link listens at its default address when `--live-link` doesn't say (`LiveLinkChoice`, `dev`
    /// builds): only `--offscreen`, which serves a person's tools; a capture, a bench and a contact sheet draw or
    /// time something and exit, and listen only where they're told (M6 line 51).
    pub fn listens_unasked(&self) -> bool {
        matches!(self, Self::Serve)
    }
}

/// An antialiasing technique (`--aa`), over the quality tier's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Antialiasing {
    /// Neither: every edge a hard pixel step.
    Off,
    /// Multisampling alone: the tier's sample count, or 4× where the tier has none.
    Msaa,
    /// Temporal AA alone (the desktop tiers').
    Taa,
}

/// A phone tier's upscaler in place of its own (`--upscaler`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpscalerFlag {
    /// The fused pass's bilinear read (M5 L14).
    Bilinear,
    /// MetalFX's spatial scaler in the edge upscale's place, with the tier's sharpen (M6 W17b, `dev` builds).
    MetalFx,
}

impl Options {
    /// Window, offscreen serve and capture all start from the same scene switches. Apply
    /// the tier's world and motion budgets after setting the switches, before spawning any
    /// optional lights or samples. GPU replacement keeps this scene and its live edits.
    pub fn configure_scene(&self, scene: &mut Scene, tier: TierId) -> Result<(), String> {
        scene.set_spring_floor(self.spring_floor != Some(false));
        scene.set_spring_wind(self.spring_wind != Some(false));
        scene.set_spring_turns(self.spring_turns.unwrap_or(0));
        scene.set_anim_levels_on(self.anim_levels != Some(false));
        scene.set_anim_jobs(self.anim_jobs != Some(false));
        scene.set_ambient_on(self.ambient != Some(false));
        scene.set_world_effects(self.world_effects != Some(false));
        scene.set_shedding(self.shedding != Some(false));
        scene.set_caustics(self.caustics != Some(false));
        scene.set_precipitation(self.precipitation != Some(false));
        scene.set_stateless_motes(self.stateless_motes);
        scene.set_walk_camps(self.walk_camps);
        scene.set_storm_sky(self.storm_sky != Some(false));
        scene.set_wet_characters(self.wet_characters != Some(false));
        scene.set_river_flow(!self.river_still);
        scene.set_sky_optics(self.sky_optics != Some(false));
        scene.set_beams(self.beams != Some(false));
        scene.set_ambient_life(self.ambience);
        scene.set_cold_characters(self.cold_characters != Some(false));
        scene.set_footprints(self.footprints != Some(false));
        scene.set_floaters(!self.floaters_still);
        scene.set_floater_collisions(!self.floater_collisions_off);
        scene.set_wakes(!self.wakes_off);
        scene.set_wading(!self.wading_off);
        scene.set_froxels(self.froxels);
        scene.set_froxel_sun_share(self.froxel_sun_share);
        scene.set_froxel_lookups(self.froxel_lookups.unwrap_or(true));
        crate::offscreen::set_motion_tier(scene, tier, self);
        #[cfg(feature = "dev")]
        scene.set_town_sources(self.town_look.day.as_deref(), self.town_look.light_rigs.as_deref());
        if let Some(rig) = &self.character_rig {
            scene.set_character_rig(rig)?;
        }
        if self.lights {
            scene.spawn_demo_lights();
        }
        if self.street_lamp {
            scene.spawn_street_lamp();
        }
        Ok(())
    }

    /// Sets `scene` up as the options ask: the hour and the day's length, the plants' framing at
    /// that hour and the wind, the cloud cover, the sky's and post's layers, sharpening, the
    /// screen effects, the camera's starting view and the turntable's speed. Fails if a screen
    /// effect preset is unknown.
    pub fn apply_to(&self, scene: &mut Scene) -> Result<(), String> {
        scene.set_day(self.time_of_day.unwrap_or(scene::DEFAULT_TIME_OF_DAY), self.day_length);
        if let Some(shade) = self.shade_hue {
            scene.set_shade_hue(shade)?;
        }
        if let Some(share) = self.camera_rim {
            scene.set_camera_rim(share)?;
        }
        scene.frame_foliage();
        scene.frame_shadow_party();
        if let Some(wind) = self.wind() {
            scene.set_wind(wind);
        }
        scene.set_wind_volumes(&foliage::wind_volumes(self.wind_volumes));
        scene.set_wind_volumes_follow(self.wind_volumes_follow);
        scene.set_fog_volume_arm(self.fog_volumes);
        scene.set_darkness(!self.darkness_off);
        scene.set_cloud_cover(self.cloud_cover);
        scene.set_plain_sky(self.plain_sky);
        scene.set_weather(self.weather);
        scene.set_frost(self.weather_dry.then_some(0.0));
        scene.set_sea(self.sea);
        scene.set_moon_phase(self.moon_phase.map(sapphire_render::MoonPhase));
        if let Some(path) = &self.weather_plan {
            scene.set_tool_weather_plan(Some(read_weather_plan(path)?));
        }
        if let Some(state) = &self.weather_state {
            let blend = state.blend(scene.weather_system().document())?;
            scene.set_weather_state(Some(blend)).map_err(|error| format!("--weather-state: {error}"))?;
        }
        if let Some(strike) = self.strike {
            scene.strike(strike);
        }
        scene.set_fog(!self.fog_off);
        scene.set_plain_post(self.plain_post);
        scene.set_sharpening(self.sharpening);
        scene.set_focus(self.focus);
        scene.set_shafts(self.shafts_look);
        scene.set_soft_backdrop(self.soft_backdrop);
        // Only when asked: the arena's stand fades its fighters as the game's does (M4 C7).
        if self.fade.is_some() || self.proximity_fade {
            scene.set_fade(self.fade());
        }
        scene.set_material_drive(self.drive);
        scene.set_character_lods(self.character_lods);
        if let Some((yaw, pitch)) = self.view {
            scene.camera_mut().look_from(yaw.to_radians(), pitch.to_radians());
        }
        if let Some(speed) = self.spin {
            scene.set_spin(speed);
        }
        if let Some(fov) = self.fov {
            scene.camera_mut().set_fov(fov.to_radians());
        }
        if let Some(zoom) = self.zoom {
            scene.camera_mut().set_zoom(zoom);
        }
        if let Some(scale) = self.outline_distance
            && let Err(error) = sapphire_render::quality::OUTLINE_DISTANCE.set(scale)
        {
            tracing::warn!(target: crate::LOG_TARGET, %error, "--outline-distance");
        }
        if let Some(rung) = self.rung
            && let Err(error) = sapphire_render::quality::RUNG.set(rung as i32)
        {
            tracing::warn!(target: crate::LOG_TARGET, %error, "--rung");
        }
        if let Some(view) = self.debug_view
            && let Err(error) = sapphire_render::debug_view::DEBUG_VIEW.set(view)
        {
            tracing::warn!(target: crate::LOG_TARGET, %error, "--debug-view");
        }
        if let Some(vision) = self.color_vision
            && let Err(error) = sapphire_render::color_vision::COLOR_VISION.set(vision)
        {
            tracing::warn!(target: crate::LOG_TARGET, %error, "--color-vision");
        }
        // A cull pose is outlined in debug draw's lines (M5 X1).
        if self.debug_cull_from.is_some() {
            sapphire_core::debug_draw::set_enabled(true);
        }
        match self.debug_draw {
            Some(DebugDraw::Demo(demo)) => scene.set_debug_draw_demo(demo),
            Some(DebugDraw::Views(views)) => {
                sapphire_core::debug_draw::set_enabled(true);
                views.turn_on();
            }
            #[cfg(feature = "dev")]
            Some(DebugDraw::Traversal) => {
                sapphire_core::debug_draw::set_enabled(true);
                game_combat::traversal_views::turn_on();
            }
            #[cfg(feature = "dev")]
            Some(DebugDraw::Holds) => {
                sapphire_core::debug_draw::set_enabled(true);
                sapphire_stage::hold_views::turn_on();
            }
            None => {}
        }
        for (preset, at) in &self.post_effects {
            scene.push_effect(preset, *at)?;
        }
        Ok(())
    }

    /// How the characters fade: at `--fade`'s opacity, by `--proximity-fade`'s default
    /// distances, or not at all.
    pub fn fade(&self) -> Fade {
        match (self.fade, self.proximity_fade) {
            (Some(opacity), _) => Fade::Fixed(opacity),
            (None, true) => Fade::Proximity(Default::default()),
            (None, false) => Fade::Off,
        }
    }

    /// The scene's wind: `--foliage`'s breeze at `--wind`'s strength, if either is set.
    pub fn wind(&self) -> Option<Wind> {
        (self.foliage.is_some() || self.wind.is_some())
            .then(|| Wind { strength: self.wind.unwrap_or(DEFAULT_WIND.strength), ..DEFAULT_WIND })
    }

    /// Whether `sapphire_camera`'s director frames the scene: `--arena`, on its own shot.
    #[cfg(feature = "dev")]
    pub fn has_camera_director(&self) -> bool {
        self.arena == Some(ArenaShot::Director)
    }

    /// What live tuning follows in this run.
    #[cfg(feature = "dev")]
    pub fn tuned_run(&self) -> game_combat::tuning::TunedRun<'_> {
        game_combat::tuning::TunedRun {
            camera_director: self.has_camera_director(),
            cues: self.cues,
            graph_show: self.graph.is_some(),
            arena_fight: self.arena.is_some() && self.combat.is_some(),
            screen: self.ui_screen.as_ref().map(|shown| shown.source.as_str()),
            hud: self.hud.is_some(),
            reads_files: !self.no_hot_reload,
            extra_documents: &self.watch_documents,
        }
    }

    /// Whether the run is a bench under `--draw-every`, which times nothing and whose count rows CI's scale lane
    /// holds exactly (M5 X4): a counting walk, or a fight's bench by counts.
    pub fn counts_only(&self) -> bool {
        let bench =
            self.offscreen.as_ref().is_some_and(|run| matches!(run.mode, OffscreenMode::Bench { .. }));
        self.draw_every.is_some() && bench
    }

    /// Whether what the run counts follows from its fixed steps alone (M6 fix): a bench by counts
    /// ([`Self::counts_only`]) with its textures whole, its zone streamed by steps rather than by the clock
    /// (`StreamPace::Steps`) and every load it asked for landed before the next frame's update. Not one whose
    /// textures stream (`--texture-streaming on`) or whose frames are paced as a game's (`--bench-pace`): those
    /// read a game's timing on purpose (exit test 2). Never the game, a timed bench or a capture.
    pub fn counts_by_steps(&self) -> bool {
        self.counts_only() && self.texture_streaming != Some(true) && self.bench_pace.is_none()
    }

    /// Whether the run is a capture's sequence (`--capture-every`, M6 W25), whose every frame is owed to be the same
    /// on every run: its zone streams by steps as a counting walk's does ([`Self::counts_by_steps`]), since the order
    /// places land in seeds the world's own effects.
    pub fn captures_a_sequence(&self) -> bool {
        let mode = self.offscreen.as_ref().map(|run| &run.mode);
        matches!(mode, Some(OffscreenMode::Capture { every: Some(_), .. }))
    }

    /// How live link takes connections in this run (`dev` builds, M6 line 51): as `--live-link` says, or else on the
    /// loopback interface's default port in a run a person drives, and not at all in a capture, a bench or a contact
    /// sheet, which draw or time something and exit: a golden scene or a bench that listened there took whatever any
    /// tool on the machine pushed.
    #[cfg(feature = "dev")]
    pub fn live_link_choice(&self) -> LiveLinkChoice {
        match (self.live_link, &self.offscreen) {
            (Some(given), _) => LiveLinkChoice::Given(given),
            (None, Some(run)) if !run.mode.listens_unasked() => LiveLinkChoice::Unasked,
            (None, _) => LiveLinkChoice::Loopback,
        }
    }

    /// Whether the scene is the look-dev town: `--look-dev`, or `--arena`, which fights in it.
    pub fn in_town(&self) -> bool {
        self.look_dev.is_some() || self.arena.is_some()
    }

    /// The stem of the zone these options open first, if any: `--zone`'s, or the one its trip starts from, the zone
    /// the fight's `scenario` stands in, or the look-dev town's. What a load declares before its renderer builds anything
    /// ([`sapphire_stage::Content::expect_zone`], M6 Z1c).
    pub fn first_zone(&self, scenario: Option<&str>) -> Result<Option<String>, String> {
        if self.stream == StreamChoice::Off {
            return Ok(None);
        }
        if let Some((stem, _)) = &self.zone {
            let from = self.trip_from.as_ref().map(|(from, _)| from);
            return Ok(Some(from.unwrap_or(stem).clone()));
        }
        if !self.in_town() {
            return Ok(None);
        }
        // As `Flags::elsewhere` stands it: the zone's boxes in the town's square unless it's open about them.
        let fought = match scenario {
            Some(scenario) if self.arena.is_some() && (!self.zone_blocks || self.zone_open) => {
                game_combat::arena::FightPlace::of(scenario).map_err(|error| error.to_string())?.zone
            }
            _ => None,
        };
        Ok(Some(fought.map_or(lookdev::TOWN_STEM, |(stem, _)| stem).to_owned()))
    }

    /// What the weather these options lay over the zones' (`--weather-plan`, `--weather-state`), as [`Self::apply_to`]
    /// lays it on the scene, and the shares they set (`--weather`) bring, if any: what a load declares with its first
    /// zone ([`sapphire_stage::Content::expect_weather`], M6 Z1c). A state the shipped weather hasn't is left to the scene,
    /// which refuses it or finds it in the zone's own.
    pub fn first_weather(&self) -> Result<Option<LaidWeather>, String> {
        if self.weather_plan.is_none() && self.weather_state.is_none() && self.weather.is_none() {
            return Ok(None);
        }
        let mut weather = WeatherSystem::default();
        if let Some(path) = &self.weather_plan {
            let WeatherSetup { document, plan } = read_weather_plan(path)?;
            weather.set_plan(document, Some(plan));
        }
        if let Some(Ok(blend)) = self.weather_state.as_ref().map(|state| state.blend(weather.document())) {
            weather.set_tool(Some(blend)).map_err(|error| format!("--weather-state: {error}"))?;
        }
        Ok(Some(LaidWeather::of(&weather, self.weather)))
    }

    /// Whether the look-dev character, its pose and its sky are on stage: in the town or in a zone.
    pub fn look_dev_character(&self) -> bool {
        self.in_town() || self.zone.is_some()
    }

    /// Whether the character holds the player's sword: as `--blade` says, and on `--look-dev body`.
    pub fn blade(&self) -> bool {
        // A fight, or the arena's recording of someone playing one.
        let fighting = match self.combat {
            Some(CombatOption::Fight { .. }) => true,
            Some(CombatOption::Record { script: None, .. }) => self.arena.is_some(),
            _ => false,
        };
        self.blade.unwrap_or(self.look_dev == Some(Shot::Body) || fighting)
    }

    /// The character the scene draws: its playable kind in the town or a zone, whose mesh the content loads
    /// ([`sapphire_stage::Content::new`]), the mannequin otherwise.
    pub fn character(&self) -> sapphire_assets::AssetId {
        if self.look_dev_character() { self.playable_kind() } else { sapphire_stage::content::CHARACTER }
    }

    /// The playable kind the character draws as in the town or a zone: `--playable`'s, or the heroine, whom a
    /// scenario's player is when it names none ([`game_combat::playable::KIND`]).
    pub fn playable_kind(&self) -> sapphire_assets::AssetId {
        self.playable.unwrap_or(game_combat::playable::KIND)
    }

    /// The sky material the scene draws: the look-dev town's in the town, the sandbox's otherwise.
    pub fn sky(&self) -> sapphire_assets::AssetId {
        if self.look_dev_character() { lookdev::SKY } else { sapphire_stage::content::SKY }
    }

    /// The content these options draw from, mounted on `host`: their character and sky, zones' reflection
    /// probes unless `--no-reflection-probes`, zones' probe grids unless `--no-probe-grid`, zones' fog volumes unless
    /// `--no-fog-volumes`, and `--mount`'s packs.
    pub fn mount_content(
        &self,
        host: &sapphire_platform::Host,
    ) -> Result<sapphire_stage::Content, sapphire_platform::AppInitError> {
        let mut content = sapphire_stage::Content::new(host, self.character(), self.sky())?;
        if self.no_reflection_probes {
            content.without_reflection_probes();
        }
        if self.no_probe_grid {
            content.without_probe_grids();
        }
        if self.no_fog_volumes {
            content.without_fog_volumes();
        }
        if self.far_land == Some(false) {
            content.without_far_land();
        }
        if self.precipitation == Some(false) {
            content.without_precipitation();
        }
        if self.storm_sky == Some(false) {
            content.without_storm_sky();
        }
        if self.sky_optics == Some(false) {
            content.without_sky_optics();
        }
        if self.beams == Some(false) {
            content.without_beams();
        }
        if self.footprints == Some(false) {
            content.without_footprints();
        }
        // The scene sheds only with its world effects on (`Scene::set_world_effects`), so their off arm declares no
        // leaves' pipelines either.
        if self.shedding == Some(false) || self.world_effects == Some(false) {
            content.without_shedding();
        }
        content.set_froxels(self.froxels);
        if self.no_water {
            content.without_water();
        }
        if let Some(draw) = self.ocean {
            content.set_sea_draw(draw);
        }
        content.set_zone_ground(self.terrain);
        for pack in &self.mount {
            content.mount_pack(pack)?;
        }
        Ok(content)
    }

    /// Whether the content keeps a copy of the character's mesh: the stage and the rim rig draw
    /// the character from it without its pedestal, and the look-dev stage derives its held pose
    /// from it.
    pub fn keeps_character_mesh(&self) -> bool {
        self.stage.is_some() || self.rim_rig.is_some() || self.look_dev_character()
    }

    /// What `--hair-shadow-softness` and `--hair-transmission` change in the materials the
    /// sandbox loads (M1 C8).
    pub fn material_overrides(&self) -> MaterialOverrides {
        MaterialOverrides {
            hair_shadow_softness: self.hair_shadow_softness,
            hair_transmission: self.hair_transmission,
        }
    }

    /// The view culling's thresholds on `tier`: `--cull-thresholds`' or the tier's, with `--far-proxies`' line
    /// (M6 J7b): the tier's own where it has one, [`FAR_PROXY_LINE`] where it has none.
    fn culling(&self, tier: &RenderSettings) -> CullingThresholds {
        let culling = self.culling.unwrap_or(tier.culling);
        let far_proxies = match self.far_proxies {
            None => tier.culling.far_proxies,
            Some(false) => 0.0,
            Some(true) if tier.culling.far_proxies > 0.0 => tier.culling.far_proxies,
            Some(true) => FAR_PROXY_LINE,
        };
        CullingThresholds { far_proxies, ..culling }
    }

    /// The renderer settings: the quality tier's, with the options' overrides. `--msaa` wins
    /// over `--aa`'s sample count. Under `--plain-post` no frame draws a compositing layer, so
    /// post builds none of their variants. `--upscaler bilinear` takes the edge upscaler away (M5 L14).
    pub fn render_settings(&self, tier: RenderSettings) -> RenderSettings {
        let settings = self.render_settings_quietly(tier);
        if self.main_depth == Some(MainDepth::FromPrepass) && !settings.main_depth_from_prepass() {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::info!(
                    target: crate::LOG_TARGET,
                    "--main-depth prepass needs temporal AA and one sample: the main pass keeps its own depth"
                );
            });
        }
        settings
    }

    /// [`Self::render_settings`], saying nothing.
    fn render_settings_quietly(&self, tier: RenderSettings) -> RenderSettings {
        let (msaa, temporal) = match self.aa {
            None => (tier.msaa, tier.temporal),
            Some(Antialiasing::Off) => (Msaa::Off, false),
            Some(Antialiasing::Msaa) if tier.msaa == Msaa::Off => (Msaa::X4, false),
            Some(Antialiasing::Msaa) => (tier.msaa, false),
            Some(Antialiasing::Taa) => (Msaa::Off, true),
        };
        RenderSettings {
            msaa: self.msaa.unwrap_or(msaa),
            temporal,
            light_path: self.light_path.unwrap_or(tier.light_path),
            post_variants: if self.plain_post { PostVariants::NONE } else { tier.post_variants },
            view_culling: self.view_culling.unwrap_or(tier.view_culling),
            culling: self.culling(&tier),
            levels: LevelSettings { mode: self.lods.unwrap_or(tier.levels.mode), ..tier.levels },
            draw_runs: self.draw_runs.unwrap_or(tier.draw_runs),
            main_depth: self.main_depth.unwrap_or(tier.main_depth),
            upscaler: match (self.upscaler, tier.upscaler) {
                (Some(UpscalerFlag::Bilinear), _) => Upscaler::Bilinear,
                (Some(UpscalerFlag::MetalFx), Upscaler::Edge { sharpen }) => Upscaler::MetalFx { sharpen },
                (_, upscaler) => upscaler,
            },
            capsule_bins: self.capsule_bins.unwrap_or(tier.capsule_bins),
            character_switches: self.character_switches,
            measure_pixels: self.measure_pixels,
            measure_occlusion: self.measure_occlusion,
            measure_unfolded_overlays: self.measure_unfolded_overlays,
            resolve_outputs: self.resolve_outputs,
            after_resolve_passes: self.after_resolve_passes,
            measure_separate_prepasses: self.separate_prepasses,
            effects_view_test: !self.effects_view_test_off,
            fog_volume_skip: self.fog_volume_skip.unwrap_or(tier.fog_volume_skip),
            hold_scene: !self.hold_off,
            patch_draw_list: !self.draw_list_rebuild,
            half_precision: self.half_precision.unwrap_or(tier.half_precision),
            temporal_upscaler: self.temporal_upscaler.unwrap_or(tier.temporal_upscaler),
            probe_cell_classes: !self.probe_cell_classes_off,
            shelter_read: self.shelter_read,
            spread_probe_shows: !self.probe_show_all,
            measure_probe_paths: self.measure_probe_paths,
            measure_sky_deck: self.measure_sky_deck,
            shadow_switches: self.shadow_switches,
            shafts: tier.shafts && self.shafts != Some(Switch::Off),
            inset: InsetSettings {
                supersample: self.inset_supersample.unwrap_or(tier.inset.supersample),
                cutin_supersample: (self.cutin_supersample.or(self.inset_supersample))
                    .unwrap_or(tier.inset.cutin_supersample),
                cutin_filter: self.cutin_filter.unwrap_or(tier.inset.cutin_filter),
                ..tier.inset
            },
            foliage: FoliageSettings {
                local_air: self.local_air.unwrap_or(tier.foliage.local_air),
                weather: if self.foliage_weather == Some(false) {
                    FoliageWeather::Off
                } else {
                    tier.foliage.weather
                },
                ..tier.foliage
            },
            foliage_field: FieldSettings {
                enabled: self.foliage_field.unwrap_or(tier.foliage_field.enabled),
                proxies: self.tree_proxies.unwrap_or(tier.foliage_field.proxies),
                proxy_distance: self.tree_proxy_distance.unwrap_or(tier.foliage_field.proxy_distance),
                grass_ring: if self.grass == Some(false) { 0 } else { tier.foliage_field.grass_ring },
                spot_casters: self.field_spot_casters.unwrap_or(tier.foliage_field.spot_casters),
                impostors: self.tree_impostors.unwrap_or(tier.foliage_field.impostors),
                cap_impostors: self.cap_impostors.unwrap_or(tier.foliage_field.cap_impostors),
                far_trees: self.far_trees.unwrap_or(tier.foliage_field.far_trees),
                impostor_sink: self.impostor_sink.unwrap_or(tier.foliage_field.impostor_sink),
                impostor_prepass: self.impostor_prepass.unwrap_or(tier.foliage_field.impostor_prepass),
                crossfade: self.field_crossfade.unwrap_or(tier.foliage_field.crossfade),
                vines: self.vines.unwrap_or(tier.foliage_field.vines),
                cast_masks: self.field_cast_masks.unwrap_or(tier.foliage_field.cast_masks),
                vertex: self.field_vertex.unwrap_or(tier.foliage_field.vertex),
                grass_edge: self.grass_edge.unwrap_or(tier.foliage_field.grass_edge),
                grass_levels: self.grass_levels.unwrap_or(tier.foliage_field.grass_levels),
                palette: self.foliage_palette.or(tier.foliage_field.palette),
                ..tier.foliage_field
            },
            grass_trail: if self.grass_trail == Some(false) {
                GrassTrailSettings::OFF
            } else {
                tier.grass_trail
            },
            snow_press: if self.snow_press == Some(false) {
                SnowPressSettings::OFF
            } else {
                SnowPressSettings {
                    refill: self.press_refill.unwrap_or(tier.snow_press.refill),
                    ..tier.snow_press
                }
            },
            rain_surfaces: RainSurfaceSettings {
                ripples: if self.ripples_off { 0 } else { tier.rain_surfaces.ripples },
                ..tier.rain_surfaces
            },
            precipitation: PrecipitationSettings {
                far_sheets: if self.far_sheets_off { 0 } else { tier.precipitation.far_sheets },
                kinds: self.precipitation_kinds.unwrap_or(tier.precipitation.kinds),
                water: tier.precipitation.water && !self.rain_meets_water_off,
                fused_sheets: tier.precipitation.fused_sheets && !self.precipitation_quads,
                sheet_streaks: self.sheet_streaks.unwrap_or(tier.precipitation.sheet_streaks),
                ..tier.precipitation
            },
            fog_volumes: FogVolumeSettings {
                after_resolve: self.late_fog_volumes.unwrap_or(tier.fog_volumes.after_resolve),
                ..tier.fog_volumes
            },
            cover_surfaces: CoverSurfaceSettings {
                cover: tier.cover_surfaces.cover && !self.cover_off,
                lattice: self.cover_lattice.unwrap_or(tier.cover_surfaces.lattice),
                ..tier.cover_surfaces
            },
            terrain: sapphire_render::terrain::TerrainSettings {
                broad: self.terrain_broad.unwrap_or(tier.terrain.broad),
                broad_slope: self.terrain_broad_slope.unwrap_or(tier.terrain.broad_slope),
                object_lights: self.terrain_object_lights.unwrap_or(tier.terrain.object_lights),
                object_light_cap: self.terrain_object_light_cap.unwrap_or(tier.terrain.object_light_cap),
                wet: self.terrain_wet.unwrap_or(tier.terrain.wet),
                // The flag picks the covered wet or none, so every tier's `off` arm is dry too.
                wet_open: tier.terrain.wet_open && self.terrain_wet.is_none(),
                ..tier.terrain
            },
            ice_surfaces: IceSurfaceSettings {
                ice: tier.ice_surfaces.ice && !self.ice_off,
                ..tier.ice_surfaces
            },
            water: WaterSettings {
                refraction: tier.water.refraction && !self.water_refraction_off,
                look: tier.water.look && !self.water_look_off,
                bank: tier.water.bank && !self.water_bank_off,
                sheet: tier.water.sheet && !self.water_sheet_off,
                caustics: if self.caustics == Some(false) {
                    sapphire_render::WaterCaustics::Off
                } else {
                    tier.water.caustics
                },
                ocean: OceanSettings {
                    shore: self.shore_waves.unwrap_or(tier.water.ocean.shore),
                    ..tier.water.ocean
                },
                rain_rings: if self.rain_on_water_off { 0 } else { tier.water.rain_rings },
                whitecaps: tier.water.whitecaps && !self.rain_on_water_off,
                ..tier.water
            },
            screen_reflections: if self.ssr_off {
                sapphire_render::ScreenReflections::Off
            } else {
                tier.screen_reflections
            },
            planar_reflection: tier.planar_reflection && !self.planar_reflection_off,
            shadows: tier.shadows.map(|shadows| ShadowSettings {
                others: if self.own_shadows_only { 0 } else { shadows.others },
                received_maps: self.received_maps.unwrap_or(shadows.received_maps),
                spots: if self.no_spot_shadows { 0 } else { shadows.spots },
                cache: self.shadow_cache.unwrap_or(shadows.cache),
                refit: self.shadow_refit.unwrap_or(shadows.refit),
                caster_cull: self.caster_cull.unwrap_or(shadows.caster_cull),
                classify: self.shadow_classify.unwrap_or(shadows.classify),
                light_latch: match self.light_latch_frames {
                    // A table without a bound takes the shipped tiers' rather than latching nothing.
                    Some(frames) if shadows.light_latch.steps == 0 => {
                        LightLatch { frames, steps: LightLatch::STEPS }
                    }
                    Some(frames) => LightLatch { frames, ..shadows.light_latch },
                    None => shadows.light_latch,
                },
                clouds: self.cloud_shadows.unwrap_or(shadows.clouds),
                deck: self.deck_shadow.unwrap_or(shadows.deck),
                ..shadows
            }),
            sky: SkySettings {
                cube_interval: self.sky_interval.unwrap_or(tier.sky.cube_interval),
                deck_skip: self.sky_deck_skip.unwrap_or(tier.sky.deck_skip),
                ..tier.sky
            },
            ..tier
        }
    }

    /// Eye adaptation's setting (M6 V4): as `--adaptation` says, else off for a capture's pictures, which keep the
    /// authored exposure so the goldens draw as they did, and the tier's everywhere else. It is a quality setting, as
    /// `--shadows` is, so every stage the run stands (a game capture's and a tier change's too) resolves it alike.
    fn adaptation(&self) -> Switch {
        self.adaptation.unwrap_or(if self.pictures() { Switch::Off } else { Switch::Auto })
    }

    /// Glare's setting (M6 V15): as `--glare` says, else none in a capture's pictures, so the goldens from before it
    /// draw as they did, and the tier's everywhere else; a quality setting, as eye adaptation's is.
    fn glare(&self) -> Switch {
        self.glare.unwrap_or(if self.pictures() { Switch::Off } else { Switch::Auto })
    }

    /// Whether the run takes a capture's pictures (`--capture`, `--contact-sheet`).
    fn pictures(&self) -> bool {
        self.offscreen.as_ref().is_some_and(|offscreen| {
            matches!(offscreen.mode, OffscreenMode::Capture { .. } | OffscreenMode::ContactSheet { .. })
        })
    }

    /// Sequences and fight benches choose their step before the first render applies the forced rung.
    pub fn initial_frame_rate(&self, tier: &QualityTier) -> u32 {
        let depth = self.rung.unwrap_or(0).min(tier.ladder.len());
        let state = LadderState::of(&tier.ladder[..depth]);
        state.frame_rate.map_or(tier.frame_rate, |cap| cap.min(tier.frame_rate))
    }

    /// The player's quality settings: the command line's, until a settings screen (M3).
    pub fn quality_settings(&self) -> QualitySettings {
        QualitySettings {
            tier: self.tier,
            render_scale: self.render_scale,
            dynamic_resolution: self.dynamic_resolution,
            shadows: self.shadows.unwrap_or_default(),
            ambient_occlusion: self.ambient_occlusion.unwrap_or_default(),
            adaptation: self.adaptation(),
            glare: self.glare(),
            shed: self.shed,
            ceiling: None,
        }
    }

    /// Parses `args`, which includes the program name first. Unknown arguments are returned
    /// so the caller can warn about them; SDL and the OS may pass their own. A scripted run
    /// refuses them instead: see [`Options::refuse_unknown`].
    pub fn parse(args: &[String]) -> Result<(Self, Vec<String>), String> {
        Self::parse_args(args.get(1..).unwrap_or_default(), None)
    }

    fn parse_args(args: &[String], mut startup: Option<&mut Startup>) -> Result<(Self, Vec<String>), String> {
        let mut options = Self::default();
        let mut unknown = Vec::new();
        let (mut capture, mut bench, mut capture_ticks, mut size) = (None, None, None, None);
        let mut serve = false;
        let (mut cue, mut cue_repeat) = (None, None);
        let (mut capture_frames, mut capture_step, mut capture_every) = (None, None, None);
        let (mut ik, mut ik_ground, mut ik_look) = (false, None, None);
        let (mut faces, mut face_layout) = (false, None);
        let (mut replay, mut record, mut scenario, mut script) = (None, None, None, None);
        let mut fight = false;
        let (mut hud_mode, mut hud_insets, mut hud_scale) = (None, None, None);
        let mut hud_paused = false;
        let mut hud_energy = None;
        let (mut ui_game, mut ui_time, mut ui_walk) = (None, None, Vec::new());
        let mut ui_under: Vec<String> = Vec::new();
        let (mut ui_locale, mut ui_scale, mut ui_pseudo) = (None, None, false);
        let (mut ui_turn, mut ui_spin, mut ui_dialogue) = (None, None, None);
        let (mut ui_text, mut ui_subtitle) = (None, None);
        let mut ui_plain = false;
        let (mut arena_flag, mut arena_shot) = (false, None);
        let mut face_mouth_flag = false;
        let mut sheet = SheetArgs::default();
        // The flags named, as `--game` asks.
        let mut given: Vec<&str> = Vec::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if let Some(early) = &mut startup {
                early.help |= is_help_flag(arg);
                early.version |= game_ui::version::is_version_flag(arg);
                early.offscreen |= is_offscreen_flag(arg);
                early.serves |= arg == OFFSCREEN_FLAG;
            }
            // `--name=value` or `--name value`.
            let (name, mut inline) = match arg.split_once('=') {
                Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
                _ => (arg.as_str(), None),
            };
            let mut value = |name: &str| {
                inline.take().or_else(|| args.next().cloned()).ok_or_else(|| format!("{name} needs a value"))
            };
            match name {
                "--platform-smoke" => options.platform_smoke = true,
                "--frames" => options.frame_limit = Some(number(&value("--frames")?, "--frames")?),
                "--seconds" => {
                    let seconds: u64 = number(&value("--seconds")?, "--seconds")?;
                    if seconds == 0 {
                        return Err("--seconds expects a whole number of seconds above 0".to_owned());
                    }
                    options.time_limit = Some(std::time::Duration::from_secs(seconds));
                }
                "--aa" => {
                    options.aa = Some(match value("--aa")?.as_str() {
                        "off" => Antialiasing::Off,
                        "msaa" => Antialiasing::Msaa,
                        "taa" => Antialiasing::Taa,
                        other => return Err(format!("--aa expects off, msaa or taa, got {other:?}")),
                    });
                }
                "--msaa" => {
                    options.msaa = Some(match value("--msaa")?.as_str() {
                        "off" | "1" => Msaa::Off,
                        "2" => Msaa::X2,
                        "4" => Msaa::X4,
                        "8" => Msaa::X8,
                        other => return Err(format!("--msaa expects off, 2, 4 or 8, got {other:?}")),
                    });
                }
                "--tier" => {
                    let raw = value("--tier")?;
                    options.tier = Some(TierId::from_key(&raw).ok_or_else(|| {
                        let keys: Vec<&str> = TierId::ALL.iter().map(|tier| tier.key()).collect();
                        format!("--tier expects one of {}, got {raw:?}", keys.join(", "))
                    })?);
                }
                "--render-scale" => {
                    let scale: f32 = number(&value("--render-scale")?, "--render-scale")?;
                    if !(MIN_RENDER_SCALE..=1.0).contains(&scale) {
                        return Err(format!("--render-scale expects {MIN_RENDER_SCALE} to 1, got {scale}"));
                    }
                    options.render_scale = Some(scale);
                }
                "--upscaler" => {
                    options.upscaler = match value("--upscaler")?.as_str() {
                        "bilinear" => Some(UpscalerFlag::Bilinear),
                        "edge" => None,
                        "metal-fx" if cfg!(not(feature = "dev")) => {
                            return Err(
                                "--upscaler metal-fx prices MetalFX's spatial scaler against the edge \
                                        upscaler, which only `dev` builds measure (`--features dev`)"
                                    .to_owned(),
                            );
                        }
                        "metal-fx" => Some(UpscalerFlag::MetalFx),
                        other => {
                            return Err(format!(
                                "--upscaler expects bilinear, edge or metal-fx, got {other:?}"
                            ));
                        }
                    };
                }
                "--shafts" => {
                    options.shafts = Some(match value("--shafts")?.as_str() {
                        "on" => Switch::On,
                        "off" => Switch::Off,
                        other => return Err(format!("--shafts expects on or off, got {other:?}")),
                    });
                }
                "--adaptation" => {
                    options.adaptation = Some(match value("--adaptation")?.as_str() {
                        "on" => Switch::On,
                        "off" => Switch::Off,
                        other => return Err(format!("--adaptation expects on or off, got {other:?}")),
                    });
                }
                "--glare" => {
                    options.glare = Some(match value("--glare")?.as_str() {
                        "on" => Switch::On,
                        "off" => Switch::Off,
                        other => return Err(format!("--glare expects on or off, got {other:?}")),
                    });
                }
                "--shafts-look" => options.shafts_look = Some(parse_shafts(&value("--shafts-look")?)?),
                "--dynamic-resolution" => options.dynamic_resolution = true,
                "--shadows" => {
                    options.shadows = Some(match value("--shadows")?.as_str() {
                        "on" => Switch::On,
                        "off" => Switch::Off,
                        other => return Err(format!("--shadows expects on or off, got {other:?}")),
                    });
                }
                "--ao" => {
                    options.ambient_occlusion = Some(match value("--ao")?.as_str() {
                        "off" => OcclusionSetting::Off,
                        "capsule" => OcclusionSetting::Capsules,
                        "full" => OcclusionSetting::Full,
                        other => return Err(format!("--ao expects off, capsule or full, got {other:?}")),
                    });
                }
                "--shed" => {
                    let raw = value("--shed")?;
                    let pass = OptionalPass::from_key(&raw).ok_or_else(|| {
                        let keys: Vec<&str> = OptionalPass::ALL.iter().map(|pass| pass.key()).collect();
                        format!("--shed expects one of {}, got {raw:?}", keys.join(", "))
                    })?;
                    options.shed = options.shed.with(pass);
                }
                "--stage" => {
                    let raw = value("--stage")?;
                    options.stage =
                        Some(StudioLayout::from_name(&raw).ok_or_else(|| {
                            format!("--stage expects floor, pillar or plinth, got {raw:?}")
                        })?);
                }
                "--lights" => options.lights = true,
                "--street-lamp" => options.street_lamp = true,
                "--skinned" => options.skinned = true,
                "--time-of-day" => {
                    let hours: f32 = number(&value("--time-of-day")?, "--time-of-day")?;
                    if !(0.0..24.0).contains(&hours) {
                        return Err(format!("--time-of-day expects hours from 0 to below 24, got {hours}"));
                    }
                    options.time_of_day = Some(hours);
                }
                "--day-length" => {
                    let seconds: f32 = number(&value("--day-length")?, "--day-length")?;
                    if !(seconds.is_finite() && seconds > 0.0) {
                        return Err(format!(
                            "--day-length expects a positive number of seconds, got {seconds}"
                        ));
                    }
                    options.day_length = Some(seconds);
                }
                "--day" => options.town_look.day = Some(PathBuf::from(value("--day")?)),
                "--light-rigs" => options.town_look.light_rigs = Some(PathBuf::from(value("--light-rigs")?)),
                "--effect" => {
                    let parsed = EffectFlags::parse(&value("--effect")?)?;
                    let flags = options.effect.get_or_insert_with(EffectFlags::default);
                    (flags.name, flags.ticks) = (parsed.name, parsed.ticks);
                }
                "--effect-library" => {
                    let path = PathBuf::from(value("--effect-library")?);
                    options.effect.get_or_insert_with(EffectFlags::default).library = Some(path);
                }
                "--effect-place" => {
                    let raw = value("--effect-place")?;
                    let place = sapphire_stage::vfx::EffectPlace::from_name(&raw)
                        .ok_or_else(|| format!("--effect-place expects ground or hit, got {raw:?}"))?;
                    options.effect.get_or_insert_with(EffectFlags::default).place = place;
                }
                "--character-rig" => options.character_rig = Some(value("--character-rig")?),
                "--shade-hue" => options.shade_hue = Some(parse_shade_hue(&value("--shade-hue")?)?),
                "--camera-rim" => {
                    let share: f32 = number(&value("--camera-rim")?, "--camera-rim")?;
                    if !(0.0..=1.0).contains(&share) {
                        return Err(format!("--camera-rim expects a share from 0 to 1, got {share}"));
                    }
                    options.camera_rim = Some(share);
                }
                "--swatches" => options.swatches = true,
                "--materials" => options.materials = true,
                "--two-sided" => options.two_sided = true,
                "--hair-shadow-softness" => {
                    let softness: f32 = number(&value("--hair-shadow-softness")?, "--hair-shadow-softness")?;
                    if !(softness.is_finite() && softness >= 0.0) {
                        return Err(format!(
                            "--hair-shadow-softness expects meters, at least 0, got {softness}"
                        ));
                    }
                    options.hair_shadow_softness = Some(softness);
                }
                "--hair-transmission" => {
                    let strength: f32 = number(&value("--hair-transmission")?, "--hair-transmission")?;
                    if !(strength.is_finite() && strength >= 0.0) {
                        return Err(format!(
                            "--hair-transmission expects a strength, at least 0, got {strength}"
                        ));
                    }
                    options.hair_transmission = Some(strength);
                }
                "--fade" => {
                    let opacity: f32 = number(&value("--fade")?, "--fade")?;
                    if !(0.0..=1.0).contains(&opacity) {
                        return Err(format!("--fade expects an opacity from 0 to 1, got {opacity}"));
                    }
                    options.fade = Some(opacity);
                }
                "--proximity-fade" => options.proximity_fade = true,
                "--dissolve" => {
                    let dissolve: f32 = number(&value("--dissolve")?, "--dissolve")?;
                    if !(0.0..=1.0).contains(&dissolve) {
                        return Err(format!("--dissolve expects a share from 0 to 1, got {dissolve}"));
                    }
                    options.drive.dissolve = dissolve;
                }
                "--emission-scale" => {
                    let scale: f32 = number(&value("--emission-scale")?, "--emission-scale")?;
                    if !(scale.is_finite() && scale >= 0.0) {
                        return Err(format!("--emission-scale expects a scale, at least 0, got {scale}"));
                    }
                    options.drive.emission = scale;
                }
                "--flash" => {
                    let raw = value("--flash")?;
                    let flash: Vec<f32> = number_list(&raw, "--flash")?;
                    let &[r, g, b] = flash.as_slice() else {
                        return Err(format!("--flash expects R,G,B, got {raw:?}"));
                    };
                    if ![r, g, b].iter().all(|c| c.is_finite() && *c >= 0.0) {
                        return Err(format!("--flash expects linear R,G,B, none negative, got {raw:?}"));
                    }
                    options.drive.flash = Vec3::new(r, g, b);
                }
                "--glass" => options.glass = true,
                "--faces" => faces = true,
                "--face-layout" => {
                    let raw = value("--face-layout")?;
                    face_layout = Some(FaceLayout::from_name(&raw).ok_or_else(|| {
                        format!("--face-layout expects one of {}, got {raw:?}", FaceLayout::NAMES.join(", "))
                    })?);
                }
                "--rim-rig" => {
                    let raw = value("--rim-rig")?;
                    options.rim_rig = Some(RimLayout::from_name(&raw).ok_or_else(|| {
                        format!("--rim-rig expects angles, backlit or folded, got {raw:?}")
                    })?);
                }
                "--environment" => options.environment = true,
                "--foliage" => {
                    let raw = value("--foliage")?;
                    options.foliage = Some(FoliageView::from_name(&raw).ok_or_else(|| {
                        format!("--foliage expects grove, backlit, ground, field or proxies, got {raw:?}")
                    })?);
                    // The plants stand in the courtyard.
                    options.environment = true;
                }
                "--wind" => {
                    let strength: f32 = number(&value("--wind")?, "--wind")?;
                    if !(0.0..=4.0).contains(&strength) {
                        return Err(format!("--wind expects 0 to 4, got {strength}"));
                    }
                    options.wind = Some(strength);
                }
                "--wind-volumes" => {
                    let count: usize = number(&value("--wind-volumes")?, "--wind-volumes")?;
                    if count > foliage::MAX_WIND_VOLUMES {
                        return Err(format!(
                            "--wind-volumes expects 0 to {}, got {count}",
                            foliage::MAX_WIND_VOLUMES
                        ));
                    }
                    options.wind_volumes = count;
                }
                "--wind-volumes-follow" => options.wind_volumes_follow = true,
                "--local-air" => {
                    options.local_air = Some(match value("--local-air")?.as_str() {
                        "off" => LocalAir::Off,
                        "vertex" => LocalAir::Vertex,
                        "root" => LocalAir::Root,
                        other => {
                            return Err(format!("--local-air expects off, vertex or root, got {other:?}"));
                        }
                    });
                }
                "--grass-trail" => {
                    options.grass_trail = Some(match value("--grass-trail")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--grass-trail expects on or off, got {other:?}")),
                    });
                }
                "--snow-press" => {
                    options.snow_press = Some(match value("--snow-press")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--snow-press expects on or off, got {other:?}")),
                    });
                }
                "--press-refill" => {
                    options.press_refill = Some(match value("--press-refill")?.as_str() {
                        "rect" => PressRefill::Rect,
                        "whole" => PressRefill::Whole,
                        other => return Err(format!("--press-refill expects rect or whole, got {other:?}")),
                    });
                }
                "--probes" => (options.probes, options.environment) = (true, true),
                "--hud" => {
                    let mode = match value("--hud")?.as_str() {
                        "fixed" => HudMode::Fixed,
                        "live" => HudMode::Live,
                        other => return Err(format!("--hud expects fixed or live, got {other:?}")),
                    };
                    hud_mode = Some(mode);
                }
                "--game" => options.game = Some(GameStart::parse(&value("--game")?)?),
                "--progress" => options.progress = Some(PathBuf::from(value("--progress")?)),
                "--game-forward" => options.game_forward = true,
                "--game-photo" => options.game_photo = true,
                "--game-language" => {
                    let language = value("--game-language")?;
                    if !game_ui::menus::LANGUAGES.contains(&language.as_str()) {
                        return Err(format!("--game-language: the game has no {language:?}"));
                    }
                    options.game_language = Some(language);
                }
                "--game-draw-from" => {
                    options.game_draw_from = number(&value("--game-draw-from")?, "--game-draw-from")?;
                }
                "--display-scale" => {
                    let scale: f32 = number(&value("--display-scale")?, "--display-scale")?;
                    if !(scale.is_finite() && scale > 0.0) {
                        return Err(format!("--display-scale expects a positive scale, got {scale}"));
                    }
                    options.display.scale = scale;
                }
                "--no-touch-controls" => options.display.touch = false,
                "--display-text" => {
                    options.display_text =
                        Some(crate::display_text::DisplaySample::parse(&value("--display-text")?)?);
                }
                "--draw-every" => options.draw_every = Some(number(&value("--draw-every")?, "--draw-every")?),
                "--inventory-without" => options.inventory_without = Some(value("--inventory-without")?),
                "--hud-insets" => hud_insets = Some(parse_insets(&value("--hud-insets")?)?),
                "--hud-paused" => hud_paused = true,
                "--hud-energy" => {
                    let energy: f32 = number(&value("--hud-energy")?, "--hud-energy")?;
                    if !(0.0..=1.0).contains(&energy) {
                        return Err(format!("--hud-energy expects 0 to 1, got {energy}"));
                    }
                    hud_energy = Some(energy);
                }
                // Which screens there are is the content's menus document's, read when the screen loads.
                "--ui-game" => ui_game = Some(value("--ui-game")?),
                // Which screens there are is the content's menus document's too.
                "--ui-under" => {
                    let names = value("--ui-under")?;
                    ui_under = names.split(',').map(str::to_owned).collect();
                    if ui_under.iter().any(String::is_empty) {
                        return Err(format!("--ui-under expects <screen>[,<screen>...], got {names:?}"));
                    }
                }
                "--ui-turn" => {
                    let across: f32 = number(&value("--ui-turn")?, "--ui-turn")?;
                    if !across.is_finite() {
                        return Err(format!("--ui-turn expects a share of a drag across, got {across}"));
                    }
                    ui_turn = Some(across);
                }
                "--ui-spin" => {
                    let across: f32 = number(&value("--ui-spin")?, "--ui-spin")?;
                    if !across.is_finite() {
                        return Err(format!("--ui-spin expects a share of a drag across, got {across}"));
                    }
                    ui_spin = Some(across);
                }
                "--ui-dialogue" => ui_dialogue = Some(DialoguePreview::parse(&value("--ui-dialogue")?)?),
                "--ui-text" => ui_text = Some(crate::screen::parse_text_size(&value("--ui-text")?)?),
                "--ui-subtitle" => {
                    ui_subtitle = Some(crate::screen::parse_subtitles(&value("--ui-subtitle")?)?)
                }
                "--ui-time" => {
                    let seconds: f32 = number(&value("--ui-time")?, "--ui-time")?;
                    if !(seconds >= 0.0 && seconds.is_finite()) {
                        return Err(format!("--ui-time expects a time in seconds, got {seconds}"));
                    }
                    ui_time = Some(seconds);
                }
                "--ui-walk" => {
                    ui_walk = value("--ui-walk")?.split(',').map(str::to_owned).collect();
                    if ui_walk.iter().any(|step| step.trim().is_empty()) {
                        return Err("--ui-walk needs a nonempty step between commas".into());
                    }
                }
                "--ui-locale" => ui_locale = Some(value("--ui-locale")?),
                "--ui-version" => options.ui_version = Some(value("--ui-version")?),
                "--ui-pseudo" => ui_pseudo = true,
                "--ui-plain" => ui_plain = true,
                "--ui-scale" => {
                    let scale: f32 = number(&value("--ui-scale")?, "--ui-scale")?;
                    if !(scale > 0.0 && scale.is_finite()) {
                        return Err(format!("--ui-scale expects a positive scale, got {scale}"));
                    }
                    ui_scale = Some(scale);
                }
                "--hud-scale" => {
                    let scale: f32 = number(&value("--hud-scale")?, "--hud-scale")?;
                    if !(scale.is_finite() && scale > 0.0) {
                        return Err(format!("--hud-scale expects a positive scale, got {scale}"));
                    }
                    hud_scale = Some(scale);
                }
                "--look-dev" => {
                    let raw = value("--look-dev")?;
                    options.look_dev = Some(Shot::from_name(&raw).ok_or_else(|| {
                        let names: Vec<&str> = Shot::ALL.iter().map(|shot| shot.name()).collect();
                        format!("--look-dev expects one of {}, got {raw:?}", names.join(", "))
                    })?);
                }
                "--clip" => options.clip = Some(lookdev::ClipName::parse(&value("--clip")?)),
                "--clip-in-place" => options.clip_in_place = true,
                flag @ ("--face" | "--face-curve") => {
                    let raw = value(flag)?;
                    let (name, weight) = match raw.split_once(':') {
                        Some((name, weight)) => (name, Some(weight)),
                        None => (raw.as_str(), None),
                    };
                    let preset = ExpressionPreset::from_name(name).ok_or_else(|| {
                        let names: Vec<&str> =
                            ExpressionPreset::ALL.iter().map(|preset| preset.name()).collect();
                        format!("{flag} expects one of {}, got {name:?}", names.join(", "))
                    })?;
                    let weight = match weight {
                        Some(weight) => unit(flag, weight)?,
                        None => 1.0,
                    };
                    let face = options.face.get_or_insert_default();
                    if flag == "--face" {
                        face.expression = Some((preset, weight));
                    } else {
                        face.curve = Some((preset, weight));
                    }
                }
                "--face-custom" => {
                    let raw = value("--face-custom")?;
                    let (name, weight) = match raw.split_once(':') {
                        Some((name, weight)) => (name, unit("--face-custom", weight)?),
                        None => (raw.as_str(), 1.0),
                    };
                    if name.is_empty() {
                        return Err("--face-custom expects <custom expression's name>[:<weight>]".to_owned());
                    }
                    options.face.get_or_insert_default().custom = Some((Name::new(name), weight));
                }
                "--face-mouth" => {
                    let mouth = unit("--face-mouth", &value("--face-mouth")?)?;
                    options.face.get_or_insert_default().open_mouth(mouth);
                    face_mouth_flag = true;
                }
                "--face-said" => {
                    let raw = value("--face-said")?;
                    let usage = || {
                        format!("--face-said expects <voice sound's asset ID>@<milliseconds>, got {raw:?}")
                    };
                    let (sound, at_ms) = raw.split_once('@').ok_or_else(usage)?;
                    let sound = sound.parse().map_err(|error| format!("{}: {error}", usage()))?;
                    let at_ms = at_ms.parse().map_err(|error| format!("{}: {error}", usage()))?;
                    options.face.get_or_insert_default().said = Some(lookdev::SaidAt { sound, at_ms });
                }
                "--model" => {
                    options.model =
                        Some(value("--model")?.parse().map_err(|error| format!("--model: {error}"))?)
                }
                "--arena" => arena_flag = true,
                "--party" => options.party = true,
                "--zone-blocks" => options.zone_blocks = true,
                "--zone-open" => options.zone_open = true,
                "--timeline" => {
                    let raw = value("--timeline")?;
                    let id = raw.parse().map_err(|error| format!("--timeline expects a UUID: {error}"))?;
                    options.timeline = Some(id);
                }
                "--arena-shot" => {
                    let raw = value("--arena-shot")?;
                    arena_shot = Some(ArenaShot::from_name(&raw).ok_or_else(|| {
                        let names: Vec<&str> = ArenaShot::ALL.iter().map(|shot| shot.name()).collect();
                        format!("--arena-shot expects one of {}, got {raw:?}", names.join(", "))
                    })?);
                }
                "--blade" => {
                    options.blade = Some(match value("--blade")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--blade expects on or off, got {other:?}")),
                    });
                }
                "--springs" => {
                    options.springs = Some(match value("--springs")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--springs expects on or off, got {other:?}")),
                    });
                }
                "--spring-interval" => {
                    let ticks: u32 = number(&value("--spring-interval")?, "--spring-interval")?;
                    if ticks == 0 {
                        return Err("--spring-interval expects at least 1 tick between solves".to_owned());
                    }
                    options.spring_interval = Some(ticks);
                }
                "--spring-close" => {
                    let meters: f32 = number(&value("--spring-close")?, "--spring-close")?;
                    if !(meters >= 0.0 && meters.is_finite()) {
                        return Err("--spring-close expects a distance of 0 meters or more".to_owned());
                    }
                    options.spring_close = Some(meters);
                }
                "--spring-entry" => {
                    options.spring_entry = Some(match value("--spring-entry")?.as_str() {
                        "seed" => SpringEntry::Seed,
                        "chain" => SpringEntry::Chain,
                        "settle" => SpringEntry::Settle,
                        other => {
                            return Err(format!(
                                "--spring-entry expects seed, chain or settle, got {other:?}"
                            ));
                        }
                    });
                }
                "--spring-schedule" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the clearance's schedule, which only `dev` builds change (`--features dev`)"
                        ));
                    }
                    options.spring_schedule = Some(match value(name)?.as_str() {
                        "shipped" => SpringSchedule::Shipped,
                        "j1" => SpringSchedule::Is(ClearanceSchedule::J1),
                        "chain" => SpringSchedule::Is(ClearanceSchedule::Even),
                        "split" => SpringSchedule::Is(ClearanceSchedule::SplitChain),
                        other => {
                            return Err(format!("{name} expects shipped, j1, chain or split, got {other:?}"));
                        }
                    });
                }
                "--spring-search" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the clearance's search, which only `dev` builds change (`--features dev`)"
                        ));
                    }
                    options.spring_search = Some(match value(name)?.as_str() {
                        "shipped" => SpringSearch::Shipped,
                        "full" => SpringSearch::Is(ClearanceSearch::Full),
                        "check" => SpringSearch::Is(ClearanceSearch::Checked),
                        other => return Err(format!("{name} expects shipped, full or check, got {other:?}")),
                    });
                }
                "--spring-floor" => {
                    options.spring_floor = Some(match value("--spring-floor")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--spring-floor expects on or off, got {other:?}")),
                    });
                }
                "--spring-wind" => {
                    options.spring_wind = Some(match value("--spring-wind")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--spring-wind expects on or off, got {other:?}")),
                    });
                }
                "--anim-levels" => {
                    options.anim_levels = Some(match value("--anim-levels")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--anim-levels expects on or off, got {other:?}")),
                    });
                }
                "--anim-jobs" => {
                    options.anim_jobs = Some(match value("--anim-jobs")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--anim-jobs expects on or off, got {other:?}")),
                    });
                }
                "--ambient" => {
                    options.ambient = Some(match value("--ambient")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--ambient expects on or off, got {other:?}")),
                    });
                }
                "--world-effects" => {
                    options.world_effects = Some(match value("--world-effects")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--world-effects expects on or off, got {other:?}")),
                    });
                }
                "--shedding" => {
                    options.shedding = Some(match value("--shedding")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--shedding expects on or off, got {other:?}")),
                    });
                }
                "--caustics" => {
                    options.caustics = Some(match value("--caustics")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--caustics expects on or off, got {other:?}")),
                    });
                }
                "--precipitation" => {
                    options.precipitation = Some(match value("--precipitation")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--precipitation expects on or off, got {other:?}")),
                    });
                }
                "--precipitation-kinds" => {
                    options.precipitation_kinds = Some(match value(name)?.as_str() {
                        "all" => PrecipitationKinds::All,
                        "rain-snow" => PrecipitationKinds::RainSnow,
                        other => return Err(format!("{name} expects all or rain-snow, got {other:?}")),
                    });
                }
                "--sheet-streaks" => {
                    options.sheet_streaks = Some(match value(name)?.as_str() {
                        "table" => SheetStreaks::Table,
                        "hash" => SheetStreaks::Hash,
                        other => return Err(format!("{name} expects table or hash, got {other:?}")),
                    });
                }
                "--storm-sky" => {
                    options.storm_sky = Some(match value("--storm-sky")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--storm-sky expects on or off, got {other:?}")),
                    });
                }
                "--footprints" => {
                    options.footprints = Some(match value("--footprints")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--footprints expects on or off, got {other:?}")),
                    });
                }
                "--cover" => {
                    options.cover_off = match value("--cover")?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("--cover expects on or off, got {other:?}")),
                    };
                }
                "--cover-lattice" => {
                    options.cover_lattice = Some(match value("--cover-lattice")?.as_str() {
                        "window" => CoverLattice::Window,
                        "hash" => CoverLattice::Hash,
                        other => {
                            return Err(format!("--cover-lattice expects window or hash, got {other:?}"));
                        }
                    });
                }
                "--wet-characters" => {
                    let on = match value("--wet-characters")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--wet-characters expects on or off, got {other:?}")),
                    };
                    options.wet_characters = Some(on);
                }
                "--sky-interval" => {
                    let frames: u32 = number(&value("--sky-interval")?, "--sky-interval")?;
                    if !(1..=SkySettings::MAX_CUBE_INTERVAL).contains(&frames) {
                        return Err(format!(
                            "--sky-interval expects 1 to {} frames between the sky cube's faces",
                            SkySettings::MAX_CUBE_INTERVAL
                        ));
                    }
                    options.sky_interval = Some(frames);
                }
                "--deck-shadow" => {
                    options.deck_shadow = Some(match value("--deck-shadow")?.as_str() {
                        "hashed" => DeckShadow::Hashed,
                        "baked" => DeckShadow::Baked,
                        "table" => DeckShadow::Table,
                        other => {
                            return Err(format!(
                                "--deck-shadow expects hashed, baked or table, got {other:?}"
                            ));
                        }
                    });
                }
                "--sky-deck-skip" => {
                    options.sky_deck_skip = Some(match value("--sky-deck-skip")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--sky-deck-skip expects on or off, got {other:?}")),
                    });
                }
                "--sky-optics" => {
                    options.sky_optics = Some(match value("--sky-optics")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--sky-optics expects on or off, got {other:?}")),
                    });
                }
                "--moon-phase" => {
                    let raw = value("--moon-phase")?;
                    let phase = raw.parse::<f32>().ok().filter(|phase| (0.0..=1.0).contains(phase));
                    options.moon_phase = Some(phase.ok_or_else(|| {
                        format!("--moon-phase expects a share of the cycle, 0 to 1, got {raw:?}")
                    })?);
                }
                "--beams" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices lights' beams against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.beams = Some(match value("--beams")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--beams expects on or off, got {other:?}")),
                    });
                }
                "--froxel-sun-share" => {
                    let share: f32 = number(&value("--froxel-sun-share")?, "--froxel-sun-share")?;
                    if !(0.0..=1.0).contains(&share) {
                        return Err(format!("--froxel-sun-share expects a share from 0 to 1, got {share}"));
                    }
                    options.froxel_sun_share = Some(share);
                }
                "--froxels" => {
                    options.froxels = Some(match value("--froxels")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--froxels expects on or off, got {other:?}")),
                    });
                }
                "--froxel-lookups" => {
                    options.froxel_lookups = Some(match value("--froxel-lookups")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--froxel-lookups expects on or off, got {other:?}")),
                    });
                }
                "--cold-characters" => {
                    options.cold_characters = Some(match value("--cold-characters")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--cold-characters expects on or off, got {other:?}")),
                    });
                }
                "--spring-turns" => {
                    let raw = value("--spring-turns")?;
                    let turns = raw.parse::<u32>().ok().filter(|turns| (2..=32).contains(turns));
                    options.spring_turns =
                        Some(turns.ok_or_else(|| {
                            format!("--spring-turns expects 2 to 32 characters, got {raw:?}")
                        })?);
                }
                "--playable" => {
                    let raw = value("--playable")?;
                    let kind = sapphire_gameplay::replay::playable_kind_named(&raw)
                        .map_err(|error| format!("--playable {raw}: {error}"))?;
                    options.playable = Some(kind.kind);
                }
                "--look" => options.look = Some(number(&value("--look")?, "--look")?),
                "--graph" => {
                    let raw = value("--graph")?;
                    options.graph = Some(GraphScript::from_name(&raw).ok_or_else(|| {
                        let names: Vec<&str> = GraphScript::ALL.iter().map(|script| script.name()).collect();
                        format!("--graph expects one of {}, got {raw:?}", names.join(", "))
                    })?);
                }
                "--ik" => {
                    ik = match value("--ik")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--ik expects on or off, got {other:?}")),
                    };
                }
                "--ik-ground" => {
                    let raw = value("--ik-ground")?;
                    ik_ground = Some(sapphire_stage::ik::IkGround::from_name(&raw).ok_or_else(|| {
                        let names: Vec<_> =
                            sapphire_stage::ik::IkGround::ALL.iter().map(|ground| ground.name()).collect();
                        format!("--ik-ground expects one of {}, got {raw:?}", names.join(", "))
                    })?);
                }
                "--ik-look" => {
                    ik_look = Some(sapphire_stage::ik::IkLook::parse(&value("--ik-look")?)?);
                }
                "--ragdoll-drop" => {
                    let raw = value("--ragdoll-drop")?;
                    options.ragdoll_drop =
                        Some(sapphire_stage::ragdolls::RagdollBed::from_name(&raw).ok_or_else(|| {
                            let names: Vec<_> = sapphire_stage::ragdolls::RagdollBed::ALL
                                .iter()
                                .map(|bed| bed.name())
                                .collect();
                            format!("--ragdoll-drop expects one of {}, got {raw:?}", names.join(", "))
                        })?);
                }
                "--cloud-cover" => {
                    let cover: f32 = number(&value("--cloud-cover")?, "--cloud-cover")?;
                    if !(0.0..=1.0).contains(&cover) {
                        return Err(format!("--cloud-cover expects 0 to 1, got {cover}"));
                    }
                    options.cloud_cover = Some(cover);
                }
                "--weather" => {
                    let raw = value("--weather")?;
                    options.weather_dry = raw == "dry";
                    options.weather = Some(parse_weather(&raw)?);
                }
                "--sea" => options.sea = Some(parse_sea(&value("--sea")?)?),
                "--weather-state" => {
                    options.weather_state = Some(WeatherStateArg::parse(&value("--weather-state")?)?);
                }
                "--weather-plan" => options.weather_plan = Some(PathBuf::from(value("--weather-plan")?)),
                "--strike" => options.strike = Some(parse_strike(&value("--strike")?)?),
                "--view" => options.view = Some(parse_view(&value("--view")?)?),
                "--fov" => {
                    let degrees: f32 = number(&value("--fov")?, "--fov")?;
                    if !(5.0..=120.0).contains(&degrees) {
                        return Err(format!("--fov expects 5 to 120 degrees, got {degrees}"));
                    }
                    options.fov = Some(degrees);
                }
                "--zoom" => {
                    let factor: f32 = number(&value("--zoom")?, "--zoom")?;
                    if !(factor.is_finite() && factor > 0.0) {
                        return Err(format!("--zoom expects a positive factor, got {factor}"));
                    }
                    options.zoom = Some(factor);
                }
                "--outline-row" => options.outline_row = true,
                "--shadow-party" => {
                    let count: usize = number(&value("--shadow-party")?, "--shadow-party")?;
                    if !(1..=3).contains(&count) {
                        return Err(format!("--shadow-party expects 1 to 3, got {count}"));
                    }
                    options.shadow_party = Some(count);
                }
                "--hard-edges" => options.hard_edges = true,
                "--outline-distance" => {
                    let scale: f32 = number(&value("--outline-distance")?, "--outline-distance")?;
                    if !(0.0..=4.0).contains(&scale) {
                        return Err(format!("--outline-distance expects 0 to 4, got {scale}"));
                    }
                    options.outline_distance = Some(scale);
                }
                "--rung" => {
                    let rung: usize = number(&value("--rung")?, "--rung")?;
                    let most = sapphire_render::quality::ladder::MAX_RUNGS;
                    if rung > most {
                        return Err(format!("--rung expects 0 to {most}, got {rung}"));
                    }
                    options.rung = Some(rung);
                }
                "--debug-view" => {
                    let name = value("--debug-view")?;
                    let view = DebugView::from_name(&name).ok_or_else(|| {
                        let names: Vec<&str> = DebugView::ALL.iter().map(|view| view.name()).collect();
                        format!("--debug-view expects one of {}, got {name:?}", names.join(", "))
                    })?;
                    options.debug_view = Some(view);
                }
                "--debug-cull-from" => {
                    options.debug_cull_from = Some(parse_cull_pose(&value("--debug-cull-from")?)?);
                }
                "--color-vision" => {
                    let name = value("--color-vision")?;
                    let vision = ColorVision::from_name(&name).ok_or_else(|| {
                        let names: Vec<&str> = ColorVision::ALL.iter().map(|vision| vision.name()).collect();
                        format!("--color-vision expects one of {}, got {name:?}", names.join(", "))
                    })?;
                    options.color_vision = Some(vision);
                }
                "--debug-draw" => {
                    options.debug_draw = Some(DebugDraw::parse(&value("--debug-draw")?)?);
                }
                "--plain-sky" => options.plain_sky = true,
                "--no-reflection-probes" => options.no_reflection_probes = true,
                "--no-probe-grid" => options.no_probe_grid = true,
                "--no-fog-volumes" => options.no_fog_volumes = true,
                #[cfg(not(feature = "dev"))]
                "--water" | "--ocean" | "--shore-waves" => {
                    return Err(format!("{name} needs a development build (`--features dev`)"));
                }
                #[cfg(feature = "dev")]
                "--water" => {
                    options.no_water = match value("--water")?.as_str() {
                        "off" => true,
                        "on" => false,
                        other => return Err(format!("--water expects off or on, got {other:?}")),
                    };
                }
                #[cfg(feature = "dev")]
                "--ocean" => {
                    options.ocean = Some(match value("--ocean")?.as_str() {
                        "grid" => Some(SeaDraw::Grid),
                        "plane" => Some(SeaDraw::Plane),
                        "off" => None,
                        other => return Err(format!("--ocean expects grid, plane or off, got {other:?}")),
                    });
                }
                #[cfg(feature = "dev")]
                "--shore-waves" => {
                    options.shore_waves = Some(match value("--shore-waves")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--shore-waves expects on or off, got {other:?}")),
                    });
                }
                "--stream" => options.stream = StreamChoice::parse(&value("--stream")?)?,
                "--zone" => {
                    let raw = value("--zone")?;
                    let (stem, at) = raw.split_once(':').unwrap_or((&raw, "player_start"));
                    if stem.trim().is_empty() || at.trim().is_empty() {
                        return Err(format!("--zone expects <name>[:<spawn>], got {raw:?}"));
                    }
                    options.zone = Some((stem.to_owned(), at.to_owned()));
                }
                "--mount" => options.mount.push(value("--mount")?),
                "--trip-from" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(
                            "--trip-from travels into a zone for a walk's count, which only `dev` builds take \
                             (`--features dev`)"
                                .to_owned(),
                        );
                    }
                    let raw = value("--trip-from")?;
                    let (stem, frame) = raw
                        .split_once('@')
                        .filter(|(stem, _)| !stem.is_empty())
                        .ok_or_else(|| format!("--trip-from expects <zone>@<frame>, got {raw:?}"))?;
                    options.trip_from = Some((stem.to_owned(), number(frame, "--trip-from")?));
                }
                "--zone-walk" => {
                    let raw = value("--zone-walk")?;
                    let (spline, speed) =
                        raw.split_once(':').map_or(Ok((raw.as_str(), None)), |(spline, speed)| {
                            number(speed, "--zone-walk").map(|speed: f32| (spline, Some(speed)))
                        })?;
                    if spline.trim().is_empty() {
                        return Err(format!("--zone-walk expects <spline>[:<speed>], got {raw:?}"));
                    }
                    let speed = speed.unwrap_or_else(|| sapphire_gameplay::arena::profile().run_speed);
                    if !speed.is_finite() || speed < 0.0 {
                        return Err(format!("--zone-walk speed must be finite and nonnegative, got {speed}"));
                    }
                    options.zone_walk = Some((spline.to_owned(), speed));
                }
                "--fog" => {
                    options.fog_off = match value("--fog")?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("--fog expects on or off, got {other:?}")),
                    };
                }
                "--plain-post" => options.plain_post = true,
                "--character-shadows" => {
                    options.own_shadows_only = match value("--character-shadows")?.as_str() {
                        "others" => false,
                        "own" => true,
                        other => {
                            return Err(format!("--character-shadows expects own or others, got {other:?}"));
                        }
                    };
                }
                "--received-maps" => {
                    let maps: u32 = number(&value("--received-maps")?, "--received-maps")?;
                    // The renderer's own range: the slots a character's entry has.
                    let settings = ShadowSettings { received_maps: maps, ..ShadowSettings::default() };
                    if let Err((_, range)) = settings.validate() {
                        return Err(format!("--received-maps {range}, got {maps}"));
                    }
                    options.received_maps = Some(maps);
                }
                "--spot-shadows" => {
                    options.no_spot_shadows = match value("--spot-shadows")?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("--spot-shadows expects on or off, got {other:?}")),
                    };
                }
                "--shadow-cache" => {
                    options.shadow_cache = Some(match value("--shadow-cache")?.as_str() {
                        "turns" => CascadeCache::Turns,
                        "kept" => CascadeCache::Kept,
                        "held" => CascadeCache::Held,
                        other => {
                            return Err(format!("--shadow-cache expects turns, kept or held, got {other:?}"));
                        }
                    });
                }
                "--shadow-refit" => {
                    options.shadow_refit = Some(match value("--shadow-refit")?.as_str() {
                        "whole" => CascadeRefit::Whole,
                        "split" => CascadeRefit::Split,
                        "balanced" => CascadeRefit::Balanced,
                        other => {
                            return Err(format!(
                                "--shadow-refit expects whole, split or balanced, got {other:?}"
                            ));
                        }
                    });
                }
                "--caster-cull" => {
                    options.caster_cull = Some(match value("--caster-cull")?.as_str() {
                        "fit" => CasterCulling::Fit,
                        "view" => CasterCulling::View,
                        other => return Err(format!("--caster-cull expects fit or view, got {other:?}")),
                    });
                }
                "--light-latch" => {
                    let latch = value("--light-latch")?;
                    let frames = match latch.as_str() {
                        "off" => LightLatch::OFF.frames,
                        frames => number(frames, "--light-latch")?,
                    };
                    if frames > LightLatch::MAX_FRAMES {
                        return Err(format!(
                            "--light-latch expects off or at most {} frames, got {frames}",
                            LightLatch::MAX_FRAMES
                        ));
                    }
                    options.light_latch_frames = Some(frames);
                }
                "--view-culling" => {
                    options.view_culling = Some(match value("--view-culling")?.as_str() {
                        "on" => CullingMode::On,
                        "frustum" => CullingMode::FrustumOnly,
                        "off" => CullingMode::Off,
                        other => {
                            return Err(format!("--view-culling expects on, frustum or off, got {other:?}"));
                        }
                    });
                }
                "--lods" => {
                    options.lods = Some(match value("--lods")?.as_str() {
                        "on" => LevelsMode::On,
                        "off" => LevelsMode::Off,
                        other => match other.parse::<u8>() {
                            Ok(level) if level <= LevelsMode::MAX_LEVEL => LevelsMode::Fixed(level),
                            _ => {
                                return Err(format!(
                                    "--lods expects on, off or a level 0..=7, got {other:?}"
                                ));
                            }
                        },
                    });
                }
                "--character-lods" => {
                    options.character_lods = match value("--character-lods")?.as_str() {
                        "on" => CharacterLods::On,
                        "off" => CharacterLods::Off,
                        "hero" => CharacterLods::Hero,
                        other => {
                            return Err(format!("--character-lods expects on, off or hero, got {other:?}"));
                        }
                    };
                }
                "--measure-no-rim"
                | "--measure-no-local-lights"
                | "--measure-light-cap"
                | "--measure-one-received-slot"
                | "--measure-no-hull-shadow"
                | "--measure-unlit-hulls"
                | "--measure-material-read"
                | "--measure-control-unbound"
                | "--measure-no-wet-characters"
                | "--measure-pixels" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the character pixel, which only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    let switches = &mut options.character_switches;
                    match name {
                        "--measure-no-rim" => switches.no_rim = true,
                        "--measure-no-local-lights" => switches.no_local_lights = true,
                        "--measure-light-cap" => {
                            switches.light_cap = Some(number(&value(name)?, name)?);
                        }
                        "--measure-one-received-slot" => switches.one_received_slot = true,
                        "--measure-no-hull-shadow" => switches.no_hull_shadow = true,
                        "--measure-unlit-hulls" => switches.unlit_hulls = true,
                        "--measure-material-read" => {
                            switches.material_read = match value(name)?.as_str() {
                                "two-levels" => MaterialRead::TwoLevels,
                                "fractional" => MaterialRead::Fractional,
                                "whole" => MaterialRead::Whole,
                                other => {
                                    return Err(format!(
                                        "{name} expects two-levels, fractional or whole, got {other:?}"
                                    ));
                                }
                            };
                        }
                        "--measure-control-unbound" => switches.control_unbound = true,
                        "--measure-no-wet-characters" => switches.no_wet_characters = true,
                        _ => options.measure_pixels = true,
                    }
                }
                "--hull-shadow" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the hulls' shadow, which only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.character_switches.hull_shadow = match value(name)?.as_str() {
                        "one" => HullShadow::One,
                        "both" => HullShadow::Both,
                        other => return Err(format!("{name} expects one or both, got {other:?}")),
                    };
                }
                "--character-cleanups" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the character shader's cleanups, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.character_switches.cleanups = match value(name)?.as_str() {
                        "on" => CharacterCleanups::On,
                        "off" => CharacterCleanups::Off,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--measure-occlusion" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} counts the draws the depth hides, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.measure_occlusion = true;
                }
                "--measure-sky-deck" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} counts the sky's pixels under a whole storm deck, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.measure_sky_deck = true;
                }
                "--measure-probe-paths" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} counts the probe grid's lookups, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.measure_probe_paths = true;
                }
                "--measure-no-shadow-receiving" | "--measure-one-shadow-tap" | "--measure-shadow-paths" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the sun's shadow receiving, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    let switches = &mut options.shadow_switches;
                    match name {
                        "--measure-no-shadow-receiving" => switches.no_receiving = true,
                        "--measure-one-shadow-tap" => switches.one_tap = true,
                        _ => switches.paths = true,
                    }
                }
                "--shadow-classify" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the classified shadow receiver, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.shadow_classify = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--probe-show" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the reflection probes' spread show, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.probe_show_all = match value(name)?.as_str() {
                        "spread" => false,
                        "all" => true,
                        other => return Err(format!("{name} expects spread or all, got {other:?}")),
                    };
                }
                "--reflection-reshow" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} times the reflection probes' show, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    let frames = value(name)?;
                    options.reflection_reshow =
                        Some(frames.parse().map_err(|_| {
                            format!("{name} expects a number of frames over 0, got {frames:?}")
                        })?);
                }
                "--probe-cell-classes" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the probe grid's cell classes, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.probe_cell_classes_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--shelter-read" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the shelter map's gather against four loads, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.shelter_read = match value(name)?.as_str() {
                        "gather" => ShelterRead::Gather,
                        "loads" => ShelterRead::Loads,
                        other => return Err(format!("{name} expects gather or loads, got {other:?}")),
                    };
                }
                "--measure-unfolded-overlays" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} times the phones' interface apart, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.measure_unfolded_overlays = true;
                }
                "--resolve-outputs" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices temporal AA's mask pass and the effects' copy, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.resolve_outputs = match value(name)?.as_str() {
                        "inline" => ResolveOutputs::Inline,
                        "separate" => ResolveOutputs::Separate,
                        other => return Err(format!("{name} expects inline or separate, got {other:?}")),
                    };
                }
                "--after-resolve-passes" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the draws after the resolve in one render pass against one each, which \
                             only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.after_resolve_passes = match value(name)?.as_str() {
                        "one" => AfterResolvePasses::One,
                        "split" => AfterResolvePasses::Split,
                        other => return Err(format!("{name} expects one or split, got {other:?}")),
                    };
                }
                "--character-prepass" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the characters' pass against the two before M6 F4, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.separate_prepasses = match value(name)?.as_str() {
                        "separate" => true,
                        "shared" => false,
                        other => return Err(format!("{name} expects separate or shared, got {other:?}")),
                    };
                }
                "--effects-view-test" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the effects' view test against every effect drawn, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.effects_view_test_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--hold-under-menus" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the scene held under a modal screen against it drawn, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.hold_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--rain-on-water" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the rain's rings and the storm's whitecaps on water against neither, \
                             which only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.rain_on_water_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--rain-meets-water" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices rain ending at the water's surface against rain falling through it, which \
                             only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.rain_meets_water_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--river-flow" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} draws the water still for the running water's measure, which only `dev` builds \
                             take (`--features dev`)"
                        ));
                    }
                    options.river_still = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--floaters" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} holds the floaters at rest for their measure, which only `dev` builds take \
                             (`--features dev`)"
                        ));
                    }
                    options.floaters_still = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--floater-collisions" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} turns the floaters' collisions off for their measure, which only `dev` builds \
                             take (`--features dev`)"
                        ));
                    }
                    options.floater_collisions_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--wakes" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} turns the swimmers' rings and splashes off for their measure, which only `dev` \
                             builds take (`--features dev`)"
                        ));
                    }
                    options.wakes_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--wading" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} turns the waders' rings and splashes off for their measure, which only `dev` \
                             builds take (`--features dev`)"
                        ));
                    }
                    options.wading_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--stateless" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} lays stateless motes for the stateless path's measure, which only `dev` builds \
                             take (`--features dev`)"
                        ));
                    }
                    options.stateless_motes = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--walk-camps" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} stands lamps and embers along a zone walk for the draws after the resolve to \
                             measure, which only `dev` builds take (`--features dev`)"
                        ));
                    }
                    options.walk_camps = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--effects-heavy" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} lays the preset library's skills on every fighter for the effects' caps' measure, which \
                             only `dev` builds take (`--features dev`)"
                        ));
                    }
                    options.effects_heavy = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--vfx-mesh-particles" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} lays the shipped mesh particles on the fighters for their measure, which only \
                             `dev` builds take (`--features dev`)"
                        ));
                    }
                    options.vfx_mesh_particles = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--vfx-ribbons" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} lays the shipped ribbons and beams on the fighters for their measure, which \
                             only `dev` builds take (`--features dev`)"
                        ));
                    }
                    options.vfx_ribbons = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--ambience" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices a zone's ambient life, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.ambience = match value(name)?.as_str() {
                        "on" => AmbienceArm::On,
                        "off" => AmbienceArm::Off,
                        "cap" => AmbienceArm::Cap,
                        other => return Err(format!("{name} expects on, off or cap, got {other:?}")),
                    };
                }
                "--strip-bands" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} lays banded light on the fight's ribbons and beams for their measure, which \
                             only `dev` builds take (`--features dev`)"
                        ));
                    }
                    options.strip_bands = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--vfx-lights" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} lays the shipped lit effect on the fighters for its measure, which only `dev` \
                             builds take (`--features dev`)"
                        ));
                    }
                    options.vfx_lights = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--vfx-bends" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} lays the shipped bending effect on the fighters for its measure, which only \
                             `dev` builds take (`--features dev`)"
                        ));
                    }
                    options.vfx_bends = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--effect-sheets" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices painted sheets against the shipped shapes, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.effect_sheets = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--draw-list" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the draw list patched against rebuilt, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.draw_list_rebuild = match value(name)?.as_str() {
                        "patch" => false,
                        "rebuild" => true,
                        other => return Err(format!("{name} expects patch or rebuild, got {other:?}")),
                    };
                }
                "--effect-terms" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices stepped timing and banded light against the sheets alone, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.effect_terms = match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--fog-volumes" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices a zone's fog volumes against fewer, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.fog_volumes = match value(name)?.as_str() {
                        "0" => Some(0),
                        "4" => Some(4),
                        "most" => None,
                        other => return Err(format!("{name} expects 0, 4 or most, got {other:?}")),
                    };
                }
                "--fog-volume-skip" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the fog volumes a ray skips against walking them all, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.fog_volume_skip = Some(match value(name)?.as_str() {
                        "off" => FogVolumeSkip::Off,
                        "rays" => FogVolumeSkip::Rays,
                        "view" => FogVolumeSkip::View,
                        other => return Err(format!("{name} expects off, rays or view, got {other:?}")),
                    });
                }
                "--late-fog-volumes" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices fog volumes on the draws after the resolve against none, which only \
                             `dev` builds measure (`--features dev`)"
                        ));
                    }
                    let families = value(name)?;
                    options.late_fog_volumes = Some(late_fog_volumes(&families).ok_or_else(|| {
                        format!(
                            "{name} expects all, off, or a list of effects, rain, and beams or beams-dim, got \
                             {families:?}"
                        )
                    })?);
                }
                "--darkness" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices fog volumes' darkness and the carried light against none, which only \
                             `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.darkness_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--half-precision" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices programs in half precision against the shipping ones, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    let arm = value(name)?;
                    options.half_precision =
                        Some(HalfPrecision::ALL.into_iter().find(|arm_| arm_.name() == arm).ok_or_else(
                            || format!("{name} expects off, upscaler, character or both, got {arm:?}"),
                        )?);
                }
                "--cloud-shadows" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the storm deck's shadow on the world against none, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.cloud_shadows = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--ripples" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the rain's rings in puddles against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.ripples_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--ice" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices frozen water drawn as ice against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.ice_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--water-refraction" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the desktops' refraction copy against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.water_refraction_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--water-look" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the water's look against the water without it, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.water_look_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--water-bank" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the water's wet bank against the look without it, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.water_bank_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--water-sheet" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices a fall's sheet against the look without it, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.water_sheet_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--ssr" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices screen-space reflections against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.ssr_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--planar-reflection" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the characters mirrored in water against none, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.planar_reflection_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--temporal-upscaler" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices MetalFX's temporal scaler against temporal AA's resolve, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    let which = value(name)?;
                    options.temporal_upscaler = Some(
                        TemporalUpscaler::ALL
                            .into_iter()
                            .find(|upscaler| upscaler.name() == which)
                            .ok_or_else(|| format!("{name} expects taau or metal-fx, got {which:?}"))?,
                    );
                }
                "--far-sheets" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the weather's far sheets against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.far_sheets_off = match value(name)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    };
                }
                "--precipitation-sheets" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the weather's fused far sheets against a quad each, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.precipitation_quads = match value(name)?.as_str() {
                        "fused" => false,
                        "quads" => true,
                        other => return Err(format!("{name} expects fused or quads, got {other:?}")),
                    };
                }
                "--far-proxies" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the far cells' proxies against their instances, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.far_proxies = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--foliage-field" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the foliage field against plants as entities, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.foliage_field = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--terrain" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices a zone's terrain against cell meshes, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.terrain = match value(name)?.as_str() {
                        "draw" => ZoneGround::Terrain,
                        "meshes" => ZoneGround::Meshes,
                        other => return Err(format!("{name} expects draw or meshes, got {other:?}")),
                    };
                }
                "--grass" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices a zone's grass against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.grass = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--terrain-broad" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices terrain's broader sample against its repeat, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.terrain_broad = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--terrain-broad-slope" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices terrain's slope rule from the broad slope, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.terrain_broad_slope = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--terrain-object-lights" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices terrain's local lights on the per-object path, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    let value = value(name)?;
                    options.terrain_object_light_cap = None;
                    options.terrain_object_lights = Some(match value.as_str() {
                        "on" => true,
                        "off" => false,
                        cap @ ("1" | "2" | "3" | "4") => {
                            options.terrain_object_light_cap = cap.parse().ok();
                            true
                        }
                        other => return Err(format!("{name} expects on, off or 1 to 4, got {other:?}")),
                    });
                }
                "--terrain-wet" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the rain's wet on terrain against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.terrain_wet = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--tree-proxies" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices trees' canopy proxies against their cards in the shadows, which only \
                             `dev` builds measure (`--features dev`)"
                        ));
                    }
                    let raw = value(name)?;
                    options.tree_proxy_distance = None;
                    options.tree_proxies = Some(match raw.as_str() {
                        "on" => true,
                        "off" => false,
                        other => {
                            let metres = other.parse::<u32>().map_err(|_| {
                                format!("{name} expects on, off or a distance in whole metres, got {other:?}")
                            })?;
                            options.tree_proxy_distance = Some(metres);
                            true
                        }
                    });
                }
                "--field-spot-casters" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the foliage field's plants in the spot lights' shadows, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.field_spot_casters = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--tree-impostors" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices far trees' impostors against their coarsest level, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.tree_impostors = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--cap-impostors" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices far trees drawn as impostors past the foliage field's cap against trees \
                             left out, which only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.cap_impostors = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--far-trees" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices a zone's trees past its cells against none, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.far_trees = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--impostor-sink" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices sinking impostor trees by their ground's error against standing them on \
                             their roots, which only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.impostor_sink = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--impostor-prepass" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices drawing impostor trees in the scene prepass against the main view alone, \
                             which only `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.impostor_prepass = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--field-crossfade" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the foliage field's level crossfade against popping, which only `dev` \
                             builds measure (`--features dev`)"
                        ));
                    }
                    options.field_crossfade = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--vines" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the vines wall strokes hang against none, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.vines = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--field-cast-masks" => {
                    options.field_cast_masks = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--field-vertex" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the field's vertex work against it as shipped, which only `dev` builds \
                             measure (`--features dev`)"
                        ));
                    }
                    options.field_vertex = Some(field_vertex(name, &value(name)?)?);
                }
                "--grass-edge" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the grass ring's edge against blades that keep their colour, which only \
                             `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.grass_edge = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--grass-levels" => {
                    options.grass_levels = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--far-land" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the far ring and the outcrops against the land without them, which only \
                             `dev` builds measure (`--features dev`)"
                        ));
                    }
                    options.far_land = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--foliage-palette" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} overrides a zone's choice of palettes, which only `dev` builds do (`--features dev`)"
                        ));
                    }
                    let text = value(name)?;
                    options.foliage_palette = match text.parse::<u8>() {
                        Ok(palette) if palette < 4 => Some(palette),
                        _ => return Err(format!("{name} expects a palette from 0 to 3, got {text:?}")),
                    };
                }
                "--foliage-weather" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices the weather on foliage against none, which only `dev` builds measure \
                             (`--features dev`)"
                        ));
                    }
                    options.foliage_weather = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--capsule-bins" => {
                    options.capsule_bins = Some(match value("--capsule-bins")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--capsule-bins expects on or off, got {other:?}")),
                    });
                }
                "--cull-thresholds" => {
                    let raw = value("--cull-thresholds")?;
                    let [distance, least_pixels, least_texels] =
                        number_list::<f32>(&raw, "--cull-thresholds")?[..]
                    else {
                        return Err(format!(
                            "--cull-thresholds expects <distance>,<pixels>,<texels>, got {raw:?}"
                        ));
                    };
                    let thresholds =
                        CullingThresholds { distance, least_pixels, least_texels, far_proxies: 0.0 };
                    thresholds
                        .validate()
                        .map_err(|(field, problem)| format!("--cull-thresholds: {field} {problem}"))?;
                    options.culling = Some(thresholds);
                }
                "--main-depth" => {
                    options.main_depth = Some(match value("--main-depth")?.as_str() {
                        "own" => MainDepth::Own,
                        "prepass" => MainDepth::FromPrepass,
                        other => return Err(format!("--main-depth expects own or prepass, got {other:?}")),
                    });
                }
                "--draw-runs" => {
                    options.draw_runs = Some(match value("--draw-runs")?.as_str() {
                        "off" => DrawRuns::Off,
                        "shadows" => DrawRuns::Shadows,
                        "every" => DrawRuns::EveryView,
                        "every-opaque" => DrawRuns::EveryViewOpaque,
                        other => {
                            return Err(format!(
                                "--draw-runs expects off, shadows, every or every-opaque, got {other:?}"
                            ));
                        }
                    });
                }
                "--texture-streaming" => {
                    options.texture_streaming = Some(match value("--texture-streaming")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--texture-streaming expects on or off, got {other:?}")),
                    });
                }
                "--texture-pool" => {
                    let mib: u32 = number(&value("--texture-pool")?, "--texture-pool")?;
                    if mib == 0 {
                        return Err("--texture-pool expects a pool of at least 1 MiB".to_owned());
                    }
                    options.texture_pool_mib = Some(mib);
                }
                "--sharpening" => {
                    let amount: f32 = number(&value("--sharpening")?, "--sharpening")?;
                    if !(0.0..=1.0).contains(&amount) {
                        return Err(format!("--sharpening expects 0 to 1, got {amount}"));
                    }
                    options.sharpening = Some(amount);
                }
                "--post-effect" => options.post_effects.push(parse_post_effect(&value("--post-effect")?)?),
                "--focus" => options.focus = Some(parse_focus(&value("--focus")?)?),
                "--soft-backdrop" => {
                    let raw = value("--soft-backdrop")?;
                    let blur = raw
                        .parse::<f32>()
                        .ok()
                        .filter(|blur| *blur > 0.0 && *blur <= sapphire_render::MAX_FOCUS_BLUR);
                    let message = || {
                        format!(
                            "--soft-backdrop expects a blur above 0 and at most {}, got {raw:?}",
                            sapphire_render::MAX_FOCUS_BLUR
                        )
                    };
                    options.soft_backdrop = Some(blur.ok_or_else(message)?);
                }
                "--effect-scale" => {
                    options.effect_scale = Some(parse_effect_scale(&value("--effect-scale")?)?)
                }
                "--cue" => cue = Some(sapphire_stage::audio::named_cue(&value("--cue")?)?),
                "--cue-repeat" => {
                    let seconds: f32 = number(&value("--cue-repeat")?, "--cue-repeat")?;
                    if !(seconds.is_finite() && seconds > 0.0) {
                        return Err(format!(
                            "--cue-repeat expects a positive number of seconds, got {seconds}"
                        ));
                    }
                    cue_repeat = Some(seconds);
                }
                "--cues" => options.cues = true,
                "--decals" => {
                    options.decals = Some(match value("--decals")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--decals expects on or off, got {other:?}")),
                    });
                }
                "--distortion" => {
                    options.distortion = Some(match value("--distortion")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--distortion expects on or off, got {other:?}")),
                    });
                }
                "--cutins" => {
                    (options.cutins_off, options.cutins_full) = match value("--cutins")?.as_str() {
                        "on" => (false, false),
                        "off" => (true, false),
                        "full" => (false, true),
                        other => return Err(format!("--cutins expects on, off or full, got {other:?}")),
                    };
                }
                flag @ ("--inset-supersample" | "--cutin-supersample") => {
                    let raw = value(flag)?;
                    let supersample = Supersample::from_factor(&raw)
                        .ok_or_else(|| format!("{flag} expects 1, 1.5 or 2, got {raw:?}"))?;
                    match flag {
                        "--inset-supersample" => options.inset_supersample = Some(supersample),
                        _ => options.cutin_supersample = Some(supersample),
                    }
                }
                "--cutin-filter" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} prices a filter no tier ships, which only `dev` builds change (`--features dev`)"
                        ));
                    }
                    options.cutin_filter = Some(match value(name)?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("{name} expects on or off, got {other:?}")),
                    });
                }
                "--cutin-library" => options.cutin_library = Some(PathBuf::from(value("--cutin-library")?)),
                "--vfx" => {
                    let raw = value("--vfx")?;
                    options.vfx = Some(VfxShow::from_name(&raw).ok_or_else(|| {
                        let names: Vec<&str> = VfxShow::ALL.iter().map(|show| show.name()).collect();
                        format!("--vfx expects one of {}, got {raw:?}", names.join(", "))
                    })?);
                }
                "--no-hot-reload" => options.no_hot_reload = true,
                "--no-audio" => options.no_audio = true,
                "--combat-input" => options.combat_input = true,
                "--serial-passes" => options.serial_passes = true,
                "--bench-overlap" => options.bench_overlap = true,
                "--bench-ticks" => options.bench_ticks = Some(parse_ticks(&value("--bench-ticks")?)?),
                "--live-link" => options.live_link = Some(value("--live-link")?.parse()?),
                "--quit-on-stdin-eof" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(
                            "--quit-on-stdin-eof ends `--offscreen`'s serving, which only `dev` builds have \
                                    (`--features dev`)"
                                .to_owned(),
                        );
                    }
                    options.quit_on_stdin_eof = true;
                }
                "--offline-audio" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(
                            "--offline-audio mixes `--offscreen`'s sound, which only `dev` builds serve \
                                    (`--features dev`)"
                                .to_owned(),
                        );
                    }
                    options.offline_audio = true;
                }
                "--live-link-address" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(
                            "--live-link-address says where live link listens, which only `dev` builds have \
                                    (`--features dev`)"
                                .to_owned(),
                        );
                    }
                    options.live_link_address = Some(PathBuf::from(value("--live-link-address")?));
                }
                "--spin" => {
                    let speed: f32 = number(&value("--spin")?, "--spin")?;
                    if !speed.is_finite() {
                        return Err(format!("--spin expects radians per second, got {speed}"));
                    }
                    options.spin = Some(speed);
                }
                "--light-path" => {
                    options.light_path = Some(match value("--light-path")?.as_str() {
                        "clustered" => LightPath::Clustered,
                        "per-object" => LightPath::PerObject,
                        other => {
                            return Err(format!(
                                "--light-path expects clustered or per-object, got {other:?}"
                            ));
                        }
                    });
                }
                // Its panel list is optional, so it only comes inline: `--debug-overlay=all`.
                DEBUG_OVERLAY_FLAG => options.debug_overlay = Some(inline.take().unwrap_or_default()),
                CAPTURE_FLAG => capture = Some(PathBuf::from(value(CAPTURE_FLAG)?)),
                BENCH_FLAG => bench = Some(number(&value(BENCH_FLAG)?, BENCH_FLAG)?),
                "--bench-trace" => options.bench_trace = Some(PathBuf::from(value("--bench-trace")?)),
                "--bench-pace" => options.bench_pace = Some(number(&value("--bench-pace")?, "--bench-pace")?),
                COMPUTE_THREADS_FLAG => {
                    options.compute_threads =
                        Some(number(&value(COMPUTE_THREADS_FLAG)?, COMPUTE_THREADS_FLAG)?);
                }
                "--max-encoders" => {
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} measures the encoder cap, which only `dev` builds change (`--features dev`)"
                        ));
                    }
                    let most: u32 = number(&value(name)?, name)?;
                    if !(1..=16).contains(&most) {
                        return Err(format!("{name} expects 1 to 16, got {most}"));
                    }
                    options.max_encoders = Some(most);
                }
                WORKER_CLASS_FLAG => {
                    options.unclassed_workers = match value(WORKER_CLASS_FLAG)?.as_str() {
                        "on" => false,
                        "off" => true,
                        other => return Err(format!("{WORKER_CLASS_FLAG} expects on or off, got {other:?}")),
                    };
                }
                OFFSCREEN_FLAG => serve = true,
                CONTACT_SHEET_FLAG => {
                    let clip = lookdev::ClipName::parse(&value(CONTACT_SHEET_FLAG)?);
                    sheet.output = Some((clip, PathBuf::from(value(CONTACT_SHEET_FLAG)?)));
                }
                "--sheet-cells" => {
                    let cells: u32 = number(&value("--sheet-cells")?, "--sheet-cells")?;
                    if !(1..=64).contains(&cells) {
                        return Err(format!("--sheet-cells expects 1 to 64, got {cells}"));
                    }
                    sheet.cells = Some(cells);
                }
                "--sheet-ticks" => sheet.ticks = number_list(&value("--sheet-ticks")?, "--sheet-ticks")?,
                "--sheet-views" => sheet.views = number_list(&value("--sheet-views")?, "--sheet-views")?,
                "--capture-ticks" => {
                    capture_ticks = Some(number(&value("--capture-ticks")?, "--capture-ticks")?)
                }
                "--capture-frames" => {
                    let count: u32 = number(&value("--capture-frames")?, "--capture-frames")?;
                    if count == 0 {
                        return Err("--capture-frames expects at least 1".to_owned());
                    }
                    capture_frames = Some(count);
                }
                "--capture-step" => capture_step = Some(number(&value("--capture-step")?, "--capture-step")?),
                "--capture-every" => {
                    let raw = value("--capture-every")?;
                    let every = raw.parse().map_err(|_| {
                        format!("--capture-every expects a number of ticks, at least 1, got {raw:?}")
                    })?;
                    capture_every = Some(every);
                }
                "--capture-through-trips" => options.capture_through_trips = true,
                "--size" => size = Some(parse_size(&value("--size")?)?),
                "--replay" => replay = Some(in_home(&value("--replay")?, std::env::var_os("HOME"))),
                "--record" => record = Some(PathBuf::from(value("--record")?)),
                "--scenario" => scenario = Some(value("--scenario")?),
                "--script" => script = Some(value("--script")?),
                "--watch-document" => {
                    let path = PathBuf::from(value("--watch-document")?);
                    if cfg!(not(feature = "dev")) {
                        return Err(
                            "--watch-document feeds hot reload, which only `dev` builds have (`--features dev`)"
                                .to_owned(),
                        );
                    }
                    options.watch_documents.push(path);
                }
                "--fight" => fight = true,
                "--defeat-burst" => {
                    let ticks: Vec<u64> = number_list(&value("--defeat-burst")?, "--defeat-burst")?;
                    if cfg!(not(feature = "dev")) {
                        return Err(
                            "--defeat-burst is a dev tool, which only `dev` builds have (`--features dev`)"
                                .to_owned(),
                        );
                    }
                    options.defeat_burst = ticks;
                }
                "--powered-reactions" => {
                    let on = match value("--powered-reactions")?.as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(format!("--powered-reactions expects on or off, got {other:?}")),
                    };
                    if cfg!(not(feature = "dev")) {
                        return Err("--powered-reactions is a dev tool, which only `dev` builds have \
                                    (`--features dev`)"
                            .to_owned());
                    }
                    options.powered_reactions_off = !on;
                }
                "--raise-staging" => {
                    let staging = match value(name)?.as_str() {
                        "frame" => RaiseStaging::Frame,
                        "worker" => RaiseStaging::Worker,
                        other => return Err(format!("{name} expects frame or worker, got {other:?}")),
                    };
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} measures the raises' staging, which only `dev` builds \
                                            change (`--features dev`)"
                        ));
                    }
                    options.raise_staging = Some(staging);
                }
                "--texture-lowers" => {
                    let lowers = match value(name)?.as_str() {
                        "lazy" => TextureLowers::Lazy,
                        "pool" => TextureLowers::Pool,
                        other => return Err(format!("{name} expects lazy or pool, got {other:?}")),
                    };
                    if cfg!(not(feature = "dev")) {
                        return Err(format!(
                            "{name} measures the streamer's lowers, which only `dev` builds change (`--features dev`)"
                        ));
                    }
                    options.texture_lowers = Some(lowers);
                }
                _ => {
                    unknown.push(arg.clone());
                    continue;
                }
            }
            if let Some(value) = inline {
                return Err(format!("{name} takes no value, got {value:?}"));
            }
            given.push(name);
        }
        if startup.is_some() {
            return Ok((options, unknown));
        }
        options.hud = match (hud_mode, hud_insets, hud_scale, hud_paused, hud_energy) {
            (None, None, None, false, None) => None,
            (None, ..) => {
                return Err("--hud-insets, --hud-scale, --hud-paused and --hud-energy need --hud".to_owned());
            }
            (Some(HudMode::Live), .., Some(_)) => {
                return Err("--hud-energy is the fixed frame's: a live HUD reads the fight's".to_owned());
            }
            (Some(mode), insets, scale, paused, energy) => {
                Some(HudOptions { mode, insets, scale: scale.unwrap_or(1.0), paused, energy })
            }
        };
        let companions = ui_locale.is_some()
            || ui_scale.is_some()
            || ui_pseudo
            || ui_plain
            || ui_time.is_some()
            || !ui_walk.is_empty()
            || ui_turn.is_some()
            || ui_spin.is_some()
            || ui_dialogue.is_some()
            || ui_text.is_some()
            || ui_subtitle.is_some()
            || !ui_under.is_empty();
        if ui_game.is_none() && companions {
            return Err("--ui-locale, --ui-scale, --ui-pseudo, --ui-plain, --ui-time, --ui-walk, --ui-turn, --ui-spin, \
                        --ui-dialogue, --ui-text, --ui-subtitle and --ui-under need --ui-game"
                .to_owned());
        }
        if matches!(ui_game.as_deref(), Some(crate::screen::BOOT | crate::screen::BOOT_UPDATE)) {
            for (given, flag) in [
                (ui_dialogue.is_some(), "--ui-dialogue"),
                (ui_subtitle.is_some(), "--ui-subtitle"),
                (!ui_under.is_empty(), "--ui-under"),
            ] {
                if given {
                    return Err(format!("{flag} is unavailable on a boot screen"));
                }
            }
        }
        options.ui_screen = ui_game.map(|screen| {
            let shown = ScreenOptions::of(&screen);
            ScreenOptions {
                locale: ui_locale.unwrap_or(shown.locale),
                pseudo: ui_pseudo,
                scale: ui_scale.unwrap_or(shown.scale),
                plain: ui_plain,
                time: ui_time.unwrap_or(shown.time),
                walk: ui_walk,
                turn: ui_turn.unwrap_or(shown.turn),
                spin: ui_spin.unwrap_or(shown.spin),
                dialogue: ui_dialogue,
                text: ui_text.unwrap_or(shown.text),
                subtitle: ui_subtitle.as_ref().map(|(subtitles, _)| subtitles.clone()),
                fight_lines: ui_subtitle.as_ref().is_some_and(|(_, fight)| *fight),
                version: options.ui_version.clone().unwrap_or(shown.version),
                under: ui_under,
                ..shown
            }
        });
        options.faces = match (faces, face_layout) {
            (true, layout) => Some(layout.unwrap_or_default()),
            (false, Some(_)) => return Err("--face-layout needs --faces".to_owned()),
            (false, None) => None,
        };
        if options.fade.is_some() && options.proximity_fade {
            return Err("--fade and --proximity-fade are exclusive: each sets the opacity".to_owned());
        }
        if options.two_sided && options.swatches {
            return Err(
                "--two-sided and --swatches are exclusive: both stand on the character's left".to_owned()
            );
        }
        if options.glass && (options.two_sided || options.swatches) {
            return Err(
                "--glass is exclusive with --two-sided and --swatches: they stand on the character's left"
                    .to_owned(),
            );
        }
        if options.faces.is_some() && options.rim_rig.is_some() {
            return Err("--faces and --rim-rig are exclusive: each frames the camera on its rig".to_owned());
        }
        let sheet =
            sheet.resolve(&mut options, capture.is_some() || bench.is_some() || serve, record.is_some())?;
        if options.look_dev.is_some()
            && (options.stage.is_some()
                || options.environment
                || options.foliage.is_some()
                || options.outline_row
                || options.faces.is_some()
                || options.rim_rig.is_some()
                || options.hard_edges)
        {
            return Err(
                "--look-dev is a scene of its own: drop --stage, --environment, --probes, --foliage, \
                 --outline-row, --faces, --rim-rig and --hard-edges"
                    .to_owned(),
            );
        }
        if cue_repeat.is_some() && cue.is_none() {
            return Err("--cue-repeat needs --cue".to_owned());
        }
        if options.offline_audio && !serve {
            return Err(format!("--offline-audio mixes {OFFSCREEN_FLAG}'s sound: it needs {OFFSCREEN_FLAG}"));
        }
        if options.offline_audio && cue.is_none() {
            return Err("--offline-audio mixes --cue's cue: with none it would mix nothing".to_owned());
        }
        let mixed_offline = serve && options.offline_audio;
        if cue.is_some()
            && (capture.is_some() || bench.is_some() || (serve && !mixed_offline) || sheet.is_some())
        {
            return Err(format!(
                "--cue plays on the audio device, which {CAPTURE_FLAG}, {BENCH_FLAG}, {OFFSCREEN_FLAG} and {CONTACT_SHEET_FLAG} never open"
            ));
        }
        options.cue = cue.map(|id| CueOption { id, repeat: cue_repeat });
        if options.clip.is_some() && options.look_dev.is_none() && !arena_flag {
            return Err("--clip plays on the look-dev character: it needs --look-dev or --arena".to_owned());
        }
        if options.clip_in_place && options.clip.is_none() {
            return Err("--clip-in-place needs --clip".to_owned());
        }
        if options.town_look != TownLookFiles::default() && options.look_dev.is_none() {
            return Err("--day and --light-rigs are the look-dev town's: they need --look-dev".to_owned());
        }
        if options.model.is_some() && options.look_dev.is_none() {
            return Err("--model stands on the look-dev stage: it needs --look-dev".to_owned());
        }
        if options.face.is_some()
            && (options.look_dev.is_none() || options.clip.is_some() || options.graph.is_some())
        {
            return Err("--face, --face-curve, --face-custom, --face-mouth and --face-said are the held look-dev character's: they need --look-dev, and no --clip or --graph".to_owned());
        }
        if face_mouth_flag && options.face.is_some_and(|face| face.said.is_some()) {
            return Err("--face-mouth and --face-said each say the mouth: give one".to_owned());
        }
        if options.playable.is_some() && options.look_dev.is_none() {
            return Err("--playable stands a kind on the look-dev stage: it needs --look-dev".to_owned());
        }
        if options.graph.is_some() && options.look_dev.is_none() {
            return Err("--graph plays on the look-dev character: it needs --look-dev".to_owned());
        }
        if options.graph.is_some() && options.clip.is_some() {
            return Err("--graph and --clip are exclusive: the graph chooses what plays".to_owned());
        }
        if options.shadow_party.is_some()
            && (options.look_dev.is_some()
                || arena_flag
                || options.outline_row
                || options.faces.is_some()
                || options.rim_rig.is_some()
                || options.hard_edges)
        {
            return Err(
                "--shadow-party frames the camera on its party: drop --look-dev, --arena, --outline-row, \
                 --faces, --rim-rig and --hard-edges"
                    .to_owned(),
            );
        }
        options.arena = match (arena_flag, arena_shot) {
            (true, shot) => Some(shot.unwrap_or_default()),
            (false, Some(_)) => return Err("--arena-shot needs --arena".to_owned()),
            (false, None) => None,
        };
        if options.timeline.is_some() && options.arena != Some(ArenaShot::Director) {
            return Err(
                "--timeline's shots go to the director: it needs --arena, on the director's shot".to_owned()
            );
        }
        if options.arena.is_some()
            && (options.look_dev.is_some()
                || options.stage.is_some()
                || options.environment
                || options.foliage.is_some()
                || options.outline_row
                || options.faces.is_some()
                || options.rim_rig.is_some()
                || options.hard_edges)
        {
            return Err("--arena is a scene of its own: drop --look-dev, --stage, --environment, --probes, \
                 --foliage, --outline-row, --faces, --rim-rig and --hard-edges"
                .to_owned());
        }
        if options.party && options.arena.is_none() {
            return Err("--party needs --arena: it's who stands in the square".to_owned());
        }
        if options.blade.is_some() && !options.in_town() {
            return Err("--blade goes in the character's hand: it needs --look-dev or --arena".to_owned());
        }
        if options.springs.is_some()
            && options.clip.is_none()
            && options.graph.is_none()
            && options.arena.is_none()
        {
            return Err(
                "--springs runs under a clip or a graph: it needs --clip, --graph or --arena".to_owned()
            );
        }
        if options.spring_interval.is_some() && options.arena.is_none() {
            return Err("--spring-interval paces a fight's clothes: it needs --arena".to_owned());
        }
        if options.spring_close.is_some() && options.arena.is_none() {
            return Err("--spring-close paces a fight's clothes: it needs --arena".to_owned());
        }
        if options.spring_entry.is_some() && options.arena.is_none() {
            return Err("--spring-entry sets how a fight's springs enter: it needs --arena".to_owned());
        }
        if options.spring_schedule.is_some() && options.arena.is_none() {
            return Err("--spring-schedule spreads a fight's clothes' solves: it needs --arena".to_owned());
        }
        if options.spring_search.is_some() && options.arena.is_none() {
            return Err(
                "--spring-search sets how a fight's clothes' solves search: it needs --arena".to_owned()
            );
        }
        if options.spring_floor.is_some()
            && options.clip.is_none()
            && options.graph.is_none()
            && options.arena.is_none()
        {
            return Err(
                "--spring-floor lays springs on the ground: it needs --clip, --graph or --arena".to_owned()
            );
        }
        if options.spring_wind.is_some()
            && options.clip.is_none()
            && options.graph.is_none()
            && options.arena.is_none()
            && options.zone.is_none()
            && options.game.is_none()
        {
            return Err(
                "--spring-wind leans springs into the air: it needs --clip, --graph, --arena, --zone or --game"
                    .to_owned(),
            );
        }
        if (options.anim_levels.is_some() || options.anim_jobs.is_some()) && options.arena.is_none() {
            return Err("--anim-levels and --anim-jobs pose a fight's crowd: they need --arena".to_owned());
        }
        if options.spring_turns.is_some() && options.clip.is_none() && options.graph.is_none() {
            return Err("--spring-turns takes the character's springs in turns: it needs --clip or --graph"
                .to_owned());
        }
        if ik && options.clip.is_none() && options.graph.is_none() {
            return Err("--ik solves over a clip or a graph: it needs --clip or --graph".to_owned());
        }
        if ik_ground.is_some() && options.arena.is_some() {
            return Err("--ik-ground is the look-dev stage's test bed: the arena has its own".to_owned());
        }
        if !ik && (ik_ground.is_some() || ik_look.is_some()) {
            return Err("--ik-ground and --ik-look need --ik on".to_owned());
        }
        options.ik = ik
            .then(|| sapphire_stage::ik::IkOptions { ground: ik_ground.unwrap_or_default(), look: ik_look });
        if options.ragdoll_drop.is_some() {
            if options.arena.is_some()
                || options.look_dev.is_none()
                || (options.clip.is_none() && options.graph.is_none())
            {
                return Err(
                    "--ragdoll-drop drops the look-dev character: it needs --look-dev, and --clip or \
                            --graph (whose defeat falls, or whose heavy hit it holds powered)"
                        .to_owned(),
                );
            }
            let takes = [GraphScript::Defeat, GraphScript::Knockdown, GraphScript::HitBehind];
            if options.graph.is_some_and(|script| !takes.contains(&script)) {
                return Err(
                    "--ragdoll-drop under a graph drops its defeat or holds its heavy hit powered: it \
                            needs --graph defeat, knockdown or hit-behind"
                        .to_owned(),
                );
            }
            if options.ik.is_some() {
                return Err("--ragdoll-drop stands the character on its own bed: not with --ik on".to_owned());
            }
        }
        // A sequence plays (M6 W25), so its frames are a tick apart at the least; the tier's rate, once the stage is
        // known, may put them further ([`KeepEvery::frames`]).
        let step = capture_step.unwrap_or(u32::from(capture_every.is_some()));
        let frames = CaptureFrames { count: capture_frames.unwrap_or(1), step };
        let every = match capture_every {
            Some(ticks) if capture.is_some() && options.game.is_none() => {
                Some(plays_a_sequence(ticks, frames.count, capture_step, options.draw_every)?)
            }
            _ => None,
        };
        if usize::from(capture.is_some()) + usize::from(bench.is_some()) + usize::from(serve) > 1 {
            return Err(format!("{CAPTURE_FLAG}, {BENCH_FLAG} and {OFFSCREEN_FLAG} are exclusive"));
        }
        if options.time_limit.is_some() && (serve || sheet.is_some() || capture.is_some() || bench.is_some())
        {
            return Err(format!(
                "--seconds ends a window: {CAPTURE_FLAG}, {BENCH_FLAG}, {OFFSCREEN_FLAG} and {CONTACT_SHEET_FLAG} end \
                 by their own frames"
            ));
        }
        if options.frame_limit.is_some() && (sheet.is_some() || capture.is_some() || bench.is_some()) {
            return Err(format!(
                "--frames ends a window or {OFFSCREEN_FLAG}: {CAPTURE_FLAG}, {BENCH_FLAG} and {CONTACT_SHEET_FLAG} \
                 count their own"
            ));
        }
        if options.quit_on_stdin_eof && !serve {
            return Err(format!(
                "--quit-on-stdin-eof ends {OFFSCREEN_FLAG}'s serving: it needs {OFFSCREEN_FLAG}"
            ));
        }
        if options.combat_input && (serve || sheet.is_some() || capture.is_some() || bench.is_some()) {
            return Err("--combat-input binds a window's input: no one plays offscreen".to_owned());
        }
        let mode = match (capture, bench) {
            _ if serve => Some(OffscreenMode::Serve),
            _ if sheet.is_some() => sheet,
            (Some(path), _) => {
                let ticks = capture_ticks.unwrap_or(90);
                // A capture of a replay's end can't be checked until the replay is read.
                let at_replays_end = replay.is_some() && capture_ticks.is_none();
                if !at_replays_end && frames.first_tick(ticks).is_none() {
                    return Err(format!(
                        "--capture-frames {} --capture-step {} start before tick 0 for --capture-ticks {ticks}",
                        frames.count, frames.step
                    ));
                }
                Some(OffscreenMode::Capture { path, ticks, frames, every })
            }
            (None, Some(frames)) => Some(OffscreenMode::Bench { frames }),
            (None, None) => None,
        };
        let capturing = matches!(mode, Some(OffscreenMode::Capture { .. }));
        if fight && options.arena.is_none() {
            return Err("--fight fights in the arena: it needs --arena".to_owned());
        }
        if fight && (replay.is_some() || record.is_some() || scenario.is_some()) {
            return Err("--fight is a fight of its own: drop --replay, --record and --scenario".to_owned());
        }
        if options.game.is_some() && (!capturing || fight || replay.is_some() || record.is_some()) {
            return Err("--game draws the game's own runs with no window: it needs --capture, and no --fight, --replay or --record".to_owned());
        }
        if options.game.is_some() {
            // The game's own scene, a frame a tick, on the command line's quality settings (`--tier` and
            // the rest, which a golden pins): what else would change the scene or the capture can't reach
            // it, so it's refused rather than dropped.
            if let Some(flag) = given.iter().find(|flag| !GAME_FLAGS.contains(flag)) {
                return Err(format!(
                    "--game draws the game's own scene a frame a tick, which {flag} doesn't reach"
                ));
            }
        }
        if options.game_photo
            && let Some(OffscreenMode::Capture { ticks, .. }) = &mode
        {
            let lead = game_flow::capture::PHOTO_LEAD;
            if options.game == Some(GameStart::Title) || *ticks <= lead {
                return Err(format!(
                    "--game-photo needs an open fight {lead} frames before capture. Choose --game continue or new-game and more than {lead} --capture-ticks"
                ));
            }
        }
        if options.game == Some(GameStart::Continue) && options.progress.is_none() {
            return Err(
                "--game continue continues the save --progress names, and keeps none of its own".to_owned()
            );
        }
        if options.ui_screen.is_some() && options.display_text.is_some() {
            return Err(
                "--ui-game and --display-text each fill the interface's glyph pages: draw one of them"
                    .to_owned(),
            );
        }
        if options.ui_version.is_some() && options.game.is_none() && options.ui_screen.is_none() {
            return Err("--ui-version labels the title's version: it needs --ui-game or --game".to_owned());
        }
        if options.progress.is_some() && options.game.is_none() {
            return Err("--progress is the save the game's own show starts over: it needs --game".to_owned());
        }
        let game_flags = options.game_forward
            || options.game_photo
            || options.game_language.is_some()
            || options.game_draw_from > 0;
        if game_flags && options.game.is_none() {
            return Err(
                "--game-forward, --game-photo, --game-language and --game-draw-from play the game's own show: they \
                        need --game"
                    .to_owned(),
            );
        }
        if options.display != game_ui::hud::OffscreenDisplay::default()
            && options.game.is_none()
            && options.hud.is_none()
        {
            return Err(
                "--display-scale and --no-touch-controls draw the game's or the HUD's frame: they need \
                        --game or --hud"
                    .to_owned(),
            );
        }
        options.combat = match (replay, record, scenario, script) {
            (None, None, None, script) if fight => Some(CombatOption::Fight { script, party: options.party }),
            (None, None, None, None) => None,
            (Some(path), None, None, None) => {
                Some(CombatOption::Replay { path, to_end: capture_ticks.is_none() })
            }
            (None, Some(path), Some(scenario), script) => {
                Some(CombatOption::Record { path, scenario, script })
            }
            (Some(_), Some(_), ..) => return Err("--replay and --record are exclusive".to_owned()),
            (None, Some(_), None, _) => return Err("--record needs --scenario".to_owned()),
            _ => return Err("--scenario and --script need --record".to_owned()),
        };
        // The arena has colliders to draw with no fight.
        let arena_colliders =
            options.arena.is_some() && options.debug_draw == Some(DebugDraw::Views(CombatViews::COLLIDERS));
        if options.debug_draw.is_some_and(DebugDraw::needs_a_fight)
            && options.combat.is_none()
            && !arena_colliders
        {
            return Err("--debug-draw's views of a fight need --replay or --record".to_owned());
        }
        if options.zone_open && !options.zone_blocks {
            return Err(
                "--zone-open opens a --zone-blocks stage's zone about its blocks: it needs --zone-blocks"
                    .to_owned(),
            );
        }
        if options.zone_blocks
            && (options.arena.is_none()
                || !matches!(options.combat, Some(CombatOption::Replay { .. }))
                || mode.is_none())
        {
            return Err(
                "--zone-blocks stands a replay's zone in the arena, offscreen: it needs --arena, --replay and \
                 --capture, --bench or --offscreen"
                    .to_owned()
            );
        }
        // Only a capture, a bench or a contact sheet wears a look (M6 W19): a window wears none, and serve remakes
        // its renderer at a tier change, which puts the kind's own mesh back with no word.
        if options.look.is_some() && matches!(mode, None | Some(OffscreenMode::Serve)) {
            return Err(
                "--look wears a look for a capture, a bench or a contact sheet: it needs --capture, \
                        --bench or --contact-sheet"
                    .to_owned(),
            );
        }
        if options.party && options.combat.is_none() {
            return Err("--party needs --replay, --record or --fight: it draws a fight's party".to_owned());
        }
        if options.live_link_address.is_some()
            && matches!(options.live_link, Some(LiveLinkOption::Off | LiveLinkOption::Connect(_)))
        {
            return Err(
                "--live-link-address writes where live link listens: it needs a link that listens".to_owned()
            );
        }
        if options.live_link_address.is_some()
            && options.live_link.is_none()
            && mode.as_ref().is_some_and(|mode| !mode.listens_unasked())
        {
            return Err(
                "--live-link-address writes where live link listens, and a capture, a bench or a contact sheet listens \
                 only where --live-link says (--live-link listen=127.0.0.1:0 for a port of its own)"
                    .to_owned(),
            );
        }
        if options.cues && options.combat.is_none() {
            return Err("--cues needs --replay or --record: it fires a fight's cues".to_owned());
        }
        if options.decals.is_some() && !options.cues {
            return Err("--decals needs --cues: it says whether the cues' ground decals draw".to_owned());
        }
        if options.effects_heavy && !options.cues {
            return Err("--effects-heavy needs --cues: it lays the cues' effects on the fighters".to_owned());
        }
        if options.vfx_mesh_particles && !options.cues {
            return Err(
                "--vfx-mesh-particles needs --cues: it lays the cues' mesh particles on the fighters"
                    .to_owned(),
            );
        }
        if options.vfx_ribbons && !options.cues {
            return Err(
                "--vfx-ribbons needs --cues: it lays the cues' ribbons and beams on the fighters".to_owned()
            );
        }
        if options.strip_bands && !options.vfx_ribbons {
            return Err("--strip-bands needs --vfx-ribbons on: it bands the strips that lays".to_owned());
        }
        if options.vfx_lights.is_some() && !options.cues {
            return Err("--vfx-lights needs --cues: it lays the cues' lit effect on the fighters".to_owned());
        }
        if options.vfx_bends.is_some() && !options.cues {
            return Err(
                "--vfx-bends needs --cues: it lays the cues' bending effect on the fighters".to_owned()
            );
        }
        if options.effect_sheets && !options.cues {
            return Err(
                "--effect-sheets needs --cues: it lays painted sheets on the cues' effects".to_owned()
            );
        }
        if options.effect_terms && !options.effect_sheets {
            return Err("--effect-terms needs --effect-sheets on: it lays the terms on the placeholder map"
                .to_owned());
        }
        if options.distortion.is_some() && !options.cues && options.vfx.is_none() {
            return Err(
                "--distortion needs --cues or --vfx: it says whether their effects' bends draw".to_owned()
            );
        }
        if (options.cutins_off || options.cutins_full) && !options.cues {
            return Err("--cutins needs --cues: the cues play a fight's cut-ins".to_owned());
        }
        if options.cutin_library.is_some() && !options.cues {
            return Err("--cutin-library needs --cues: the cues play a fight's cut-ins".to_owned());
        }
        if options.cues && options.vfx.is_some() {
            return Err("--cues and --vfx are exclusive: both play the frame's effects".to_owned());
        }
        if options.cues && options.cue.is_some() {
            return Err("--cues and --cue are exclusive: both play the frame's sound".to_owned());
        }
        if options.bench_trace.is_some()
            && !(matches!(mode, Some(OffscreenMode::Bench { .. }))
                && (matches!(options.combat, Some(CombatOption::Replay { .. } | CombatOption::Fight { .. }))
                    || options.zone_walk.is_some()))
        {
            return Err(format!(
                "--bench-trace needs {BENCH_FLAG} of a fight or a walk: --replay, --fight with --script, or \
                 --zone-walk"
            ));
        }
        if options.reflection_reshow.is_some() && !matches!(mode, Some(OffscreenMode::Bench { .. })) {
            return Err(format!(
                "--reflection-reshow needs {BENCH_FLAG}: it shows probes again by the bench's frames"
            ));
        }
        if options.walk_camps && options.zone_walk.is_none() {
            return Err("--walk-camps needs --zone-walk, whose rail they stand along".to_owned());
        }
        if options.zone_walk.is_some() && options.zone.is_none() {
            return Err("--zone-walk needs --zone".to_owned());
        }
        if options.zone.is_some() && options.in_town() {
            return Err("--zone is a stage of its own: not with --look-dev or --arena".to_owned());
        }
        if options.zone.is_some() && mode.is_none() {
            return Err("--zone draws offscreen: with --capture, --bench or --offscreen".to_owned());
        }
        if options.trip_from.is_some()
            && (options.zone_walk.is_none()
                || options.draw_every.is_none()
                || !matches!(mode, Some(OffscreenMode::Bench { .. })))
        {
            return Err(format!(
                "--trip-from travels into --zone's zone in a counting walk: it needs {BENCH_FLAG} with --draw-every, \
                 --zone and --zone-walk"
            ));
        }
        if let Some(effect) = &options.effect {
            if effect.name.is_empty() {
                return Err(
                    "--effect-library and --effect-place say of --effect's effect: they need --effect"
                        .to_owned(),
                );
            }
            if options.look_dev.is_none() || mode.is_none() {
                return Err(
                    "--effect stands on the look-dev stage offscreen: it needs --look-dev and --capture, \
                     --bench or --offscreen"
                        .to_owned(),
                );
            }
            if options.vfx.is_some() || options.cues {
                return Err(
                    "--effect shows one effect in place of what plays: not with --vfx or --cues".to_owned()
                );
            }
        }
        let benching = matches!(mode, Some(OffscreenMode::Bench { .. }));
        let fight = matches!(options.combat, Some(CombatOption::Replay { .. } | CombatOption::Fight { .. }));
        let bench_of_a_load = benching && (fight || options.zone.is_some());
        if options.inventory_without.is_some() && !bench_of_a_load {
            return Err(format!(
                "--inventory-without needs {BENCH_FLAG} of a fight (--replay, or --fight with --script) or of a zone"
            ));
        }
        if options.bench_pace.is_some()
            && !(benching && !fight && options.zone_walk.is_some() && options.draw_every.is_some())
        {
            return Err(format!(
                "--bench-pace needs {BENCH_FLAG} of a counting walk: --zone-walk with --draw-every"
            ));
        }
        if options.bench_overlap && !(benching && options.draw_every.is_none() && !options.serial_passes) {
            return Err(format!(
                "--bench-overlap needs a timed {BENCH_FLAG}: not with --draw-every, which times nothing, or \
                 --serial-passes, which waits for the GPU after every pass"
            ));
        }
        if options.bench_ticks.is_some() && !(benching && fight && options.draw_every.is_none()) {
            return Err(format!(
                "--bench-ticks needs a timed {BENCH_FLAG} of a fight (--replay, or --fight with --script): its ticks \
                 are the fight's, and --draw-every reads no rows"
            ));
        }
        if options.bench_ticks.is_some() && options.bench_overlap {
            return Err("--bench-ticks doesn't go with --bench-overlap, whose reading takes the whole fight's queue, \
                        not the ticks'"
                .to_owned());
        }
        if options.draw_every.is_some() && !(capturing || serve || bench_of_a_load) {
            return Err(format!(
                "--draw-every needs {CAPTURE_FLAG}, {OFFSCREEN_FLAG}, or {BENCH_FLAG} of a fight (--replay, or \
                 --fight with --script) or of a zone"
            ));
        }
        let drawn_alone = matches!(mode, Some(OffscreenMode::Capture { .. } | OffscreenMode::Bench { .. }));
        match &options.combat {
            Some(CombatOption::Replay { .. }) if !drawn_alone => {
                return Err(format!("--replay needs {CAPTURE_FLAG} or {BENCH_FLAG}"));
            }
            Some(CombatOption::Record { script: Some(_), .. }) if mode.is_none() => {
                return Err(format!(
                    "--script needs {CAPTURE_FLAG}, {BENCH_FLAG} or {OFFSCREEN_FLAG}: the windowed app records \
                     who's playing"
                ));
            }
            Some(CombatOption::Record { script: None, .. }) if mode.is_some() => {
                return Err(
                    "--record needs --scenario and --script without a window: no one's there to play"
                        .to_owned(),
                );
            }
            Some(CombatOption::Fight { script: None, .. }) if mode.is_some() => {
                return Err("--fight needs --script without a window: no one's there to play".to_owned());
            }
            // The sandbox's own bindings would take the dodge and the heavy off a pad.
            // Someone's there to play it, or a script plays a phone's fight unattended (exit test 4), so
            // it's all on: the bars, the zones, the sparks and the sound. A recording in the arena is the
            // same fight, written down.
            Some(CombatOption::Fight { .. }) if mode.is_none() => options.play_in_a_window(),
            Some(CombatOption::Record { script: None, .. }) if options.arena.is_some() => {
                options.play_in_a_window();
            }
            _ => {}
        }
        if options.debug_cull_from.is_some() && !options.debug_view.is_some_and(DebugView::is_scale) {
            let names: Vec<&str> = DebugView::SCALE.iter().map(|view| view.name()).collect();
            return Err(format!(
                "--debug-cull-from needs --debug-view {}: only the scale views cull from a pose",
                names.join(", ")
            ));
        }
        if options.debug_cull_from.is_some() && mode.is_none() {
            return Err(format!("--debug-cull-from needs {CAPTURE_FLAG}, {BENCH_FLAG} or {OFFSCREEN_FLAG}"));
        }
        for (given, flag) in [
            (capture_ticks.is_some(), "--capture-ticks"),
            (capture_frames.is_some(), "--capture-frames"),
            (capture_step.is_some(), "--capture-step"),
            (capture_every.is_some(), "--capture-every"),
        ] {
            if given && !capturing {
                return Err(format!("{flag} needs {CAPTURE_FLAG}"));
            }
        }
        if !options.defeat_burst.is_empty() && (options.arena.is_none() || options.combat.is_none()) {
            return Err("--defeat-burst drops a fight's enemies: it needs --arena and a fight".to_owned());
        }
        if options.capture_through_trips
            && !matches!(options.combat, Some(CombatOption::Replay { to_end: false, .. }))
        {
            return Err(format!(
                "--capture-through-trips needs {CAPTURE_FLAG} of a --replay with --capture-ticks"
            ));
        }
        options.offscreen = match mode {
            Some(mode) => {
                let default_size = match mode {
                    OffscreenMode::ContactSheet { .. } => crate::contact_sheet::DEFAULT_CELL,
                    _ => (1920, 1080),
                };
                let (width, height) = size.unwrap_or(default_size);
                Some(Offscreen { mode, width, height })
            }
            None if size.is_some() => {
                return Err(format!("--size needs {CAPTURE_FLAG}, {BENCH_FLAG} or {OFFSCREEN_FLAG}"));
            }
            None => None,
        };
        if options.platform_smoke
            && (options.offscreen.is_some()
                || options.time_limit.is_some()
                || options.frame_limit.is_none_or(|n| n < 4))
        {
            return Err(
                "--platform-smoke needs a window and --frames of at least 4, without --seconds".into()
            );
        }
        Ok((options, unknown))
    }

    /// What a fight someone plays in a window takes without being asked: see where it's called.
    fn play_in_a_window(&mut self) {
        self.combat_input = true;
        self.cues = self.vfx.is_none() && self.cue.is_none();
        let live = HudOptions { mode: HudMode::Live, ..HudOptions::default() };
        self.hud.get_or_insert(live);
    }

    /// An error if a `--capture` or `--bench` run was given arguments it doesn't know. Scripts
    /// start these, so no argument of the OS's or SDL's is among them, and a misspelled pin would
    /// otherwise render another picture, which a golden bootstrapped from it would then hold
    /// forever (review DV-9). The windowed app and `--offscreen` only warn.
    pub fn refuse_unknown(&self, unknown: &[String]) -> Result<(), String> {
        let scripted = self.offscreen.as_ref().is_some_and(|offscreen| {
            matches!(
                offscreen.mode,
                OffscreenMode::Capture { .. }
                    | OffscreenMode::Bench { .. }
                    | OffscreenMode::ContactSheet { .. }
            )
        });
        if scripted && !unknown.is_empty() {
            return Err(format!(
                "{CAPTURE_FLAG} and {BENCH_FLAG} refuse arguments they don't know: {unknown:?}"
            ));
        }
        Ok(())
    }

    /// An error if the windowed app was given an offscreen mode. Every entry runs those as
    /// `OffscreenApp`: `main` by the process's arguments, and Android's `SDL_main` by the launching
    /// intent's (M3 Z2b). An entry that didn't would open a window that draws until stopped, and
    /// never take the capture or the bench it was asked for.
    pub fn refuse_offscreen(&self) -> Result<(), String> {
        if self.offscreen.is_some() {
            return Err(format!(
                "{CAPTURE_FLAG}, {BENCH_FLAG} and {OFFSCREEN_FLAG} run as the offscreen app, not the windowed one: \
                 this entry should have picked it"
            ));
        }
        Ok(())
    }

    /// Resolve relative input and output filenames under a phone's cache, where the app may
    /// read and write and `run-as` and `devicectl` can reach. Pack names and asset IDs stay as given.
    pub fn files_under(&mut self, dir: &Path) {
        let under = |path: &mut PathBuf| {
            if path.is_relative() {
                *path = dir.join(&*path);
            }
        };
        if let Some(CombatOption::Record { path, .. } | CombatOption::Replay { path, .. }) = &mut self.combat
        {
            under(path);
        }
        if let Some(Offscreen {
            mode: OffscreenMode::Capture { path, .. } | OffscreenMode::ContactSheet { path, .. },
            ..
        }) = &mut self.offscreen
        {
            under(path);
        }
        for path in [
            self.town_look.day.as_mut(),
            self.town_look.light_rigs.as_mut(),
            self.effect.as_mut().and_then(|effect| effect.library.as_mut()),
            self.progress.as_mut(),
            self.weather_plan.as_mut(),
            self.cutin_library.as_mut(),
            self.bench_trace.as_mut(),
            self.live_link_address.as_mut(),
        ]
        .into_iter()
        .flatten()
        .chain(&mut self.watch_documents)
        {
            under(path);
        }
    }
}

/// `--capture-every <ticks>` (M6 W25): a capture's frames kept as a sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeepEvery {
    /// One frame is kept every this many ticks.
    pub ticks: NonZeroU32,
    /// `--capture-step`, the ticks between its frames; `None` for the tier's own rate, known once the stage is.
    pub step: Option<NonZeroU32>,
}

impl KeepEvery {
    /// The frames the sequence plays, `count` of them: `--capture-step`'s ticks apart, or the ticks a frame takes at
    /// `rate`, the tier's frames a second (2 at Mobile-Low's 30). An error where frames that far apart keep none but
    /// the last, or don't land on the ticks to keep.
    pub fn frames(self, count: u32, rate: Option<NonZeroU32>) -> Result<CaptureFrames, String> {
        let (step, whose) = match self.step {
            Some(step) => (step.get(), "--capture-step's".to_owned()),
            None => {
                let rate = rate.map_or(sapphire_time::TICK_HZ, NonZeroU32::get);
                (crate::fight_bench::steps_a_frame(rate), format!("the tier's, at {rate} frames a second"))
            }
        };
        let every = self.ticks.get();
        if !every.is_multiple_of(step) {
            return Err(format!(
                "--capture-every {every} isn't a multiple of the ticks between frames, {step} ({whose}): no frame lands \
                 on some of the ticks it would keep"
            ));
        }
        if every > step.saturating_mul(count.saturating_sub(1)) {
            return Err(format!(
                "--capture-every {every} would keep the last frame alone: {count} frames, {step} ticks apart \
                 ({whose}), play fewer ticks than that. Give more --capture-frames"
            ));
        }
        Ok(CaptureFrames { count, step })
    }
}

/// What `--capture-every` asks of a capture of `count` frames, or an error saying why it can't keep a sequence of
/// them: it needs frames that play, every one of them drawn. What the tier's rate decides waits for the stage
/// ([`KeepEvery::frames`]).
fn plays_a_sequence(
    ticks: NonZeroU32,
    count: u32,
    step: Option<u32>,
    draw_every: Option<NonZeroU32>,
) -> Result<KeepEvery, String> {
    if count < 2 {
        let why =
            "--capture-every needs --capture-frames, at least 2, for how many frames the sequence plays";
        return Err(why.to_owned());
    }
    if step == Some(0) {
        return Err(
            "--capture-every plays the scene: not with --capture-step 0, which holds it still".to_owned()
        );
    }
    if draw_every.is_some() {
        return Err("--capture-every draws every frame, as a game does: not with --draw-every".to_owned());
    }
    let keep = KeepEvery { ticks, step: step.and_then(NonZeroU32::new) };
    if keep.step.is_some() {
        keep.frames(count, None)?;
    }
    Ok(keep)
}

/// `--late-fog-volumes`' draws: `all`, `off`, or each family named once by commas, `beams-dim` the beams dimmed alone.
fn late_fog_volumes(raw: &str) -> Option<LateFogVolumes> {
    match raw {
        "all" => return Some(LateFogVolumes::ALL),
        "off" => return Some(LateFogVolumes::OFF),
        _ => {}
    }
    let mut taken = LateFogVolumes::OFF;
    for family in raw.split(',') {
        let before = taken;
        match family {
            "effects" => taken.effects = true,
            "rain" => taken.precipitation = true,
            "beams" if taken.beams == BeamFogVolumes::Off => taken.beams = BeamFogVolumes::Full,
            "beams-dim" if taken.beams == BeamFogVolumes::Off => taken.beams = BeamFogVolumes::Dim,
            _ => return None,
        }
        if taken == before {
            return None;
        }
    }
    Some(taken)
}

/// `<first>-<last>`: a fight's ticks, both counted, the first no later than the last.
fn parse_ticks(raw: &str) -> Result<std::ops::RangeInclusive<u64>, String> {
    let invalid =
        || format!("--bench-ticks expects FIRST-LAST, a fight's ticks with FIRST at most LAST, got {raw:?}");
    let (first, last) = raw.split_once('-').ok_or_else(invalid)?;
    let tick = |raw: &str| raw.trim().parse::<u64>().map_err(|_| invalid());
    let (first, last) = (tick(first)?, tick(last)?);
    if first > last {
        return Err(invalid());
    }
    Ok(first..=last)
}

fn number<T: std::str::FromStr>(raw: &str, name: &str) -> Result<T, String> {
    raw.parse().map_err(|_| format!("{name} expects a number, got {raw:?}"))
}

/// A list of numbers, comma-separated: 64 at most, as a sheet's cells are.
fn number_list<T: std::str::FromStr>(raw: &str, name: &str) -> Result<Vec<T>, String> {
    let values: Vec<T> = raw.split(',').map(|value| number(value.trim(), name)).collect::<Result<_, _>>()?;
    if values.len() > 64 {
        return Err(format!("{name} expects 64 values at most, got {}", values.len()));
    }
    Ok(values)
}

/// `<left>,<top>,<right>,<bottom>` in points, none negative.
fn parse_insets(raw: &str) -> Result<Insets, String> {
    let invalid = || format!("--hud-insets expects LEFT,TOP,RIGHT,BOTTOM, none negative, got {raw:?}");
    let values: Vec<f32> =
        raw.split(',').map(|value| value.trim().parse().map_err(|_| invalid())).collect::<Result<_, _>>()?;
    let [left, top, right, bottom] = values[..] else { return Err(invalid()) };
    if ![left, top, right, bottom].iter().all(|value| value.is_finite() && *value >= 0.0) {
        return Err(invalid());
    }
    Ok(Insets { left, top, right, bottom })
}

/// `<r>,<g>,<b>,<share>`: a hue that isn't black and a share within 0 to 1.
fn parse_shade_hue(raw: &str) -> Result<CharacterShadeKey, String> {
    let invalid = || {
        format!(
            "--shade-hue expects R,G,B,SHARE, a hue that isn't black and a share within 0..=1, got {raw:?}"
        )
    };
    let values: Vec<f32> =
        raw.split(',').map(|value| value.trim().parse().map_err(|_| invalid())).collect::<Result<_, _>>()?;
    let [r, g, b, share] = values[..] else { return Err(invalid()) };
    let hue = [r, g, b];
    let color = hue.iter().all(|c| c.is_finite() && *c >= 0.0) && hue.iter().any(|c| *c > 0.0);
    if !color || !(0.0..=1.0).contains(&share) {
        return Err(invalid());
    }
    Ok(CharacterShadeKey { hue, share })
}

fn parse_view(raw: &str) -> Result<(f32, f32), String> {
    let invalid = || format!("--view expects YAW,PITCH in degrees, pitch within -85..=85, got {raw:?}");
    let (yaw, pitch) = raw.split_once(',').ok_or_else(invalid)?;
    let (yaw, pitch): (f32, f32) =
        (yaw.trim().parse().map_err(|_| invalid())?, pitch.trim().parse().map_err(|_| invalid())?);
    if !yaw.is_finite() || !(-85.0..=85.0).contains(&pitch) {
        return Err(invalid());
    }
    Ok((yaw, pitch))
}

/// `--debug-cull-from`'s `<x>,<y>,<z>,<yaw>,<pitch>`: a position in meters, then a yaw (0 looks along
/// −Z, positive turns toward +X) and a pitch (positive looks up, within ±89) in degrees (M5 X1).
fn parse_cull_pose(raw: &str) -> Result<CullPose, String> {
    let invalid = || {
        format!(
            "--debug-cull-from expects X,Y,Z,YAW,PITCH in meters and degrees, pitch within -89..=89, got {raw:?}"
        )
    };
    let values: Vec<f32> = raw
        .split(',')
        .map(|value| value.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| invalid())?;
    let [x, y, z, yaw, pitch] = values[..] else { return Err(invalid()) };
    if !values.iter().all(|value| value.is_finite()) || !(-89.0..=89.0).contains(&pitch) {
        return Err(invalid());
    }
    Ok(CullPose { position: Vec3::new(x, y, z), yaw: yaw.to_radians(), pitch: pitch.to_radians() })
}

/// `--strike`'s `<seconds>,<bearing>,<metres>` (M6 W8b): when on the world's clock, the bearing from -1 to 1, and the
/// distance from the camera, at least a metre.
fn parse_strike(raw: &str) -> Result<Strike, String> {
    let invalid = || format!("--strike expects <seconds>,<bearing -1 to 1>,<metres, 1 or more>, got {raw:?}");
    let numbers = raw
        .split(',')
        .map(|text| text.trim().parse::<f64>().map_err(|_| invalid()))
        .collect::<Result<Vec<_>, _>>()?;
    match numbers[..] {
        [at, bearing, distance]
            if at.is_finite()
                && at >= 0.0
                && (-1.0..=1.0).contains(&bearing)
                && distance >= 1.0
                && distance.is_finite() =>
        {
            Ok(Strike { at, bearing: bearing as f32, distance: distance as f32 })
        }
        _ => Err(invalid()),
    }
}

/// `--sea`'s value: `calm` (0), `storm` (1) or a share from 0 to 1.
fn parse_sea(raw: &str) -> Result<f32, String> {
    let share = match raw {
        "calm" => 0.0,
        "storm" => 1.0,
        share => {
            share.parse::<f32>().map_err(|_| format!("--sea expects calm, storm or 0 to 1, got {raw:?}"))?
        }
    };
    if !(0.0..=1.0).contains(&share) {
        return Err(format!("--sea expects calm, storm or 0 to 1, got {raw:?}"));
    }
    Ok(share)
}

/// `--weather-plan`'s plan (M6 Y9): the document at `path` and its states' document, from the plan's directory,
/// read and held to each other. A file that can't be read, or a plan that isn't valid, says which and why.
fn read_weather_plan(path: &Path) -> Result<WeatherSetup, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("--weather-plan {}: {error}", path.display()))?;
    let beside = path.parent().unwrap_or(Path::new(""));
    let states = |name: &str| {
        let states = beside.join(name);
        std::fs::read_to_string(&states).map_err(|error| format!("{}: {error}", states.display()))
    };
    WeatherSetup::read_alone(&text, states)
        .map_err(|error| format!("--weather-plan {}: {error}", path.display()))
}

/// `--weather`'s `<wetness>,<puddles>` (M5 L4) or all five accumulated shares, `<wetness>,<puddles>,<snow>,<sand>,<ice>`
/// (M6 Y8), each a share from 0 to 1, or `dry`.
fn parse_weather(raw: &str) -> Result<Weather, String> {
    let invalid = || {
        format!(
            "--weather expects <wetness>,<puddles>[,<snow>,<sand>,<ice>], each 0 to 1, or dry, got {raw:?}"
        )
    };
    if raw == "dry" {
        return Ok(Weather::DRY);
    }
    let shares = raw
        .split(',')
        .map(|text| match text.trim().parse::<f32>() {
            Ok(value) if (0.0..=1.0).contains(&value) => Ok(value),
            _ => Err(invalid()),
        })
        .collect::<Result<Vec<f32>, String>>()?;
    match shares[..] {
        [wetness, puddles] => Ok(Weather { wetness, puddles, ..Weather::DRY }),
        [wetness, puddles, snow, sand, ice] => Ok(Weather { wetness, puddles, snow, sand, ice }),
        _ => Err(invalid()),
    }
}

/// `--weather-state`'s states, by name (M6 W8a): `state` alone, or a transition `weight` of the way from `state`
/// to `to`.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherStateArg {
    pub state: String,
    pub to: Option<(String, f32)>,
}

impl WeatherStateArg {
    /// `<state>` or `<from>:<to>@<weight>`, the weight 0 to 1.
    fn parse(raw: &str) -> Result<Self, String> {
        let invalid =
            || format!("--weather-state expects <state> or <from>:<to>@<weight 0 to 1>, got {raw:?}");
        let Some((from, rest)) = raw.split_once(':') else {
            return if raw.is_empty() {
                Err(invalid())
            } else {
                Ok(Self { state: raw.to_owned(), to: None })
            };
        };
        let (to, weight) = rest.split_once('@').ok_or_else(invalid)?;
        let weight: f32 = weight.trim().parse().map_err(|_| invalid())?;
        if from.is_empty() || to.is_empty() || !(0.0..=1.0).contains(&weight) {
            return Err(invalid());
        }
        Ok(Self { state: from.to_owned(), to: Some((to.to_owned(), weight)) })
    }

    /// The blend it names among `document`'s states, or which name it hasn't.
    pub fn blend(&self, document: &WeatherDocument) -> Result<WeatherBlend, String> {
        let state = |name: &str| {
            document
                .state(name)
                .ok_or_else(|| format!("--weather-state: `{name}` isn't one of the weather's states"))
        };
        let from = state(&self.state)?;
        Ok(match &self.to {
            None => WeatherBlend::settled(from),
            Some((to, weight)) => WeatherBlend { from: Some(from), to: state(to)?, weight: *weight },
        })
    }
}

/// `--effect-scale`'s `<flashes>:<motion>`: flashes `normal` or `reduced`, as the player's setting has them
/// (M4 A3), and motion 0 to 1.
fn parse_effect_scale(raw: &str) -> Result<EffectScale, String> {
    let invalid = || format!("--effect-scale expects <normal|reduced>:<motion from 0 to 1>, got {raw}");
    let (flashes, motion) = raw.split_once(':').ok_or_else(invalid)?;
    let flash_swing = match flashes {
        "normal" => EffectScale::FULL.flash_swing,
        "reduced" => EffectScale::SAFE_FLASH_SWING,
        _ => return Err(invalid()),
    };
    let motion = motion.parse::<f32>().ok().filter(|share| (0.0..=1.0).contains(share));
    Ok(EffectScale { flash_swing, motion: motion.ok_or_else(invalid)? })
}

/// A number from 0 to 1, for `flag`.
fn unit(flag: &str, raw: &str) -> Result<f32, String> {
    raw.parse::<f32>()
        .ok()
        .filter(|value| (0.0..=1.0).contains(value))
        .ok_or_else(|| format!("{flag} expects a number from 0 to 1, got {raw:?}"))
}

/// `<strength>,<length>[,<r>,<g>,<b>]`: a day's shafts key's numbers, each in its range (M5 L13).
fn parse_shafts(raw: &str) -> Result<sapphire_render::LightShafts, String> {
    let invalid = || {
        format!(
            "--shafts-look expects STRENGTH,LENGTH[,R,G,B]: a strength above 0, a length above 0 and at most {} frame \
             heights, and a linear tint from 0, got {raw:?}",
            sapphire_render::MAX_SHAFT_LENGTH
        )
    };
    let values: Vec<f32> = raw
        .split(',')
        .map(|part| part.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| invalid())?;
    let (strength, length, tint) = match values[..] {
        [strength, length] => (strength, length, Vec3::ONE),
        [strength, length, r, g, b] => (strength, length, Vec3::new(r, g, b)),
        _ => return Err(invalid()),
    };
    let good = strength.is_finite()
        && strength > 0.0
        && length.is_finite()
        && length > 0.0
        && length <= sapphire_render::MAX_SHAFT_LENGTH
        && tint.is_finite()
        && tint.min_element() >= 0.0;
    if !good {
        return Err(invalid());
    }
    Ok(sapphire_render::LightShafts { strength, tint, length })
}

/// `<distance>,<sharp>,<near>,<far>,<blur>`: a focus key's numbers, each in its range.
fn parse_focus(raw: &str) -> Result<sapphire_render::Focus, String> {
    let invalid = || {
        format!(
            "--focus expects DISTANCE,SHARP,NEAR,FAR,BLUR: metres (a distance and growths above 0, a sharp range from \
             0) and the largest blur as a fraction of the picture's height, above 0 and at most {}, got {raw:?}",
            sapphire_render::MAX_FOCUS_BLUR
        )
    };
    let values: Vec<f32> = raw
        .split(',')
        .map(|part| part.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| invalid())?;
    let [distance, sharp, near, far, blur] = values[..] else { return Err(invalid()) };
    let positive = |value: f32| value.is_finite() && value > 0.0;
    let good = positive(distance)
        && sharp.is_finite()
        && sharp >= 0.0
        && positive(near)
        && positive(far)
        && positive(blur)
        && blur <= sapphire_render::MAX_FOCUS_BLUR;
    if !good {
        return Err(invalid());
    }
    Ok(sapphire_render::Focus { distance, sharp, near, far, blur })
}

/// `<preset>` or `<preset>@<seconds>`.
fn parse_post_effect(raw: &str) -> Result<(String, Option<f32>), String> {
    let invalid = || format!("--post-effect expects PRESET or PRESET@SECONDS, got {raw:?}");
    let (name, at) = match raw.split_once('@') {
        Some((name, seconds)) => {
            let seconds: f32 = seconds.parse().map_err(|_| invalid())?;
            if !(seconds.is_finite() && seconds >= 0.0) {
                return Err(invalid());
            }
            (name, Some(seconds))
        }
        None => (raw, None),
    };
    if name.is_empty() {
        return Err(invalid());
    }
    Ok((name.to_owned(), at))
}

fn parse_size(raw: &str) -> Result<(u32, u32), String> {
    let invalid = || format!("--size expects WIDTHxHEIGHT, got {raw:?}");
    let (width, height) = raw.split_once('x').ok_or_else(invalid)?;
    let (width, height) = (width.parse().map_err(|_| invalid())?, height.parse().map_err(|_| invalid())?);
    if width == 0 || height == 0 {
        return Err(invalid());
    }
    Ok((width, height))
}

/// Where `--game` starts: at the title, or past it as its new game or continue would.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameStart {
    Title,
    NewGame,
    Continue,
}

impl GameStart {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "title" => Ok(Self::Title),
            "new-game" => Ok(Self::NewGame),
            "continue" => Ok(Self::Continue),
            other => Err(format!("--game expects title, new-game or continue, got {other:?}")),
        }
    }

    /// What the title's chosen at once.
    #[must_use]
    pub const fn command(self) -> Option<FlowCommand> {
        match self {
            Self::Title => None,
            Self::NewGame => Some(FlowCommand::NewGame),
            Self::Continue => Some(FlowCommand::Continue),
        }
    }
}

/// A `--replay` path, `~/` read as the app's home (M6 X3): on an iPhone its data container, where the phone
/// session copies its replays, a path no one outside the app knows; elsewhere as written.
fn in_home(path: &str, home: Option<std::ffi::OsString>) -> PathBuf {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(path),
    }
}
/// `--field-vertex`'s value (M6 W28e): `shipped` (none of the halves), `lean` (the tiers'), or a comma list of the
/// halves on alone (`trail`, `runs`).
fn field_vertex(name: &str, value: &str) -> Result<FieldVertex, String> {
    match value {
        "shipped" => return Ok(FieldVertex::SHIPPED),
        "lean" => return Ok(FieldVertex::LEAN),
        _ => {}
    }
    let mut vertex = FieldVertex::SHIPPED;
    for half in value.split(',') {
        match half {
            "trail" => vertex.trail = true,
            "runs" => vertex.runs = true,
            other => {
                return Err(format!(
                    "{name} expects shipped, lean or a comma list of trail and runs, got {other:?}"
                ));
            }
        }
    }
    Ok(vertex)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<(Options, Vec<String>), String> {
        let args: Vec<String> =
            std::iter::once("sandbox").chain(args.iter().copied()).map(String::from).collect();
        Options::parse(&args)
    }

    #[test]
    fn the_public_capture_recipes_are_in_help_and_arguments() {
        let guide = include_str!("lib.rs");
        for flag in [
            "--look-dev",
            "--model",
            "--shafts-look",
            "--debug-cull-from",
            "--game",
            "--progress",
            "--game-forward",
            "--game-language",
        ] {
            assert!(USAGE.lines().any(|line| line.split_whitespace().next() == Some(flag)), "{flag}");
            assert!(guide.lines().any(|line| line.starts_with("//!") && line.contains(flag)), "{flag}");
        }
        let (run, unknown) =
            parse(&["--look-dev", "hero", "--frames", "600", "--debug-overlay=all"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(run.frame_limit, Some(600));
        assert_eq!(run.debug_overlay.as_deref(), Some("all"));
    }

    /// What live tuning follows comes from the flags: a fight needs the arena as well as a simulation, and
    /// `--no-hot-reload` reads no saved document.
    #[cfg(feature = "dev")]
    #[test]
    fn a_run_tells_live_tuning_what_it_holds() {
        let run = |args: &[&str]| {
            let (options, _) = parse(args).expect("good arguments");
            let run = options.tuned_run();
            (run.arena_fight, run.graph_show, run.cues, run.camera_director, run.reads_files)
        };
        assert_eq!(run(&["--arena", "--fight"]), (true, false, true, true, true));
        assert_eq!(run(&["--look-dev", "hero", "--graph", "walk"]), (false, true, false, false, true));
        assert_eq!(run(&["--look-dev", "hero"]), (false, false, false, false, true));
        assert_eq!(run(&["--arena"]), (false, false, false, true, true));
        assert_eq!(run(&["--no-hot-reload"]), (false, false, false, false, false));
        let cues = ["--offscreen", "--record", "a", "--scenario", "duel", "--script", "attempts", "--cues"];
        assert_eq!(run(&cues), (false, false, true, false, true));
    }

    /// Spec §5.15: a capture or a bench can't be asked to open an audio device.
    #[test]
    fn no_offscreen_run_takes_a_cue() {
        for mode in [&["--capture", "x.png"][..], &["--bench", "4"], &["--offscreen"]] {
            let args: Vec<&str> = mode.iter().copied().chain(["--cue", "hit"]).collect();
            let error = parse(&args).unwrap_err();
            assert!(error.contains("--cue") && error.contains(mode[0]), "{error}");
        }
    }

    /// `--look` (M6 W19) is worn only by a capture, a bench or a contact sheet: a window wears none, and
    /// `--offscreen`'s serve remakes its renderer at a tier change, which would put the kind's own mesh back with no
    /// word.
    #[test]
    fn a_look_is_worn_only_where_the_renderer_stays() {
        for mode in
            [&["--look-dev", "hero", "--capture", "x.png"][..], &["--look-dev", "hero", "--bench", "4"]]
        {
            let args: Vec<&str> = ["--look", "1"].into_iter().chain(mode.iter().copied()).collect();
            assert_eq!(parse(&args).unwrap().0.look, Some(1), "{mode:?}");
        }
        let sheet = parse(&["--contact-sheet", "Hit_A", "x.png", "--look", "1"]).unwrap().0;
        assert_eq!(sheet.look, Some(1), "a contact sheet");
        for refused in [
            &["--look-dev", "hero", "--look", "1"][..],
            &["--look-dev", "hero", "--look", "1", "--offscreen"],
        ] {
            let error = parse(refused).unwrap_err();
            assert!(error.contains("--look") && error.contains("--contact-sheet"), "{refused:?}: {error}");
        }
    }

    #[test]
    fn a_cue_is_asked_for_by_name() {
        let (options, unknown) = parse(&["--cue", "swing", "--cue-repeat", "1.5"]).unwrap();
        assert!(unknown.is_empty());
        let id = sapphire_stage::audio::named_cue("swing").unwrap();
        assert_eq!(options.cue, Some(CueOption { id, repeat: Some(1.5) }));
        assert_eq!(parse(&["--cue", "hit"]).unwrap().0.cue.and_then(|cue| cue.repeat), None);
        assert_eq!(parse(&[]).unwrap().0.cue, None, "no sound unless asked");

        assert!(parse(&["--cue", "nope"]).unwrap_err().contains("click, hit, swing"));
        assert!(parse(&["--cue-repeat", "1"]).unwrap_err().contains("needs --cue"));
        for bad in ["0", "-1", "inf", "NaN"] {
            let error = parse(&["--cue", "hit", "--cue-repeat", bad]).unwrap_err();
            assert!(error.contains("--cue-repeat"), "{error}");
        }
    }

    #[test]
    fn platform_smoke_requires_a_window_and_a_frame_limit() {
        let (options, unknown) = parse(&["--platform-smoke", "--frames", "1800"]).unwrap();
        assert!(options.platform_smoke && unknown.is_empty());
        assert!(parse(&["--platform-smoke"]).is_err());
        assert!(parse(&["--platform-smoke", "--frames", "3"]).is_err());
        assert!(parse(&["--platform-smoke", "--frames", "20", "--seconds", "1"]).is_err());
        assert!(parse(&["--platform-smoke", "--frames", "20", "--offscreen"]).is_err());
    }

    #[test]
    fn parses_known_options() {
        let (options, unknown) = parse(&["--frames", "120", "--msaa", "off", "--skinned"]).unwrap();
        assert_eq!(
            options,
            Options { frame_limit: Some(120), msaa: Some(Msaa::Off), skinned: true, ..Options::default() }
        );
        assert!(unknown.is_empty());
    }

    #[test]
    fn render_options_override_the_tier() {
        let mobile =
            RenderSettings { light_path: LightPath::PerObject, max_lights: 8, ..RenderSettings::default() };
        let (options, _) = parse(&["--lights", "--light-path", "clustered", "--msaa", "2"]).unwrap();
        assert!(options.lights);
        let settings = options.render_settings(mobile);
        assert_eq!((settings.light_path, settings.msaa), (LightPath::Clustered, Msaa::X2));
        assert_eq!((settings.max_lights, settings.bloom_levels), (8, 5), "the rest stay the tier's");

        let defaults = Options::default();
        assert!(!defaults.lights);
        assert_eq!(defaults.render_settings(mobile), mobile, "no overrides: the tier's settings");
        let (per_object, _) = parse(&["--light-path=per-object"]).unwrap();
        assert_eq!(per_object.render_settings(RenderSettings::default()).light_path, LightPath::PerObject);
        assert!(parse(&["--light-path", "deferred"]).is_err());
    }

    /// `--rain-on-water off` rings no water and breaks no whitecaps, and leaves the rest of the tier's water; `on`
    /// is the tier's (M6 H6). The `water:` field is where H2's and W4's own water flags land too, so this is what
    /// catches one of them dropped in a merge.
    #[cfg(feature = "dev")]
    #[test]
    fn rain_on_water_off_rings_no_water_and_breaks_no_whitecaps() {
        let tier = RenderSettings::default();
        assert!(
            tier.water.rain_rings > 0 && tier.water.whitecaps,
            "the default rings and breaks: {:?}",
            tier.water
        );
        let (off, _) = parse(&["--rain-on-water", "off"]).unwrap();
        let water = off.render_settings(tier).water;
        assert_eq!((water.rain_rings, water.whitecaps), (0, false));
        assert_eq!(WaterSettings { rain_rings: tier.water.rain_rings, whitecaps: true, ..water }, tier.water);
        let (on, _) = parse(&["--rain-on-water", "on"]).unwrap();
        assert_eq!(on.render_settings(tier).water, tier.water);
    }

    /// `--rain-meets-water off` lets the rain fall through the water and leaves the rest of the tier's precipitation;
    /// `on` is the tier's (M6 H6b).
    #[cfg(feature = "dev")]
    #[test]
    fn rain_meets_water_off_lets_the_rain_fall_through_the_water() {
        let tier = RenderSettings::default();
        assert!(tier.precipitation.water, "every tier ends drops at the water");
        let (off, _) = parse(&["--rain-meets-water", "off"]).unwrap();
        let precipitation = off.render_settings(tier).precipitation;
        assert!(!precipitation.water);
        assert_eq!(PrecipitationSettings { water: true, ..precipitation }, tier.precipitation);
        let (on, _) = parse(&["--rain-meets-water", "on"]).unwrap();
        assert_eq!(on.render_settings(tier).precipitation, tier.precipitation);
    }

    #[test]
    fn a_graph_plays_on_the_look_dev_character_alone() {
        assert_eq!(parse(&["--look-dev", "hero"]).unwrap().0.graph, None);
        let (options, _) = parse(&["--look-dev", "hero", "--graph", "cancel"]).unwrap();
        assert_eq!(options.graph, Some(GraphScript::Cancel));
        let error = parse(&["--graph", "cancel"]).unwrap_err();
        assert!(error.contains("--look-dev"), "{error}");
        let error = parse(&["--look-dev", "hero", "--graph", "dance"]).unwrap_err();
        assert!(error.contains("cancel") && error.contains("dance"), "{error}");
        let error = parse(&["--look-dev", "hero", "--graph", "run", "--clip", "strike"]).unwrap_err();
        assert!(error.contains("exclusive"), "{error}");
    }

    #[test]
    fn quality_options_are_the_players_settings() {
        let (options, _) =
            parse(&["--tier", "mobile-low", "--render-scale", "0.7", "--dynamic-resolution"]).unwrap();
        assert_eq!(
            options.quality_settings(),
            QualitySettings {
                tier: Some(TierId::MobileLow),
                render_scale: Some(0.7),
                dynamic_resolution: true,
                shadows: Switch::Auto,
                ambient_occlusion: OcclusionSetting::Auto,
                adaptation: Switch::Auto,
                glare: Switch::Auto,
                shed: OptionalPasses::NONE,
                ceiling: None,
            }
        );
        let (shedding, _) = parse(&["--shed", "cirrus", "--shed=bloom-level"]).unwrap();
        assert_eq!(
            shedding.quality_settings().shed,
            [OptionalPass::Cirrus, OptionalPass::BloomLevel].into_iter().collect()
        );
        assert!(parse(&["--shed", "fog"]).unwrap_err().contains("sky-face-rate"));
        let (pinned, _) = parse(&["--ao", "off"]).unwrap();
        assert_eq!(pinned.quality_settings().ambient_occlusion, OcclusionSetting::Off, "a real setting");
        assert_eq!(parse(&["--ao=capsule"]).unwrap().0.ambient_occlusion, Some(OcclusionSetting::Capsules));
        assert_eq!(parse(&["--ao", "full"]).unwrap().0.ambient_occlusion, Some(OcclusionSetting::Full));
        assert!(parse(&["--ao", "ssao"]).is_err());
        let (off, _) = parse(&["--shadows", "off"]).unwrap();
        assert_eq!(off.quality_settings().shadows, Switch::Off, "a real quality setting");
        assert_eq!(parse(&["--shadows=on"]).unwrap().0.shadows, Some(Switch::On));
        assert!(parse(&["--shadows", "soft"]).is_err());
        let (staged, _) = parse(&["--stage", "pillar"]).unwrap();
        assert_eq!(staged.stage, Some(StudioLayout::Pillar));
        assert!(parse(&["--stage", "arena"]).is_err());
        assert_eq!(Options::default().quality_settings(), QualitySettings::default());
        assert_eq!(parse(&["--tier=Desktop-High"]).unwrap().0.tier, Some(TierId::DesktopHigh));
        assert!(parse(&["--tier", "ultra"]).unwrap_err().contains("desktop-high"));
        assert!(parse(&["--render-scale", "0.2"]).is_err(), "below the minimum");
        assert!(parse(&["--render-scale", "1.5"]).is_err());
        assert!(parse(&["--render-scale", "NaN"]).is_err());
    }

    #[test]
    fn a_contact_sheet_names_its_clip_and_pins_what_it_implies() {
        let (options, _) = parse(&["--contact-sheet", "Hit_A", "sheet.png"]).unwrap();
        assert_eq!(options.clip, Some(lookdev::ClipName::parse("Hit_A")));
        assert_eq!(options.look_dev, Some(Shot::Hero));
        assert_eq!(options.aa, Some(Antialiasing::Msaa), "a cell has no history for temporal AA");
        assert!(options.fog_off);
        assert_eq!(options.time_of_day, Some(12.0));
        let offscreen = options.offscreen.expect("a mode of its own");
        assert_eq!((offscreen.width, offscreen.height), crate::contact_sheet::DEFAULT_CELL);
        let OffscreenMode::ContactSheet { path, cells, .. } = offscreen.mode else { panic!("a sheet") };
        assert_eq!((path, cells), (PathBuf::from("sheet.png"), crate::contact_sheet::DEFAULT_CELLS));

        // A camera past any use refuses, and says what it takes.
        let sheet_at =
            |zoom: &str| parse(&["--contact-sheet", "idle", "sheet.png", "--zoom", zoom]).map(drop);
        assert!(sheet_at("1.6").is_ok() && sheet_at("0.01").is_ok() && sheet_at("1000").is_ok());
        for zoom in ["1e30", "1000.5", "0.009"] {
            let refused = sheet_at(zoom).expect_err("past any use");
            assert!(refused.contains("--zoom expects 0.01 to 1000"), "{refused}");
        }
        // Only a sheet's: an orbit camera's zoom has its own limits.
        assert!(parse(&["--zoom", "1e30"]).is_ok());

        // Told otherwise, it does as it's told.
        let (options, _) = parse(&[
            "--contact-sheet",
            "idle",
            "sheet.png",
            "--sheet-cells",
            "3",
            "--size",
            "400x500",
            "--time-of-day",
            "18",
            "--aa",
            "taa",
        ])
        .unwrap();
        assert_eq!((options.time_of_day, options.aa), (Some(18.0), Some(Antialiasing::Taa)));
        let offscreen = options.offscreen.expect("a mode of its own");
        assert_eq!((offscreen.width, offscreen.height), (400, 500));
        assert!(matches!(offscreen.mode, OffscreenMode::ContactSheet { cells: 3, .. }));

        // Ticks and views by name, for reading one part of a move.
        let (options, _) = parse(&[
            "--contact-sheet",
            "idle",
            "sheet.png",
            "--sheet-ticks",
            "0, 7,9",
            "--sheet-views",
            "205,90",
        ])
        .unwrap();
        let mode = options.offscreen.expect("a mode of its own").mode;
        let OffscreenMode::ContactSheet { ticks, yaws, .. } = mode else { panic!("a sheet") };
        assert_eq!((ticks, yaws), (vec![0, 7, 9], vec![205, 90]));
        assert!(parse(&["--sheet-ticks", "3"]).unwrap_err().contains("--contact-sheet"));
        assert!(parse(&["--sheet-views", "3"]).unwrap_err().contains("--contact-sheet"));

        // Any clip by its ID. A name isn't looked for until the packs are mounted (`ClipName::resolve`).
        let id = "15af86bb-67b3-4208-bc54-1618aabf450b";
        assert!(parse(&["--contact-sheet", id, "sheet.png"]).is_ok());

        let refused = |args: &[&str], says: &str| {
            let error = parse(args).unwrap_err();
            assert!(error.contains(says), "{args:?}: {error}");
        };
        let sheet = ["--contact-sheet", "Hit_A", "a.png"];
        let record = ["--record=out.sreplay", "--scenario=duel", "--script=attempts"];
        refused(&[sheet, record].concat(), "--record");
        refused(&[record, sheet].concat(), "--record");
        assert!(parse(&[&record[..], &["--capture", "shot.png"]].concat()).is_ok());
        refused(&["--contact-sheet", "Hit_A"], "--contact-sheet");
        refused(&["--contact-sheet", "Hit_A", "a.png", "--capture", "b.png"], "--capture");
        refused(&["--contact-sheet", "Hit_A", "a.png", "--look-dev", "hero"], "--look-dev");
        refused(&["--contact-sheet", "Hit_A", "a.png", "--sheet-cells", "0"], "--sheet-cells");
        refused(&["--sheet-cells", "4"], "--contact-sheet");
        refused(&["--clip", "other", "--contact-sheet", "Hit_A", "a.png"], "--clip");
        refused(&["--contact-sheet", "Hit_A", "a.png", "--clip", "other"], "--clip");
        let sheet =
            parse(&["--sheet-cells", "4", "--contact-sheet=idle", "a.png", "--sheet-cells=3"]).unwrap().0;
        assert!(matches!(sheet.offscreen.unwrap().mode, OffscreenMode::ContactSheet { cells: 3, .. }));

        let (options, unknown) = parse(&["--contact-sheet", "Hit_A", "a.png", "--zoon", "2"]).unwrap();
        assert!(options.refuse_unknown(&unknown).is_err(), "a script's typo draws no other picture");
        assert!(is_offscreen_flag("--contact-sheet"), "never opens the window");
    }

    #[test]
    fn time_of_day_options_set_the_hour_and_the_cycle() {
        let (options, _) = parse(&["--time-of-day", "18.5", "--day-length=1440"]).unwrap();
        assert_eq!((options.time_of_day, options.day_length), (Some(18.5), Some(1440.0)));
        assert_eq!(parse(&[]).unwrap().0.time_of_day, None);
        assert!(parse(&["--time-of-day", "24"]).is_err());
        assert!(parse(&["--time-of-day", "-1"]).is_err());
        assert!(parse(&["--time-of-day", "noon"]).is_err());
        assert!(parse(&["--day-length", "0"]).is_err());
        assert!(parse(&["--day-length", "inf"]).is_err());
    }

    #[test]
    fn the_character_rig_takes_a_preset_name() {
        assert_eq!(
            parse(&["--character-rig", "portrait"]).unwrap().0.character_rig.as_deref(),
            Some("portrait")
        );
        assert_eq!(
            parse(&["--character-rig=gameplay"]).unwrap().0.character_rig.as_deref(),
            Some("gameplay")
        );
        assert_eq!(parse(&[]).unwrap().0.character_rig, None);
        assert!(parse(&["--character-rig"]).is_err(), "needs a name");
    }

    /// A town's look from documents needs the town, and names a document it can't read (M6 T15a).
    #[test]
    fn day_and_light_rigs_files_are_the_towns() {
        assert!(parse(&["--day", "a_day.ron"]).is_err(), "no --look-dev");
        let (options, _) = parse(&["--look-dev", "hero", "--day", "no/such_day.ron"]).expect("flags");
        #[cfg(feature = "dev")]
        {
            assert_eq!(crate::reload::day_source(&options), Path::new("no/such_day.ron"));
            let (options, _) = parse(&["--look-dev", "hero", "--light-rigs", "x/mine.ron"]).unwrap();
            assert_eq!(crate::reload::light_rigs_source(&options), Path::new("x/mine.ron"));
        }
        let error = options.town_look.read().expect_err("no such file");
        assert!(error.contains("--day no/such_day.ron"), "{error}");
    }

    /// An effect still at a time is the look-dev stage's, offscreen, by name and seconds, from the shipped library or
    /// another, on the ground or at a hit (M6 T14).
    #[test]
    fn an_effect_is_named_at_a_time_on_the_look_dev_stage() {
        use sapphire_stage::vfx::EffectPlace;
        let flags = |extra: &[&str]| {
            let mut args = vec!["--look-dev", "hero", "--capture", "a.png"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let (options, _) = flags(&["--effect", "hit_spark@0.25", "--effect-place", "hit"]).expect("flags");
        let effect = options.effect.expect("an effect");
        assert_eq!((effect.name.as_str(), effect.ticks, effect.place), ("hit_spark", 15, EffectPlace::Hit));
        let shown = effect.read().expect("the shipped library has it");
        assert_eq!((shown.effect.as_str(), shown.ticks), ("hit_spark", 15));
        let (options, _) = flags(&["--effect", "nothing@1"]).expect("flags");
        assert!(options.effect.expect("an effect").read().unwrap_err().contains("no such effect"));
        let (options, _) =
            flags(&["--effect", "dust_puff@1", "--effect-library", "no/such.effects.ron"]).unwrap();
        assert!(options.effect.expect("an effect").read().unwrap_err().contains("--effect-library no/such"));
        assert_eq!(flags(&[]).unwrap().0.effect, None);
        for wrong in ["hit_spark", "@1", "hit_spark@-1", "hit_spark@soon", "hit_spark@61"] {
            assert!(flags(&["--effect", wrong]).is_err(), "{wrong}");
        }
        assert!(flags(&["--effect-place", "hit"]).unwrap_err().contains("need --effect"));
        assert!(flags(&["--effect", "hit_spark@0", "--effect-place", "sky"]).is_err());
        assert!(flags(&["--effect", "hit_spark@0", "--vfx", "dust"]).unwrap_err().contains("--vfx"));
        assert!(parse(&["--look-dev", "hero", "--effect", "hit_spark@0"]).unwrap_err().contains("offscreen"));
        assert!(
            parse(&["--capture", "a.png", "--effect", "hit_spark@0"]).unwrap_err().contains("--look-dev")
        );
    }

    /// A ragdoll drop is the look-dev character's, over a clip, on its own bed (M6 A10).
    #[test]
    fn a_ragdoll_drop_takes_a_bed_and_needs_the_look_dev_clip() {
        use sapphire_stage::ragdolls::RagdollBed;
        let drop = |bed: &str| parse(&["--look-dev", "hero", "--clip", "idle", "--ragdoll-drop", bed]);
        for bed in RagdollBed::ALL {
            assert_eq!(drop(bed.name()).unwrap().0.ragdoll_drop, Some(bed));
        }
        assert!(drop("roof").unwrap_err().contains("floor, step, wall"));
        assert_eq!(parse(&["--look-dev", "hero", "--clip", "idle"]).unwrap().0.ragdoll_drop, None);
        assert!(parse(&["--look-dev", "hero", "--ragdoll-drop", "floor"]).unwrap_err().contains("--clip"));
        assert!(
            parse(&["--arena", "--clip", "idle", "--ragdoll-drop", "floor"])
                .unwrap_err()
                .contains("--look-dev")
        );
        let with_ik = ["--look-dev", "hero", "--clip", "idle", "--ik", "on", "--ragdoll-drop", "step"];
        assert!(parse(&with_ik).unwrap_err().contains("--ik on"));
        // A graph's defeat falls (M6 A11).
        let graph = ["--look-dev", "down", "--graph", "defeat", "--ragdoll-drop", "floor"];
        assert_eq!(parse(&graph).unwrap().0.ragdoll_drop, Some(RagdollBed::Floor));
        // A heavy hit's reaction is held powered on it (M6 A12).
        let knockdown = ["--look-dev", "down", "--graph", "knockdown", "--ragdoll-drop", "floor"];
        assert_eq!(parse(&knockdown).unwrap().0.ragdoll_drop, Some(RagdollBed::Floor));
        // Only the defeat script defeats the character and only the hits' scripts strike it, so another would
        // never drop.
        let walk = ["--look-dev", "down", "--graph", "walk", "--ragdoll-drop", "floor"];
        assert!(parse(&walk).unwrap_err().contains("--graph defeat, knockdown or hit-behind"));
    }

    /// A burst of defeats drops a fight's enemies, in `dev` builds (M6 A11).
    #[test]
    fn a_defeat_burst_needs_a_fight_in_the_arena() {
        let burst = ["--bench", "1", "--arena", "--replay", "a", "--defeat-burst", "400"];
        if cfg!(feature = "dev") {
            assert_eq!(parse(&burst).unwrap().0.defeat_burst, [400]);
            let twice = ["--bench", "1", "--arena", "--replay", "a", "--defeat-burst", "400,900"];
            assert_eq!(parse(&twice).unwrap().0.defeat_burst, [400, 900]);
            let alone = parse(&["--look-dev", "hero", "--defeat-burst", "400"]).unwrap_err();
            assert!(alone.contains("--arena and a fight"), "{alone}");
        } else {
            assert!(parse(&burst).unwrap_err().contains("dev"));
        }
    }

    /// Powered reactions are on, and a `dev` build turns them off (M6 A12).
    #[test]
    fn powered_reactions_are_on_and_a_dev_build_turns_them_off() {
        assert!(!parse(&["--bench", "1", "--arena"]).unwrap().0.powered_reactions_off);
        let off = ["--bench", "1", "--arena", "--powered-reactions", "off"];
        if cfg!(feature = "dev") {
            assert!(parse(&off).unwrap().0.powered_reactions_off);
            let on = ["--bench", "1", "--arena", "--powered-reactions", "on"];
            assert!(!parse(&on).unwrap().0.powered_reactions_off);
            let bad = parse(&["--bench", "1", "--powered-reactions", "maybe"]).unwrap_err();
            assert!(bad.contains("on or off"), "{bad}");
        } else {
            assert!(parse(&off).unwrap_err().contains("dev"));
        }
    }

    #[test]
    fn look_dev_takes_a_shot_and_its_own_character() {
        let (options, _) = parse(&["--look-dev", "hero"]).unwrap();
        assert_eq!(options.look_dev, Some(Shot::Hero));
        assert_eq!(options.character(), game_combat::playable::KIND);
        assert!(options.keeps_character_mesh());
        assert_eq!(parse(&["--look-dev=wide"]).unwrap().0.look_dev, Some(Shot::Wide));
        assert_eq!(parse(&["--look-dev", "face"]).unwrap().0.look_dev, Some(Shot::Face));
        assert_eq!(parse(&["--look-dev", "enemy"]).unwrap().0.look_dev, Some(Shot::Enemy));
        assert!(parse(&["--look-dev", "close"]).unwrap_err().contains("wide, hero, sky"));
        assert_eq!(parse(&["--look-dev", "hero"]).unwrap().0.clip, None);
        assert_eq!(
            parse(&["--look-dev", "hero", "--clip", "strike"]).unwrap().0.clip,
            Some(lookdev::ClipName::parse("strike"))
        );
        assert!(parse(&["--clip", "strike"]).unwrap_err().contains("--look-dev"));
        assert_eq!(
            parse(&["--arena", "--clip", "idle"]).unwrap().0.clip,
            Some(lookdev::ClipName::parse("idle"))
        );
        let solving = ["--look-dev", "hero", "--clip", "strike", "--ik", "on"];
        assert_eq!(parse(&solving).unwrap().0.ik, Some(sapphire_stage::ik::IkOptions::default()));
        assert_eq!(parse(&["--look-dev", "hero", "--clip", "strike", "--ik", "off"]).unwrap().0.ik, None);
        assert_eq!(parse(&["--look-dev", "hero", "--clip", "strike"]).unwrap().0.ik, None, "off by default");
        let on_a_slope = [
            "--look-dev",
            "hero",
            "--clip",
            "strike",
            "--ik",
            "on",
            "--ik-ground",
            "slope",
            "--ik-look",
            "1,1.5,2",
        ];
        assert_eq!(
            parse(&on_a_slope).unwrap().0.ik,
            Some(sapphire_stage::ik::IkOptions {
                ground: sapphire_stage::ik::IkGround::Slope,
                look: Some(sapphire_stage::ik::IkLook::Point(Vec3::new(1.0, 1.5, 2.0))),
            })
        );
        assert!(parse(&["--look-dev", "hero", "--ik", "on"]).unwrap_err().contains("--clip"));
        // Over a graph, as over a clip.
        let on_a_graph = ["--look-dev", "hero", "--graph", "walk", "--ik", "on"];
        assert_eq!(parse(&on_a_graph).unwrap().0.ik, Some(sapphire_stage::ik::IkOptions::default()));
        // On the arena's own colliders, which have no test bed to choose.
        let in_the_arena = ["--arena", "--clip", "idle", "--ik", "on"];
        assert_eq!(parse(&in_the_arena).unwrap().0.ik, Some(sapphire_stage::ik::IkOptions::default()));
        assert!(
            parse(&["--arena", "--clip", "idle", "--ik", "on", "--ik-ground", "step"])
                .unwrap_err()
                .contains("the arena has its own")
        );
        assert!(parse(&["--arena", "--ik", "on"]).unwrap_err().contains("--clip"));
        assert!(parse(&["--look-dev", "hero", "--clip", "strike", "--ik", "maybe"]).is_err());
        assert!(
            parse(&["--look-dev", "hero", "--clip", "strike", "--ik-ground", "step"])
                .unwrap_err()
                .contains("--ik on")
        );
        assert!(
            parse(&["--look-dev", "hero", "--clip", "strike", "--ik", "on", "--ik-ground", "hill"]).is_err()
        );
        assert!(
            parse(&["--look-dev", "hero", "--clip", "strike", "--ik", "on", "--ik-look", "1,2"]).is_err()
        );
        let orbit = ["--look-dev", "hero", "--clip", "strike", "--ik", "on", "--ik-look", "orbit"];
        assert_eq!(
            parse(&orbit).unwrap().0.ik.and_then(|ik| ik.look),
            Some(sapphire_stage::ik::IkLook::Orbit)
        );
        let in_place = ["--look-dev", "hero", "--clip", "strike", "--clip-in-place"];
        assert!(parse(&in_place).unwrap().0.clip_in_place);
        assert!(parse(&["--look-dev", "hero", "--clip-in-place"]).unwrap_err().contains("--clip"));
        // The held character's face (M5 C5).
        let face = |args: &[&str]| parse(args).map(|(options, ..)| options.face);
        let happy = face(&["--look-dev", "face", "--face", "happy"]).unwrap().unwrap();
        assert_eq!((happy.expression, happy.mouth.visemes), (Some((ExpressionPreset::Happy, 1.0)), [0.0; 5]));
        let speaking =
            face(&["--look-dev", "face", "--face", "sad:0.5", "--face-mouth", "0.8"]).unwrap().unwrap();
        assert_eq!(
            (speaking.expression, speaking.mouth.visemes[0]),
            (Some((ExpressionPreset::Sad, 0.5)), 0.8)
        );
        assert_eq!(face(&["--look-dev", "face", "--face-mouth", "1"]).unwrap().unwrap().expression, None);
        // A voice line's mouth at a moment (M6 A24), read once the content is up.
        let line = "868d5969-ea82-4ac9-836e-8a63a5daef19";
        let said = face(&["--look-dev", "face", "--face-said", &format!("{line}@350")]).unwrap().unwrap();
        let at = lookdev::SaidAt { sound: line.parse().unwrap(), at_ms: 350 };
        assert_eq!((said.said, said.mouth.visemes), (Some(at), [0.0; 5]));
        for (value, why) in
            [("350", "<milliseconds>"), (&format!("{line}@soon")[..], "<milliseconds>"), ("x@350", "<voice")]
        {
            assert!(
                face(&["--look-dev", "face", "--face-said", value]).unwrap_err().contains(why),
                "{value}"
            );
        }
        let both = ["--look-dev", "face", "--face-mouth", "1", "--face-said", &format!("{line}@350")];
        assert!(face(&both).unwrap_err().contains("give one"));
        assert!(face(&["--face-said", &format!("{line}@350")]).unwrap_err().contains("--look-dev"));
        // A preset as a face curve drives it (M6 A23), beside a key's.
        let curve = ["--look-dev", "face", "--face", "sad:0.5", "--face-curve", "happy:0.75"];
        let curve = face(&curve).unwrap().unwrap();
        assert_eq!(
            (curve.expression, curve.curve),
            (Some((ExpressionPreset::Sad, 0.5)), Some((ExpressionPreset::Happy, 0.75)))
        );
        assert!(
            face(&["--look-dev", "face", "--face-curve", "grin"])
                .unwrap_err()
                .contains("--face-curve expects")
        );
        assert!(face(&["--face-curve", "happy"]).unwrap_err().contains("--look-dev"));
        // A custom expression of the rig's, by name, as a face curve drives it (M6 A21).
        let custom = face(&["--look-dev", "face", "--face-custom", "starEyes"]).unwrap().unwrap();
        assert_eq!(custom.custom, Some((Name::new("starEyes"), 1.0)));
        let blush = face(&["--look-dev", "face", "--face-custom", "blush:0.5"]).unwrap().unwrap();
        assert_eq!(blush.custom, Some((Name::new("blush"), 0.5)));
        assert!(face(&["--look-dev", "face", "--face-custom", ":1"]).unwrap_err().contains("--face-custom"));
        assert!(face(&["--face-custom", "blush"]).unwrap_err().contains("--look-dev"));
        assert!(face(&["--look-dev", "face", "--face", "grin"]).unwrap_err().contains("happy"));
        assert!(face(&["--look-dev", "face", "--face", "happy:2"]).unwrap_err().contains("0 to 1"));
        assert!(face(&["--face", "happy"]).unwrap_err().contains("--look-dev"));
        assert!(face(&["--look-dev", "hero", "--clip", "strike", "--face", "happy"]).is_err());
        // A model, by asset IDs, on the look-dev stage only.
        let model = "41e229ad-28a3-41f9-aeb8-ba214e06be6a:0853fc78-9a5d-4f9d-bcfe-1c8a485a0db4@12";
        let parsed = parse(&["--look-dev", "enemy", "--model", model]).unwrap().0.model.unwrap();
        assert_eq!((parsed.clip.is_some(), parsed.tick, parsed.face), (true, 12, None));
        let parsed =
            parse(&["--look-dev", "enemy", "--model", &format!("{model}+aa")]).unwrap().0.model.unwrap();
        assert_eq!(parsed.face, Some(ExpressionPreset::Aa));
        assert!(parse(&["--model", model]).unwrap_err().contains("--look-dev"));
        assert!(parse(&["--look-dev", "enemy", "--model", "lancer"]).unwrap_err().contains("--model"));
        // The sword: where a scene asks, and on the shot made for reading moves.
        assert!(!parse(&["--look-dev", "hero"]).unwrap().0.blade());
        assert!(parse(&["--look-dev", "body"]).unwrap().0.blade());
        assert!(!parse(&["--look-dev", "body", "--blade", "off"]).unwrap().0.blade());
        assert!(parse(&["--look-dev", "hero", "--blade", "on"]).unwrap().0.blade());
        assert!(!parse(&["--arena"]).unwrap().0.blade());
        assert!(parse(&["--arena", "--fight"]).unwrap().0.blade(), "whoever fights has one");
        assert!(!parse(&["--arena", "--fight", "--blade", "off"]).unwrap().0.blade());
        assert!(parse(&["--arena", "--blade", "on"]).unwrap().0.blade());
        assert!(parse(&["--blade", "on"]).unwrap_err().contains("--look-dev"));
        assert!(parse(&["--look-dev", "hero", "--blade", "maybe"]).unwrap_err().contains("on or off"));
        let springs = ["--look-dev", "hero", "--clip", "strike", "--springs", "off"];
        assert_eq!(parse(&springs).unwrap().0.springs, Some(false));
        assert_eq!(parse(&["--look-dev", "hero", "--clip", "strike"]).unwrap().0.springs, None);
        assert!(parse(&["--look-dev", "hero", "--springs", "on"]).unwrap_err().contains("--clip"));
        let floor = ["--look-dev", "down", "--graph", "defeat", "--spring-floor", "off"];
        assert_eq!(parse(&floor).unwrap().0.spring_floor, Some(false));
        assert_eq!(parse(&["--look-dev", "down", "--graph", "defeat"]).unwrap().0.spring_floor, None);
        assert!(parse(&["--look-dev", "hero", "--spring-floor", "on"]).unwrap_err().contains("--graph"));
        let calm = ["--arena", "--wind", "3.5", "--spring-wind", "off"];
        assert_eq!(parse(&calm).unwrap().0.spring_wind, Some(false));
        assert_eq!(parse(&["--look-dev", "hero", "--clip", "idle"]).unwrap().0.spring_wind, None);
        assert!(parse(&["--look-dev", "hero", "--spring-wind", "on"]).unwrap_err().contains("--arena"));
        assert!(parse(&["--arena", "--spring-wind", "gusty"]).unwrap_err().contains("on or off"));
        let crowd = ["--arena", "--anim-levels", "off", "--anim-jobs", "on"];
        let crowd = parse(&crowd).unwrap().0;
        assert_eq!((crowd.anim_levels, crowd.anim_jobs), (Some(false), Some(true)));
        assert!(parse(&["--look-dev", "hero", "--anim-jobs", "off"]).unwrap_err().contains("--arena"));
        assert!(parse(&["--arena", "--anim-levels", "half"]).unwrap_err().contains("on or off"));
        assert_eq!(
            parse(&["--zone", "proving_hub", "--capture", "x.png", "--ambient", "off"]).unwrap().0.ambient,
            Some(false)
        );
        assert_eq!(parse(&["--zone", "proving_hub", "--capture", "x.png"]).unwrap().0.ambient, None);
        // The world's own effects (M6 N9): on unless it says off.
        let bench = ["--bench", "1", "--zone", "district"];
        assert_eq!(parse(&bench).unwrap().0.world_effects, None);
        assert_eq!(
            parse(&[&bench[..], &["--world-effects", "off"]].concat()).unwrap().0.world_effects,
            Some(false)
        );
        assert_eq!(
            parse(&[&bench[..], &["--world-effects", "on"]].concat()).unwrap().0.world_effects,
            Some(true)
        );
        assert!(
            parse(&[&bench[..], &["--world-effects", "few"]].concat()).unwrap_err().contains("on or off")
        );
        // Falling leaves (M6 G5): on unless it says off.
        assert_eq!(parse(&bench).unwrap().0.shedding, None);
        assert_eq!(parse(&[&bench[..], &["--shedding", "off"]].concat()).unwrap().0.shedding, Some(false));
        assert_eq!(parse(&[&bench[..], &["--shedding", "on"]].concat()).unwrap().0.shedding, Some(true));
        assert!(parse(&[&bench[..], &["--shedding", "some"]].concat()).unwrap_err().contains("on or off"));
        // Caustics (M6 H4): the tier's unless it says off, which leaves the rest of the water as it is.
        let mut diving = RenderSettings::default();
        diving.water.caustics = sapphire_render::WaterCaustics::Dive;
        let water = |args: &[&str]| parse(args).unwrap().0.render_settings_quietly(diving).water;
        assert_eq!((water(&[]), water(&["--caustics", "on"])), (diving.water, diving.water));
        assert_eq!(water(&["--caustics", "off"]).caustics, sapphire_render::WaterCaustics::Off);
        assert_eq!(
            WaterSettings { caustics: diving.water.caustics, ..water(&["--caustics=off"]) },
            diving.water
        );
        assert_eq!(parse(&[&bench[..], &["--caustics", "off"]].concat()).unwrap().0.caustics, Some(false));
        assert!(parse(&["--caustics", "some"]).unwrap_err().contains("on or off"));
        // The water's look (M6 H8a): as it ships unless a dev build says off, the rest of the water the same
        // either way; a build without `dev` refuses the switch.
        if cfg!(feature = "dev") {
            assert_eq!((water(&[]).look, water(&["--water-look", "on"]).look), (true, true));
            assert_eq!(WaterSettings { look: true, ..water(&["--water-look", "off"]) }, diving.water);
            assert!(parse(&["--water-look", "some"]).unwrap_err().contains("on or off"));
            // And its wet bank alone (M6 H8c): as it ships unless a dev build says off, the rest the same.
            assert_eq!((water(&[]).bank, water(&["--water-bank", "on"]).bank), (true, true));
            assert_eq!(WaterSettings { bank: true, ..water(&["--water-bank", "off"]) }, diving.water);
            assert!(parse(&["--water-bank", "some"]).unwrap_err().contains("on or off"));
            // And a fall's sheet alone (M6 H8d): as it ships unless a dev build says off, the rest the same.
            assert_eq!((water(&[]).sheet, water(&["--water-sheet", "on"]).sheet), (true, true));
            assert_eq!(WaterSettings { sheet: true, ..water(&["--water-sheet", "off"]) }, diving.water);
            assert!(parse(&["--water-sheet", "some"]).unwrap_err().contains("on or off"));
        } else {
            assert!(water(&[]).look);
            assert!(parse(&["--water-look", "off"]).unwrap_err().contains("dev"));
            assert!(water(&[]).bank);
            assert!(parse(&["--water-bank", "off"]).unwrap_err().contains("dev"));
            assert!(water(&[]).sheet);
            assert!(parse(&["--water-sheet", "off"]).unwrap_err().contains("dev"));
        }
        // Rain and snow (M6 W6): on unless it says off.
        assert_eq!(parse(&bench).unwrap().0.precipitation, None);
        let off = parse(&[&bench[..], &["--precipitation", "off"]].concat()).unwrap().0;
        assert_eq!(off.precipitation, Some(false));
        if cfg!(feature = "dev") {
            assert!(parse(&[&bench[..], &["--beams", "some"]].concat()).unwrap_err().contains("on or off"));
        }
        assert!(
            parse(&[&bench[..], &["--precipitation", "heavy"]].concat()).unwrap_err().contains("on or off")
        );
        // Which kinds fall (M6 Y5): every one unless it says rain-snow, W6's draw, in any build; the tier's sheets
        // and curl either way.
        let kinds = |options: &Options| {
            options.render_settings_quietly(RenderSettings::default()).precipitation.kinds
        };
        assert_eq!(kinds(&parse(&bench).unwrap().0), PrecipitationKinds::All);
        let w6 = parse(&[&bench[..], &["--precipitation-kinds", "rain-snow"]].concat()).unwrap().0;
        assert_eq!(kinds(&w6), PrecipitationKinds::RainSnow);
        assert_eq!(w6.render_settings_quietly(RenderSettings::default()).precipitation.far_sheets, 3);
        assert!(
            parse(&[&bench[..], &["--precipitation-kinds", "hail"]].concat())
                .unwrap_err()
                .contains("all or rain-snow")
        );
        // The far sheets' streaks (M6 Y5e): the tier's hash (every tier's since the table's kill line, line 78)
        // unless it says table, in any build, and nothing else moves.
        let plain = parse(&bench).unwrap().0.render_settings_quietly(RenderSettings::default());
        assert_eq!(plain.precipitation.sheet_streaks, SheetStreaks::Hash);
        let table = parse(&[&bench[..], &["--sheet-streaks", "table"]].concat()).unwrap().0;
        let precipitation =
            PrecipitationSettings { sheet_streaks: SheetStreaks::Table, ..plain.precipitation };
        assert_eq!(
            table.render_settings_quietly(RenderSettings::default()),
            RenderSettings { precipitation, ..plain }
        );
        let hashed = parse(&[&bench[..], &["--sheet-streaks", "hash"]].concat()).unwrap().0;
        assert_eq!(hashed.render_settings_quietly(RenderSettings::default()), plain);
        assert!(
            parse(&[&bench[..], &["--sheet-streaks", "keys"]].concat())
                .unwrap_err()
                .contains("table or hash")
        );
        // The storm sky (M6 Y4): on unless it says off.
        assert_eq!(parse(&bench).unwrap().0.storm_sky, None);
        let off = parse(&[&bench[..], &["--storm-sky", "off"]].concat()).unwrap().0;
        assert_eq!(off.storm_sky, Some(false));
        assert!(parse(&[&bench[..], &["--storm-sky", "low"]].concat()).unwrap_err().contains("on or off"));
        // Weather on the characters (M6 W9): on unless it says off, which pins the characters dry and nothing
        // more (`--measure-no-wet-characters` compiles the branch out).
        assert_eq!(parse(&bench).unwrap().0.wet_characters, None);
        // The cover (M6 V5): the tier's unless it says off, in any build.
        assert!(!parse(&bench).unwrap().0.cover_off);
        assert!(parse(&[&bench[..], &["--cover", "off"]].concat()).unwrap().0.cover_off);
        assert!(!parse(&[&bench[..], &["--cover", "on"]].concat()).unwrap().0.cover_off);
        assert!(parse(&[&bench[..], &["--cover", "deep"]].concat()).unwrap_err().contains("on or off"));
        // The patches' lattice (M6 V5e): the tier's (the window on Mobile-High, the hash on the other tiers since
        // line 78) unless it says otherwise, in any build.
        assert_eq!(parse(&bench).unwrap().0.cover_lattice, None);
        for (arm, lattice) in [("hash", CoverLattice::Hash), ("window", CoverLattice::Window)] {
            let options = parse(&[&bench[..], &["--cover-lattice", arm]].concat()).unwrap().0;
            assert_eq!(options.cover_lattice, Some(lattice), "{arm}");
        }
        assert!(
            parse(&[&bench[..], &["--cover-lattice", "table"]].concat())
                .unwrap_err()
                .contains("window or hash")
        );
        // Mobile-High reads the window and the other tiers hash (line 78, the window's kill line), and either arm
        // moves nothing but the lattice.
        let tiers = sapphire_render::quality::TierTable::shipped();
        for tier in TierId::ALL {
            let shipped = tiers.get(tier).render_settings();
            let plain = parse(&bench).unwrap().0.render_settings(shipped);
            let tiers_own =
                if tier == TierId::MobileHigh { CoverLattice::Window } else { CoverLattice::Hash };
            assert_eq!(plain.cover_surfaces.lattice, tiers_own, "{tier:?}");
            for (arm, lattice) in [("hash", CoverLattice::Hash), ("window", CoverLattice::Window)] {
                let options = parse(&[&bench[..], &["--cover-lattice", arm]].concat()).unwrap().0;
                let cover_surfaces = CoverSurfaceSettings { lattice, ..plain.cover_surfaces };
                assert_eq!(
                    options.render_settings(shipped),
                    RenderSettings { cover_surfaces, ..plain },
                    "{tier:?} {arm}"
                );
            }
        }
        // Footprints (M6 V7): on unless it says off, in any build.
        assert_eq!(parse(&bench).unwrap().0.footprints, None);
        assert_eq!(
            parse(&[&bench[..], &["--footprints", "off"]].concat()).unwrap().0.footprints,
            Some(false)
        );
        assert_eq!(parse(&[&bench[..], &["--footprints", "on"]].concat()).unwrap().0.footprints, Some(true));
        assert!(parse(&[&bench[..], &["--footprints", "deep"]].concat()).unwrap_err().contains("on or off"));
        let dry = parse(&[&bench[..], &["--wet-characters", "off"]].concat()).unwrap().0;
        assert_eq!(dry.wet_characters, Some(false));
        assert!(dry.character_switches.is_shipping());
        let wet = parse(&[&bench[..], &["--wet-characters", "on"]].concat()).unwrap().0;
        assert_eq!((wet.wet_characters, wet.character_switches.is_shipping()), (Some(true), true));
        assert!(
            parse(&[&bench[..], &["--wet-characters", "damp"]].concat()).unwrap_err().contains("on or off")
        );
        // The sky's optics (M6 V11): on unless it says off; the moon's phase a share of its cycle.
        assert_eq!((parse(&bench).unwrap().0.sky_optics, parse(&bench).unwrap().0.moon_phase), (None, None));
        let off = parse(&[&bench[..], &["--sky-optics", "off", "--moon-phase", "0.8"]].concat()).unwrap().0;
        assert_eq!((off.sky_optics, off.moon_phase), (Some(false), Some(0.8)));
        assert!(parse(&[&bench[..], &["--sky-optics", "dim"]].concat()).unwrap_err().contains("on or off"));
        assert!(parse(&[&bench[..], &["--moon-phase", "1.5"]].concat()).unwrap_err().contains("0 to 1"));
        // The cold on the characters (M6 Y7): on unless it says off.
        assert_eq!(parse(&bench).unwrap().0.cold_characters, None);
        let off = parse(&[&bench[..], &["--cold-characters", "off"]].concat()).unwrap().0;
        assert_eq!(off.cold_characters, Some(false));
        assert!(
            parse(&[&bench[..], &["--cold-characters", "icy"]].concat()).unwrap_err().contains("on or off")
        );
        // Froxel fog (M6 V14a): as each zone says unless it says on or off.
        assert_eq!(parse(&bench).unwrap().0.froxels, None);
        for (word, froxels) in [("on", true), ("off", false)] {
            assert_eq!(parse(&[&bench[..], &["--froxels", word]].concat()).unwrap().0.froxels, Some(froxels));
        }
        assert!(parse(&[&bench[..], &["--froxels", "thick"]].concat()).unwrap_err().contains("on or off"));
        assert_eq!(parse(&bench).unwrap().0.froxel_sun_share, None);
        // Its lookups (M6 V14b): on unless it says off.
        assert_eq!(parse(&bench).unwrap().0.froxel_lookups, None);
        let off = parse(&[&bench[..], &["--froxel-lookups", "off"]].concat()).unwrap().0;
        assert_eq!(off.froxel_lookups, Some(false));
        assert!(
            parse(&[&bench[..], &["--froxel-lookups", "dim"]].concat()).unwrap_err().contains("on or off")
        );
        let share = parse(&[&bench[..], &["--froxel-sun-share", "0.5"]].concat()).unwrap().0.froxel_sun_share;
        assert_eq!(share, Some(0.5));
        assert!(
            parse(&[&bench[..], &["--froxel-sun-share", "1.5"]].concat()).unwrap_err().contains("0 to 1")
        );
        let mounts = parse(&[
            "--zone",
            "district",
            "--capture",
            "x.png",
            "--mount",
            "zone_proving_hub",
            "--mount",
            "fonts",
        ])
        .unwrap()
        .0;
        assert_eq!(mounts.mount, ["zone_proving_hub", "fonts"]);
        assert!(
            parse(&["--zone", "proving_hub", "--capture", "x.png", "--ambient", "few"])
                .unwrap_err()
                .contains("on or off")
        );
        assert_eq!(
            parse(&["--look-dev", "hero", "--clip", "strike", "--spring-turns", "3"]).unwrap().0.spring_turns,
            Some(3)
        );
        assert!(parse(&["--look-dev", "hero", "--clip", "strike", "--spring-turns", "1"]).is_err());
        assert!(parse(&["--look-dev", "hero", "--spring-turns", "3"]).unwrap_err().contains("--clip"));
        let aster = parse(&["--look-dev", "hero", "--playable", "hero", "--graph", "turn"]).unwrap().0;
        assert_ne!(aster.playable_kind(), game_combat::playable::KIND, "Aster, not the heroine");
        assert_eq!(aster.character(), aster.playable_kind());
        assert_eq!(parse(&["--look-dev", "hero"]).unwrap().0.playable_kind(), game_combat::playable::KIND);
        assert!(parse(&["--look-dev", "hero", "--playable", "nobody"]).unwrap_err().contains("nobody"));
        assert!(parse(&["--arena", "--playable", "hero"]).unwrap_err().contains("--look-dev"));
        let wrong = ["--look-dev", "hero", "--clip", "strike", "--springs", "maybe"];
        assert!(parse(&wrong).unwrap_err().contains("on or off"));
        assert!(parse(&["--look-dev", "sky", "--stage", "floor"]).is_err());
        assert!(parse(&["--environment", "--look-dev", "sky"]).is_err());
        assert!(parse(&["--look-dev", "wide", "--outline-row"]).is_err());
        assert!(parse(&["--faces", "--look-dev", "hero"]).is_err());
        assert!(parse(&["--look-dev", "hero", "--rim-rig", "angles"]).is_err());
        assert!(parse(&["--look-dev", "wide", "--hard-edges"]).is_err());
        let foliage = parse(&["--look-dev", "wide", "--foliage", "grove"]).unwrap_err();
        assert!(foliage.contains("--foliage"), "{foliage}");
        let defaults = Options::default();
        assert_eq!(defaults.character(), sapphire_stage::content::CHARACTER);
        assert!(!defaults.keeps_character_mesh());
    }

    #[test]
    fn the_environment_is_off_unless_asked_for() {
        assert!(!parse(&[]).unwrap().0.environment);
        let (options, unknown) = parse(&["--environment", "--time-of-day", "18.5"]).unwrap();
        assert!(options.environment && !options.probes && unknown.is_empty());
        let (options, _) = parse(&["--probes"]).unwrap();
        assert!(options.probes && options.environment, "the grid lights the courtyard");
    }

    #[test]
    fn foliage_brings_the_courtyard_and_a_breeze() {
        let defaults = parse(&[]).unwrap().0;
        assert_eq!((defaults.foliage, defaults.wind()), (None, None), "calm without foliage");
        let (options, unknown) = parse(&["--foliage", "backlit"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(options.foliage, Some(FoliageView::Backlit));
        assert!(options.environment, "in the courtyard");
        assert_eq!(options.wind(), Some(DEFAULT_WIND));
        let (options, _) = parse(&["--foliage=grove", "--wind", "2.5"]).unwrap();
        assert_eq!(options.wind(), Some(Wind { strength: 2.5, ..DEFAULT_WIND }));
        assert_eq!(parse(&["--wind", "0"]).unwrap().0.wind().map(|wind| wind.strength), Some(0.0));
        assert!(parse(&["--foliage", "forest"]).is_err());
        assert!(parse(&["--foliage"]).is_err(), "needs a view");
        assert!(parse(&["--wind", "5"]).is_err());
        assert!(parse(&["--wind", "NaN"]).is_err());
        assert_eq!(defaults.wind_volumes, 0, "no local air without the switch");
        assert_eq!(parse(&["--wind-volumes", "8"]).unwrap().0.wind_volumes, 8);
        assert!(!defaults.wind_volumes_follow, "the volumes stand at the grove");
        assert!(parse(&["--wind-volumes", "8", "--wind-volumes-follow"]).unwrap().0.wind_volumes_follow);
        assert!(parse(&["--wind-volumes", "9"]).is_err(), "the field holds 8");
        assert!(parse(&["--wind-volumes", "-1"]).is_err());
        let local_air = |args: &[&str]| {
            parse(args).unwrap().0.render_settings(RenderSettings::default()).foliage.local_air
        };
        assert_eq!(local_air(&[]), LocalAir::Vertex, "the tier's");
        assert_eq!(local_air(&["--wind-volumes", "8", "--local-air", "root"]), LocalAir::Root);
        assert_eq!(local_air(&["--local-air", "off"]), LocalAir::Off);
        assert!(parse(&["--local-air", "everywhere"]).is_err());
        // M6 W15b: the tier's trail, or none, in any build.
        let trail =
            |args: &[&str]| parse(args).unwrap().0.render_settings(RenderSettings::default()).grass_trail;
        assert_eq!(trail(&[]), RenderSettings::default().grass_trail, "the tier's");
        assert_eq!(trail(&["--grass-trail", "on"]), RenderSettings::default().grass_trail);
        assert_eq!(trail(&["--grass-trail", "off"]), GrassTrailSettings::OFF);
        assert!(parse(&["--grass-trail", "half"]).is_err());
        // M6 V8a: the tier's press, or none, in any build.
        let press =
            |args: &[&str]| parse(args).unwrap().0.render_settings(RenderSettings::default()).snow_press;
        assert_eq!(press(&[]), RenderSettings::default().snow_press, "the tier's");
        assert_eq!(press(&["--snow-press", "on"]), RenderSettings::default().snow_press);
        assert_eq!(press(&["--snow-press", "off"]), SnowPressSettings::OFF);
        assert!(parse(&["--snow-press", "deep"]).is_err());
        // M6 V8d: the tier's refill (the whole square, since the rectangle's kill line at line 78), or its
        // rectangle, in any build.
        assert_eq!(press(&[]).refill, PressRefill::Whole);
        assert_eq!(press(&["--press-refill", "whole"]), RenderSettings::default().snow_press);
        let rect = SnowPressSettings { refill: PressRefill::Rect, ..RenderSettings::default().snow_press };
        assert_eq!(press(&["--press-refill", "rect"]), rect);
        assert_eq!(press(&["--press-refill", "rect", "--snow-press", "off"]), SnowPressSettings::OFF);
        assert!(parse(&["--press-refill", "half"]).unwrap_err().contains("rect or whole"));
        // M6 W28c: the tier's casting masks, or every cascade restaled as before, in any build.
        let masks = |args: &[&str]| {
            parse(args).unwrap().0.render_settings(RenderSettings::default()).foliage_field.cast_masks
        };
        assert!(masks(&[]), "the tier's");
        assert!(masks(&["--field-cast-masks", "on"]));
        assert!(!masks(&["--field-cast-masks", "off"]));
        assert!(parse(&["--field-cast-masks", "some"]).is_err());
    }

    /// M6 W28e: the field's vertex work, the tier's (lean) unset; as shipped, lean or halves alone in a `dev` build,
    /// which a shipping build refuses.
    #[test]
    fn the_field_vertex_work_is_the_tiers_or_the_flags() {
        let vertex = |args: &[&str]| {
            parse(args).unwrap().0.render_settings(RenderSettings::default()).foliage_field.vertex
        };
        assert_eq!(vertex(&[]), FieldVertex::LEAN, "the tier's");
        let parsed = parse(&["--field-vertex", "shipped"]);
        if cfg!(not(feature = "dev")) {
            let error = parsed.expect_err("a shipping build refuses it");
            assert!(error.contains("--field-vertex") && error.contains("dev"), "{error}");
            return;
        }
        assert_eq!(vertex(&["--field-vertex", "shipped"]), FieldVertex::SHIPPED);
        assert_eq!(vertex(&["--field-vertex", "lean"]), FieldVertex::LEAN);
        assert_eq!(vertex(&["--field-vertex", "trail"]), FieldVertex { trail: true, runs: false });
        assert_eq!(vertex(&["--field-vertex", "runs"]), FieldVertex { trail: false, runs: true });
        assert_eq!(vertex(&["--field-vertex", "runs,trail"]), FieldVertex::LEAN);
        assert!(parse(&["--field-vertex", "boxes"]).is_err());
        assert!(parse(&["--field-vertex", "some"]).is_err());
        assert!(parse(&["--field-vertex", "runs,"]).is_err());
    }

    #[test]
    fn a_zone_walk_can_hold_its_start_but_never_go_backwards() {
        let walk = |rail: &str| parse(&["--bench", "1", "--zone", "nature", "--zone-walk", rail]);
        for rail in ["falls:-6", "falls:NaN", "falls:inf", "falls:-inf"] {
            assert!(walk(rail).unwrap_err().contains("--zone-walk speed"));
        }
        let speed = |rail| walk(rail).unwrap().0.zone_walk.unwrap().1;
        assert_eq!(speed("falls:0"), 0.0);
        assert_eq!(speed("cave:0.4"), 0.4);
        assert_eq!(speed("falls"), sapphire_gameplay::arena::profile().run_speed);
    }

    #[test]
    fn the_zone_stage_names_a_zone_by_its_stem_and_draws_offscreen() {
        let bench = ["--bench", "1"];
        let (options, _) = parse(&[&bench[..], &["--zone", "ward"]].concat()).unwrap();
        assert_eq!(options.zone, Some(("ward".to_owned(), "player_start".to_owned())));
        assert!(options.look_dev_character() && options.keeps_character_mesh() && !options.in_town());
        assert_eq!(options.character(), game_combat::playable::KIND);
        let (options, _) =
            parse(&[&bench[..], &["--zone", "ward:boss", "--zone-walk", "tour:2.5"]].concat()).unwrap();
        assert_eq!(options.zone, Some(("ward".to_owned(), "boss".to_owned())));
        assert_eq!(options.zone_walk, Some(("tour".to_owned(), 2.5)));
        assert!(parse(&[&bench[..], &["--zone-walk", "tour"]].concat()).is_err(), "no zone to walk");
        assert!(parse(&[&bench[..], &["--zone", "ward", "--arena"]].concat()).is_err(), "a stage of its own");
        assert!(parse(&["--zone", "ward"]).is_err(), "it has no window");
        let without = ["--zone", "ward", "--inventory-without", "ambient"];
        assert!(parse(&[&bench[..], &without[..]].concat()).is_ok());
        assert!(parse(&[&["--capture", "x.png"][..], &without[..]].concat()).is_err(), "only a bench says");
    }

    /// `--trip-from` (M6 W1b) takes a zone and a frame, in a `dev` build alone, and only for a counting walk: a bench
    /// under `--draw-every` with a zone and a rail to walk once it's there.
    #[test]
    fn a_trip_from_a_zone_goes_with_a_counting_walk_in_dev_builds() {
        let walk = ["--bench", "100", "--draw-every", "7", "--zone", "nature", "--zone-walk", "all:32"];
        let trip = ["--trip-from", "district@120"];
        let parsed = parse(&[&walk[..], &trip[..]].concat());
        if cfg!(not(feature = "dev")) {
            let error = parsed.expect_err("a shipping build refuses it");
            assert!(error.contains("--trip-from") && error.contains("dev"), "{error}");
            return;
        }
        assert_eq!(parsed.unwrap().0.trip_from, Some(("district".to_owned(), 120)));
        assert_eq!(parse(&walk).unwrap().0.trip_from, None);
        for bad in ["district", "@120", "district@soon"] {
            assert!(parse(&[&walk[..], &["--trip-from", bad]].concat()).is_err(), "{bad}");
        }
        let unwalked = ["--bench", "100", "--draw-every", "7", "--zone", "nature"];
        assert!(parse(&[&unwalked[..], &trip[..]].concat()).is_err(), "no rail to walk");
        let timed = ["--bench", "100", "--zone", "nature", "--zone-walk", "all:32"];
        assert!(parse(&[&timed[..], &trip[..]].concat()).is_err(), "not a counting walk");
        let captured =
            ["--capture", "x.png", "--draw-every", "7", "--zone", "nature", "--zone-walk", "all:32"];
        assert!(parse(&[&captured[..], &trip[..]].concat()).is_err(), "not a bench");
    }

    #[test]
    fn startup_observes_only_flag_positions() {
        for label in ["--help", "--version", "--capture", "--offscreen"] {
            let flags = Startup::read(&["--ui-version".into(), label.into()]);
            assert!(!flags.help && !flags.version && !flags.offscreen, "{label}");
            let flags = Startup::read(&["--ui-version=x".into(), label.into()]);
            assert_eq!(flags.version, label == "--version");
            assert_eq!(flags.help, label == "--help");
            assert_eq!(flags.offscreen, is_offscreen_flag(label));
            assert_eq!(flags.serves, label == "--offscreen");
        }
    }

    #[test]
    fn required_names_cannot_be_empty() {
        for args in [
            &["--capture", "a.png", "--zone", ""][..],
            &["--capture", "a.png", "--zone", "ward:"],
            &["--bench", "1", "--zone", "ward", "--zone-walk", ":2"],
            &["--ui-game", "hud", "--ui-walk", "left,"],
        ] {
            assert!(parse(args).unwrap_err().contains(args[args.len() - 2]));
        }
    }

    #[test]
    fn boot_previews_refuse_unavailable_models_and_underlays() {
        for screen in [crate::screen::BOOT, crate::screen::BOOT_UPDATE] {
            parse(&["--ui-game", screen]).unwrap();
            for (flag, value) in
                [("--ui-dialogue", "1"), ("--ui-subtitle", "large:solid"), ("--ui-under", "hud")]
            {
                assert!(parse(&["--ui-game", screen, flag, value]).unwrap_err().contains(flag));
            }
        }
    }

    #[cfg(not(feature = "dev"))]
    #[test]
    fn water_probes_name_the_required_feature() {
        for flag in ["--water", "--ocean", "--shore-waves"] {
            let error = parse(&[flag, "off"]).unwrap_err();
            assert!(error.contains(flag) && error.contains("--features dev"));
        }
    }

    #[test]
    fn sky_options_set_the_cloud_cover_and_the_view() {
        let (options, _) = parse(&["--cloud-cover", "0", "--view=120,-15", "--plain-sky"]).unwrap();
        assert_eq!((options.cloud_cover, options.view), (Some(0.0), Some((120.0, -15.0))));
        assert!(options.plain_sky && !Options::default().plain_sky);
        #[cfg(feature = "dev")]
        {
            assert!(parse(&["--water", "off"]).unwrap().0.no_water);
            assert!(!parse(&["--water", "on"]).unwrap().0.no_water && !Options::default().no_water);
            assert!(parse(&["--water", "dry"]).is_err());
            // The sea's grid's probe arms (M6 H1b).
            assert_eq!(parse(&["--ocean", "plane"]).unwrap().0.ocean, Some(Some(SeaDraw::Plane)));
            assert_eq!(parse(&["--ocean", "grid"]).unwrap().0.ocean, Some(Some(SeaDraw::Grid)));
            assert_eq!(parse(&["--ocean", "off"]).unwrap().0.ocean, Some(None));
            assert_eq!(Options::default().ocean, None);
            assert!(parse(&["--ocean", "lake"]).is_err());
            // The shore waves' probe arms (M6 H2), on the tier's sea.
            let shore =
                |args: &[&str]| parse(args).unwrap().0.render_settings_quietly(RenderSettings::default());
            assert!(!shore(&["--shore-waves", "off"]).water.ocean.shore);
            assert!(shore(&["--shore-waves", "on"]).water.ocean.shore && shore(&[]).water.ocean.shore);
            assert_eq!(Options::default().shore_waves, None);
            assert!(parse(&["--shore-waves", "big"]).is_err());
            // Refraction's arm (M6 W4) and the shore waves' each set their own field of the one water override,
            // keeping the other's, on a tier that refracts.
            let mut refracting = RenderSettings::default();
            refracting.water.refraction = true;
            let water = |args: &[&str]| parse(args).unwrap().0.render_settings_quietly(refracting).water;
            assert!(water(&[]).refraction && water(&[]).ocean.shore);
            let (refraction_off, shore_off) =
                (water(&["--water-refraction", "off"]), water(&["--shore-waves", "off"]));
            assert!(!refraction_off.refraction && refraction_off.ocean.shore);
            assert!(shore_off.refraction && !shore_off.ocean.shore);
            let both = water(&["--water-refraction", "off", "--shore-waves", "off"]);
            assert!(!both.refraction && !both.ocean.shore);
        }
        // The sea's share (M6 H1a): by name or number, from 0 to 1; the weather's without one.
        assert_eq!(parse(&["--sea", "calm"]).unwrap().0.sea, Some(0.0));
        assert_eq!(parse(&["--sea", "storm"]).unwrap().0.sea, Some(1.0));
        assert_eq!(parse(&["--sea", "0.2"]).unwrap().0.sea, Some(0.2));
        assert_eq!(Options::default().sea, None);
        for wrong in ["rough", "1.5", "-0.1", "NaN"] {
            assert!(parse(&["--sea", wrong]).is_err(), "{wrong}");
        }
        let probes = parse(&["--no-reflection-probes"]).unwrap().0;
        assert!(probes.no_reflection_probes && !Options::default().no_reflection_probes);
        let grid = parse(&["--no-probe-grid"]).unwrap().0;
        assert!(grid.no_probe_grid && !Options::default().no_probe_grid);
        let fogless = parse(&["--no-fog-volumes"]).unwrap().0;
        assert!(fogless.no_fog_volumes && !Options::default().no_fog_volumes);
        assert_eq!(parse(&["--view", " -40.5 , 10 "]).unwrap().0.view, Some((-40.5, 10.0)));
        assert_eq!(parse(&[]).unwrap().0.cloud_cover, None);
        let wet = parse(&["--weather", "0.8,0.25"]).unwrap().0;
        assert_eq!(wet.weather, Some(Weather { wetness: 0.8, puddles: 0.25, ..Weather::DRY }));
        assert_eq!(parse(&["--weather=dry"]).unwrap().0.weather, Some(Weather::DRY));
        // The keyword alone clears the keyed frost (M6 V5): shares of 0 keep it.
        assert!(parse(&["--weather=dry"]).unwrap().0.weather_dry);
        assert!(!parse(&["--weather", "0,0"]).unwrap().0.weather_dry);
        assert_eq!(parse(&[]).unwrap().0.weather, None, "the zone's and its day's");
        let all = parse(&["--weather", "0.5,0.25,0.75,0.1,0.2"]).unwrap().0;
        let shares = Weather { wetness: 0.5, puddles: 0.25, snow: 0.75, sand: 0.1, ice: 0.2 };
        assert_eq!(all.weather, Some(shares), "all five shares (M6 Y8)");
        for wrong in
            ["0.5", "1.5,0", "0,-0.1", "NaN,0", "wet", "0,0,0", "0,0,0,0", "0,0,0,0,2", "0,0,0,0,0,0"]
        {
            assert!(parse(&["--weather", wrong]).is_err(), "{wrong}");
        }
        let storm = parse(&["--weather-state", "clear:storm@0.25"]).unwrap().0.weather_state.expect("given");
        assert_eq!(storm, WeatherStateArg { state: "clear".into(), to: Some(("storm".into(), 0.25)) });
        let document = sapphire_world::weather::default_weather();
        let blend = storm.blend(&document).expect("shipped states");
        assert_eq!((blend.from, blend.to, blend.weight), (document.state("clear"), 4, 0.25));
        let mist = parse(&["--weather-state=mist"]).unwrap().0.weather_state.expect("given");
        assert_eq!(mist.blend(&document), Ok(WeatherBlend::settled(9)));
        assert!(WeatherStateArg { state: "monsoon".into(), to: None }.blend(&document).is_err());
        for wrong in ["", "clear:storm", "clear:storm@2", ":storm@0.5", "clear:@0.5", "clear:storm@x"] {
            assert!(parse(&["--weather-state", wrong]).is_err(), "{wrong:?}");
        }
        // The exit run's day (M6 Y9): the plan and its states beside it read, held to each other; a missing file,
        // or states that aren't beside it, say so.
        let bench = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/nature");
        let day = parse(&["--weather-plan", "bench/nature/day.weather_plan.ron"]).unwrap().0.weather_plan;
        assert_eq!(day, Some(PathBuf::from("bench/nature/day.weather_plan.ron")));
        for arm in ["day.weather_plan.ron", "day_sandstorm.weather_plan.ron"] {
            let setup = read_weather_plan(&bench.join(arm)).expect("the day reads");
            assert_eq!(setup.document.state("aurora").map(|_| setup.plan.regions().len()), Some(1), "{arm}");
        }
        assert!(read_weather_plan(&bench.join("no_such.weather_plan.ron")).is_err());
        assert!(read_weather_plan(&bench.join("nature_day.ron")).is_err(), "a day isn't a plan");
        let strike = parse(&["--strike", "1.37,0.2,400"]).unwrap().0.strike.expect("given");
        assert_eq!(strike, Strike { at: 1.37, bearing: 0.2, distance: 400.0 });
        for wrong in
            ["", "1,0", "1,0,400,2", "-1,0,400", "1,1.5,400", "1,0,0.5", "1,0,inf", "NaN,0,400", "a,0,400"]
        {
            assert!(parse(&["--strike", wrong]).is_err(), "{wrong:?}");
        }
        assert!(parse(&["--cloud-cover", "1.5"]).is_err());
        assert!(parse(&["--cloud-cover", "NaN"]).is_err());
        assert!(parse(&["--view", "120"]).is_err());
        assert!(parse(&["--view", "0,90"]).is_err(), "the orbit camera stops short of straight up");
        assert!(parse(&["--view", "inf,0"]).is_err());
    }

    #[test]
    fn material_and_fade_options_place_the_samples_and_fade_the_characters() {
        let (options, unknown) = parse(&["--materials", "--fade", "0.25"]).unwrap();
        assert!(unknown.is_empty());
        assert!(options.materials && !Options::default().materials);
        assert_eq!(options.fade(), Fade::Fixed(0.25));
        assert_eq!(parse(&["--proximity-fade"]).unwrap().0.fade(), Fade::Proximity(Default::default()));
        assert_eq!(Options::default().fade(), Fade::Off);
        assert!(parse(&["--fade", "1.5"]).is_err());
        assert!(parse(&["--fade", "NaN"]).is_err());
        assert!(parse(&["--fade", "0.5", "--proximity-fade"]).is_err(), "exclusive");
    }

    #[test]
    fn material_drive_options_parse_and_glass_stands_alone_on_the_left() {
        let (options, unknown) =
            parse(&["--dissolve", "0.4", "--emission-scale", "2", "--flash", "1,0.5,0", "--glass"]).unwrap();
        assert!(unknown.is_empty());
        let drive = MaterialDrive {
            dissolve: 0.4,
            emission: 2.0,
            flash: Vec3::new(1.0, 0.5, 0.0),
            ..MaterialDrive::NONE
        };
        assert_eq!(options.drive, drive);
        assert!(options.glass);
        assert_eq!(Options::default().drive, MaterialDrive::NONE);
        assert!(!Options::default().glass);
        for bad in [
            &["--dissolve", "1.5"][..],
            &["--dissolve", "NaN"],
            &["--emission-scale", "-1"],
            &["--flash", "1,1"],
            &["--flash", "1,-1,0"],
            &["--flash", "inf,0,0"],
            &["--glass", "--two-sided"],
            &["--glass", "--swatches"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn two_sided_places_the_garments_on_the_swatches_side() {
        let (options, unknown) = parse(&["--two-sided", "--materials"]).unwrap();
        assert!(unknown.is_empty());
        assert!(options.two_sided && !Options::default().two_sided);
        assert!(parse(&["--two-sided", "--swatches"]).is_err(), "both stand on the character's left");
    }

    #[test]
    fn hair_overrides_parse_and_reach_the_materials() {
        let options = parse(&["--hair-shadow-softness", "0.02", "--hair-transmission", "0.8"]).unwrap().0;
        assert_eq!((options.hair_shadow_softness, options.hair_transmission), (Some(0.02), Some(0.8)));
        let overrides = MaterialOverrides { hair_shadow_softness: Some(0.02), hair_transmission: Some(0.8) };
        assert_eq!(options.material_overrides(), overrides);
        assert!(Options::default().material_overrides().is_empty());
        for flag in ["--hair-shadow-softness", "--hair-transmission"] {
            for wrong in ["-0.01", "NaN", "inf", "soft"] {
                assert!(parse(&[flag, wrong]).is_err(), "{flag} {wrong}");
            }
        }
    }

    #[test]
    fn camera_rim_parses_a_share() {
        assert_eq!(parse(&["--camera-rim", "0.75"]).unwrap().0.camera_rim, Some(0.75));
        assert_eq!(Options::default().camera_rim, None);
        for wrong in ["1.5", "-0.1", "NaN", "behind"] {
            assert!(parse(&["--camera-rim", wrong]).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_screen_s_companions_need_it() {
        assert_eq!(Options::default().ui_screen, None);
        let (options, _) = parse(&["--ui-game", "title"]).unwrap();
        assert_eq!(options.ui_screen, Some(ScreenOptions::of("title")));
        let (options, _) = parse(&[
            "--ui-game",
            "pause",
            "--ui-locale",
            "ja",
            "--ui-scale",
            "2",
            "--ui-pseudo",
            "--ui-plain",
        ])
        .unwrap();
        let shown = ScreenOptions {
            locale: "ja".to_owned(),
            pseudo: true,
            scale: 2.0,
            plain: true,
            ..ScreenOptions::of("pause")
        };
        assert_eq!(options.ui_screen, Some(shown));
        let (options, _) =
            parse(&["--ui-game", "settings", "--ui-time", "0.25", "--ui-walk", "down,confirm"]).unwrap();
        let shown = ScreenOptions {
            time: 0.25,
            walk: vec!["down".to_owned(), "confirm".to_owned()],
            ..ScreenOptions::of("settings")
        };
        assert_eq!(options.ui_screen, Some(shown));
        // Which screens there are is the content's: `screen.rs` holds a name it doesn't have to be refused.
        let (options, _) = parse(&["--ui-game", "character", "--ui-turn", "0.25"]).unwrap();
        let shown = ScreenOptions { turn: 0.25, ..ScreenOptions::of("character") };
        assert_eq!(options.ui_screen, Some(shown));
        // Screens under the shown one, the bottom first (M6 F7's probe, three deep).
        let (options, _) = parse(&["--ui-game", "graphics", "--ui-under", "pause,settings"]).unwrap();
        let shown = ScreenOptions {
            under: vec!["pause".to_owned(), "settings".to_owned()],
            ..ScreenOptions::of("graphics")
        };
        assert_eq!(options.ui_screen, Some(shown));
        for args in [
            &["--ui-locale", "ja"][..],
            &["--ui-under", "pause"],
            &["--ui-game", "graphics", "--ui-under", "pause,"],
            &["--ui-turn", "0.5"],
            &["--ui-game", "character", "--ui-turn", "inf"],
            &["--ui-scale", "2"],
            &["--ui-pseudo"],
            &["--ui-plain"],
            &["--ui-time", "1"],
            &["--ui-walk", "down"],
            &["--ui-game", "title", "--ui-time", "-1"],
            &["--ui-game", "title", "--ui-scale", "0"],
            &["--ui-game", "title", "--ui-scale", "many"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    /// A screen and the display text would each number the interface's glyph pages from 0 and write over the
    /// other's glyphs.
    #[test]
    fn a_screen_and_the_display_text_are_refused_together() {
        let both = ["--ui-game", "title", "--display-text", "latin"];
        assert!(parse(&both).unwrap_err().contains("--ui-game and --display-text"));
        for alone in [&both[..2], &both[2..]] {
            assert!(parse(alone).is_ok(), "{alone:?}");
        }
        assert!(
            parse(&["--hud", "fixed", "--display-text", "latin"]).is_ok(),
            "the HUD draws no glyph pages"
        );
    }

    /// The title's version label is this build's, `v` and the workspace's version with no build number, as
    /// the sandbox is never packaged, unless `--ui-version` pins one, as the title's goldens do, for the
    /// screen or for the game's own show (0.1.0).
    #[test]
    fn the_titles_version_is_this_builds_unless_pinned() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(ScreenOptions::of("title").version, format!("v{version}"));
        let (options, _) = parse(&["--ui-game", "title", "--ui-version", "v0.1.0 (1234)"]).unwrap();
        assert_eq!(options.ui_screen.unwrap().version, "v0.1.0 (1234)");
        let (options, _) = parse(&["--ui-game", "title", "--ui-version", ""]).unwrap();
        assert_eq!(options.ui_screen.unwrap().version, "", "empty shows none");
        let (options, _) =
            parse(&["--game", "title", "--capture", "x", "--ui-version", "v0.1.0 (1234)"]).unwrap();
        assert_eq!(options.ui_version.as_deref(), Some("v0.1.0 (1234)"));
        let refused = parse(&["--ui-version", "v1"]).expect_err("nothing to label");
        assert!(refused.contains("--ui-game or --game"), "{refused}");
        assert!(parse(&["--ui-game", "title", "--ui-version"]).is_err(), "it needs a label");
    }

    /// `--version` says the sandbox's name and the workspace's version, and is no scene's flag.
    #[test]
    fn version_says_the_sandbox_and_its_version() {
        assert_eq!(version_line(), format!("Sapphire Sandbox {}", env!("CARGO_PKG_VERSION")));
        assert!(game_ui::version::is_version_flag("--version"));
        assert!(!is_offscreen_flag("--version") && !is_help_flag("--version"));
    }

    #[test]
    fn the_hud_takes_a_mode_and_its_companions_need_it() {
        assert_eq!(Options::default().hud, None);
        let (options, _) = parse(&["--hud", "fixed"]).unwrap();
        assert_eq!(options.hud, Some(HudOptions::default()));
        let (options, _) = parse(&["--hud-scale", "3", "--hud=live", "--hud-insets", "62, 0,62,21"]).unwrap();
        let insets = Insets { left: 62.0, top: 0.0, right: 62.0, bottom: 21.0 };
        let live =
            HudOptions { mode: HudMode::Live, insets: Some(insets), scale: 3.0, paused: false, energy: None };
        assert_eq!(options.hud, Some(live));
        let (options, _) = parse(&["--hud", "live", "--hud-paused"]).unwrap();
        assert!(options.hud.is_some_and(|hud| hud.paused));
        let (options, _) = parse(&["--hud", "fixed", "--hud-energy", "0.5"]).unwrap();
        assert_eq!(options.hud.and_then(|hud| hud.energy), Some(0.5));
        for wrong in [
            &["--hud", "maybe"][..],
            &["--hud-insets", "1,2,3,4"],
            &["--hud-scale", "2"],
            &["--hud-paused"],
            &["--hud-energy", "1"],
            &["--hud", "live", "--hud-energy", "1"],
            &["--hud", "fixed", "--hud-energy", "1.5"],
            &["--hud", "fixed", "--hud-energy", "full"],
            &["--hud", "fixed", "--hud-insets", "1,2,3"],
            &["--hud", "fixed", "--hud-insets", "1,2,3,-4"],
            &["--hud", "fixed", "--hud-scale", "0"],
        ] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn shade_hue_parses_a_hue_and_its_share() {
        let (options, unknown) = parse(&["--shade-hue", "0.5, 0.6,1,0.7"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(options.shade_hue, Some(CharacterShadeKey { hue: [0.5, 0.6, 1.0], share: 0.7 }));
        assert_eq!(Options::default().shade_hue, None);
        for wrong in ["0.5,0.6,1", "0,0,0,0.5", "1,1,1,1.5", "1,-1,1,0.5", "1,1,NaN,0.5", "1,1,1,0.5,1"] {
            assert!(parse(&["--shade-hue", wrong]).is_err(), "{wrong}");
        }
    }

    #[test]
    fn shafts_switch_off_and_hold_a_look() {
        let tier = || RenderSettings { shafts: true, ..RenderSettings::default() };
        let options = |args: &[&str]| parse(args).unwrap().0;
        assert!(options(&[]).render_settings(tier()).shafts);
        assert!(options(&["--shafts", "on"]).render_settings(tier()).shafts);
        assert!(!options(&["--shafts", "off"]).render_settings(tier()).shafts);
        assert!(!options(&["--shafts", "on"]).render_settings(RenderSettings::default()).shafts);
        assert!(parse(&["--shafts", "maybe"]).unwrap_err().contains("on or off"));
    }

    /// Eye adaptation (M6 V4): the tier's in a bench or a window, off in a capture unless asked (a game capture's
    /// too). It is a quality setting, which `Quality` resolves against the tier (never on one without it), so
    /// `render_settings` leaves the tier's alone.
    #[test]
    fn eye_adaptation_follows_the_tier_but_a_capture_keeps_the_authored_exposure() {
        let options = |args: &[&str]| parse(args).unwrap().0;
        let adapts = |args: &[&str]| options(args).quality_settings().adaptation;
        assert_eq!(adapts(&[]), Switch::Auto);
        assert_eq!(adapts(&["--bench", "4"]), Switch::Auto);
        assert_eq!(adapts(&["--bench", "4", "--adaptation", "off"]), Switch::Off);
        assert_eq!(adapts(&["--capture", "x.png"]), Switch::Off, "the goldens' exposure");
        assert_eq!(adapts(&["--game", "title", "--capture", "x.png"]), Switch::Off, "a game capture's too");
        assert_eq!(adapts(&["--capture", "x.png", "--adaptation", "on"]), Switch::On);
        assert_eq!(adapts(&["--game", "title", "--capture", "x.png", "--adaptation", "on"]), Switch::On);
        let tier = RenderSettings { adaptation: true, ..RenderSettings::default() };
        assert!(
            options(&["--capture", "x.png"]).render_settings(tier).adaptation,
            "the quality's call, not here"
        );
        assert!(parse(&["--adaptation", "maybe"]).unwrap_err().contains("on or off"));
        // Glare (M6 V15) likewise: the tier's but in a capture, unless asked.
        let glares = |args: &[&str]| options(args).quality_settings().glare;
        assert_eq!(glares(&[]), Switch::Auto);
        assert_eq!(glares(&["--bench", "4", "--glare", "off"]), Switch::Off);
        assert_eq!(glares(&["--capture", "x.png"]), Switch::Off, "the goldens' frames");
        assert_eq!(glares(&["--game", "title", "--capture", "x.png"]), Switch::Off, "a game capture's too");
        assert_eq!(glares(&["--capture", "x.png", "--glare", "on"]), Switch::On);
        assert!(parse(&["--glare", "maybe"]).unwrap_err().contains("on or off"));
        let look = options(&["--shafts-look", "0.5,0.6,1,0.7,0.4"]).shafts_look.expect("a look");
        assert_eq!(look.tint, Vec3::new(1.0, 0.7, 0.4));
        assert_eq!((look.strength, look.length), (0.5, 0.6));
        assert_eq!(options(&["--shafts-look", "0.5,0.6"]).shafts_look.expect("a look").tint, Vec3::ONE);
        for bad in ["0,0.5", "0.5,0", "0.5,1.5", "0.5", "0.5,0.5,1,1", "0.5,0.5,-1,1,1", "a,b", "NaN,0.5"] {
            assert!(parse(&["--shafts-look", bad]).is_err(), "{bad:?}");
        }
    }

    /// `--grass-levels` (M6 G11c) is any build's: on and off over the tier's, the tier's without it, nonsense refused.
    #[test]
    fn grass_levels_take_on_or_off_over_the_tiers() {
        let levels = |args: &[&str], tier: bool| {
            let mut settings = RenderSettings::default();
            settings.foliage_field.grass_levels = tier;
            parse(args).expect("good arguments").0.render_settings(settings).foliage_field.grass_levels
        };
        assert!(levels(&["--grass-levels", "on"], false));
        assert!(!levels(&["--grass-levels", "off"], true));
        assert!(!levels(&[], false) && levels(&[], true), "the tier's");
        for bad in ["yes", "", "On"] {
            let refused = parse(&["--grass-levels", bad]).unwrap_err();
            assert!(refused.contains("--grass-levels expects on or off"), "{bad:?}: {refused}");
        }
        assert!(parse(&["--grass-levels"]).is_err(), "a value");
    }

    #[test]
    fn focus_holds_a_key_and_refuses_nonsense() {
        let (options, unknown) = parse(&["--focus", "2.4,0.3,1,6,0.01"]).unwrap();
        assert!(unknown.is_empty());
        let focus = sapphire_render::Focus { distance: 2.4, sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01 };
        assert_eq!(options.focus, Some(focus));
        assert_eq!(Options::default().focus, None);
        let (options, _) = parse(&["--soft-backdrop", "0.01"]).unwrap();
        assert_eq!(options.soft_backdrop, Some(0.01));
        for bad in ["0", "-0.01", "0.03", "NaN", "soft"] {
            assert!(parse(&["--soft-backdrop", bad]).is_err(), "{bad:?}");
        }
        for bad in [
            "",
            "2.4",
            "2.4,0.3,1,6",
            "2.4,0.3,1,6,0.01,1",
            "0,0,1,1,0.01",
            "2,-1,1,1,0.01",
            "2,0,0,1,0.01",
            "2,0,1,1,0",
            "2,0,1,1,0.5",
            "2,0,1,NaN,0.01",
            "a,b,c,d,e",
        ] {
            assert!(parse(&["--focus", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn post_options_drop_the_layers_and_set_sharpening() {
        let (options, unknown) = parse(&["--plain-post", "--sharpening", "0.4"]).unwrap();
        assert!(unknown.is_empty());
        assert!(options.plain_post && !Options::default().plain_post);
        assert_eq!(options.sharpening, Some(0.4));
        assert_eq!(parse(&[]).unwrap().0.sharpening, None);
        assert!(parse(&["--sharpening", "1.5"]).is_err());
        assert!(parse(&["--sharpening", "NaN"]).is_err());
        // No frame draws a layer, so post builds none of their variants.
        let tier = RenderSettings::default();
        assert_eq!(options.render_settings(tier).post_variants, PostVariants::NONE);
        assert_eq!(Options::default().render_settings(tier).post_variants, PostVariants::COMPOSITING);
    }

    #[test]
    fn view_culling_turns_off_for_comparisons() {
        let tier = RenderSettings::default();
        assert_eq!(Options::default().render_settings(tier).view_culling, CullingMode::On, "on by default");
        let culling = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).view_culling;
        assert_eq!(culling(&["--view-culling", "off"]), CullingMode::Off);
        assert_eq!(culling(&["--view-culling", "frustum"]), CullingMode::FrustumOnly);
        assert_eq!(culling(&["--view-culling=on"]), CullingMode::On);
        assert!(parse(&["--view-culling", "some"]).is_err());
        // Levels of detail, at the tier's bias whatever the mode.
        let biased = RenderSettings { levels: LevelSettings { bias: 0.5, ..LevelSettings::ON }, ..tier };
        let lods = |args: &[&str]| parse(args).unwrap().0.render_settings(biased).levels;
        assert_eq!(lods(&[]), biased.levels, "the tier's");
        assert_eq!(lods(&["--lods", "off"]), LevelSettings { mode: LevelsMode::Off, bias: 0.5 });
        assert_eq!(lods(&["--lods=2"]).mode, LevelsMode::Fixed(2));
        assert_eq!(lods(&["--lods", "on"]).mode, LevelsMode::On);
        assert!(parse(&["--lods", "8"]).is_err() && parse(&["--lods", "some"]).is_err());
        // Who may draw coarser (M5 D5).
        let lods = |args: &[&str]| parse(args).unwrap().0.character_lods;
        assert_eq!(lods(&[]), CharacterLods::On);
        assert_eq!(lods(&["--character-lods", "off"]), CharacterLods::Off);
        assert_eq!(lods(&["--character-lods=hero"]), CharacterLods::Hero);
        assert!(parse(&["--character-lods", "some"]).is_err());
        // The thresholds a walk tries instead of the tier's.
        let thresholds = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).culling;
        assert_eq!(thresholds(&[]), tier.culling);
        let tried =
            CullingThresholds { distance: 500.0, least_pixels: 1.5, least_texels: 2.0, far_proxies: 0.0 };
        assert_eq!(thresholds(&["--cull-thresholds", "500,1.5,2"]), tried);
        assert!(parse(&["--cull-thresholds", "500,1.5"]).is_err());
        assert!(parse(&["--cull-thresholds", "-1,0,0"]).is_err());
    }

    #[test]
    fn the_main_depth_is_the_tiers_unless_asked() {
        let tiers = sapphire_render::quality::TierTable::shipped();
        let desktop = tiers.get(TierId::DesktopHigh).render_settings();
        let phone = tiers.get(TierId::MobileLow).render_settings();
        let settings = |args: &[&str], tier| parse(args).unwrap().0.render_settings(tier);
        assert_eq!(settings(&[], desktop).main_depth, MainDepth::Own, "the tier's");
        assert!(!settings(&[], desktop).main_depth_from_prepass());
        assert!(!settings(&["--main-depth", "own"], desktop).main_depth_from_prepass());
        assert!(settings(&["--main-depth=prepass"], desktop).main_depth_from_prepass());
        // A phone (no temporal AA) and a desktop under MSAA keep their own, whatever is asked.
        assert!(!settings(&["--main-depth", "prepass"], phone).main_depth_from_prepass());
        assert!(!settings(&["--main-depth", "prepass", "--aa", "msaa"], desktop).main_depth_from_prepass());
        assert!(parse(&["--main-depth", "equal"]).is_err());
    }

    #[test]
    fn draw_runs_turn_off_for_the_bench() {
        let tier = RenderSettings::default();
        let runs = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).draw_runs;
        assert_eq!(runs(&[]), DrawRuns::EveryView, "the tier's");
        assert_eq!(runs(&["--draw-runs", "off"]), DrawRuns::Off);
        assert_eq!(runs(&["--draw-runs=every"]), DrawRuns::EveryView);
        assert_eq!(runs(&["--draw-runs", "shadows"]), DrawRuns::Shadows);
        assert_eq!(runs(&["--draw-runs", "every-opaque"]), DrawRuns::EveryViewOpaque);
        assert!(parse(&["--draw-runs", "prepasses"]).is_err());
        assert!(parse(&["--draw-runs", "on"]).is_err());
    }

    /// M6 B9's two probes' switches: each the tier's unless it says, so no run that leaves it out moves.
    #[test]
    fn the_probes_supersample_and_clearance_interval_are_the_tiers_unless_asked() {
        let tiers = sapphire_render::quality::TierTable::shipped();
        let desktop = tiers.get(TierId::DesktopHigh).render_settings();
        let phone = tiers.get(TierId::MobileHigh).render_settings();
        let inset = |args: &[&str], tier| parse(args).unwrap().0.render_settings(tier).inset;
        assert_eq!(inset(&[], desktop), desktop.inset, "the tier's");
        assert_eq!(inset(&[], phone), phone.inset, "the tier's");
        let both = |settings: InsetSettings| (settings.supersample, settings.cutin_supersample);
        assert_eq!(both(inset(&["--inset-supersample", "1"], desktop)), (Supersample::One, Supersample::One));
        assert_eq!(both(inset(&["--inset-supersample=2"], phone)), (Supersample::Two, Supersample::Two));
        let half = (Supersample::OneAndHalf, Supersample::OneAndHalf);
        assert_eq!(both(inset(&["--inset-supersample", "1.5"], desktop)), half, "M6 E2's arm");
        let one = inset(&["--inset-supersample", "1"], desktop);
        assert_eq!((one.max_side, one.cutin_side), (desktop.inset.max_side, desktop.inset.cutin_side));
        // The cut-in's own, over the insets' whichever comes first, and the showcase's left as it was.
        let cutin = inset(&["--cutin-supersample", "1.5"], desktop);
        assert_eq!(both(cutin), (desktop.inset.supersample, Supersample::OneAndHalf));
        let over = inset(&["--cutin-supersample", "1.5", "--inset-supersample", "1"], desktop);
        assert_eq!(both(over), (Supersample::One, Supersample::OneAndHalf));
        for wrong in ["3", "1.25", "half"] {
            assert!(parse(&["--inset-supersample", wrong]).is_err(), "{wrong}");
            assert!(parse(&["--cutin-supersample", wrong]).is_err(), "{wrong}");
        }
        // The 1× filter (M6 E2): the tier's, off everywhere, unless a `dev` build says.
        assert!(!inset(&[], desktop).cutin_filter && !inset(&[], phone).cutin_filter);
        let filtered = parse(&["--cutin-filter", "on"]);
        if cfg!(feature = "dev") {
            assert!(filtered.unwrap().0.render_settings(desktop).inset.cutin_filter);
            assert!(!inset(&["--cutin-filter", "off"], desktop).cutin_filter);
            assert!(parse(&["--cutin-filter", "yes"]).is_err());
        } else {
            assert!(filtered.unwrap_err().contains("dev"));
        }

        let fight = ["--bench", "1", "--arena", "--replay", "a"];
        let interval = |args: &[&str]| parse(&[&fight[..], args].concat()).unwrap().0.spring_interval;
        assert_eq!(interval(&[]), None, "the tier's");
        assert_eq!(interval(&["--spring-interval", "2"]), Some(2));
        assert!(parse(&[&fight[..], &["--spring-interval", "0"]].concat()).is_err());
        assert!(parse(&["--spring-interval", "2"]).unwrap_err().contains("--arena"));
        let entry = |args: &[&str]| parse(&[&fight[..], args].concat()).unwrap().0.spring_entry;
        assert_eq!(entry(&[]), None, "the tier's");
        assert_eq!(entry(&["--spring-entry", "settle"]), Some(SpringEntry::Settle));
        assert_eq!(entry(&["--spring-entry", "seed"]), Some(SpringEntry::Seed));
        assert_eq!(entry(&["--spring-entry", "chain"]), Some(SpringEntry::Chain));
        let close = |args: &[&str]| parse(&[&fight[..], args].concat()).unwrap().0.spring_close;
        assert_eq!(close(&[]), None, "the tier's");
        assert_eq!(close(&["--spring-close", "4"]), Some(4.0));
        assert!(parse(&[&fight[..], &["--spring-close", "-1"]].concat()).is_err());
        assert!(parse(&["--spring-close", "4"]).unwrap_err().contains("--arena"));
        assert!(parse(&[&fight[..], &["--spring-entry", "solve"]].concat()).is_err());
        assert!(parse(&["--spring-entry", "seed"]).unwrap_err().contains("--arena"));
    }

    #[test]
    fn texture_streaming_and_its_pool_are_chosen_on_the_command_line() {
        let options = |args: &[&str]| parse(args).unwrap().0;
        assert_eq!(options(&[]).texture_streaming, None, "the run's kind decides");
        assert_eq!(options(&["--texture-streaming", "off"]).texture_streaming, Some(false));
        assert_eq!(options(&["--texture-streaming=on"]).texture_streaming, Some(true));
        assert_eq!(options(&["--texture-pool", "256"]).texture_pool_mib, Some(256));
        assert!(parse(&["--texture-streaming", "some"]).is_err());
        assert!(parse(&["--texture-pool", "0"]).is_err() && parse(&["--texture-pool", "lots"]).is_err());
    }

    #[test]
    fn capsule_bins_turn_off_for_comparisons() {
        let tier = RenderSettings::default();
        assert!(Options::default().render_settings(tier).capsule_bins, "on by default");
        let bins = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).capsule_bins;
        assert!(!bins(&["--capsule-bins", "off"]));
        assert!(bins(&["--capsule-bins=on"]));
        assert!(parse(&["--capsule-bins", "some"]).is_err());
    }

    #[test]
    fn the_shadow_party_frames_the_camera_alone() {
        assert_eq!(parse(&["--shadow-party", "3", "--stage", "floor"]).unwrap().0.shadow_party, Some(3));
        assert!(parse(&["--shadow-party", "4"]).is_err() && parse(&["--shadow-party", "0"]).is_err());
        for other in [&["--faces"][..], &["--outline-row"], &["--hard-edges"], &["--look-dev", "hero"]] {
            assert!(parse(&[&["--shadow-party", "2"][..], other].concat()).is_err(), "{other:?}");
        }
    }

    #[test]
    fn characters_receive_the_tiers_shadows_of_each_other_unless_told_their_own() {
        let tier = RenderSettings { shadows: Some(ShadowSettings::default()), ..RenderSettings::default() };
        let others = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).shadows.map(|s| s.others);
        assert_eq!(others(&[]), Some(ShadowSettings::default().others), "the tier's");
        assert_eq!(others(&["--character-shadows", "own"]), Some(0));
        assert_eq!(others(&["--character-shadows=others"]), Some(ShadowSettings::default().others));
        assert!(parse(&["--character-shadows", "all"]).is_err());
        let off = RenderSettings { shadows: None, ..tier };
        assert_eq!(parse(&["--character-shadows", "own"]).unwrap().0.render_settings(off).shadows, None);
    }

    /// M6 P1's arm: the tier's cap on the received shadows read from maps unless told, and
    /// `--received-maps 4` on Desktop-High is its table as it was before the cap, a map in every slot.
    #[test]
    fn characters_read_the_tiers_received_maps_unless_told() {
        let table = sapphire_render::quality::TierTable::shipped();
        let high = table.get(TierId::DesktopHigh).render_settings();
        let maps =
            |args: &[&str]| parse(args).unwrap().0.render_settings(high).shadows.map(|s| s.received_maps);
        assert_eq!(maps(&[]), Some(2), "the tier's");
        assert_eq!(maps(&["--received-maps=1"]), Some(1));
        assert!(parse(&["--received-maps", "5"]).unwrap_err().contains("0..=4"));
        assert!(parse(&["--received-maps", "two"]).is_err());
        let before = parse(&["--received-maps", "4"]).unwrap().0.render_settings(high);
        let shadows = high.shadows.map(|shadows| ShadowSettings { received_maps: 4, ..shadows });
        assert_eq!(before, RenderSettings { shadows, ..high }, "only the cap moves");
        assert_eq!(shadows.map(|s| (s.others, s.received_maps)), Some((4, 4)), "a map in every slot");
        assert_eq!(ShadowSettings::default().received_maps, 4, "as a table without the cap reads");
        // The phones draw no maps: theirs reads none, and so changes nothing.
        for tier in [TierId::MobileHigh, TierId::MobileLow] {
            let shadows = table.get(tier).render_settings().shadows.expect("shadows");
            assert_eq!((shadows.character_shadow, shadows.received_maps), (false, 0), "{tier:?}");
        }
    }

    /// M6 W4b's, Y4b's and W4c's arms: the sky cube's rate, the storm deck's read and the layers under it, each
    /// the tier's unless told, and moving nothing else.
    #[test]
    fn the_sky_cubes_rate_and_the_decks_read_are_the_tiers_unless_told() {
        let table = sapphire_render::quality::TierTable::shipped();
        let high = table.get(TierId::DesktopHigh).render_settings();
        let settings = |args: &[&str]| parse(args).unwrap().0.render_settings(high);
        let plain = settings(&[]);
        assert_eq!((plain.sky, plain.shadows), (high.sky, high.shadows), "the tier's");
        assert_eq!(high.sky.cube_interval, 2);
        let every_frame = settings(&["--sky-interval", "1"]);
        assert_eq!(
            every_frame,
            RenderSettings { sky: SkySettings { cube_interval: 1, ..plain.sky }, ..plain }
        );
        assert_eq!(settings(&["--sky-interval=2"]), plain);
        for wrong in ["0", "61", "two"] {
            assert!(parse(&["--sky-interval", wrong]).is_err(), "{wrong}");
        }
        assert_eq!(high.shadows.map(|shadows| shadows.deck), Some(DeckShadow::Table));
        for (arm, deck) in [("baked", DeckShadow::Baked), ("hashed", DeckShadow::Hashed)] {
            let shadows = plain.shadows.map(|shadows| ShadowSettings { deck, ..shadows });
            assert_eq!(settings(&["--deck-shadow", arm]), RenderSettings { shadows, ..plain }, "{arm}");
        }
        assert_eq!(settings(&["--deck-shadow", "table"]), plain);
        assert!(parse(&["--deck-shadow", "texture"]).unwrap_err().contains("hashed, baked or table"));
        // M6 W4c's arm: the layers under a whole deck skipped on every tier, drawn with off.
        assert!(high.sky.deck_skip);
        let drawn = settings(&["--sky-deck-skip", "off"]);
        assert_eq!(drawn, RenderSettings { sky: SkySettings { deck_skip: false, ..plain.sky }, ..plain });
        assert_eq!(settings(&["--sky-deck-skip", "on"]), plain);
        assert!(parse(&["--sky-deck-skip", "some"]).unwrap_err().contains("on or off"));
    }

    #[test]
    fn spot_lights_cast_the_tiers_shadows_unless_told_off() {
        let tier = RenderSettings { shadows: Some(ShadowSettings::default()), ..RenderSettings::default() };
        let spots = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).shadows.map(|s| s.spots);
        assert_eq!(spots(&[]), Some(ShadowSettings::default().spots), "the tier's");
        assert_eq!(spots(&["--spot-shadows", "off"]), Some(0));
        assert_eq!(spots(&["--spot-shadows=on"]), Some(ShadowSettings::default().spots));
        assert!(parse(&["--spot-shadows", "some"]).is_err());
    }

    #[test]
    fn the_cascades_are_kept_as_the_tier_says_unless_told() {
        let shadows = ShadowSettings { cache: CascadeCache::Kept, ..ShadowSettings::default() };
        let tier = RenderSettings { shadows: Some(shadows), ..RenderSettings::default() };
        let cache = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).shadows.map(|s| s.cache);
        assert_eq!(cache(&[]), Some(CascadeCache::Kept), "the tier's");
        assert_eq!(cache(&["--shadow-cache", "turns"]), Some(CascadeCache::Turns));
        assert_eq!(cache(&["--shadow-cache=held"]), Some(CascadeCache::Held));
        assert!(parse(&["--shadow-cache", "layered"]).is_err());
        // The game's own scene takes it too (`capture::game`, `GameCapture::shadow_cache`): a golden from
        // before kept cascades pins drawing in turns there as anywhere.
        let game = parse(&["--capture", "x.png", "--game", "title", "--shadow-cache", "turns"]).unwrap().0;
        assert_eq!((game.game, game.shadow_cache), (Some(GameStart::Title), Some(CascadeCache::Turns)));
    }

    #[test]
    fn held_cascades_refit_as_the_tier_says_unless_told() {
        let shadows = ShadowSettings { refit: CascadeRefit::Split, ..ShadowSettings::default() };
        let tier = RenderSettings { shadows: Some(shadows), ..RenderSettings::default() };
        let refit = |args: &[&str]| parse(args).unwrap().0.render_settings(tier).shadows.map(|s| s.refit);
        assert_eq!(refit(&[]), Some(CascadeRefit::Split), "the tier's");
        assert_eq!(refit(&["--shadow-refit", "whole"]), Some(CascadeRefit::Whole));
        assert_eq!(refit(&["--shadow-refit=split"]), Some(CascadeRefit::Split));
        assert_eq!(refit(&["--shadow-refit", "balanced"]), Some(CascadeRefit::Balanced));
        assert!(parse(&["--shadow-refit", "scroll"]).is_err());
    }

    #[test]
    fn fresh_cascades_cull_as_the_tier_says_unless_told() {
        let shadows = ShadowSettings { caster_cull: CasterCulling::View, ..ShadowSettings::default() };
        let tier = RenderSettings { shadows: Some(shadows), ..RenderSettings::default() };
        let cull =
            |args: &[&str]| parse(args).unwrap().0.render_settings(tier).shadows.map(|s| s.caster_cull);
        assert_eq!(cull(&[]), Some(CasterCulling::View), "the tier's");
        assert_eq!(cull(&["--caster-cull", "fit"]), Some(CasterCulling::Fit));
        assert_eq!(cull(&["--caster-cull=view"]), Some(CasterCulling::View));
        assert!(parse(&["--caster-cull", "frustum"]).is_err());
    }

    #[test]
    fn the_shadows_latch_the_light_as_the_tier_says_unless_told() {
        let shadows =
            ShadowSettings { light_latch: LightLatch { frames: 30, steps: 8 }, ..ShadowSettings::default() };
        let tier = RenderSettings { shadows: Some(shadows), ..RenderSettings::default() };
        let latch =
            |args: &[&str]| parse(args).unwrap().0.render_settings(tier).shadows.map(|s| s.light_latch);
        assert_eq!(latch(&[]), Some(LightLatch { frames: 30, steps: 8 }), "the tier's");
        assert_eq!(latch(&["--light-latch", "off"]), Some(LightLatch { frames: 0, steps: 8 }));
        assert!(!latch(&["--light-latch", "off"]).unwrap().latches(), "off takes every step on its frame");
        assert_eq!(latch(&["--light-latch=12"]), Some(LightLatch { frames: 12, steps: 8 }));
        assert!(parse(&["--light-latch", "121"]).is_err());
        // A table without a latch takes the shipped tiers' bound with a frame count.
        let unlatched =
            RenderSettings { shadows: Some(ShadowSettings::default()), ..RenderSettings::default() };
        let latched = parse(&["--light-latch", "30"]).unwrap().0.render_settings(unlatched).shadows.unwrap();
        assert_eq!(latched.light_latch, LightLatch { frames: 30, steps: LightLatch::STEPS });
        assert!(latched.light_latch.latches() && latched.validate().is_ok());
        assert!(parse(&["--light-latch", "on"]).is_err());
    }

    /// A phone's app runs from nowhere it can write: a path of its own stands, and any other goes under
    /// the cache, which is what can be fetched from a phone, and pushed to one (M3 Z2b).
    #[test]
    fn a_phones_files_go_under_its_cache() {
        let under = |args: &[&str]| {
            let (mut options, _) = parse(args).unwrap();
            options.files_under(Path::new("/cache"));
            options
        };
        let recorded = |path: &str| match under(&["--arena", "--record", path, "--scenario", "s"]).combat {
            Some(CombatOption::Record { path, .. }) => path,
            _ => panic!("a recording"),
        };
        assert_eq!(recorded("touch.sreplay"), PathBuf::from("/cache/touch.sreplay"));
        assert_eq!(recorded("/data/touch.sreplay"), PathBuf::from("/data/touch.sreplay"));

        let sheet = under(&["--contact-sheet", "Hit_A", "sheet.png"]);
        assert!(matches!(sheet.offscreen, Some(Offscreen {
            mode: OffscreenMode::ContactSheet { path, .. }, ..
        }) if path == Path::new("/cache/sheet.png")));
        let bench = under(&["--bench", "1", "--bench-trace", "trace.log", "--replay", "x"]);
        assert_eq!(bench.bench_trace.as_deref(), Some(Path::new("/cache/trace.log")));
        let look = under(&["--look-dev", "hero", "--day", "looks/day.ron"]);
        assert_eq!(look.town_look.day.as_deref(), Some(Path::new("/cache/looks/day.ron")));
        let mut mobile = Options {
            progress: Some("run.save".into()),
            watch_documents: vec!["more.ron".into(), "/data/other.ron".into()],
            ..Options::default()
        };
        mobile.files_under(Path::new("/cache"));
        assert_eq!(mobile.progress.as_deref(), Some(Path::new("/cache/run.save")));
        assert_eq!(
            mobile.watch_documents,
            [PathBuf::from("/cache/more.ron"), PathBuf::from("/data/other.ron")]
        );

        let played = under(&["--capture", "end.png", "--arena", "--replay", "zone-trip.sreplay"]);
        assert!(
            matches!(&played.combat, Some(CombatOption::Replay { path, .. }) if path.as_path() == Path::new("/cache/zone-trip.sreplay"))
        );
        assert!(matches!(
            &played.offscreen,
            Some(Offscreen { mode: OffscreenMode::Capture { path, .. }, .. }) if path.as_path() == Path::new("/cache/end.png")
        ));
        let own = under(&["--capture", "/sdcard/end.png", "--replay", "/data/local/tmp/a.sreplay"]);
        assert!(matches!(&own.combat, Some(CombatOption::Replay { path, .. }) if path.starts_with("/data")));
        assert!(matches!(
            &own.offscreen,
            Some(Offscreen { mode: OffscreenMode::Capture { path, .. }, .. }) if path.starts_with("/sdcard")
        ));
    }

    /// The cues' decals draw unless `--decals off` says not, which only means something with `--cues`.
    #[test]
    fn decals_draw_unless_pinned_off() {
        let cues = ["--capture", "x.png", "--replay", "a.sreplay", "--cues"];
        assert_eq!(parse(&cues).unwrap().0.decals, None);
        assert_eq!(parse(&[&cues[..], &["--decals", "off"]].concat()).unwrap().0.decals, Some(false));
        assert_eq!(parse(&[&cues[..], &["--decals", "on"]].concat()).unwrap().0.decals, Some(true));
        assert!(parse(&[&cues[..], &["--decals", "maybe"]].concat()).unwrap_err().contains("on or off"));
        let plain = ["--capture", "x.png", "--replay", "a.sreplay", "--decals", "off"];
        assert!(parse(&plain).unwrap_err().contains("--decals needs --cues"));
    }

    /// A phone tier upscales along edges unless `--upscaler bilinear` says not (M5 L14); a desktop tier has
    /// nothing to take away.
    #[test]
    fn phones_upscale_along_edges_unless_pinned_bilinear() {
        use sapphire_render::quality::TierTable;
        let table = TierTable::shipped();
        let settings =
            |args: &[&str], tier| parse(args).unwrap().0.render_settings(table.get(tier).render_settings());
        let phone = ["--capture", "x.png", "--tier", "mobile-low"];
        assert!(settings(&phone, TierId::MobileLow).upscaler.edge());
        let edge = [&phone[..], &["--upscaler", "edge"]].concat();
        assert!(settings(&edge, TierId::MobileLow).upscaler.edge());
        let bilinear = [&phone[..], &["--upscaler", "bilinear"]].concat();
        assert_eq!(settings(&bilinear, TierId::MobileLow).upscaler, Upscaler::Bilinear);
        let desktop = ["--capture", "x.png", "--upscaler", "bilinear"];
        assert_eq!(settings(&desktop, TierId::DesktopHigh).upscaler, Upscaler::Bilinear);
        assert!(parse(&["--upscaler", "sharp"]).unwrap_err().contains("bilinear, edge or metal-fx"));
        // M6 W17b: MetalFX's spatial scaler with the tier's sharpen, in dev builds alone; nothing on a desktop tier.
        let metal_fx = [&phone[..], &["--upscaler", "metal-fx"]].concat();
        if cfg!(feature = "dev") {
            let Upscaler::Edge { sharpen } = table.get(TierId::MobileLow).upscaler else { panic!("edge") };
            assert_eq!(settings(&metal_fx, TierId::MobileLow).upscaler, Upscaler::MetalFx { sharpen });
            let desktop = ["--capture", "x.png", "--upscaler", "metal-fx"];
            assert_eq!(settings(&desktop, TierId::DesktopHigh).upscaler, Upscaler::Bilinear);
        } else {
            assert!(parse(&metal_fx).unwrap_err().contains("dev"));
        }
    }

    /// Effects' bends draw unless `--distortion off` says not, which means something with `--cues` or `--vfx`.
    #[test]
    fn bends_draw_unless_pinned_off() {
        let cues = ["--capture", "x.png", "--replay", "a.sreplay", "--cues"];
        assert_eq!(parse(&cues).unwrap().0.distortion, None);
        assert_eq!(parse(&[&cues[..], &["--distortion", "off"]].concat()).unwrap().0.distortion, Some(false));
        assert_eq!(parse(&[&cues[..], &["--distortion", "on"]].concat()).unwrap().0.distortion, Some(true));
        assert!(parse(&[&cues[..], &["--distortion", "maybe"]].concat()).unwrap_err().contains("on or off"));
        let show = ["--capture", "x.png", "--vfx", "distort-haze", "--distortion", "off"];
        assert_eq!(parse(&show).unwrap().0.distortion, Some(false));
        let plain = ["--capture", "x.png", "--replay", "a.sreplay", "--distortion", "off"];
        assert!(parse(&plain).unwrap_err().contains("--distortion needs --cues or --vfx"));
    }

    /// A recording in the arena is the same fight as `--fight`, written down: a phone has no other way to
    /// keep a session, and no keyboard to pass flags from. Elsewhere it stays as it was.
    #[test]
    fn a_recording_in_the_arena_is_a_fight_someone_plays() {
        let args = ["--arena", "--record", "a.sreplay", "--scenario", "arena-fight"];
        let (played, unknown) = parse(&args).unwrap();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert!(played.combat_input && played.cues && played.blade());
        assert_eq!(played.hud.map(|hud| hud.mode), Some(HudMode::Live));
        played.refuse_offscreen().expect("Android's windowed app can record too");
        assert!(!parse(&[&args[..], &["--blade", "off"]].concat()).unwrap().0.blade());

        let (plain, _) = parse(&["--record", "a.sreplay", "--scenario", "melee"]).unwrap();
        assert!(!plain.combat_input && !plain.cues && !plain.blade());
        assert_eq!(plain.hud, None);

        // A script needs no one, and draws what it did.
        let scripted = ["--capture", "x", "--arena", "--record", "a", "--scenario", "s", "--script", "p"];
        let (scripted, _) = parse(&scripted).unwrap();
        assert!(!scripted.combat_input && !scripted.cues && !scripted.blade());
        assert_eq!(scripted.hud, None);
    }

    /// A fight has no file: in a window whoever's there plays it on combat's bindings alone, anywhere else
    /// a script does, down the same path, and a script can stand in for them in a window too, which is how
    /// a phone fights for 15 minutes with no one holding it.
    #[test]
    fn a_fight_is_played_in_a_window_or_scripted_anywhere_else() {
        let (windowed, unknown) = parse(&["--arena", "--fight"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(windowed.combat, Some(CombatOption::Fight { script: None, party: false }));
        assert!(windowed.cues, "whoever's there gets the sparks and the sound");
        assert_eq!(windowed.hud.map(|hud| hud.mode), Some(HudMode::Live), "and the bars");
        assert!(windowed.offscreen.is_none());
        assert!(windowed.combat_input, "the sandbox's bindings would take the dodge off a pad");
        windowed.refuse_offscreen().expect("Android's windowed app can fight too");

        let scripted = Some(CombatOption::Fight { script: Some("idle".to_owned()), party: false });
        for offscreen in [&["--offscreen"][..], &["--capture", "x"], &["--bench", "10"]] {
            let args = [offscreen, &["--arena", "--fight", "--script", "idle"]].concat();
            let (options, _) = parse(&args).unwrap();
            assert_eq!(options.combat, scripted, "{offscreen:?}");
            assert!(!options.combat_input, "{offscreen:?}");
        }

        let refused = |args: &[&str], part: &str| {
            let error = parse(args).expect_err("refused");
            assert!(error.contains(part), "{args:?}: {error}");
        };
        let (unattended, unknown) = parse(&["--arena", "--fight", "--script", "fight-back"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(
            unattended.combat,
            Some(CombatOption::Fight { script: Some("fight-back".to_owned()), party: false })
        );
        assert!(unattended.offscreen.is_none());
        assert!(unattended.cues, "the whole load");
        assert_eq!(unattended.hud.map(|hud| hud.mode), Some(HudMode::Live));
        unattended.refuse_offscreen().expect("Android's windowed app runs it");

        refused(&["--fight"], "--arena");
        refused(&["--game", "title"], "--capture");
        refused(&["--game", "title", "--capture", "x", "--replay", "a"], "--replay");
        refused(&["--game", "over", "--capture", "x"], "--game expects");
        // What the game's capture can't reach is refused, not dropped.
        for (flag, value) in [
            ("--capture-frames", "4"),
            ("--capture-step", "2"),
            ("--capture-every", "6"),
            ("--draw-every", "50"),
            ("--aa", "off"),
            ("--msaa", "4"),
            ("--look-dev", "hero"),
            ("--zone", "lantern_ward"),
            ("--ui-game", "title"),
            ("--time-of-day", "18"),
            ("--wind", "2"),
        ] {
            let args = ["--game", "title", "--capture", "x", flag, value];
            refused(
                &args,
                &format!("--game draws the game's own scene a frame a tick, which {flag} doesn't reach"),
            );
        }
        refused(&["--game", "title", "--capture", "x", "--arena"], "which --arena doesn't reach");
        // The quality settings reach it, as a golden pins its tier.
        let (pinned, _) = parse(&["--game", "title", "--capture", "x", "--tier", "desktop-high"]).unwrap();
        assert_eq!(pinned.quality_settings().tier, Some(TierId::DesktopHigh));
        // With no save of its own, a continue with none named would draw the title, saying nothing.
        refused(&["--game", "continue", "--capture", "x"], "--progress names");
        refused(&["--progress", "saved.ron", "--capture", "x"], "--progress");
        let (game, _) = parse(&["--game", "continue", "--progress", "saved.ron", "--capture", "x"]).unwrap();
        assert_eq!(game.game.and_then(GameStart::command), Some(FlowCommand::Continue));
        assert_eq!(game.progress.as_deref(), Some(Path::new("saved.ron")));
        refused(&["--game-forward", "--capture", "x"], "--game-forward");
        refused(&["--game", "title", "--game-language", "fr", "--capture", "x"], "no \"fr\"");
        let (game, _) = parse(&[
            "--game",
            "continue",
            "--progress",
            "saved.ron",
            "--game-forward",
            "--game-language",
            "ja",
            "--game-draw-from",
            "161",
            "--game-photo",
            "--capture",
            "x",
        ])
        .unwrap();
        assert!(game.game_forward && game.game_photo);
        assert_eq!(game.game_language.as_deref(), Some("ja"));
        assert_eq!(game.game_draw_from, 161);
        refused(&["--game-draw-from", "161", "--capture", "x"], "--game-draw-from");
        refused(&["--game-photo", "--capture", "x"], "--game-photo");
        refused(&["--game", "title", "--game-photo", "--capture", "x"], "--game-photo");
        let court = ["--game", "continue", "--progress", "saved.ron", "--capture", "x"];
        let short = [&court[..], &["--capture-ticks", "20"]].concat();
        assert!(parse(&short).is_ok());
        refused(&[short.as_slice(), &["--game-photo"]].concat(), "--game-photo");
        assert!(parse(&[&court[..], &["--capture-ticks", "45", "--game-photo"]].concat()).is_ok());
        refused(&["--game", "title", "--game-draw-from", "late", "--capture", "x"], "expects a number");
        // A store's screen (M4 S5): a phone's three pixels a point, or a desktop's, with no touch controls.
        assert_eq!(game.display, game_ui::hud::OffscreenDisplay::default(), "as captures always drew");
        let (shot, _) =
            parse(&["--game", "title", "--display-scale", "3", "--no-touch-controls", "--capture", "x"])
                .unwrap();
        assert_eq!(shot.display, game_ui::hud::OffscreenDisplay { scale: 3.0, touch: false });
        let (shot, _) = parse(&["--hud", "live", "--no-touch-controls", "--capture", "x"]).unwrap();
        assert!(!shot.display.touch);
        refused(&["--display-scale", "2", "--capture", "x"], "need --game or --hud");
        refused(&["--no-touch-controls", "--capture", "x"], "need --game or --hud");
        refused(&["--game", "title", "--display-scale", "0", "--capture", "x"], "positive scale");
        refused(&["--arena", "--fight", "--capture", "x"], "no one's there");
        refused(&["--arena", "--fight", "--offscreen"], "no one's there");
        refused(&["--arena", "--fight", "--capture", "x", "--replay", "a"], "--replay");
        refused(&["--arena", "--fight", "--record", "a", "--scenario", "s"], "--record");
        refused(&["--arena", "--fight", "--scenario", "s"], "--scenario");
    }

    #[test]
    fn the_arena_takes_a_shot_and_the_town_s_character_and_sky() {
        assert_eq!(Options::default().arena, None);
        let (options, unknown) = parse(&["--arena"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(options.arena, Some(ArenaShot::Director));
        // A fight in a window takes a recording, played by the bindings.
        let (live, unknown) =
            parse(&["--arena", "--record", "fight.sreplay", "--scenario", "arena"]).unwrap();
        assert!(unknown.is_empty());
        assert!(live.combat.is_some() && live.arena.is_some());
        assert_eq!(options.look_dev, None);
        assert_eq!(options.character(), game_combat::playable::KIND);
        assert_eq!(options.sky(), lookdev::SKY);
        assert!(options.keeps_character_mesh());
        assert_eq!(parse(&["--arena", "--arena-shot", "over"]).unwrap().0.arena, Some(ArenaShot::Over));
        assert_eq!(parse(&["--arena-shot=follow", "--arena"]).unwrap().0.arena, Some(ArenaShot::Follow));
    }

    #[test]
    fn the_arena_refuses_what_the_look_dev_stage_refuses() {
        for excluded in [
            &["--look-dev", "hero"][..],
            &["--stage", "floor"],
            &["--environment"],
            &["--probes"],
            &["--foliage", "grove"],
            &["--outline-row"],
            &["--faces"],
            &["--rim-rig", "angles"],
            &["--hard-edges"],
        ] {
            let args: Vec<&str> = ["--arena"].iter().chain(excluded).copied().collect();
            let error = parse(&args).expect_err(&format!("{args:?} isn't a scene"));
            assert!(error.contains("--arena is a scene of its own"), "{args:?}: {error}");
            assert!(error.contains(excluded[0]), "{args:?}: {error}");
        }
    }

    #[test]
    fn a_party_needs_the_arena_and_a_fight() {
        assert!(!Options::default().party);
        let fight = ["--record", "fight.sreplay", "--scenario", "party"];
        let (options, _) = parse(&["--arena", "--party", fight[0], fight[1], fight[2], fight[3]]).unwrap();
        assert!(options.party);
        let error = parse(&["--party", fight[0], fight[1], fight[2], fight[3]]).expect_err("no arena");
        assert!(error.contains("needs --arena"), "{error}");
        let error = parse(&["--arena", "--party"]).expect_err("no fight");
        assert!(error.contains("needs --replay, --record or --fight"), "{error}");
        let (fighting, _) = parse(&["--arena", "--fight", "--party"]).unwrap();
        assert_eq!(fighting.combat, Some(CombatOption::Fight { script: None, party: true }));
    }

    #[test]
    fn the_arena_s_other_flags_need_it() {
        const INTRO: &str = "--timeline=8f1c2a6e-5b7d-4e39-9a10-2c64d7e0b311";
        assert!(parse(&["--arena", INTRO]).unwrap().0.timeline.is_some());
        assert!(parse(&[INTRO]).unwrap_err().contains("--arena"));
        assert!(parse(&["--arena", "--arena-shot", "follow", INTRO]).unwrap_err().contains("director"));
        assert!(parse(&["--arena", "--timeline", "soon"]).unwrap_err().contains("UUID"));
        let error = parse(&["--arena-shot", "over"]).expect_err("no arena");
        assert!(error.contains("needs --arena"), "{error}");
        let error = parse(&["--arena", "--arena-shot", "near"]).expect_err("no such shot");
        assert!(error.contains("follow") && error.contains("over"), "{error}");
    }

    /// Only the arena's colliders draw with no fight: elsewhere there are none, and a volume is a fight's.
    #[test]
    fn the_arena_draws_its_colliders_with_no_fight() {
        assert_eq!(
            parse(&["--arena", "--debug-draw", "colliders"]).unwrap().0.debug_draw,
            Some(DebugDraw::Views(CombatViews::COLLIDERS)),
        );
        let refused: [&[&str]; 3] = [
            &["--debug-draw", "colliders"],
            &["--arena", "--debug-draw", "volumes"],
            &["--arena", "--debug-draw", "combat"],
        ];
        for args in refused {
            let error = parse(args).expect_err("no fight");
            assert!(error.contains("--replay or --record"), "{args:?}: {error}");
        }
    }

    /// The traversal view (M6 A20) is a `dev` build's: a shipping build refuses it by name, saying which builds
    /// have it.
    #[cfg(not(feature = "dev"))]
    #[test]
    fn a_shipping_build_refuses_the_traversal_view_naming_dev() {
        let replay = ["--capture", "x", "--replay", "a", "--debug-draw", "traversal"];
        let error = parse(&replay).expect_err("a shipping build has no traversal view");
        assert!(error.contains("traversal") && error.contains("`dev`"), "{error}");
    }

    /// A `dev` build takes the traversal view, which needs a fight as the combat views do.
    #[cfg(feature = "dev")]
    #[test]
    fn a_dev_build_takes_the_traversal_view_with_a_fight() {
        let replay = ["--capture", "x", "--replay", "a", "--debug-draw", "traversal"];
        assert_eq!(parse(&replay).unwrap().0.debug_draw, Some(DebugDraw::Traversal));
        let error = parse(&["--debug-draw", "traversal"]).expect_err("no fight");
        assert!(error.contains("--replay or --record"), "{error}");
    }

    /// The view of holds (M7 I7) is a `dev` build's too, and needs no fight: a shipping build refuses it by name.
    #[test]
    fn only_a_dev_build_takes_the_view_of_holds() {
        let parsed = parse(&["--look-dev", "hero", "--graph", "handshake", "--debug-draw", "holds"]);
        #[cfg(feature = "dev")]
        assert_eq!(parsed.unwrap().0.debug_draw, Some(DebugDraw::Holds));
        #[cfg(not(feature = "dev"))]
        {
            let error = parsed.expect_err("a shipping build has no such view");
            assert!(error.contains("holds") && error.contains("`dev`"), "{error}");
        }
    }

    #[test]
    fn debug_draw_is_named_on_the_command_line() {
        assert_eq!(Options::default().debug_draw, None);
        let (options, unknown) = parse(&["--debug-draw", "shapes"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(options.debug_draw, Some(DebugDraw::Demo(DebugDrawDemo::Shapes)));
        assert_eq!(
            parse(&["--debug-draw=lines:2000"]).unwrap().0.debug_draw,
            Some(DebugDraw::Demo(DebugDrawDemo::Lines(2000)))
        );
        assert!(parse(&["--debug-draw", "circles"]).is_err());
        // The views of a fight have nothing to show without one.
        let error = parse(&["--debug-draw", "volumes"]).expect_err("no fight");
        assert!(error.contains("--replay or --record"), "{error}");
        let (options, _) = parse(&["--capture", "x", "--replay", "a", "--debug-draw", "combat"]).unwrap();
        assert!(matches!(options.debug_draw, Some(DebugDraw::Views(_))));
        assert!(parse(&["--record", "a", "--scenario", "s", "--debug-draw", "colliders"]).is_ok());
    }

    #[test]
    fn a_cull_pose_needs_a_scale_view_a_capture_and_five_numbers() {
        let with = |args: &[&str]| {
            let args: Vec<&str> = ["--capture", "x.png"].into_iter().chain(args.iter().copied()).collect();
            parse(&args)
        };
        let (options, _) = with(&["--debug-view", "culling", "--debug-cull-from", "1, 2,-3,90,-10"]).unwrap();
        let pose = options.debug_cull_from.expect("a pose");
        assert_eq!(pose.position, Vec3::new(1.0, 2.0, -3.0));
        assert!(
            (pose.yaw - 90f32.to_radians()).abs() < 1e-6 && (pose.pitch + 10f32.to_radians()).abs() < 1e-6
        );
        for view in DebugView::SCALE {
            assert!(with(&["--debug-view", view.name(), "--debug-cull-from=0,0,0,0,0"]).is_ok(), "{view:?}");
        }
        for args in [
            &["--debug-cull-from", "0,0,0,0,0"][..],
            &["--debug-view", "overdraw", "--debug-cull-from", "0,0,0,0,0"],
            &["--debug-view", "off", "--debug-cull-from", "0,0,0,0,0"],
        ] {
            let error = with(args).unwrap_err();
            assert!(error.contains("needs --debug-view levels, textures, culling, runs"), "{error}");
        }
        let error = parse(&["--debug-view", "levels", "--debug-cull-from", "0,0,0,0,0"]).unwrap_err();
        assert!(error.contains("needs --capture"), "no window: {error}");
        for raw in ["0,0,0,0", "0,0,0,0,0,0", "0,0,x,0,0", "0,0,0,0,90", "0,0,inf,0,0"] {
            let error = with(&["--debug-view", "levels", "--debug-cull-from", raw]).unwrap_err();
            assert!(error.contains("expects X,Y,Z,YAW,PITCH"), "{raw}: {error}");
        }
        assert_eq!(Options::default().debug_cull_from, None);
    }

    #[test]
    fn the_debug_view_is_named_on_the_command_line() {
        let (options, unknown) = parse(&["--debug-view", "overdraw"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(options.debug_view, Some(DebugView::Overdraw));
        assert_eq!(parse(&["--debug-view=Wireframe"]).unwrap().0.debug_view, Some(DebugView::Wireframe));
        assert_eq!(parse(&["--debug-view", "off"]).unwrap().0.debug_view, Some(DebugView::Off));
        assert_eq!(Options::default().debug_view, None);
        let error = parse(&["--debug-view", "normals"]).unwrap_err();
        assert!(error.contains("off, wireframe, overdraw, lights"), "{error}");
    }

    #[test]
    fn the_color_vision_is_named_on_the_command_line() {
        use sapphire_look::Dichromacy;
        let (options, unknown) = parse(&["--color-vision", "deuteranopia"]).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(options.color_vision, Some(ColorVision::Simulated(Dichromacy::Deuteranopia)));
        assert_eq!(parse(&["--color-vision=off"]).unwrap().0.color_vision, Some(ColorVision::Off));
        assert_eq!(Options::default().color_vision, None);
        let error = parse(&["--color-vision", "achromatopsia"]).unwrap_err();
        assert!(error.contains("off, protanopia, deuteranopia, tritanopia"), "{error}");
    }

    #[test]
    fn fresh_scenes_apply_the_world_and_motion_tier_with_or_without_overrides() {
        let (overrides, _) = parse(&["--arena", "--anim-levels", "off", "--caustics", "off"]).unwrap();
        for options in [Options::default(), overrides] {
            for tier in TierId::ALL {
                let mut scene =
                    Scene::with_character(sapphire_render::MeshHandle::from_raw(0), [[0.0; 3]; 2], false);
                options.configure_scene(&mut scene, tier).unwrap();
                assert_eq!(scene.motion_tier(), tier);
                assert_eq!(scene.world_effects_mut().budget(), sapphire_world::effects::world_budget(tier));
            }
        }
    }

    #[test]
    fn outline_options_set_the_scenes_the_lens_and_the_cutoff_scale() {
        let args = ["--outline-row", "--hard-edges", "--fov", "20", "--zoom=0.6", "--outline-distance", "0"];
        let (options, _) = parse(&args).unwrap();
        assert!(options.outline_row && options.hard_edges);
        assert_eq!((options.fov, options.zoom, options.outline_distance), (Some(20.0), Some(0.6), Some(0.0)));
        let defaults = Options::default();
        assert!(!defaults.outline_row && !defaults.hard_edges);
        assert_eq!((defaults.fov, defaults.zoom, defaults.outline_distance), (None, None, None));
        assert!(parse(&["--fov", "2"]).is_err());
        assert!(parse(&["--fov", "150"]).is_err());
        assert!(parse(&["--zoom", "0"]).is_err());
        assert!(parse(&["--zoom", "inf"]).is_err());
        assert!(parse(&["--outline-distance", "-1"]).is_err());
        assert!(parse(&["--outline-distance", "5"]).is_err());
    }

    #[test]
    fn a_rung_holds_the_ladder_down() {
        assert_eq!(parse(&["--rung", "3"]).unwrap().0.rung, Some(3));
        assert_eq!(Options::default().rung, None);
        assert!(parse(&["--rung", "9"]).unwrap_err().contains("0 to 8"));
        assert!(parse(&["--rung", "-1"]).is_err());
    }

    #[test]
    fn look_dev_rigs_take_their_layouts() {
        assert_eq!(parse(&["--faces"]).unwrap().0.faces, Some(FaceLayout::Lights));
        assert_eq!(parse(&["--faces", "--face-layout", "turn"]).unwrap().0.faces, Some(FaceLayout::Turn));
        assert_eq!(parse(&["--face-layout=hair", "--faces"]).unwrap().0.faces, Some(FaceLayout::Hair));
        let gi = parse(&["--faces", "--face-layout", "gi-clamped"]).unwrap().0.faces;
        assert_eq!(gi, Some(FaceLayout::GiClamped));
        assert!(parse(&["--face-layout", "hair"]).is_err(), "a layout needs the rig");
        assert!(parse(&["--faces", "--face-layout", "bangs"]).is_err());
        assert_eq!(parse(&["--rim-rig", "backlit"]).unwrap().0.rim_rig, Some(RimLayout::Backlit));
        assert!(parse(&["--rim-rig", "front"]).is_err());
        assert!(parse(&["--faces", "--rim-rig", "angles"]).is_err(), "one rig frames the camera");
        let defaults = Options::default();
        assert_eq!((defaults.faces, defaults.rim_rig), (None, None));
    }

    #[test]
    fn hot_reload_is_on_unless_turned_off() {
        assert!(!parse(&[]).unwrap().0.no_hot_reload);
        assert!(parse(&["--serial-passes"]).unwrap().0.serial_passes && !Options::default().serial_passes);
        let (options, unknown) = parse(&["--no-hot-reload", "--bench", "10"]).unwrap();
        assert!(options.no_hot_reload && unknown.is_empty());
    }

    /// A replay under `~/` is in the app's home: an iPhone's data container (M6 X3).
    #[test]
    fn a_replay_in_the_home_is_found_there() {
        let home = Some(std::ffi::OsString::from("/container"));
        assert_eq!(in_home("~/tmp/a.sreplay", home.clone()), Path::new("/container/tmp/a.sreplay"));
        assert_eq!(in_home("tmp/a.sreplay", home), Path::new("tmp/a.sreplay"));
        assert_eq!(in_home("~/tmp/a.sreplay", None), Path::new("~/tmp/a.sreplay"));
    }

    /// `--seconds` (M6 X3) ends a window by the real clock, and only a window.
    #[test]
    fn a_window_may_end_by_the_clock() {
        let (options, _) = parse(&["--seconds", "1800"]).unwrap();
        assert_eq!(options.time_limit, Some(std::time::Duration::from_secs(1800)));
        assert!(parse(&["--seconds", "0"]).is_err() && parse(&["--seconds", "-1"]).is_err());
        assert!(parse(&["--seconds", "5", "--bench", "10"]).unwrap_err().contains("--seconds"));
        assert!(parse(&["--seconds", "5", "--capture", "x.png"]).unwrap_err().contains("--seconds"));
    }

    /// `--no-audio` (M6 X3) keeps a window silent, a zone's and a fight's sounds with it, and takes no value.
    #[test]
    fn audio_opens_unless_turned_off() {
        assert!(!parse(&[]).unwrap().0.no_audio);
        let (options, unknown) = parse(&["--no-audio"]).unwrap();
        assert!(options.no_audio && unknown.is_empty());
        assert!(parse(&["--no-audio=true"]).unwrap_err().contains("takes no value"));
    }

    #[test]
    fn live_link_listens_dials_or_is_off() {
        assert_eq!(parse(&[]).unwrap().0.live_link, None, "the default: loopback");
        let live_link = |arg: &str| parse(&["--live-link", arg]).map(|(options, _)| options.live_link);
        assert_eq!(live_link("off"), Ok(Some(LiveLinkOption::Off)));
        let lan: SocketAddr = "0.0.0.0:7811".parse().unwrap();
        assert_eq!(live_link("0.0.0.0:7811"), Ok(Some(LiveLinkOption::Listen(lan))));
        assert_eq!(live_link("listen=0.0.0.0:7811"), Ok(Some(LiveLinkOption::Listen(lan))));
        let host: SocketAddr = "127.0.0.1:7811".parse().unwrap();
        assert_eq!(live_link("connect=127.0.0.1:7811"), Ok(Some(LiveLinkOption::Connect(host))));
        assert_eq!(
            parse(&["--live-link=connect=[::1]:7811"]).unwrap().0.live_link,
            Some(LiveLinkOption::Connect("[::1]:7811".parse().unwrap()))
        );
        assert!(
            live_link("localhost:7811").unwrap_err().contains("127.0.0.1:7811"),
            "an address, not a name"
        );
        assert!(live_link("connect=7811").is_err());
        if cfg!(feature = "dev") {
            let (options, _) =
                parse(&["--live-link", "listen=127.0.0.1:0", "--live-link-address", "link.txt"]).unwrap();
            assert_eq!(options.live_link_address, Some(PathBuf::from("link.txt")));
            for dials in ["off", "connect=127.0.0.1:7811"] {
                let refused = parse(&["--live-link", dials, "--live-link-address", "link.txt"]).unwrap_err();
                assert!(refused.contains("listens"), "{refused}");
            }
            assert!(parse(&["--offscreen", "--quit-on-stdin-eof"]).unwrap().0.quit_on_stdin_eof);
            for elsewhere in [&["--quit-on-stdin-eof"][..], &["--bench", "1", "--quit-on-stdin-eof"]] {
                assert!(parse(elsewhere).unwrap_err().contains("--offscreen"), "{elsewhere:?}");
            }
            let (options, _) = parse(&["--offscreen", "--offline-audio", "--cue", "swing"]).unwrap();
            assert!(options.offline_audio && options.cue.is_some(), "an offscreen run mixes a cue offline");
            assert!(parse(&["--offline-audio"]).unwrap_err().contains("--offscreen"));
            assert!(parse(&["--capture", "x.png", "--offline-audio"]).unwrap_err().contains("--offscreen"));
            assert!(parse(&["--offscreen", "--offline-audio"]).unwrap_err().contains("--cue"));
        } else {
            assert!(parse(&["--offscreen", "--offline-audio"]).unwrap_err().contains("dev"));
            assert!(parse(&["--live-link-address", "link.txt"]).unwrap_err().contains("dev"));
            assert!(parse(&["--quit-on-stdin-eof"]).unwrap_err().contains("dev"));
        }
        assert!(live_link("dial=127.0.0.1:7811").is_err());
    }

    /// A run a person drives listens on the default address unless told otherwise; a capture, a bench and a
    /// contact sheet only where `--live-link` says (M6 line 51), so no tool another process points there reaches
    /// what they draw or time.
    #[cfg(feature = "dev")]
    #[test]
    fn only_a_run_a_person_drives_listens_unasked() {
        let choice = |args: &[&str]| parse(args).unwrap().0.live_link_choice();
        assert_eq!(choice(&[]), LiveLinkChoice::Loopback, "the window");
        assert_eq!(choice(&["--offscreen"]), LiveLinkChoice::Loopback);
        let own = LiveLinkChoice::Given(LiveLinkOption::Listen("127.0.0.1:0".parse().unwrap()));
        assert_eq!(choice(&["--offscreen", "--live-link", "listen=127.0.0.1:0"]), own);
        for run in [&["--capture", "x.png"][..], &["--bench", "10"], &["--contact-sheet", "idle", "x.png"]] {
            assert_eq!(choice(run), LiveLinkChoice::Unasked, "{run:?}");
            assert_eq!(choice(&[run, &["--live-link", "listen=127.0.0.1:0"]].concat()), own, "{run:?}");
            let off = choice(&[run, &["--live-link", "off"]].concat());
            assert_eq!(off, LiveLinkChoice::Given(LiveLinkOption::Off), "{run:?}");
            let refused = parse(&[run, &["--live-link-address", "link.txt"]].concat()).unwrap_err();
            assert!(refused.contains("listens only where --live-link says"), "{run:?}: {refused}");
            let asked =
                [run, &["--live-link", "listen=127.0.0.1:0", "--live-link-address", "link.txt"]].concat();
            assert_eq!(
                parse(&asked).unwrap().0.live_link_address,
                Some(PathBuf::from("link.txt")),
                "{run:?}"
            );
        }
        assert!(parse(&["--offscreen", "--live-link-address", "link.txt"]).is_ok(), "on the default address");
    }

    /// No golden scene's capture listens (M6 line 51): every scene of `tests/golden/scenes.ron`, its command line
    /// as the golden runner gives it, has no link for a tool on this machine to reach, the editor's tests' and
    /// another checkout's included.
    #[cfg(feature = "dev")]
    #[test]
    fn no_golden_scene_listens() {
        let goldens = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden");
        let scenes = sapphire_testkit::scenes::scenes(&goldens).expect("the goldens' scenes");
        assert!(scenes.iter().any(|scene| scene.dev), "some play in the development sandbox");
        for scene in &scenes {
            let line: Vec<&str> =
                ["--capture", "x.png"].into_iter().chain(scene.args.iter().map(String::as_str)).collect();
            let (options, _) = parse(&line).unwrap_or_else(|error| panic!("{}: {error}", scene.name));
            // Unasked, or a row's own pin of `--live-link off`; never a link.
            let choice = options.live_link_choice();
            assert!(
                matches!(choice, LiveLinkChoice::Unasked | LiveLinkChoice::Given(LiveLinkOption::Off)),
                "{}: {choice:?}",
                scene.name
            );
        }
    }

    #[test]
    fn the_debug_overlay_takes_an_optional_inline_panel_list() {
        let (options, unknown) = parse(&["--debug-overlay", "--frames", "5"]).unwrap();
        assert_eq!((options.debug_overlay.as_deref(), options.frame_limit), (Some(""), Some(5)));
        assert!(unknown.is_empty(), "the next argument is not its value");
        let (options, _) = parse(&["--capture", "a.png", "--debug-overlay=stats,graph"]).unwrap();
        assert_eq!(options.debug_overlay.as_deref(), Some("stats,graph"));
        assert_eq!(parse(&[]).unwrap().0.debug_overlay, None);
    }

    #[test]
    fn parses_offscreen_modes_in_any_order() {
        let (options, _) =
            parse(&["--size", "640x360", "--capture", "out.png", "--capture-ticks", "5"]).unwrap();
        assert_eq!(
            options.offscreen,
            Some(Offscreen {
                mode: OffscreenMode::Capture {
                    path: "out.png".into(),
                    ticks: 5,
                    frames: CaptureFrames::default(),
                    every: None
                },
                width: 640,
                height: 360
            })
        );
        let (options, _) = parse(&["--capture", "a.png"]).unwrap();
        assert_eq!(
            options.offscreen,
            Some(Offscreen {
                mode: OffscreenMode::Capture {
                    path: "a.png".into(),
                    ticks: 90,
                    frames: CaptureFrames::default(),
                    every: None
                },
                width: 1920,
                height: 1080
            })
        );
        let (options, _) = parse(&["--bench", "300", "--msaa", "2"]).unwrap();
        assert_eq!(
            options.offscreen,
            Some(Offscreen { mode: OffscreenMode::Bench { frames: 300 }, width: 1920, height: 1080 })
        );
        assert_eq!(options.msaa, Some(Msaa::X2));
        let (options, _) = parse(&["--look-dev", "hero", "--offscreen", "--size", "1280x720"]).unwrap();
        assert_eq!(
            options.offscreen,
            Some(Offscreen { mode: OffscreenMode::Serve, width: 1280, height: 720 })
        );
        // These end by their own frames, and nobody plays them.
        for mode in [&["--capture", "a.png"][..], &["--bench", "300"], &["--contact-sheet", "idle", "a.png"]]
        {
            for (extra, why) in
                [(&["--frames", "5"][..], "--frames"), (&["--combat-input"], "--combat-input")]
            {
                let error = parse(&[mode, extra].concat()).unwrap_err();
                assert!(error.starts_with(why), "{mode:?}: {error}");
            }
        }
        assert!(parse(&["--offscreen", "--combat-input"]).unwrap_err().starts_with("--combat-input"));
        let (options, _) = parse(&["--offscreen", "--frames", "600"]).unwrap();
        assert_eq!(
            (options.offscreen, options.frame_limit),
            (Some(Offscreen { mode: OffscreenMode::Serve, width: 1920, height: 1080 }), Some(600)),
            "--frames ends it"
        );
        assert!(is_offscreen_flag("--offscreen"), "never opens the window");
        assert!(parse(&["--offscreen", "--bench", "10"]).is_err(), "exclusive");
        assert!(parse(&["--offscreen", "--capture", "a.png"]).is_err(), "exclusive");
        assert!(parse(&["--offscreen", "--capture-ticks", "4"]).is_err(), "needs --capture");
    }

    #[test]
    fn the_exit_storm_trace_runs_from_tick_one_to_six_hundred() {
        let mut args: Vec<_> = "--zone nature --weather-state storm --strike 5,0,600 --view 0,-60 \
            --no-hot-reload --live-link off --size 640x360 --capture storm.png --capture-frames 600 --capture-step 1"
            .split_whitespace()
            .collect();
        assert!(parse(&args).is_err(), "the default last tick is too early");
        args.extend(["--capture-ticks", "600"]);
        let (options, unknown) = parse(&args).unwrap();
        assert!(unknown.is_empty());
        let Some(Offscreen { mode: OffscreenMode::Capture { ticks, frames, .. }, .. }) = options.offscreen
        else {
            panic!("a capture");
        };
        assert_eq!((frames.first_tick(ticks), ticks, frames.count), (Some(1), 600, 600));
    }

    #[test]
    fn captures_draw_frames_up_to_their_tick() {
        let (options, _) = parse(&[
            "--capture",
            "a.png",
            "--capture-frames",
            "32",
            "--capture-step=1",
            "--capture-ticks",
            "90",
        ])
        .unwrap();
        let Some(Offscreen { mode: OffscreenMode::Capture { ticks, frames, .. }, .. }) = options.offscreen
        else {
            panic!("a capture");
        };
        assert_eq!((ticks, frames), (90, CaptureFrames { count: 32, step: 1 }));
        assert_eq!(frames.first_tick(ticks), Some(59), "the last of 32 frames a tick apart is tick 90");
        assert_eq!(CaptureFrames { count: 32, step: 0 }.first_tick(90), Some(90), "still frames");
        assert_eq!(CaptureFrames::default().first_tick(0), Some(0));
        assert!(parse(&["--capture", "a.png", "--capture-frames", "0"]).is_err());
        assert!(
            parse(&[
                "--capture",
                "a.png",
                "--capture-ticks",
                "10",
                "--capture-frames",
                "12",
                "--capture-step",
                "1"
            ])
            .is_err(),
            "would start before tick 0"
        );
        assert!(parse(&["--bench", "10", "--capture-frames", "4"]).is_err(), "needs --capture");
        assert!(parse(&["--capture-step", "1"]).is_err(), "needs --capture");
    }

    #[test]
    fn a_forced_frame_cap_applies_before_the_first_offscreen_frame() {
        let tiers = sapphire_render::quality::TierTable::shipped();
        let rate = |tier, rung: &str| parse(&["--rung", rung]).unwrap().0.initial_frame_rate(tiers.get(tier));
        assert_eq!(rate(TierId::DesktopLow, "4"), 60);
        assert_eq!(rate(TierId::DesktopLow, "5"), 30);
        assert_eq!(rate(TierId::MobileLow, "0"), 30);
        let every = KeepEvery { ticks: NonZeroU32::new(1).unwrap(), step: None };
        let cap = NonZeroU32::new(rate(TierId::DesktopLow, "5"));
        assert!(every.frames(5, cap).is_err());
        let explicit = KeepEvery { step: NonZeroU32::new(1), ..every };
        assert_eq!(explicit.frames(5, cap).unwrap().step, 1);
    }

    /// `--capture-every` (M6 W25) plays at the tier's frame rate unless `--capture-step` says, and refuses in words
    /// what it can't reach.
    #[test]
    fn a_sequence_plays_at_the_tiers_rate_and_says_what_it_refuses() {
        let sequence = ["--capture", "a.png", "--capture-ticks", "90", "--capture-frames", "31"];
        let every = |more: &[&str]| {
            let (options, _) = parse(&[&sequence[..], more].concat()).unwrap();
            match options.offscreen.map(|run| run.mode) {
                Some(OffscreenMode::Capture {
                    ticks: 90,
                    frames: CaptureFrames { count: 31, .. },
                    every,
                    ..
                }) => every,
                mode => panic!("a capture: {mode:?}"),
            }
        };
        assert_eq!(every(&[]), None);
        let plays = |more: &[&str], rate: u32| {
            every(more).expect("a sequence").frames(31, NonZeroU32::new(rate)).map(|frames| frames.step)
        };
        let six = ["--capture-every", "6"];
        assert_eq!((plays(&six, 60), plays(&six, 30)), (Ok(1), Ok(2)), "the tier's rate");
        assert_eq!(plays(&[&six[..], &["--capture-step", "1"]].concat(), 30), Ok(1), "or the other");
        assert_eq!(plays(&[&six[..], &["--capture-step", "2"]].concat(), 60), Ok(2));
        assert_eq!(plays(&["--capture-every", "5"], 60), Ok(1));
        let error = plays(&["--capture-every", "5"], 30).expect_err("between a 30 fps tier's frames");
        assert!(error.contains("multiple") && error.contains("30 frames a second"), "{error}");
        let error = plays(&["--capture-every", "31"], 60).expect_err("only the last");
        assert!(error.contains("the last frame alone"), "{error}");
        assert_eq!(plays(&["--capture-every", "30"], 60), Ok(1), "the first and the last");
        let refused = |args: &[&str], word: &str| {
            let error = parse(args).expect_err("refused");
            assert!(error.contains("--capture-every") && error.contains(word), "{args:?}: {error}");
        };
        for every in ["0", "-6", "often"] {
            refused(&[&sequence[..], &["--capture-every", every]].concat(), "at least 1");
        }
        refused(
            &[&sequence[..], &["--capture-every", "6", "--capture-step", "0"]].concat(),
            "--capture-step 0",
        );
        refused(&[&sequence[..], &["--capture-every", "5", "--capture-step", "2"]].concat(), "multiple");
        refused(
            &[&sequence[..], &["--capture-every", "62", "--capture-step", "2"]].concat(),
            "the last frame alone",
        );
        refused(&[&sequence[..], &["--capture-every", "6", "--draw-every", "4"]].concat(), "--draw-every");
        refused(&["--capture", "a.png", "--capture-every", "6"], "--capture-frames");
        refused(&["--capture", "a.png", "--capture-frames", "1", "--capture-every", "6"], "at least 2");
        refused(&["--bench", "10", "--capture-every", "6"], "needs --capture");
        refused(&["--offscreen", "--capture-every", "6"], "needs --capture");
        refused(&["--contact-sheet", "Hit_A", "a.png", "--capture-every", "6"], "needs --capture");
        refused(&["--capture-every", "6"], "needs --capture");
        refused(&["--game", "title", "--capture", "a.png", "--capture-every", "6"], "a frame a tick");
        let early = ["--capture", "a.png", "--capture-ticks", "10", "--capture-frames", "12"];
        let error = parse(&[&early[..], &["--capture-every", "2"]].concat()).expect_err("refused");
        assert!(error.contains("before tick 0"), "{error}");
    }

    #[test]
    fn antialiasing_options_pick_the_technique() {
        let taa_tier = RenderSettings { msaa: Msaa::Off, temporal: true, ..RenderSettings::default() };
        let mobile = RenderSettings { msaa: Msaa::X4, ..RenderSettings::default() };
        let settings = |args: &[&str], tier| parse(args).unwrap().0.render_settings(tier);
        let aa = |settings: RenderSettings| (settings.msaa, settings.temporal);
        assert_eq!(aa(settings(&[], taa_tier)), (Msaa::Off, true), "the tier's");
        assert_eq!(
            aa(settings(&["--aa", "msaa"], taa_tier)),
            (Msaa::X4, false),
            "4× where the tier has none"
        );
        assert_eq!(aa(settings(&["--aa=msaa", "--msaa", "8"], taa_tier)), (Msaa::X8, false));
        assert_eq!(aa(settings(&["--aa", "taa"], mobile)), (Msaa::Off, true));
        assert_eq!(aa(settings(&["--aa", "taa", "--msaa", "4"], mobile)), (Msaa::X4, true), "both");
        assert_eq!(aa(settings(&["--aa", "off"], mobile)), (Msaa::Off, false));
        assert_eq!(
            aa(settings(&["--msaa", "2"], taa_tier)),
            (Msaa::X2, true),
            "--msaa alone keeps the tier's TAA"
        );
        assert!(parse(&["--aa", "fxaa"]).is_err());

        let (options, _) = parse(&["--spin", "3"]).unwrap();
        assert_eq!(options.spin, Some(3.0));
        assert!(parse(&["--spin", "inf"]).is_err());
    }

    #[test]
    fn boolean_flags_refuse_inline_values() {
        for flag in ["--lights=false", "--no-hot-reload=false", "--offscreen=false", "--fight=true"] {
            let error = parse(&[flag]).unwrap_err();
            assert!(error.contains("takes no value"), "{flag}: {error}");
        }
        let (_, unknown) = parse(&["--platform-option=false"]).unwrap();
        assert_eq!(unknown, ["--platform-option=false"]);
    }

    #[test]
    fn a_contact_sheet_cannot_play_a_device_cue() {
        let error = parse(&["--contact-sheet", "light_1", "sheet.png", "--cue", "hit"]).unwrap_err();
        assert!(error.contains("--cue") && error.contains("--contact-sheet"), "{error}");
    }

    #[test]
    fn keeps_unknown_arguments() {
        let (options, unknown) = parse(&["-NSDocumentRevisionsDebugMode", "YES"]).unwrap();
        assert_eq!(options, Options::default());
        assert_eq!(unknown, ["-NSDocumentRevisionsDebugMode", "YES"]);
    }

    #[test]
    fn replays_and_recordings_go_with_a_capture_or_a_bench() {
        let (options, _) = parse(&["--capture", "x.png", "--replay", "a.sreplay"]).unwrap();
        let replay = |to_end| CombatOption::Replay { path: PathBuf::from("a.sreplay"), to_end };
        assert_eq!(options.combat, Some(replay(true)));
        let (options, _) =
            parse(&["--capture", "x.png", "--replay=a.sreplay", "--capture-ticks", "30"]).unwrap();
        assert_eq!(options.combat, Some(replay(false)));
        let (options, _) = parse(&["--bench", "10", "--replay", "a.sreplay"]).unwrap();
        assert_eq!(options.combat, Some(replay(true)));
        // Through a trip, to a tick of the replay's (M5 M6): only a capture of a tick before its end.
        let through = [
            "--capture",
            "x.png",
            "--replay",
            "a.sreplay",
            "--capture-ticks",
            "30",
            "--capture-through-trips",
        ];
        assert!(parse(&through).unwrap().0.capture_through_trips);
        for args in [&through[..4], &["--bench", "10", "--replay", "a.sreplay"][..]] {
            let error = parse(&[args, &["--capture-through-trips"]].concat()).expect_err("refused");
            assert!(error.contains("--capture-through-trips"), "{args:?}: {error}");
        }
        let (options, _) =
            parse(&["--bench", "10", "--record", "a.sreplay", "--scenario", "s", "--script", "p"]).unwrap();
        assert_eq!(
            options.combat,
            Some(CombatOption::Record {
                path: PathBuf::from("a.sreplay"),
                scenario: "s".to_owned(),
                script: Some("p".to_owned()),
            })
        );
        // The windowed app records whoever's playing: it has no offscreen mode to refuse.
        let (options, _) = parse(&["--record", "a.sreplay", "--scenario", "s"]).unwrap();
        assert_eq!(
            options.combat,
            Some(CombatOption::Record {
                path: PathBuf::from("a.sreplay"),
                scenario: "s".to_owned(),
                script: None,
            })
        );
        assert!(options.offscreen.is_none());
        options.refuse_offscreen().expect("Android's windowed app can record too");

        let refused = |args: &[&str], part: &str| {
            let error = parse(args).expect_err("refused");
            assert!(error.contains(part), "{args:?}: {error}");
        };
        // A capture of its end draws as many frames as it likes: that's checked once it's read.
        assert!(
            parse(&["--capture", "x", "--replay", "a", "--capture-frames", "200", "--capture-step", "1"])
                .is_ok()
        );
        refused(
            &[
                "--capture",
                "x",
                "--replay",
                "a",
                "--capture-ticks",
                "90",
                "--capture-frames",
                "200",
                "--capture-step",
                "1",
            ],
            "before tick 0",
        );
        // A replay has nothing to show in a window yet, and a window's recording is of its player.
        refused(&["--replay", "a.sreplay"], "--capture");
        refused(&["--record", "a", "--scenario", "s", "--script", "p"], "--capture");
        refused(&["--offscreen", "--replay", "a.sreplay"], "--capture");
        // Nothing without a window has a player, so `--offscreen` plays a script (M2 T2).
        refused(&["--offscreen", "--record", "a", "--scenario", "s"], "no one's there");
        parse(&["--offscreen", "--record", "a", "--scenario", "s", "--script", "p"]).unwrap();
        refused(&["--capture", "x", "--record", "a", "--scenario", "s"], "--script");
        refused(&["--bench", "10", "--record", "a", "--scenario", "s"], "--script");
        refused(&["--record", "a"], "--scenario");
        refused(&["--capture", "x", "--record", "a"], "--scenario");
        refused(&["--capture", "x", "--scenario", "s"], "--record");
        refused(&["--capture", "x", "--replay", "a", "--scenario", "s"], "--record");
        refused(&["--capture", "x", "--replay", "a", "--record", "b"], "exclusive");
        refused(&["--capture", "x", "--replay"], "--replay needs a value");
    }

    /// `--compute-threads` takes a whole number of at least 1, in the full parse and in the early read the job
    /// system starts from, which agree.
    #[test]
    fn compute_threads_take_a_count_of_at_least_one() {
        let (options, _) = parse(&["--bench", "1", "--compute-threads", "3"]).unwrap();
        assert_eq!(options.compute_threads.map(NonZeroU32::get), Some(3));
        assert_eq!(parse(&["--bench", "1"]).unwrap().0.compute_threads, None);
        for bad in ["0", "-1", "many"] {
            assert!(
                parse(&["--bench", "1", "--compute-threads", bad]).unwrap_err().contains("--compute-threads")
            );
        }
        let early = |args: &[&str]| {
            compute_threads_requested(&args.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(early(&["--bench", "1", "--compute-threads", "3"]).unwrap().map(NonZeroU32::get), Some(3));
        assert_eq!(early(&["--compute-threads=2"]).unwrap().map(NonZeroU32::get), Some(2));
        assert_eq!(early(&["--bench", "1"]).unwrap(), None);
        assert!(early(&["--compute-threads", "0"]).is_err());
        assert!(early(&["--compute-threads"]).unwrap_err().contains("needs a value"));
    }

    /// `--worker-class` takes on or off, on by default, in the full parse and in the early read the job system
    /// starts from, which agree (M6 J3).
    #[test]
    fn worker_classes_are_on_unless_turned_off() {
        assert!(!parse(&["--bench", "1"]).unwrap().0.unclassed_workers);
        assert!(!parse(&["--bench", "1", "--worker-class", "on"]).unwrap().0.unclassed_workers);
        assert!(parse(&["--bench", "1", "--worker-class", "off"]).unwrap().0.unclassed_workers);
        assert!(parse(&["--bench", "1", "--worker-class", "low"]).unwrap_err().contains("--worker-class"));
        let early = |args: &[&str]| {
            worker_classes_requested(&args.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(early(&["--bench", "1"]), Ok(true));
        assert_eq!(early(&["--worker-class", "off"]), Ok(false));
        assert_eq!(early(&["--worker-class=off", "--worker-class", "on"]), Ok(true), "the last one wins");
        assert!(early(&["--worker-class", "low"]).is_err());
        assert!(early(&["--worker-class"]).unwrap_err().contains("needs a value"));
    }

    /// `--max-encoders` takes 1 to 16, in `dev` builds only, and is the tier's own when not given (M6 J3).
    #[test]
    fn the_most_encoders_are_the_tiers_unless_a_dev_build_says() {
        assert_eq!(parse(&["--bench", "1"]).unwrap().0.max_encoders, None);
        let given = parse(&["--bench", "1", "--max-encoders", "6"]);
        if cfg!(feature = "dev") {
            assert_eq!(given.unwrap().0.max_encoders, Some(6));
            // The game's capture builds the game's own stage, which the override can't reach: refused, not dropped.
            let game = parse(&["--game", "title", "--capture", "x", "--max-encoders", "6"]);
            assert!(game.unwrap_err().contains("--max-encoders"));
            assert!(parse(&["--bench", "1", "--max-encoders", "0"]).unwrap_err().contains("1 to 16"));
            assert!(parse(&["--bench", "1", "--max-encoders", "17"]).unwrap_err().contains("1 to 16"));
        } else {
            assert!(given.unwrap_err().contains("dev"));
        }
    }

    /// The lane's counting walk counts by its steps (M6 fix): its zone streams by steps and its loads land before
    /// the next frame, as its textures are whole. A walk that streams textures or is paced as a game's, a timed
    /// bench, a capture and the game don't.
    #[test]
    fn the_counting_walk_and_only_it_counts_by_steps() {
        let walk = [
            "--bench",
            "3720",
            "--draw-every",
            "7",
            "--tier",
            "desktop-low",
            "--size",
            "320x180",
            "--zone",
            "nature",
            "--zone-walk",
            "walk",
            "--compute-threads",
            "3",
        ];
        let by_steps = |args: &[&str]| {
            let (options, _) = parse(args).unwrap_or_else(|error| panic!("{args:?}: {error}"));
            (options.counts_only(), options.counts_by_steps())
        };
        assert_eq!(by_steps(&walk), (true, true));
        let fight = ["--bench", "1", "--replay", "x", "--draw-every", "7"];
        assert_eq!(by_steps(&fight), (true, true), "a fight's bench by counts");
        assert_eq!(by_steps(&[&walk[..], &["--texture-streaming", "on"]].concat()), (true, false));
        assert_eq!(by_steps(&[&walk[..], &["--bench-pace", "60"]].concat()), (true, false));
        assert_eq!(by_steps(&[&walk[..2], &walk[4..]].concat()), (false, false), "a timed walk");
        assert_eq!(by_steps(&["--capture", "x.png", "--zone", "nature"]), (false, false));
        assert_eq!(by_steps(&[]), (false, false), "the game");
    }

    /// A bench's pace (M5 Z2) goes with a counting walk alone, at a rate above 0.
    #[test]
    fn a_bench_pace_goes_with_a_counting_walk() {
        let walk = ["--bench", "1", "--zone", "district", "--zone-walk", "tour", "--draw-every", "7"];
        let (options, _) = parse(&[&walk[..], &["--bench-pace", "60"]].concat()).unwrap();
        assert_eq!(options.bench_pace.map(NonZeroU32::get), Some(60));
        for args in [
            &walk[..6],
            &["--bench", "1", "--replay", "x", "--draw-every", "7"],
            &["--offscreen", "--zone", "district", "--zone-walk", "tour", "--draw-every", "7"],
        ] {
            assert!(
                parse(&[args, &["--bench-pace", "60"]].concat()).unwrap_err().contains("--bench-pace"),
                "{args:?}"
            );
        }
        assert!(parse(&[&walk[..], &["--bench-pace", "0"]].concat()).is_err());
    }

    /// A fight's bench reads the ticks `--bench-ticks` names (M6 B5), both counted, and only a timed bench of a fight
    /// takes it.
    #[test]
    fn the_ticks_read_go_with_a_timed_bench_of_a_fight() {
        let fight = ["--bench", "1", "--replay", "x"];
        assert_eq!(parse(&fight).unwrap().0.bench_ticks, None);
        let (options, _) = parse(&[&fight[..], &["--bench-ticks", "416-460"]].concat()).unwrap();
        assert_eq!(options.bench_ticks, Some(416..=460));
        let (options, _) = parse(&[&fight[..], &["--bench-ticks", "7-7"]].concat()).unwrap();
        assert_eq!(options.bench_ticks, Some(7..=7));
        for ticks in ["460-416", "416", "a-b", "-4"] {
            let error = parse(&[&fight[..], &["--bench-ticks", ticks]].concat()).unwrap_err();
            assert!(error.contains("FIRST-LAST"), "{ticks}: {error}");
        }
        for args in [
            &["--bench", "1"][..],
            &["--bench", "1", "--zone", "district", "--zone-walk", "tour"],
            &["--capture", "x.png", "--replay", "x"],
            &["--bench", "1", "--replay", "x", "--draw-every", "7"],
        ] {
            let error = parse(&[args, &["--bench-ticks", "1-2"]].concat()).unwrap_err();
            assert!(error.contains("--bench-ticks needs"), "{args:?}: {error}");
        }
        let error = parse(&[&fight[..], &["--bench-ticks", "1-2", "--bench-overlap"]].concat()).unwrap_err();
        assert!(error.contains("--bench-overlap"), "{error}");
        assert!(parse(&[&fight[..], &["--bench-overlap"]].concat()).is_ok(), "the overlap alone stays");
    }

    /// The overlap mode (M6 B7) is off unless asked, and goes with a timed bench alone: a plain one, a fight's or
    /// a walk's, never one of counts or of passes waited for one by one.
    #[test]
    fn the_overlap_mode_goes_with_a_timed_bench_alone() {
        assert!(!Options::default().bench_overlap && !parse(&["--bench", "1"]).unwrap().0.bench_overlap);
        for args in [
            &["--bench", "1"][..],
            &["--bench", "1", "--replay", "x"],
            &["--bench", "1", "--zone", "district", "--zone-walk", "tour"],
        ] {
            let (options, _) = parse(&[args, &["--bench-overlap"]].concat()).unwrap();
            assert!(options.bench_overlap, "{args:?}");
        }
        for args in [
            &["--capture", "x.png"][..],
            &["--bench", "1", "--replay", "x", "--draw-every", "7"],
            &["--bench", "1", "--serial-passes"],
        ] {
            let error = parse(&[args, &["--bench-overlap"]].concat()).unwrap_err();
            assert!(error.contains("--bench-overlap"), "{args:?}: {error}");
        }
    }

    #[test]
    fn a_bench_trace_goes_with_a_bench_of_a_fight() {
        let walk = &["--zone", "district", "--zone-walk", "tour"][..];
        for fight in [&["--replay", "x"][..], &["--fight", "--arena", "--script", "idle"], walk] {
            let args = [&["--bench", "1", "--bench-trace", "t.csv"], fight].concat();
            let (options, _) = parse(&args).unwrap();
            assert_eq!(options.bench_trace, Some(PathBuf::from("t.csv")));
        }
        for args in [
            &["--bench", "1", "--bench-trace", "t.csv"][..],
            &["--capture", "x.png", "--replay", "x", "--bench-trace", "t.csv"],
            &["--capture", "x.png", "--zone", "district", "--zone-walk", "tour", "--bench-trace", "t.csv"],
            &["--bench", "1", "--record", "x", "--scenario", "y", "--script", "z", "--bench-trace", "t.csv"],
        ] {
            assert!(parse(args).unwrap_err().contains("--bench-trace"), "{args:?}");
        }
        // A counting walk writes every frame it measures, drawn or not (M5 X4): the scale lane keeps it.
        let counting = [&["--bench", "1", "--draw-every", "7", "--bench-trace", "t.csv"], walk].concat();
        assert_eq!(parse(&counting).unwrap().0.bench_trace, Some(PathBuf::from("t.csv")));
        // A fight's bench under --draw-every still writes its trace (the district's fight test reads it).
        let fight = ["--bench", "1", "--replay", "x", "--draw-every", "25", "--bench-trace", "t.csv"];
        assert_eq!(parse(&fight).unwrap().0.bench_trace, Some(PathBuf::from("t.csv")));
    }

    #[test]
    fn drawing_one_frame_in_n_goes_with_a_capture_offscreen_or_a_bench_of_a_fight_or_a_zone() {
        for args in [
            &["--capture", "x.png", "--draw-every", "50"][..],
            &["--capture", "x.png", "--replay", "x", "--draw-every", "50"],
            &["--capture", "x.png", "--zone", "ward", "--draw-every", "50"],
            &["--offscreen", "--draw-every", "50"],
            &["--bench", "1", "--replay", "x", "--draw-every", "50"],
            &["--bench", "1", "--fight", "--arena", "--script", "x", "--draw-every", "50"],
            &["--bench", "1", "--zone", "ward", "--draw-every", "50"],
        ] {
            let (options, _) = parse(args).unwrap_or_else(|error| panic!("{args:?}: {error}"));
            assert_eq!(options.draw_every.map(NonZeroU32::get), Some(50), "{args:?}");
        }
        for args in [
            &["--draw-every", "50"][..],
            &["--bench", "1", "--draw-every", "50"],
            &["--bench", "1", "--arena", "--draw-every", "50"],
            &["--offscreen", "--draw-every", "0"],
            &["--bench", "1", "--replay", "x", "--draw-every", "0"],
        ] {
            assert!(parse(args).unwrap_err().contains("--draw-every"), "{args:?}");
        }
    }

    #[test]
    fn cues_go_with_a_fight() {
        let (options, _) = parse(&["--capture", "x.png", "--replay", "a.sreplay", "--cues"]).unwrap();
        assert!(options.cues);
        let (options, _) = parse(&["--capture", "x.png", "--replay", "a.sreplay"]).unwrap();
        assert!(!options.cues);
        let refused = |args: &[&str], with: &str| {
            let error = parse(args).map(|_| ()).unwrap_err();
            assert!(error.contains(with), "{args:?}: {error}");
        };
        refused(&["--capture", "x", "--cues"], "--replay or --record");
        let (options, _) = parse(&["--capture", "x", "--replay", "a", "--cues", "--arena"]).unwrap();
        assert!(options.cues, "a fight's cues land where its actors are");
        refused(&["--capture", "x", "--replay", "a", "--cues", "--vfx", "arc"], "exclusive");
        refused(&["--cues", "--record", "a", "--scenario", "s", "--cue", "hit"], "exclusive");
        // Cut-ins pinned off (M5 L10), only with the cues that play them.
        let (options, _) = parse(&["--capture", "x", "--replay", "a", "--cues", "--cutins", "off"]).unwrap();
        assert!(options.cutins_off && !options.cutins_full);
        let (options, _) = parse(&["--capture", "x", "--replay", "a", "--cues", "--cutins", "full"]).unwrap();
        assert!(options.cutins_full && !options.cutins_off);
        refused(&["--capture", "x", "--replay", "a", "--cutins", "off"], "needs --cues");
        refused(&["--capture", "x", "--replay", "a", "--cutins", "full"], "needs --cues");
        let (options, _) =
            parse(&["--capture", "x", "--replay", "a", "--cues", "--cutin-library", "c.ron"]).unwrap();
        assert_eq!(options.cutin_library, Some(PathBuf::from("c.ron")));
        refused(&["--capture", "x", "--replay", "a", "--cutin-library", "c.ron"], "needs --cues");
        refused(&["--capture", "x", "--replay", "a", "--cues", "--cutins", "maybe"], "on, off or full");
    }

    #[test]
    fn the_windowed_app_refuses_offscreen_modes() {
        for args in [
            &["--capture", "x.png"][..],
            &["--bench", "10"][..],
            &["--capture", "x.png", "--replay", "a.sreplay"][..],
            &["--bench", "10", "--replay", "a.sreplay"][..],
        ] {
            let (options, _) = parse(args).unwrap();
            assert!(options.refuse_offscreen().unwrap_err().contains("the offscreen app"), "{args:?}");
        }
        let (options, _) = parse(&["--look-dev", "wide"]).unwrap();
        assert_eq!(options.refuse_offscreen(), Ok(()));
    }

    #[test]
    fn scripted_runs_refuse_unknown_arguments() {
        for args in [
            &["--capture", "x.png", "--plain-psot", "--shadow", "off"][..],
            &["--plain-psot", "--bench", "10", "--shadow", "off"][..],
        ] {
            let (options, unknown) = parse(args).unwrap();
            assert_eq!(unknown, ["--plain-psot", "--shadow", "off"]);
            let error = options.refuse_unknown(&unknown).unwrap_err();
            assert!(error.contains("--plain-psot") && error.contains("--shadow"), "{error}");
        }
        let (options, unknown) = parse(&["--capture", "x.png", "--plain-post", "--shadows", "off"]).unwrap();
        assert_eq!(options.refuse_unknown(&unknown), Ok(()));
    }

    #[test]
    fn other_runs_keep_the_warning_for_unknown_arguments() {
        for args in [&["-NSDocumentRevisionsDebugMode", "YES"][..], &["--offscreen", "--plain-psot"][..]] {
            let (options, unknown) = parse(args).unwrap();
            assert!(!unknown.is_empty());
            assert_eq!(options.refuse_unknown(&unknown), Ok(()));
        }
    }

    #[test]
    fn rejects_bad_values() {
        assert!(parse(&["--frames"]).is_err());
        assert!(parse(&["--frames", "many"]).is_err());
        assert!(parse(&["--msaa", "3"]).is_err());
        assert!(parse(&["--capture-ticks", "4"]).is_err(), "needs --capture");
        assert!(parse(&["--bench", "10", "--capture-ticks", "4"]).is_err(), "needs --capture");
        assert!(parse(&["--size", "64x64"]).is_err(), "needs an offscreen mode");
        assert!(parse(&["--capture", "a.png", "--bench", "10"]).is_err(), "exclusive");
        assert!(parse(&["--capture", "a.png", "--size", "0x10"]).is_err());
        assert!(parse(&["--bench", "10", "--size", "wide"]).is_err());
    }

    #[test]
    fn vfx_takes_a_show() {
        assert_eq!(parse(&["--vfx", "duel"]).unwrap().0.vfx, Some(VfxShow::Duel));
        assert_eq!(parse(&["--vfx=arc"]).unwrap().0.vfx, Some(VfxShow::Arc));
        assert_eq!(parse(&[]).unwrap().0.vfx, None);
        let error = parse(&["--vfx", "fireworks"]).unwrap_err();
        assert!(error.contains("arc, hit, dust, duel"), "{error}");
    }

    /// The player's settings as a capture takes them (M4 A2).
    #[test]
    fn the_players_effect_scale_text_and_subtitles_parse() {
        let (options, _) = parse(&["--effect-scale", "reduced:0"]).unwrap();
        let reduced = EffectScale { flash_swing: EffectScale::SAFE_FLASH_SWING, motion: 0.0 };
        assert_eq!(options.effect_scale, Some(reduced));
        let (options, _) = parse(&["--effect-scale", "normal:0.5"]).unwrap();
        assert_eq!(options.effect_scale, Some(EffectScale { flash_swing: 1.0, motion: 0.5 }));
        for wrong in ["reduced", "0.25:0", "a:b", "normal:-1", "reduced:2"] {
            assert!(parse(&["--effect-scale", wrong]).is_err(), "{wrong}");
        }
        let (options, _) =
            parse(&["--ui-game", "hud", "--ui-text", "larger", "--ui-subtitle", "large:solid"]).unwrap();
        let screen = options.ui_screen.unwrap();
        assert_eq!(screen.text, game_ui::menus::TextSize::Larger);
        let subtitles = screen.subtitle.unwrap();
        assert_eq!((subtitles.size.name(), subtitles.background.name()), ("large", "solid"));
        assert!(!screen.fight_lines);
        let (options, _) = parse(&["--ui-game", "hud", "--ui-subtitle", "normal:normal:fight"]).unwrap();
        assert!(options.ui_screen.unwrap().fight_lines, "two of a fight's lines");
        assert!(parse(&["--ui-game", "hud", "--ui-subtitle", "normal:normal:cutscene"]).is_err());
        assert!(parse(&["--ui-text", "large"]).is_err(), "it needs --ui-game");
        assert!(parse(&["--ui-game", "hud", "--ui-text", "huge"]).is_err());
        assert!(parse(&["--ui-game", "hud", "--ui-subtitle", "large"]).is_err());
    }

    #[test]
    fn post_effects_repeat_and_may_be_held() {
        let (options, _) = parse(&[
            "--post-effect",
            "impact_frame@0.03",
            "--post-effect=speed_lines",
            "--post-effect",
            "a@0",
        ])
        .unwrap();
        assert_eq!(
            options.post_effects,
            [
                ("impact_frame".to_owned(), Some(0.03)),
                ("speed_lines".to_owned(), None),
                ("a".to_owned(), Some(0.0))
            ]
        );
        for bad in ["@0.1", "radial_blur@", "radial_blur@-1", "radial_blur@soon", "radial_blur@inf"] {
            assert!(parse(&["--post-effect", bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn accepts_inline_values() {
        let (options, unknown) = parse(&["--bench=60", "--size=320x200", "--msaa=off"]).unwrap();
        assert_eq!(
            options.offscreen,
            Some(Offscreen { mode: OffscreenMode::Bench { frames: 60 }, width: 320, height: 200 })
        );
        assert_eq!(options.msaa, Some(Msaa::Off));
        assert!(unknown.is_empty());
        assert!(
            is_offscreen_flag("--bench=60")
                && is_offscreen_flag("--capture")
                && !is_offscreen_flag("--benchmark")
        );
    }

    /// M6 B6: each `--measure-*` flag (and P2's `--hull-shadow`, P3's `--character-cleanups`, F6's `--resolve-outputs`,
    /// F4's `--character-prepass`, E1's `--effects-view-test`, P7's `--half-precision`, W17a's `--temporal-upscaler`,
    /// W17b's `--upscaler metal-fx`, E3's `--probe-cell-classes` and `--measure-probe-paths`, V5d's `--shelter-read`,
    /// J6b's `--draw-list`,
    /// G2a's `--foliage-field`, W13a's `--terrain`, W13c's `--terrain-broad`, W21's `--terrain-broad-slope`,
    /// W24's `--terrain-wet`,
    /// W13d's `--terrain-object-lights`, E4's `--probe-show`, G3's `--tree-proxies`, W15a's `--grass`, G2d's `--field-spot-casters`, W16's `--tree-impostors`,
    /// G2f's `--cap-impostors`, W16c's `--far-trees`, W16d's `--impostor-sink`, W28a's `--impostor-prepass`, G10's `--vines`, G2c's `--field-crossfade`, G4's `--foliage-weather`, J7b's
    /// `--far-proxies`, N4b's `--effect-sheets`, N5's `--effect-terms`, N8b's `--stateless`, V2's `--fog-volumes`, V17's
    /// `--late-fog-volumes` and `--walk-camps`, W28b's `--fog-volume-skip`, W7's `--ripples`, N10's
    /// `--effects-heavy`, N6's `--vfx-ribbons`, H3b's `--river-flow`, V3's `--darkness`, V10's `--beams`, V9's
    /// `--ambience`, Y5's `--far-sheets`, Y5c's `--precipitation-sheets` and `--after-resolve-passes`, V6's
    /// `--ice`, V12's `--cloud-shadows`, W4's `--water-refraction`, H8a's `--water-look`, H6's `--rain-on-water`,
    /// W10's `--ssr`, H5's `--floaters`, H5b's `--floater-collisions`, W5's `--wakes`, H6b's `--wading` and
    /// `--rain-meets-water`, W11's `--planar-reflection`, N13's `--vfx-lights` and `--vfx-bends`, N6b's
    /// `--strip-bands`, and S3's three shadow switches and `--shadow-classify`, W28e's `--field-vertex`, H8c's
    /// `--water-bank`, H8d's `--water-sheet` and W4c's `--measure-sky-deck`) sets its one switch in a dev build, the default is the shipping
    /// pixel, and a build without `dev` refuses them all.
    #[test]
    fn each_measure_flag_sets_its_one_switch_in_dev_builds_alone() {
        let flags: [&[&str]; 87] = [
            &["--measure-no-rim"],
            &["--measure-no-local-lights"],
            &["--measure-light-cap", "8"],
            &["--measure-one-received-slot"],
            &["--measure-no-hull-shadow"],
            &["--measure-unlit-hulls"],
            &["--hull-shadow", "both"],
            &["--character-cleanups", "off"],
            &["--measure-material-read", "whole"],
            &["--measure-control-unbound"],
            &["--measure-no-wet-characters"],
            &["--measure-pixels"],
            &["--measure-occlusion"],
            &["--measure-unfolded-overlays"],
            &["--resolve-outputs", "separate"],
            &["--character-prepass", "separate"],
            &["--effects-view-test", "off"],
            &["--hold-under-menus", "off"],
            &["--half-precision", "both"],
            &["--temporal-upscaler", "metal-fx"],
            &["--upscaler", "metal-fx"],
            &["--probe-cell-classes", "off"],
            &["--shelter-read", "loads"],
            &["--probe-show", "all"],
            &["--measure-probe-paths"],
            &["--far-proxies", "on"],
            &["--foliage-field", "off"],
            &["--terrain", "meshes"],
            &["--terrain-broad", "off"],
            &["--terrain-broad-slope", "off"],
            &["--terrain-object-lights", "off"],
            &["--terrain-object-lights", "4"],
            &["--terrain-wet", "off"],
            &["--tree-proxies", "off"],
            &["--tree-proxies", "0"],
            &["--grass", "off"],
            &["--field-spot-casters", "off"],
            &["--tree-impostors", "off"],
            &["--cap-impostors", "off"],
            &["--far-trees", "off"],
            &["--impostor-sink", "off"],
            &["--impostor-prepass", "off"],
            &["--field-crossfade", "off"],
            &["--vines", "off"],
            &["--field-vertex", "shipped"],
            &["--foliage-weather", "off"],
            &["--effect-sheets", "on", "--capture", "x.png", "--replay", "a.sreplay", "--cues"],
            &["--draw-list", "rebuild"],
            &[
                "--effect-terms",
                "on",
                "--effect-sheets",
                "on",
                "--capture",
                "x.png",
                "--replay",
                "a.sreplay",
                "--cues",
            ],
            &["--stateless", "on"],
            &["--walk-camps", "on", "--zone", "nature", "--zone-walk", "valley", "--capture", "x.png"],
            &["--fog-volumes", "4"],
            &["--late-fog-volumes", "off"],
            &["--fog-volume-skip", "off"],
            &["--ripples", "off"],
            &["--effects-heavy", "on", "--capture", "x.png", "--replay", "a.sreplay", "--cues"],
            &["--vfx-ribbons", "on", "--capture", "x.png", "--replay", "a.sreplay", "--cues"],
            &["--river-flow", "off"],
            &["--darkness", "off"],
            &["--beams", "off"],
            &["--ambience", "off"],
            &["--far-sheets", "off"],
            &["--precipitation-sheets", "quads"],
            &["--after-resolve-passes", "split"],
            &["--ice", "off"],
            &["--cloud-shadows", "off"],
            &["--vfx-mesh-particles", "on", "--capture", "x.png", "--replay", "a.sreplay", "--cues"],
            &["--water-refraction", "off"],
            &["--water-look", "off"],
            &["--water-bank", "off"],
            &["--water-sheet", "off"],
            &["--rain-on-water", "off"],
            &["--rain-meets-water", "off"],
            &["--ssr", "off"],
            &["--floaters", "off"],
            &["--floater-collisions", "off"],
            &["--wakes", "off"],
            &["--wading", "off"],
            &["--planar-reflection", "off"],
            &["--vfx-lights", "off", "--capture", "x.png", "--replay", "a.sreplay", "--cues"],
            &["--vfx-bends", "off", "--capture", "x.png", "--replay", "a.sreplay", "--cues"],
            &[
                "--strip-bands",
                "on",
                "--vfx-ribbons",
                "on",
                "--capture",
                "x.png",
                "--replay",
                "a.sreplay",
                "--cues",
            ],
            &["--measure-no-shadow-receiving"],
            &["--measure-one-shadow-tap"],
            &["--measure-shadow-paths"],
            &["--shadow-classify", "on"],
            &["--measure-sky-deck"],
        ];
        let (plain, _) = parse(&[]).expect("no flags");
        assert!(
            plain.character_switches.is_shipping()
                && !plain.measure_pixels
                && !plain.measure_occlusion
                && !plain.measure_unfolded_overlays
                && plain.resolve_outputs == ResolveOutputs::Inline
                && plain.after_resolve_passes == AfterResolvePasses::One
                && !plain.precipitation_quads
                && !plain.separate_prepasses
                && !plain.effects_view_test_off
                && !plain.hold_off
                && plain.half_precision.is_none()
                && plain.temporal_upscaler.is_none()
                && plain.upscaler.is_none()
                && !plain.probe_cell_classes_off
                && plain.shelter_read == ShelterRead::Gather
                && !plain.probe_show_all
                && !plain.measure_probe_paths
                && plain.far_proxies.is_none()
                && plain.foliage_field.is_none()
                && plain.terrain == ZoneGround::Terrain
                && plain.terrain_broad.is_none()
                && plain.terrain_broad_slope.is_none()
                && plain.terrain_object_lights.is_none()
                && plain.terrain_object_light_cap.is_none()
                && plain.terrain_wet.is_none()
                && plain.tree_proxies.is_none()
                && plain.grass.is_none()
                && plain.field_spot_casters.is_none()
                && plain.tree_impostors.is_none()
                && plain.cap_impostors.is_none()
                && plain.far_trees.is_none()
                && plain.impostor_sink.is_none()
                && plain.impostor_prepass.is_none()
                && plain.field_crossfade.is_none()
                && plain.vines.is_none()
                && plain.field_vertex.is_none()
                && plain.foliage_weather.is_none()
                && !plain.effect_sheets
                && !plain.draw_list_rebuild
                && !plain.effect_terms
                && !plain.stateless_motes
                && !plain.walk_camps
                && plain.fog_volumes.is_none()
                && plain.late_fog_volumes.is_none()
                && plain.fog_volume_skip.is_none()
                && !plain.ripples_off
                && !plain.effects_heavy
                && !plain.vfx_ribbons
                && !plain.river_still
                && !plain.darkness_off
                && plain.beams.is_none()
                && plain.ambience == AmbienceArm::On
                && !plain.far_sheets_off
                && !plain.ice_off
                && plain.cloud_shadows.is_none()
                && !plain.vfx_mesh_particles
                && !plain.water_refraction_off
                && !plain.water_look_off
                && !plain.water_bank_off
                && !plain.water_sheet_off
                && !plain.rain_on_water_off
                && !plain.rain_meets_water_off
                && !plain.ssr_off
                && !plain.floaters_still
                && !plain.floater_collisions_off
                && !plain.wakes_off
                && !plain.wading_off
                && !plain.planar_reflection_off
                && plain.vfx_lights.is_none()
                && plain.vfx_bends.is_none()
                && !plain.strip_bands
                && plain.shadow_switches.is_shipping()
                && plain.shadow_classify.is_none()
                && !plain.measure_sky_deck
        );
        assert!(
            plain.render_settings_quietly(RenderSettings::default()).probe_cell_classes,
            "the tiers' lookup"
        );
        for flag in flags {
            let parsed = parse(flag);
            if cfg!(not(feature = "dev")) {
                let error = parsed.expect_err("a shipping build refuses it");
                assert!(error.contains(flag[0]) && error.contains("dev"), "{error}");
                continue;
            }
            let (options, unknown) = parsed.expect("a dev build takes it");
            assert!(unknown.is_empty(), "{flag:?}");
            let on = usize::from(!options.character_switches.is_shipping())
                + usize::from(options.measure_pixels)
                + usize::from(options.measure_occlusion)
                + usize::from(options.measure_unfolded_overlays)
                + usize::from(options.resolve_outputs != ResolveOutputs::Inline)
                + usize::from(options.after_resolve_passes != AfterResolvePasses::One)
                + usize::from(options.precipitation_quads)
                + usize::from(options.separate_prepasses)
                + usize::from(options.effects_view_test_off)
                + usize::from(options.hold_off)
                + usize::from(options.half_precision.is_some())
                + usize::from(options.temporal_upscaler.is_some())
                + usize::from(options.upscaler == Some(UpscalerFlag::MetalFx))
                + usize::from(options.probe_cell_classes_off)
                + usize::from(options.shelter_read != ShelterRead::Gather)
                + usize::from(options.probe_show_all)
                + usize::from(options.measure_probe_paths)
                + usize::from(options.far_proxies.is_some())
                + usize::from(options.foliage_field.is_some())
                + usize::from(options.terrain != ZoneGround::Terrain)
                + usize::from(options.terrain_broad.is_some())
                + usize::from(options.terrain_broad_slope.is_some())
                + usize::from(options.terrain_object_lights.is_some())
                + usize::from(options.terrain_wet.is_some())
                + usize::from(options.tree_proxies.is_some())
                + usize::from(options.grass.is_some())
                + usize::from(options.field_spot_casters.is_some())
                + usize::from(options.tree_impostors.is_some())
                + usize::from(options.cap_impostors.is_some())
                + usize::from(options.far_trees.is_some())
                + usize::from(options.impostor_sink.is_some())
                + usize::from(options.impostor_prepass.is_some())
                + usize::from(options.field_crossfade.is_some())
                + usize::from(options.vines.is_some())
                + usize::from(options.field_vertex.is_some())
                + usize::from(options.foliage_weather.is_some())
                + usize::from(options.effect_sheets)
                + usize::from(options.draw_list_rebuild)
                + usize::from(options.effect_terms)
                + usize::from(options.stateless_motes)
                + usize::from(options.walk_camps)
                + usize::from(options.fog_volumes.is_some())
                + usize::from(options.late_fog_volumes.is_some())
                + usize::from(options.fog_volume_skip.is_some())
                + usize::from(options.ripples_off)
                + usize::from(options.effects_heavy)
                + usize::from(options.vfx_ribbons)
                + usize::from(options.river_still)
                + usize::from(options.darkness_off)
                + usize::from(options.beams == Some(false))
                + usize::from(options.ambience != AmbienceArm::On)
                + usize::from(options.far_sheets_off)
                + usize::from(options.ice_off)
                + usize::from(options.cloud_shadows.is_some())
                + usize::from(options.vfx_mesh_particles)
                + usize::from(options.water_refraction_off)
                + usize::from(options.water_look_off)
                + usize::from(options.water_bank_off)
                + usize::from(options.water_sheet_off)
                + usize::from(options.rain_on_water_off)
                + usize::from(options.rain_meets_water_off)
                + usize::from(options.ssr_off)
                + usize::from(options.floaters_still)
                + usize::from(options.floater_collisions_off)
                + usize::from(options.wakes_off)
                + usize::from(options.wading_off)
                + usize::from(options.planar_reflection_off)
                + usize::from(options.vfx_lights.is_some())
                + usize::from(options.vfx_bends.is_some())
                + usize::from(options.strip_bands)
                + usize::from(options.shadow_switches.no_receiving)
                + usize::from(options.shadow_switches.one_tap)
                + usize::from(options.shadow_switches.paths)
                + usize::from(options.shadow_classify.is_some())
                + usize::from(options.measure_sky_deck);
            // The terms are laid on the sheets' map, and the strips' bands on the strips, which their flags need.
            let needed = usize::from(options.effect_terms) + usize::from(options.strip_bands);
            assert_eq!(on, 1 + needed, "{flag:?} sets one thing");
        }
        if cfg!(feature = "dev") {
            // M6 F4: `shared`, the shipping pass, is the default; anything else but `separate` is refused.
            assert!(!parse(&["--character-prepass", "shared"]).expect("shared").0.separate_prepasses);
            assert!(parse(&["--character-prepass", "both"]).unwrap_err().contains("separate or shared"));
            // M6 line 51: a number casts the proxies from that distance, and is on.
            let (options, _) = parse(&["--tree-proxies", "40"]).expect("a distance");
            let field = options.render_settings_quietly(RenderSettings::default()).foliage_field;
            assert_eq!((field.proxies, field.proxy_distance), (true, 40));
            let field = plain.render_settings_quietly(RenderSettings::default()).foliage_field;
            assert_eq!(field.proxy_distance, sapphire_render::foliage_field::PROXY_DISTANCE, "the tier's");
            // The last of two wins whole: `on` after a distance is the tier's distance again.
            let (options, _) = parse(&["--tree-proxies", "40", "--tree-proxies", "on"]).expect("two arms");
            let field = options.render_settings_quietly(RenderSettings::default()).foliage_field;
            assert_eq!(
                (field.proxies, field.proxy_distance),
                (true, sapphire_render::foliage_field::PROXY_DISTANCE)
            );
            assert!(parse(&["--tree-proxies", "near"]).unwrap_err().contains("whole metres"));
            // M6 W28b: `view`, the shipping skip, is the default; `rays` and `off` are its probe's arms.
            let skip = |flag: &[&str]| {
                parse(flag).expect("an arm").0.render_settings_quietly(RenderSettings::default())
            };
            assert_eq!(skip(&[]).fog_volume_skip, FogVolumeSkip::View);
            assert_eq!(skip(&["--fog-volume-skip", "off"]).fog_volume_skip, FogVolumeSkip::Off);
            assert_eq!(skip(&["--fog-volume-skip", "rays"]).fog_volume_skip, FogVolumeSkip::Rays);
            assert!(parse(&["--fog-volume-skip", "on"]).unwrap_err().contains("off, rays or view"));
            // M6 V5d: the gather, the shipping read, is the default; `loads` is its probe's arm.
            assert_eq!(skip(&[]).shelter_read, ShelterRead::Gather);
            assert_eq!(skip(&["--shelter-read", "loads"]).shelter_read, ShelterRead::Loads);
            assert_eq!(skip(&["--shelter-read", "gather"]).shelter_read, ShelterRead::Gather);
            assert!(parse(&["--shelter-read", "texels"]).unwrap_err().contains("gather or loads"));
            // M6 E1: `on`, the shipping test, is the default; off restores every effect drawn.
            assert!(!parse(&["--effects-view-test", "on"]).expect("on").0.effects_view_test_off);
            assert!(parse(&["--effects-view-test", "some"]).unwrap_err().contains("on or off"));
            // M6 N4b: the sheets are laid on the cues' effects, so the arm needs them.
            assert!(parse(&["--effect-sheets", "on"]).unwrap_err().contains("--effect-sheets needs --cues"));
            // M6 N10: the heavy load is laid on the cues' effects, so it needs them.
            assert!(parse(&["--effects-heavy", "on"]).unwrap_err().contains("--effects-heavy needs --cues"));
            // M6 N6: the strips are laid on the cues' fighters, so they need them.
            assert!(parse(&["--vfx-ribbons", "on"]).unwrap_err().contains("--vfx-ribbons needs --cues"));
            // M6 N7: the mesh particles are laid on the cues' fighters, so they need them.
            let meshes = parse(&["--vfx-mesh-particles", "on"]).unwrap_err();
            assert!(meshes.contains("--vfx-mesh-particles needs --cues"));
            // M6 N6b: the bands are laid on those strips, so they need them.
            let bands = ["--strip-bands", "on", "--replay", "a.sreplay", "--cues"];
            assert!(parse(&bands).unwrap_err().contains("--strip-bands needs --vfx-ribbons on"));
            assert!(!parse(&["--strip-bands", "off"]).expect("off, the default").0.strip_bands);
            // M6 N13: the lit effect is laid on the cues' fighters, so either arm needs them.
            assert!(parse(&["--vfx-lights", "on"]).unwrap_err().contains("--vfx-lights needs --cues"));
            assert!(parse(&["--vfx-bends", "on"]).unwrap_err().contains("--vfx-bends needs --cues"));
            assert!(!parse(&["--effect-sheets", "off"]).expect("off, the default").0.effect_sheets);
            // M6 N5: the terms are laid on the sheets' map, so the arm needs it.
            let terms = ["--effect-terms", "on", "--replay", "a.sreplay", "--cues"];
            assert!(parse(&terms).unwrap_err().contains("--effect-terms needs --effect-sheets on"));
            assert!(!parse(&["--effect-terms", "off"]).expect("off, the default").0.effect_terms);
            // M6 V2: `most` is the tier's count, as no flag is; 0 and 4 hold a frame under it.
            assert_eq!(parse(&["--fog-volumes", "most"]).expect("most").0.fog_volumes, None);
            assert_eq!(parse(&["--fog-volumes", "0"]).expect("none").0.fog_volumes, Some(0));
            assert!(parse(&["--fog-volumes", "6"]).unwrap_err().contains("0, 4 or most"));
            // M6 V17: every draw after the resolve takes them on every tier; an arm changes that alone.
            let late = |args: &[&str]| {
                parse(args).expect("late").0.render_settings_quietly(RenderSettings::default()).fog_volumes
            };
            assert_eq!(late(&[]).after_resolve, LateFogVolumes::ALL);
            for (families, after_resolve) in [
                ("all", LateFogVolumes::ALL),
                ("off", LateFogVolumes::OFF),
                ("effects", LateFogVolumes { effects: true, ..LateFogVolumes::OFF }),
                ("rain", LateFogVolumes { precipitation: true, ..LateFogVolumes::OFF }),
                ("beams", LateFogVolumes { beams: BeamFogVolumes::Full, ..LateFogVolumes::OFF }),
                (
                    "effects,rain,beams-dim",
                    LateFogVolumes { beams: BeamFogVolumes::Dim, ..LateFogVolumes::ALL },
                ),
            ] {
                let taken = late(&["--late-fog-volumes", families]);
                assert_eq!(taken, FogVolumeSettings { after_resolve, ..late(&[]) }, "{families}");
            }
            // The camps stand along a zone walk's rail.
            assert!(parse(&["--walk-camps", "on"]).unwrap_err().contains("--walk-camps needs --zone-walk"));
            for wrong in ["some", "effects,", "rain,rain", "beams,beams-dim"] {
                let error = parse(&["--late-fog-volumes", wrong]).unwrap_err();
                assert!(error.contains("a list of effects, rain"), "{wrong}: {error}");
            }
            // M6 V3: darkness is on, as no flag is.
            assert!(!parse(&["--darkness", "on"]).expect("on").0.darkness_off);
            assert!(parse(&["--darkness", "dim"]).unwrap_err().contains("on or off"));
            // M6 S3: `--shadow-classify` takes the tier's place in the shadows; the switches pass through.
            let tier =
                RenderSettings { shadows: Some(ShadowSettings::default()), ..RenderSettings::default() };
            let (options, _) = parse(&["--shadow-classify", "on", "--measure-one-shadow-tap"]).expect("both");
            let settings = options.render_settings_quietly(tier);
            assert!(settings.shadows.is_some_and(|shadows| shadows.classify));
            assert!(settings.shadow_switches.one_tap && !settings.shadow_switches.no_receiving);
            assert!(parse(&["--shadow-classify", "some"]).unwrap_err().contains("on or off"));
            let (options, _) = parse(&["--effects-view-test=off"]).expect("off");
            assert!(!options.render_settings_quietly(RenderSettings::default()).effects_view_test);
            assert!(RenderSettings::default().effects_view_test, "on by default");
            // M6 F7: `on`, the shipping hold, is the default; off draws the world under a modal screen.
            assert!(!parse(&["--hold-under-menus", "on"]).expect("on").0.hold_off);
            assert!(parse(&["--hold-under-menus", "some"]).unwrap_err().contains("on or off"));
            let (options, _) = parse(&["--hold-under-menus=off"]).expect("off");
            assert!(!options.render_settings_quietly(RenderSettings::default()).hold_scene);
            assert!(RenderSettings::default().hold_scene, "on by default");
            // M6 J6b: `patch`, the kept list, is the default; `rebuild` rebuilds it for every change.
            assert!(!parse(&["--draw-list", "patch"]).expect("patch").0.draw_list_rebuild);
            assert!(parse(&["--draw-list", "some"]).unwrap_err().contains("patch or rebuild"));
            let (options, _) = parse(&["--draw-list=rebuild"]).expect("rebuild");
            assert!(!options.render_settings_quietly(RenderSettings::default()).patch_draw_list);
            assert!(RenderSettings::default().patch_draw_list, "patched by default");
        }
        if cfg!(feature = "dev") {
            let switches = |args: &[&str]| parse(args).expect("good arguments").0.character_switches;
            assert_eq!(switches(&["--measure-light-cap", "0"]).light_cap, Some(0));
            assert_eq!(
                switches(&["--measure-material-read", "fractional"]).material_read,
                MaterialRead::Fractional
            );
            assert_eq!(
                switches(&["--measure-material-read", "two-levels"]).material_read,
                MaterialRead::TwoLevels
            );
            assert!(parse(&["--measure-material-read", "bilinear"]).unwrap_err().contains("fractional"));
            let both = switches(&["--measure-no-rim", "--measure-unlit-hulls"]);
            assert!(both.no_rim && both.unlit_hulls && !both.no_hull_shadow);
            assert!(switches(&["--hull-shadow", "one"]).is_shipping(), "one read is the shipping line");
            assert_eq!(switches(&["--hull-shadow=both"]).hull_shadow, HullShadow::Both);
            assert!(parse(&["--hull-shadow", "two"]).unwrap_err().contains("one or both"));
            assert!(switches(&["--character-cleanups", "on"]).is_shipping(), "on is the shipping pixel");
            assert_eq!(switches(&["--character-cleanups=off"]).cleanups, CharacterCleanups::Off);
            assert!(parse(&["--character-cleanups", "some"]).unwrap_err().contains("on or off"));
            let outputs = |args: &[&str]| parse(args).expect("good arguments").0.resolve_outputs;
            assert_eq!(
                outputs(&["--resolve-outputs", "inline"]),
                ResolveOutputs::Inline,
                "the shipping frame"
            );
            assert_eq!(outputs(&["--resolve-outputs=separate"]), ResolveOutputs::Separate);
            assert!(parse(&["--resolve-outputs", "copied"]).unwrap_err().contains("inline or separate"));
            // M6 P7: each arm by its name, in place of the tier's; the tiers' own is off, and anything else refused.
            let tier = RenderSettings::default();
            assert_eq!(tier.half_precision, HalfPrecision::Off);
            for arm in HalfPrecision::ALL {
                let (options, _) = parse(&["--half-precision", arm.name()]).expect("an arm");
                assert_eq!(options.render_settings_quietly(tier).half_precision, arm);
            }
            let (plain, _) = parse(&[]).expect("no flags");
            assert_eq!(plain.render_settings_quietly(tier).half_precision, HalfPrecision::Off);
            assert!(
                parse(&["--half-precision", "half"]).unwrap_err().contains("upscaler, character or both")
            );
            // M6 W17a: each upscaler by its name, in place of the tier's; the tiers' own is TAAU, anything else refused.
            assert_eq!(tier.temporal_upscaler, TemporalUpscaler::Taau);
            for upscaler in TemporalUpscaler::ALL {
                let (options, _) = parse(&["--temporal-upscaler", upscaler.name()]).expect("an upscaler");
                assert_eq!(options.render_settings_quietly(tier).temporal_upscaler, upscaler);
            }
            assert_eq!(plain.render_settings_quietly(tier).temporal_upscaler, TemporalUpscaler::Taau);
            assert!(parse(&["--temporal-upscaler", "dlss"]).unwrap_err().contains("taau or metal-fx"));
            // M6 E3: `on`, the tiers' lookup, through the classes; off restores the lookup before them.
            let classes = |args: &[&str]| {
                parse(args)
                    .expect("good arguments")
                    .0
                    .render_settings_quietly(RenderSettings::default())
                    .probe_cell_classes
            };
            assert!(classes(&["--probe-cell-classes", "on"]) && !classes(&["--probe-cell-classes=off"]));
            assert!(parse(&["--probe-cell-classes", "some"]).unwrap_err().contains("on or off"));
            // M6 E4: `spread`, every tier's show under a cover, is the default; all restores the show before it.
            let spread = |args: &[&str]| {
                parse(args)
                    .expect("good arguments")
                    .0
                    .render_settings_quietly(RenderSettings::default())
                    .spread_probe_shows
            };
            assert!(spread(&[]) && spread(&["--probe-show", "spread"]) && !spread(&["--probe-show=all"]));
            assert!(parse(&["--probe-show", "some"]).unwrap_err().contains("spread or all"));
        }
    }

    /// M6 E4's timed unit: `--reflection-reshow <frames>` shows the zone's reflection probes again every so many
    /// frames, in a dev build alone, and needs a bench, whose frames it counts.
    #[test]
    fn the_reflection_reshow_takes_its_frames_in_dev_builds_alone() {
        let (plain, _) = parse(&["--bench", "1"]).expect("no reshow");
        assert_eq!(plain.reflection_reshow, None);
        let reshown = parse(&["--bench", "1", "--reflection-reshow", "30"]);
        if cfg!(not(feature = "dev")) {
            let error = reshown.expect_err("a shipping build refuses it");
            assert!(error.contains("--reflection-reshow") && error.contains("dev"), "{error}");
            return;
        }
        assert_eq!(reshown.expect("a dev build takes it").0.reflection_reshow, NonZeroU32::new(30));
        assert!(parse(&["--bench", "1", "--reflection-reshow", "0"]).unwrap_err().contains("over 0"));
        assert!(
            parse(&["--reflection-reshow", "30"]).unwrap_err().contains("--reflection-reshow needs --bench")
        );
    }

    /// `--raise-staging` takes its two values, in `dev` builds only, and is the default when not given (M6 J4);
    /// `--streamer-walk`, J4's skip of idle textures, went with the skip (M6 J4b).
    #[test]
    fn the_streamers_staging_is_the_default_unless_a_dev_build_says() {
        let given = parse(&["--bench", "1"]).unwrap().0;
        assert_eq!(given.raise_staging, None);
        let old = parse(&["--bench", "1", "--raise-staging=frame"]);
        if cfg!(feature = "dev") {
            assert_eq!(old.unwrap().0.raise_staging, Some(RaiseStaging::Frame));
            let new = parse(&["--bench", "1", "--raise-staging", "worker"]).unwrap().0;
            assert_eq!(new.raise_staging, Some(RaiseStaging::Worker));
            assert!(parse(&["--raise-staging", "gpu"]).unwrap_err().contains("frame or worker"));
        } else {
            assert!(old.unwrap_err().contains("dev"));
        }
    }

    /// `--texture-lowers` takes its two values, in `dev` builds only, and is the default when not given (M6 J4c).
    #[test]
    fn the_streamers_lowers_are_the_default_unless_a_dev_build_says() {
        assert_eq!(parse(&["--bench", "1"]).unwrap().0.texture_lowers, None);
        let lazy = parse(&["--bench", "1", "--texture-lowers=lazy"]);
        if cfg!(feature = "dev") {
            assert_eq!(lazy.unwrap().0.texture_lowers, Some(TextureLowers::Lazy));
            let pool = parse(&["--bench", "1", "--texture-lowers", "pool"]).unwrap().0;
            assert_eq!(pool.texture_lowers, Some(TextureLowers::Pool));
            assert!(parse(&["--texture-lowers", "eager"]).unwrap_err().contains("lazy or pool"));
        } else {
            assert!(lazy.unwrap_err().contains("dev"));
        }
    }
}
