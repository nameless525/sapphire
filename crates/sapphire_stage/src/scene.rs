//! The sandbox scene, as ECS data: the character on its turntable, the world clock, and the
//! camera that frames it. Shared by the windowed app and the offscreen modes, so a capture shows
//! exactly what the app draws.
//!
//! - **Resources:** `WorldClock` (from `sapphire_ecs`), the [`OrbitCamera`], the slow-motion
//!   handle, [`TimeOfDay`] (the default day, on a clock of its own issued by the world clock),
//!   the character light rig presets ([`LightRigLibrary`], the shipped ones), the screen effects
//!   (M1 P3: the [`EffectStack`] on a clock the world clock issued, and the sample presets,
//!   [`EffectLibrary`]), and the [`RenderExtract`] packet ring that extraction fills.
//! - **The character entity:** a [`Turntable`], its `EntityClock`, the [`RenderMesh`] and
//!   [`RenderTransform`] it draws with, and its [`CharacterLightRig`]:
//!   the `gameplay` preset unless `--character-rig` names another.
//! - **Demo lights** (`--lights`): three colored local lights around the character, entities
//!   with a [`RenderLight`] each ([`Scene::spawn_demo_lights`]).
//! - **The skinned stalk** (`--skinned`): a procedural skinned and morphed mesh beside the
//!   character, with its own `EntityClock`, a [`Sway`] and a [`RenderPose`] (see
//!   [`crate::skinned`]).
//! - **The shader swatches** (`--swatches`): three spheres in a column on the character's other
//!   side, static, each with a [`RenderMesh`] and its placement ([`Scene::spawn_swatches`],
//!   [`crate::swatches`]).
//! - **The material layer samples** (`--materials`, M1 C7): four spheres in a column on the
//!   character's right and a leg beyond them, static, each with a [`RenderMesh`] and its
//!   placement ([`Scene::spawn_layer_samples`], [`crate::layers`]).
//! - **The garment samples** (`--two-sided`, M1 C8): a collar, a skirt and a ribbon on the
//!   character's left, each one-sided and two-sided, static, each with a [`RenderMesh`] and its
//!   placement ([`Scene::spawn_garments`], [`crate::garments`]).
//! - **The glass samples** (`--glass`, M5 L11): a lens and a veil on the character's left, where
//!   the garments stand, static, each with a [`RenderMesh`] and its placement
//!   ([`Scene::spawn_glass`], [`crate::glass`]).
//! - **The face rig** (`--faces`, `--face-layout`): rows of the face test head well beside the
//!   character, static, each with a [`FaceRig`] beside its [`RenderMesh`] and placement, which
//!   the camera frames instead of the character ([`Scene::spawn_face_rig`], [`crate::faces`]).
//! - **The rim rig** (`--rim-rig`): a row of the character before dark and bright panels on its
//!   other side, static, each figure a character with a [`RimKey`] turning its key light, which
//!   the camera frames instead of the character ([`Scene::spawn_rim_rig`], [`crate::rims`]).
//! - **The courtyard** (`--environment`): the environment shader's test scene around the
//!   character, one static entity with a [`RenderMesh`] at the origin, and a camera pulled back
//!   to show it ([`Scene::spawn_environment`], [`crate::environment`]); with fog, its fog cards,
//!   static entities of their own ([`Scene::spawn_fog_cards`]); with `--probes`, its arcade,
//!   another at the origin, a camera turned to it, and the key hours of the ambient probe grid
//!   baked for both, from which time of day picks the keys each frame's bounce blends (M1 W5,
//!   [`Scene::spawn_arcade`]).
//! - **The plants** (`--foliage`): trees, bushes and grass patches in the courtyard, static
//!   entities with a [`RenderMesh`] and their placement, which the wind sways in the shader,
//!   and a camera for the view asked for ([`Scene::spawn_foliage`], [`Scene::frame_foliage`],
//!   [`crate::foliage`]).
//! - **The outline row** (`--outline-row`): more of the character behind it, out to past the
//!   outline cutoff, each a character with the default light rig; and **the hard-edged sample**
//!   (`--hard-edges`), which the camera frames instead of the character
//!   ([`Scene::spawn_outline_row`], [`Scene::spawn_hard_edges`], [`crate::outlines`]).
//! - **The studio** (`--stage`): a floor at the character's feet and a pillar beside it, static
//!   environment instances for shadows to fall on and be cast by ([`Scene::spawn_studio`],
//!   [`crate::studio`]).
//! - **The look-dev stage** (`--look-dev`): the town's fog cards, plants, mountains and
//!   lamps (each a [`RenderLight`] whose intensity [`Scene::frame_packet`] sets from time of
//!   day's night before extraction), around the VRM character held in a pose: a
//!   [`RenderPose`] written once, which `Extract` sends while it is new, and the
//!   [`Figure`] it makes, where the light rig finds the character's head, body and face
//!   ([`Scene::spawn_look_dev`], [`crate::lookdev`]). A new version of the character's mesh or
//!   rig under a running app holds it anew ([`Scene::follow_content`]). The town itself is a zone whose
//!   cells [`ZoneStage`] streams in as entities (M3 W2, [`Scene::open_town_zone`]).
//!   `--clip` plays a clip on the character instead (M2 N2, [`Scene::play_clip`],
//!   [`crate::animate`]): a [`ClipPlayer`] rewrites its pose and [`Figure`] each frame its clock
//!   has moved.
//!   `--look-dev enemy` and a fight stand what they stand on the same way, through [`SceneShow`].
//! - **Systems:** time of day and the screen effects tick in `FixedFirst`, after the clocks;
//!   turntables spin, and
//!   stalks sway, in `FixedCombat`. `Extract` poses them,
//!   then writes the instances that changed, the lights and the poses that changed into the
//!   frame's packet (see [`crate::extract`]). The stalk's systems are added only with `--skinned`.
//! - **Each frame's packet** starts with the main view and the scene constants, which
//!   [`Scene::frame_packet`] copies whole: they are a few resources, small and new every frame.
//!   Time of day resolves the scene constants, with the camera's position as its zone volumes'
//!   probe, and writes them; the player's filter strength and sharpening (`post.filter_strength`,
//!   `post.sharpening` or `--sharpening`) go on top, then the zone's sky material, and
//!   `--cloud-cover`'s coverage, `--plain-sky`'s bare gradient, `--fog off`'s clear air (M1 W3)
//!   or `--plain-post`'s post without its compositing layers (M1 P2), if set, the scene's wind
//!   (M1 W6, calm unless `--foliage` or `--wind` set one), and last the effect stack's effects for
//!   the frame (M1 P3: `--post-effect`, the overlay's effects panel). After `Extract` has posed
//!   and extracted the instances, it resolves each character's light rig for the frame's camera
//!   into the packet's characters (M1 C2), with its face (M1 C3) and its body (M1 R4): the
//!   turntable's head turning with it and its body a capsule from its feet to its head, each rim
//!   rig figure's key turned to its angles, and each face rig head lit from its own angles (or by
//!   its GI alone, in the GI layouts), its body a sphere around it. The characters other than the
//!   face rig's heads take the scene's fade (M1 C7, [`Fade`]): whole, a fixed opacity (`--fade`),
//!   or the proximity fade by the camera's distance to their bodies (`--proximity-fade`), which a
//!   character's [`NearFade`] can measure from a wider capsule or take from its holder (M4 C7).
//!   They take the scene's material drive too (M5 L11, [`MaterialDrive`]): `--dissolve`,
//!   `--emission-scale` and `--flash`.
//!
//! `Presentation` has no systems yet. Posing is presentation work, but a multi-threaded
//! schedule that has systems costs an allocation per run plus one per system, and wakes a
//! worker; an empty one costs nothing. In `Presentation` the pose cost 2 allocations and about
//! 8 µs more per frame (`--bench`, M5), so it runs at the head of `Extract`, on the calling thread.
//! A clip's pose (M2 N2, `--clip`) doesn't run in a schedule either: [`Scene::animate`] evaluates it
//! just before the packet, through a query made once, and costs nothing without a clip.
//!
//! Queued input is applied by [`Scene::apply`] just before a frame's fixed steps, outside them:
//! it logs, and logging allocates, which the fixed step must not (rule R6).

use std::sync::Arc;
use std::time::Duration;

use sapphire_anim::{AnimStats, SpringQuality};
use sapphire_assets::material::shader_time;
use sapphire_assets::mesh::ArchivedMesh;
use sapphire_assets::rig::ExpressionBinds;
use sapphire_core::debug_draw::{self, Collector};
use sapphire_ecs::bevy_ecs::system::SystemState;
use sapphire_ecs::prelude::*;
use sapphire_gameplay::Flags;
use sapphire_ground::{ColliderId, Ground, HeightField, WorldError};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_physics::PhysicsWorld;
use sapphire_render::color_vision::COLOR_VISION;
use sapphire_render::quality::TierId;
use sapphire_render::{
    CharacterBody, CharacterDetail, CharacterFace, CharacterInstance, DepthFade, FaceExpression, Fog,
    FogLift, Footing, FramePacket, FroxelAir, HeadBasis, MaterialDrive, MaterialHandle, MeshHandle,
    MoonPhase, PipelineInventory, PostVariants, RenderSettings, Renderer, ShadowRole, SkyLayers, SkyOptics,
    StormSky, Underwater, ViewData, Weather, Wind, WindField, WindVolume,
};
#[cfg(feature = "samples")]
use sapphire_render::{LightKind, LocalLight};
use sapphire_time::{ScaleHandle, ScaleSource, TICK_HZ};
use sapphire_vfx::VfxBudget;
use sapphire_world::ambience::{AmbienceAir, AmbienceArm, AmbienceStats, AmbientLife};
use sapphire_world::effects::{WorldEffectStats, WorldEffects, world_budget};
use sapphire_world::fade::ProximityFade;
use sapphire_world::fog_volumes;
use sapphire_world::light_rig::{
    CharacterLightRig, KeyDirection, LightRig, LightRigId, LightRigLibrary, LightRigRim, LightRigs,
    NamedLightRig, ResolveRig,
};
use sapphire_world::screen_effects::{EffectLibrary, EffectStack, tick_screen_effects};
use sapphire_world::shed::{ShedStats, Shedding, leaf_budget};
use sapphire_world::tod::weather::{WeatherBlend, WeatherDocument, WeatherError};
use sapphire_world::tod::{self, TimeOfDay, tick_time_of_day};
use sapphire_world::weather::lightning::{
    BOLT_EFFECT, FLASH_SECONDS, Lightning, LightningStats, LightningView, MAX_FRAME_STRIKES, ScreenRule,
    Strike, Thunder,
};
use sapphire_world::weather::{
    Temperature, WeatherAudio, WeatherClock, WeatherOverride, WeatherPlan, WeatherSetup, WeatherSystem,
};

use crate::LOG_TARGET;
use crate::anim_graph::GraphShow;
use crate::anim_levels::{AnimLevels, LevelView, anim_levels};
use crate::animate::{SpringAir, SpringKey, SpringRole, SpringView, spring_quality};
use crate::audio::SceneSound;
use crate::bodies::{ClipPlayer, Drawn, Finished, GraphDriver, Listed, RenderPose, assert_settled};
use crate::content::Content;
use crate::content::GraphKey;
use crate::cutin::{self, CutInShot, CutInStand};
use crate::ragdolls::{
    DeathFall, RagdollBed, RagdollDriver, RagdollReactions, RagdollSlots, ragdoll_cap, ragdoll_quality,
};

/// A cut-in stand's springs, being readied off the frame ([`Scene::prepare_cutin`]).
enum CutInSprings {
    Fitting(lookdev::ClearanceFit),
    /// `None` for a rig with no springs.
    Fitted(Option<Box<sapphire_anim::SpringBones>>),
}
use crate::darkness::{CARRIED_AT, CarriedLight, Flickering, LitCircle, lit_radius};
#[cfg(feature = "samples")]
use crate::debug_shapes::DebugDrawDemo;
use crate::environment;
use crate::extract::{self, PriorityLight, RenderExtract, RenderLight, RenderMesh, RenderTransform};
#[cfg(feature = "samples")]
use crate::faces::{self, FaceLayout, FaceRig};
use crate::floaters::{FloaterStats, Floaters};
#[cfg(feature = "samples")]
use crate::foliage::{self, FoliageMeshes, FoliageView, Plant};
#[cfg(feature = "samples")]
use crate::garments;
#[cfg(feature = "samples")]
use crate::glass;
use crate::ik::{IkControls, IkDriver, IkGround, IkLook, IkOptions};
#[cfg(feature = "samples")]
use crate::layers::{self, SAMPLES};
use crate::lookdev::{self, Shot, TownMeshes};
use crate::orbit::OrbitCamera;
#[cfg(feature = "samples")]
use crate::outlines::{self, ROW};
use crate::props::PropMeshes;
use crate::rims::{self, Panel, RimKey, RimLayout, RimRigMeshes};
#[cfg(feature = "samples")]
use crate::shadow_party::{self, OTHERS};
use crate::show::{ContentChanges, SceneShow};
use crate::showcase::{self, InsetShot, Showcased};
use crate::skinned::{self, Sway};
use crate::studio::{self, Piece, StudioLayout, StudioMeshes, Subject};
#[cfg(feature = "samples")]
use crate::swatches::{self, SWATCHES};
use crate::turntable::{self, Turntable};
use crate::vfx::{EffectAt, EffectPlayer, VfxPlayer, VfxShow};
use crate::wakes::{WakeStats, Wakes, WaterMark};
use crate::water::{GroundFloor, WaterTwin, WaterTwinStats};

/// World slow motion while toggled, in per-mille (perfect-dodge style, spec §4.5).
const SLOW_MOTION: u32 = 200;
/// Fixed steps the hitstop action freezes the turntable for.
const HITSTOP_TICKS: u16 = 8;
/// The hour the scene starts at unless `--time-of-day` says otherwise: the default day's 10:00
/// key, which is exactly the look the sandbox drew before time of day, so golden images that
/// don't choose a time are unchanged.
pub const DEFAULT_TIME_OF_DAY: f32 = 10.0;
/// The radius of a face rig head's body: a sphere around the head.
#[cfg(feature = "samples")]
const HEAD_BODY_RADIUS: f32 = 0.16;

/// The characters the light rig lights: instances drawn with a [`CharacterLightRig`], and the
/// rim rig's key, if one is a figure of it.
type Characters = Query<
    'static,
    'static,
    (
        Entity,
        &'static CharacterLightRig,
        &'static RenderTransform,
        Option<&'static RimKey>,
        Option<&'static Figure>,
        Option<&'static NearFade>,
        Option<&'static AmbientPerson>,
        Option<&'static CharacterLevels>,
        Option<&'static GraphDriver>,
        Has<Breathless>,
    ),
    With<RenderMesh>,
>;

/// The characters playing a clip, with everything that follows their skeletons.
type Players = QueryState<(
    Entity,
    &'static mut ClipPlayer,
    &'static EntityClock,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
    &'static mut RenderTransform,
)>;

/// The characters playing a graph, with everything that follows their skeletons.
type GraphPlayers = QueryState<(
    &'static mut GraphDriver,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
    &'static mut RenderTransform,
)>;

/// The face rig's heads, each a character lit from its own angles (see [`crate::faces`]).
#[cfg(feature = "samples")]
type FaceHeads =
    Query<'static, 'static, (Entity, &'static FaceRig, &'static RenderTransform), With<RenderMesh>>;
/// No face rig without the `samples` feature.
#[cfg(not(feature = "samples"))]
type FaceHeads = ();

/// What a frame's packet starts from, borrowed together in place, as [`ScreenEffects`] says why.
type FrameStart = SystemState<(
    ResMut<'static, RenderExtract>,
    Res<'static, OrbitCamera>,
    Res<'static, WorldClock>,
    ResMut<'static, TimeOfDay>,
    ResMut<'static, EffectStack>,
)>;

/// What a frame's packet lists its characters from, likewise.
type FrameCharacters = SystemState<(
    ResMut<'static, RenderExtract>,
    Res<'static, TimeOfDay>,
    Res<'static, LightRigs>,
    Characters,
    FaceHeads,
)>;

/// What a frame's packet shoots its insets from (M3 U6), and its cut-in (M5 L10), likewise.
type FrameInsets = SystemState<(
    ResMut<'static, RenderExtract>,
    Res<'static, LightRigs>,
    Query<
        'static,
        'static,
        (Entity, &'static Showcased, &'static CharacterLightRig, &'static RenderTransform),
    >,
    Query<'static, 'static, (Entity, &'static CutInStand, &'static CharacterLightRig)>,
)>;

/// A cut-in's stand, with what its pose writes (M5 L10).
type CutInStands = QueryState<(
    &'static mut CutInStand,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
    &'static RenderTransform,
)>;

/// The effect stack and its presets, borrowed together in place. `World::resource_scope` would
/// take the stack off its resource entity and put it back, two archetype moves whose first use
/// builds archetypes and tables (allocating), and the overlay's effect controls run before every
/// fixed step, which must not allocate (rule R6).
type ScreenEffects = SystemState<(ResMut<'static, EffectStack>, Res<'static, EffectLibrary>)>;

/// What input asks of the scene's own clocks, queued since the last fixed step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneActions {
    /// Flip world slow motion. Two presses before a step cancel out.
    pub toggle_slow_motion: bool,
    /// Freeze the turntable for a few ticks.
    pub hitstop: bool,
}

/// World slow motion, while it is toggled on.
#[derive(Resource, Debug, Default)]
struct SlowMotion(Option<ScaleHandle>);

/// Whether a character may draw at a coarser level of detail (M5 D5, the renderer's
/// [`CharacterDetail`]): a component on a character that says so, set by whoever stands it (a
/// fight's enemies choose by error, and stay whole while a timeline or a conversation names them).
/// A character without one stays whole, but for a zone's ambient characters, which choose by error;
/// and every character stays whole in a frame [`Scene::set_close_up`] marks.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharacterLevels(pub CharacterDetail);

impl CharacterLevels {
    /// What the frame lists a character with: whole in a close-up, else `levels`, else by error
    /// for an ambient character and whole for anyone else.
    pub fn resolve(levels: Option<&Self>, ambient: bool, close_up: bool) -> CharacterDetail {
        match levels {
            _ if close_up => CharacterDetail::Whole,
            Some(levels) => levels.0,
            None if ambient => CharacterDetail::ByError,
            None => CharacterDetail::Whole,
        }
    }
}

/// Who the frame lets draw coarser (M5 D5; the sandbox's `--character-lods`), for comparing: the
/// stage's marks ([`CharacterLevels`]), no character at all, or the scene's own character too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CharacterLods {
    /// As the stage marks them: the default.
    #[default]
    On,
    /// Every character whole, as before characters chose levels, while static draws still do.
    Off,
    /// As marked, and the scene's own character by error too: the hero's model drawn as a crowd's
    /// or a fight's would be.
    Hero,
}

/// A character of a kind that never breathes (M6 Y9, `EnemyLookDocument::breathes`): a bell guardian, a
/// construct. No breath puffs from it in the cold, and it takes no tier's slot of the nearest breathers.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Breathless;

/// Where the character's light rig finds its head and body, in the character's own space. A
/// component on a character whose pose moves, which follows its skeleton every frame (M2 N2), and on
/// one of another shape than the scene's character (M2 O4).
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Figure {
    /// The middle of the head: face and hair GI turn toward a sphere around it, and the light
    /// rig's limits are judged around it.
    pub head: Vec3,
    /// Where its feet are: over [`Self::floor`] while its pose lifts both.
    pub feet: Vec3,
    /// The height of the floor it stands on, under its feet.
    pub floor: f32,
    /// The radius of its body capsule (M1 R4), from its feet to its head: its torso's, which its
    /// shadow is cast from.
    pub body_radius: f32,
    /// How its head is turned from facing +Z upright: its face's basis (M1 C3).
    pub face: Quat,
    /// The expression its face holds: its blush and gloom weights (M1 C3).
    pub expression: FaceExpression,
    /// The material binds of the expressions its face layer shows (M6 A21,
    /// `sapphire_anim::FaceLayer::binds`): its materials' colors and UV transforms, by slot of its
    /// mesh, which the frame drives them by ([`MaterialDrive::binds`]).
    pub binds: ExpressionBinds,
}

impl Figure {
    /// The figure something held draws as, placed by `item` in this figure's space, in its own space:
    /// no body, so it adds no capsule to the holder's shadow or occlusion, and its head where the
    /// holder's is, so the light rig lights the two alike. Keep the feet too for wading depth. Its mesh
    /// uses its own slots, so it receives none of the holder's material binds.
    pub fn of_item_at(&self, item: Mat4) -> Self {
        let inverse = item.inverse();
        Self {
            head: inverse.transform_point3(self.head),
            feet: inverse.transform_point3(self.feet),
            floor: inverse.transform_point3(Vec3::new(self.feet.x, self.floor, self.feet.z)).y,
            body_radius: 0.0,
            face: Quat::IDENTITY,
            expression: self.expression,
            binds: ExpressionBinds::NONE,
        }
    }

    /// The sample mannequin (`sapphire_pipeline`'s samples): its head sphere 1.47 m above its
    /// 0.2 m pedestal, its torso's radius, its head turning with it.
    pub const MANNEQUIN: Self = Self {
        head: Vec3::new(0.0, 1.67, 0.0),
        feet: Vec3::new(0.0, 0.2, 0.0),
        floor: 0.2,
        body_radius: 0.24,
        face: Quat::IDENTITY,
        expression: FaceExpression { blush: 0.0, gloom: 0.0 },
        binds: ExpressionBinds::NONE,
    };
}

/// A lantern's light in the look-dev town, lit by night: its [`RenderLight`]'s intensity is this
/// times time of day's `day_night` (see [`crate::lookdev`]).
#[derive(Component, Debug)]
struct Lamp {
    intensity: f32,
}

/// The look-dev town's lamps, whose intensities follow the night.
type Lamps = QueryState<(&'static Lamp, &'static mut RenderLight)>;

/// The zone's flickering lights (M6 V3): their flicker and night set their intensities.
type LitLights = QueryState<(Option<&'static Lamp>, &'static mut Flickering, &'static mut RenderLight)>;

/// Every light where it stands, what sets its lit circle, and whether it is carried, for the frame's lifts.
type LitCircles = QueryState<(
    &'static RenderLight,
    &'static RenderTransform,
    (Option<&'static Lamp>, Option<&'static Flickering>, Option<&'static LitCircle>),
    Has<PriorityLight>,
)>;

/// What the look-dev stage (`--look-dev`) draws: the town, its fog cards where frames draw fog,
/// and the character's held pose and the figure it makes.
pub struct LookDev {
    pub town: TownMeshes,
    pub fog_cards: Option<[MeshHandle; environment::FOG_CARDS.len()]>,
    pub pose: RenderPose,
    pub figure: Figure,
}

/// What the look-dev town runs on ([`Scene::set_town_look`], M6 T15a): a day, its characters' light rigs, and a
/// partial day over the whole town.
#[derive(Clone, Debug, PartialEq)]
pub struct TownLook {
    pub day: tod::TodTimeline,
    pub rigs: LightRigLibrary,
    /// A day keying only what it overrides, an atmosphere volume's look (`content/looks/biomes/`), laid over the
    /// whole town as a volume is where the camera stands in it: at the volumes' step of `TimeOfDay::resolve`, over
    /// the weather. A weather state's keys aren't one: they belong under the volumes, through the weather's own path
    /// ([`Scene::set_weather_state`]).
    pub over: Option<tod::TodTimeline>,
    /// Weather states and the shares of the town's surfaces, through the weather's own path, in place of the stage's
    /// own weather (M6 Y8, the editor's weather pane), or `None` for the stage's own.
    pub weather: Option<TownWeather>,
}

impl Default for TownLook {
    /// The town's own: `content/lookdev/`'s day and light rigs, with nothing over them and the stage's own weather.
    fn default() -> Self {
        Self { day: lookdev::day(), rigs: lookdev::light_rigs(), over: None, weather: None }
    }
}

/// The look-dev town's weather (M6 Y8): a library of states, the blend of them it shows, under the volumes' looks
/// ([`Scene::set_weather_state`], the tool's), and the surfaces' shares over everything else's ([`Scene::set_weather`]),
/// as `sapphire_sandbox --weather-state <blend> --weather <shares>` lays them on the shipped states.
#[derive(Clone, Debug, PartialEq)]
pub struct TownWeather {
    pub states: Arc<WeatherDocument>,
    pub blend: WeatherBlend,
    pub shares: Weather,
}

impl TownLook {
    /// `day` in this look, as a day document is: a complete one is the town's day, a partial one (a biome's)
    /// lies over it ([`TownLook::over`]). The sandbox's `--day` and the editor's look pane both take a day so.
    pub fn take_day(&mut self, day: tod::TodTimeline) {
        if day.is_complete() {
            self.day = day;
        } else {
            self.over = Some(day);
        }
    }
}

/// How far the partial day of [`TownLook::over`] reaches from the town's middle: past its far mountains.
const TOWN_OVER_REACH: f32 = 1.0e5;

/// The day time of day runs on, by the document it comes from ([`Scene::day`]), for `dev`
/// builds, which replace it from hot reload and live link. Both days are timelines
/// (`TodTimeline`), so a timeline replaces the day only from the day's own file: the default
/// day, which `cargo xtask link watch` pushes whenever it changes, can't replace the look-dev
/// stage's ([`Scene::replace_day`]).
#[cfg(any(test, feature = "dev"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Day {
    /// The engine's default day, `crates/sapphire_world/default_day.ron`.
    Default,
    /// The look-dev stage's own (`--look-dev`), `content/lookdev/lookdev_day.ron`
    /// ([`lookdev::day`]).
    LookDev,
}

#[cfg(any(test, feature = "dev"))]
impl Day {
    /// The name of the file it comes from.
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Default => "default_day.ron",
            Self::LookDev => "lookdev_day.ron",
        }
    }

    /// What it is, in messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "default day",
            Self::LookDev => "look-dev day",
        }
    }

    /// The name of the file the character light rig presets come from with this day: the
    /// shipped presets, or the look-dev stage's own (M1 C8, [`lookdev::light_rigs`]).
    pub fn light_rigs_file_name(self) -> &'static str {
        match self {
            Self::Default => "default_light_rigs.ron",
            Self::LookDev => "lookdev_light_rigs.ron",
        }
    }
}

/// How the scene's characters fade (M1 C7; [`CharacterInstance::opacity`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fade {
    /// Whole.
    #[default]
    Off,
    /// At this opacity, 0 to 1 (`--fade`).
    Fixed(f32),
    /// By the camera's distance to each body (`--proximity-fade`).
    Proximity(ProximityFade),
}

impl Fade {
    /// The opacity of a character with `body` seen from `camera`, faded as `near` says if it says
    /// (by the proximity fade alone: a fixed fade is everyone's). A character that fades with its
    /// holder takes the holder's afterwards ([`NearFade::With`]), and is whole here.
    fn opacity(self, camera: Vec3, body: &CharacterBody, near: Option<&NearFade>) -> f32 {
        match (self, near) {
            (Self::Off, _) => 1.0,
            (Self::Fixed(opacity), _) => opacity,
            (Self::Proximity(_), Some(NearFade::Reach { radius, range })) => {
                let reach = CharacterBody { radius: body.radius.max(*radius), ..*body };
                range.opacity(camera, &reach)
            }
            (Self::Proximity(_), Some(NearFade::With(_))) => 1.0,
            (Self::Proximity(fade), None) => fade.opacity(camera, body),
        }
    }
}

/// The shipped tier table, read once: its rows a stage takes with its world tier ([`Scene::set_world_tier`]) that
/// are no render setting, since the renderer never reads them.
static SHIPPED_TIERS: std::sync::LazyLock<sapphire_render::quality::TierTable> =
    std::sync::LazyLock::new(sapphire_render::quality::TierTable::shipped);

/// A quality tier's ambient motes (M6 V9, `QualityTier::ambient_motes` in the shipped table): what a zone's ambient
/// life lays within at that world tier ([`Scene::set_world_tier`]), beside its row of the world's effects. A tier's
/// row, not a render setting: the renderer never reads it.
fn ambient_motes(tier: TierId) -> u32 {
    SHIPPED_TIERS.get(tier).ambient_motes
}

/// The most prints a quality tier's footprints' pool holds (M6 V7, `QualityTier::footprints` in the shipped table),
/// taken with the world tier as the ambient motes are: a tier's row, not a render setting.
fn footprint_cap(tier: TierId) -> usize {
    SHIPPED_TIERS.get(tier).footprints as usize
}

/// Whether a quality tier places a zone's far dressing (M6 W22b, `QualityTier::far_dressing` in the shipped table):
/// its far rocks and landmarks, everywhere but Mobile-Low. A tier's row, not a render setting.
fn far_dressing(tier: TierId) -> bool {
    SHIPPED_TIERS.get(tier).far_dressing
}

/// How a character fades as the camera nears it, when not by the scene's own [`Fade::Proximity`] range
/// from its body capsule (M4 C7): what a fight's fighters and what they hold carry, so nothing near
/// the eye sweeps whole across the view. Only a proximity fade reads it.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub enum NearFade {
    /// By `range`, measured from a capsule as wide as the character looks: its body capsule's ends,
    /// `radius` metres thick (its width as the camera frames it) if that's wider than its body. A
    /// broad boss's cloth and armour reach far past its torso's capsule.
    Reach { radius: f32, range: ProximityFade },
    /// As this character does: something it holds (a weapon), which fades with its holder however
    /// far it reaches. A holder that isn't listed this frame leaves it whole.
    With(Entity),
}

pub struct Scene {
    ecs: Ecs,
    character: Entity,
    /// The skinned stalk, with `--skinned`.
    stalk: Option<Entity>,
    /// The shader swatches, with `--swatches`.
    #[cfg(feature = "samples")]
    swatches: Option<[Entity; SWATCHES]>,
    /// The material layer samples, with `--materials`.
    #[cfg(feature = "samples")]
    layer_samples: Option<[Entity; SAMPLES]>,
    /// The garment samples, with `--two-sided`.
    #[cfg(feature = "samples")]
    garments: Option<[Entity; garments::SAMPLES]>,
    /// The glass samples, with `--glass`.
    #[cfg(feature = "samples")]
    glass: Option<[Entity; glass::SAMPLES]>,
    /// The face rig's heads, with `--faces`, and their layout.
    #[cfg(feature = "samples")]
    faces: Vec<Entity>,
    #[cfg(feature = "samples")]
    face_layout: FaceLayout,
    /// The rim rig's figures and backdrop panels, with `--rim-rig`.
    rim_figures: Vec<Entity>,
    rim_backdrop: Vec<(Entity, Panel)>,
    /// The courtyard, with `--environment`.
    #[cfg(feature = "samples")]
    courtyard: Option<Entity>,
    /// The courtyard's fog cards, with `--environment` and fog, each with its mesh's index in
    /// [`environment::FOG_CARDS`].
    fog_cards: Vec<(Entity, usize)>,
    /// The plants, with `--foliage`, and the view it asked for.
    #[cfg(feature = "samples")]
    foliage: Vec<(Entity, Plant)>,
    #[cfg(feature = "samples")]
    foliage_view: Option<FoliageView>,
    /// The air foliage moves in: calm unless `--foliage` or `--wind` set it.
    wind: Wind,
    /// The wind field's local volumes that may blow this frame (M6 Y1): the zone's and the app's, in one list.
    wind_volumes: WindCandidates,
    /// How many of the zone's fog volumes a frame takes (M6 V2).
    fog_volumes: FogVolumeCount,
    /// The arcade, with `--probes`.
    #[cfg(feature = "samples")]
    arcade: Option<Entity>,
    /// The hours the renderer's probe grid was baked at (`--probes`); empty without one.
    probe_hours: Vec<f32>,
    /// The hours the shown reflection probes were baked at, which each frame's packet picks the keys they
    /// compose from by (M5 L3).
    reflection_hours: Vec<f32>,
    /// The outline row, with `--outline-row`.
    #[cfg(feature = "samples")]
    outline_row: Option<[Entity; ROW.len()]>,
    /// The hard-edged outline sample, with `--hard-edges`.
    #[cfg(feature = "samples")]
    hard_edges: Option<Entity>,
    /// The others of the shadow party, with `--shadow-party`.
    #[cfg(feature = "samples")]
    shadow_party: Vec<Entity>,
    /// Whether the camera frames the shadow party, with `--shadow-party` (of one too).
    #[cfg(feature = "samples")]
    shadow_party_framed: bool,
    /// The studio's pieces, with `--stage`.
    studio: Vec<(Entity, Piece)>,
    /// How the studio is laid out, and toward the key light it was built for.
    studio_layout: Option<(StudioLayout, Vec3)>,
    /// The look-dev town, with `--look-dev`, its plants and its mountains.
    /// Where the character stands in the town, once it's spawned: the zone's origin lies at minus this.
    town_stand: Option<Vec3>,
    /// The partial day laid over the whole town ([`Self::set_town_look`], M6 T15a).
    town_over: Option<tod::TodVolumeId>,
    /// The custom files selected at startup. Live link identifies sources by basename.
    #[cfg(any(test, feature = "dev"))]
    town_day_source: Option<String>,
    #[cfg(any(test, feature = "dev"))]
    town_rigs_source: Option<String>,
    /// The stage's own weather states and plan, while the town shows a look's weather in their place (M6 Y8).
    town_weather: Option<(Arc<WeatherDocument>, Option<WeatherPlan>)>,
    /// The zone being streamed.
    zone: Option<ZoneStage>,
    /// The zone stage's walk along a rail (`--zone-walk`).
    zone_walk: Option<zone::ZoneWalk>,
    /// Where the view will be soon, in the world, for the zone to stream ahead ([`Self::stream_ahead`]), and
    /// how many of them there are.
    stream_ahead: ([Vec3; sapphire_world::streaming::AHEAD], usize),
    /// Zones on their way (M3 W4).
    next_zones: Vec<zone::NextZone>,
    /// The layers the zone on stage's terrain paints, as its footsteps read them (M6 W13c): what a trip's zone
    /// built before it arrived, or a fight's load gave ([`Self::ground_layers`]).
    ground_layers: Option<Arc<sapphire_zone::GroundLayers>>,
    /// What the zone on stage's look leaves on the frame beyond its day and rigs (M5 M6).
    zone_air: zone::ZoneAir,
    /// What this frame's zones on their way took: [`Self::prefetch_time`].
    prefetch_time: Duration,
    /// The zone laid out for an editor.
    layout: Option<layout::ZoneLayout>,
    town_plants: Vec<(Entity, lookdev::Plant)>,
    town_mountains: Vec<Entity>,
    /// The camera jumped since the last view: the next one says so, for temporal AA and the shadows.
    view_cut: bool,
    /// Meshes whose textures the show holds whole ([`Self::keep_textures_whole`], M5 M5).
    whole_textures: Vec<MeshHandle>,
    /// The parts the character's worn look attaches, held on its joints (M6 W19b, [`Self::follow_worn_parts`]).
    /// Boxed, as a `Scene` stays small enough to move on the main thread.
    worn_parts: Box<held::WornParts>,
    /// Whether something plays the character by a graph that a [`SceneShow`] gave it
    /// ([`Self::pose_character_by_graph`]).
    character_plays_graph: bool,
    /// The face the held character shows (`--face`, M5 C5), kept so a new version of it shows it too.
    held_face: Option<lookdev::HeldFace>,
    /// The independently held `--model` previews.
    pub(crate) preview_models: Vec<Entity>,
    /// A new version of the character landed that its other parts or its graph's clips don't fit yet
    /// ([`Self::replace_graph`]).
    character_waits: bool,
    /// Where the character's light rig finds its head and body, for a character without a
    /// [`Figure`] of its own.
    figure: Figure,
    /// Whether any character plays a clip ([`Self::play_clip`]). A scene without one does no
    /// animation work at all, not even a query.
    animating: bool,
    /// Made once, like the others.
    players: Players,
    /// The simulation a graph plays from (`--graph`, [`Self::play_graph`]). A scene without one does
    /// no graph work at all, not even a query.
    graph_show: Option<Box<GraphShow>>,
    /// Made once, like the others.
    graph_players: GraphPlayers,
    /// What animation did in the last frame (rule R9), but for the zone's crowd.
    anim_stats: AnimStats,
    /// Everyone in the frame, from when [`Self::animate`] lists them until they're posed; then the frame they made,
    /// which has the list.
    lines: Vec<Listed>,
    finished: Option<Finished>,
    /// The characters who are joined together, and with whom.
    joined: joined::Joined,
    /// The holds there are.
    book: joined::HoldBook,
    /// The stage's own characters' share of a frame.
    own: own::OwnPass,
    /// The zone's ambient characters (M5 C10), boxed: a scene moves on the main thread.
    ambient: Box<ambient::Crowd>,
    /// How the tier runs spring bones ([`Self::set_spring_quality`]).
    spring_quality: SpringQuality,
    /// The tier [`Self::set_motion_tier`] was last given, whose voice caps the sound takes (M6 U3).
    tier: TierId,
    /// The ragdolls held against the tier's cap (M6 A10).
    ragdoll_slots: RagdollSlots,
    /// The ragdoll the look-dev character's graph falls as when its defeat lands (`--graph defeat
    /// --ragdoll-drop`, M6 A11), and whether its defeat has asked for it; or holds its heavy hit's reaction on
    /// powered (`--graph knockdown|hit-behind --ragdoll-drop`, M6 A12), and the playing it last asked for.
    /// Boxed: few scenes have one, and a scene moves by value on the main thread.
    graph_fall: Option<Box<RagdollDriver>>,
    graph_fell: bool,
    graph_powered: Option<u32>,
    /// `--powered-reactions off` (M6 A12): its heavy hit's reaction plays as the graph has it.
    powered_off: bool,
    /// Frames animated, which turn the rotation of who steps their springs (M5 C2): a count, never a clock.
    spring_turn: u64,
    /// Whether springs lie on the ground under the feet ([`Self::set_spring_floor`]).
    spring_floor: bool,
    /// Whether springs lean into the air ([`Self::set_spring_wind`], M6 Y3), and the air they lean into this
    /// frame, which [`Self::animate`] takes from the last packet's wind field.
    spring_wind: bool,
    spring_air: SpringAir,
    /// How many characters the look-dev character takes turns with, itself among them, or 0 to lead
    /// ([`Self::set_spring_turns`]).
    spring_turns: u32,
    /// How the tier thins a crowd's animation by distance and sight (M5 C1, [`Self::level_view`]).
    anim_levels: AnimLevels,
    /// Whether levels thin anything ([`Self::set_anim_levels_on`]).
    anim_levels_on: bool,
    /// Whether a crowd's characters are posed in jobs ([`Self::set_anim_jobs`]).
    anim_jobs: bool,
    /// The shape of the last frame drawn, which [`Self::animate`] reads before this frame's.
    aspect: f32,
    /// The ground everyone here is on ([`Self::ground`]). A frame shares it while anyone's listed or posed, so it's the
    /// one both the frame and the scene answer from.
    ground: Arc<Ground>,
    /// The blocks drawn for `--ik on`'s demonstration ground.
    ik_blocks: Vec<Entity>,
    ik_height: f32,
    /// Additional scenery from `stand_blocks` survives a change of demonstration ground.
    scenery_blocks: Vec<Entity>,
    /// What the character looks at, and how high it stands, with `--ik-look`.
    ik_look: Option<(IkLook, f32)>,
    /// Whether `Extract` writes poses: with `--skinned`, a posed character or the face rig, whose
    /// heads' lids and gaze are poses (M1 C6).
    poses: bool,
    /// The character's object-space bounds, which demo lights, swatches and the face rig are
    /// placed around.
    bounds: [[f32; 3]; 2],
    /// Made once: a query made each frame would allocate.
    frame_start: FrameStart,
    frame_characters: FrameCharacters,
    frame_insets: FrameInsets,
    /// The showcases standing for characters in insets ([`Self::spawn_showcase`]).
    showcases: Vec<Entity>,
    /// A cut-in's stand, while one plays ([`Self::stand_cutin`]).
    cutin: Option<Entity>,
    /// A stand's springs made ready off the frame for a kind ([`Self::prepare_cutin`]).
    cutin_ready: Option<(sapphire_assets::AssetId, CutInSprings)>,
    cutin_stands: CutInStands,
    /// Made once, like the queries: [`Self::with_screen_effects`] runs inside fixed steps.
    screen_effects: ScreenEffects,
    lamps: Lamps,
    /// Darkness and the carried light (M6 V3), boxed, as every zone's frame pays for it but a scene moves by value.
    dark: Box<Dark>,
    /// The zone's sky material on the current renderer, once loaded.
    sky_material: Option<MaterialHandle>,
    /// Both cloud layers' coverage instead of time of day's (`--cloud-cover`).
    cloud_cover: Option<f32>,
    /// The sky's gradient alone (`--plain-sky`).
    plain_sky: bool,
    /// Time of day's fog, unless `--fog off` (M1 W3).
    fog: bool,
    /// The weather in place of the zone's and its day's (`--weather`, M5 L4).
    weather: Option<Weather>,
    /// The sea's share in place of the weather's (`--sea`, M6 H1a): 0 calm to 1 a storm's.
    sea: Option<f32>,
    /// Every water body drawn still ([`Self::set_river_flow`], M6 H3b).
    still_water: bool,
    /// The frost the cover draws in place of the weather's (M6 V5): `--weather dry`'s 0, or the weather's with `None`.
    frost: Option<f32>,
    /// The zone's water's waves on the CPU (M6 H1a), at the share and tier the last packet drew them at, and the
    /// content's water stamp its bodies were read at.
    water_twin: WaterTwin,
    water_stamp: u64,
    water_stats: WaterTwinStats,
    /// The zone's floating instances riding the twin (M6 H5), the tier's nearest the eye. Boxed, so a scene keeps
    /// room on the main thread.
    floaters: Box<Floaters>,
    /// What the zone's props are drawn by (M7 D3b).
    prop_meshes: PropMeshes,
    /// The rings a swimmer leaves on the water, and its splashes (M6 W5), the tier's that show most. Boxed, as the
    /// floaters are.
    wakes: Box<Wakes>,
    /// The weather's states (M6 W8a): the plan, a story flag's override, a cutscene's state and the tool's,
    /// resolved each frame before time of day. A field, not an ECS resource: one more resource type in
    /// [`Self::new`] moved characters' and foliage's pixels in 17 Metal goldens (some order follows the
    /// world's component IDs), so the weather keeps out of the world.
    weather_system: WeatherSystem,
    /// The override the story's flags last asked of the weather's plan (M6 Y6, [`Self::follow_flags`]).
    flagged_weather: Option<WeatherOverride>,
    /// Whether the weather's plan is new since the flags were last asked: its beats' states are its document's.
    flags_unasked: bool,
    /// The world's own effects (M6 N9): a zone's placed effects while their cells are in, and what other systems
    /// start in the world, on the world's clock and the tier's world budget, appended to the frame's effects after
    /// combat's. A field, as the weather is, boxed so the scene stays small enough to move (M6 N10's levels grew it).
    world_effects: Box<WorldEffects>,
    /// Whether the world's own effects step and draw (`--world-effects`, M6 N9): off, neither, the bench's arm
    /// that prices them.
    world_effects_on: bool,
    /// Falling leaves and petals (M6 G5): the zone's trees that shed near the eye, at their rate in the wind's gusts
    /// and in a blow, into the world's own effects within the tier's cap. Boxed, as they are.
    shedding: Box<Shedding>,
    /// Whether the zone's trees shed (`--shedding`, M6 G5): off, nothing falls, the frame as it was before them, the
    /// arm a probe prices them against.
    shedding_on: bool,
    /// Whether the picture wobbles while the camera is under water (`--caustics`, M6 H4).
    caustics_on: bool,
    /// Whether it wobbles by the camera's sway rather than a bend ([`Self::set_world_tier`], M6 H4): the phones.
    sways: bool,
    /// The zone's foliage's count of changes the shedding was last laid at.
    shed_generation: u64,
    /// Whether the weather's rain and snow fall (`--precipitation`, M6 W6): off takes what falls (the drops, the
    /// characters' share and the prints' fill) and keeps the shelter, which older scenes that rain pin and a probe
    /// prices them against.
    precipitation_on: bool,
    /// Whether the weather's storm sky draws (`--storm-sky`, M6 Y4, dev builds): off, its deck and cells don't,
    /// the frame drawing through the sky's plain variants, the arm a probe prices them against.
    storm_sky_on: bool,
    /// Whether the sky's optics draw (`--sky-optics`, M6 V11): off, no rainbow, halo or aurora and a full moon,
    /// the frame drawing through the sky's plain variants, the arm a probe prices them against.
    sky_optics_on: bool,
    /// The moon's phase in place of the day's (`--moon-phase`, M6 V11), for captures and benches.
    moon_phase: Option<MoonPhase>,
    /// Whether lights' beams draw (`--beams`, M6 V10): off, the frame carries none, the arm the beams' probe prices
    /// them against.
    beams_on: bool,
    /// Froxel fog in every frame (`--froxels on`), in none (`off`) or as the zone on stage says (`None`, M6 V14a).
    froxels: Option<bool>,
    /// The froxel grid's sun share in place of the zone's (`--froxel-sun-share`, M6 V14a), or the zone's (`None`).
    froxel_sun_share: Option<f32>,
    /// The draws after froxel fog's composite look its grid up (M6 V14b): on but where `--froxel-lookups off` asks.
    froxel_lookups: bool,
    /// The zone's shelter tiles about the camera, laid into the map the frame's rain and snow stop at (M6 W6).
    shelter: shelter::ShelterWindow,
    /// The water's rest surface about the camera, laid into the map the frame's rain and snow end at (M6 H6b): boxed,
    /// since only a zone with water lays it and a scene keeps to `a_scene_is_small_enough_to_move_on_the_main_thread`.
    water_heights: Box<water_heights::WaterWindow>,
    /// Whether a dev arm lays the shipped stateless motes (`drift_motes`) in the world's own effects about the
    /// camera (`--stateless on`, M6 N8b), and the handles of the copies playing: as many as fill the tier's
    /// stateless particles ([`Self::follow_render_settings`]), started again whenever they aren't (a tier's
    /// change ends them). A stated dev placement for the measure, never a zone's.
    stateless_motes: bool,
    motes: Vec<sapphire_vfx::EffectHandle>,
    /// The lamps and embers a dev arm stands along the zone walk (`--walk-camps on`, M6 V17); `None` without it.
    walk_camps: Option<zone::WalkCamps>,
    /// The tier's stateless particles drawn at most (M6 N8b), from the renderer's settings: what the motes' arm
    /// fills. Zero until a stage follows them, when the arm lays one copy.
    stateless_particles: u32,
    /// Whether the weather wets, dusts and soaks the characters (`--wet-characters`, M6 W9): off, every character
    /// draws dry, the path before it, which older scenes whose weather falls on a character pin.
    wet_characters_on: bool,
    /// The weather on each listed character, stepped every frame (M6 W9).
    soaking: soaking::Soaking,
    /// The zone's ambient life (M6 V9): the kinds of mote its ambience lays about the eye in the world's own
    /// effects, within the world tier's motes ([`Self::set_world_tier`]: none until a tier is set), and how
    /// much of each kind falls as of the last frame, which a kind may shun. Plain fields, as the world's effects
    /// are. Boxed, since only a zone with ambience lays any, so a scene keeps to
    /// `a_scene_is_small_enough_to_move_on_the_main_thread` (M6 line 49's growth took a scene past it).
    ambient_life: Box<AmbientLife>,
    life_falling: [f32; 4],
    /// Whether a frame has resolved the weather since it was last laid: before one, a step reads what falls from the
    /// state the weather heads for (a capture steps before it draws, and a trip's first step comes before a frame of
    /// the zone's own weather).
    life_falling_framed: bool,
    /// Whether the cold shows on the characters (`--cold-characters`, M6 Y7): their breath in `Cold` and
    /// `Freezing` air and frost on their dusting. Off, neither, the path before them, which older scenes whose
    /// cold air holds a character pin.
    cold_characters_on: bool,
    /// The breath of the characters near the camera, among the world's own effects (M6 Y7).
    breathing: breath::Breathing,
    /// The prints feet leave on ground that takes them (M6 V7), stepped every frame: `--footprints off` turns it off.
    footprints: footprints::Footprints,
    /// A run started over ([`Self::start_run_over`]) since the last packet: the next one says so to the renderer,
    /// which holds the grass's trail and the snow's trenches ([`FramePacket::ground_starts_over`]).
    ground_starts_over: bool,
    /// What the audio hears of the weather this frame (M6 Y3, [`Self::sound`]): the states' keyed parameters
    /// and the air at the listener.
    weather_audio: WeatherAudio,
    /// The weather's lightning (M6 W8b): the strikes the world's clock passes at the weather's rate, their flashes
    /// laid in time of day's look, their bolts among the world's effects and their thunders for the audio. A
    /// field, as the weather is, and boxed: only a storm's runs strike, and a scene moves on the main thread
    /// (`a_scene_is_small_enough_to_move_on_the_main_thread`).
    lightning: Box<Lightning>,
    /// Generation-checked plays owned by the weather, bounded by the world effect pool.
    bolts: Vec<sapphire_vfx::EffectHandle>,
    /// The hour, the ground's wetness and the world's clock of the last frame written, for the zone's ambience (M6
    /// U7).
    ambience_air: (f32, f32, f64),
    /// Post without its compositing layers (`--plain-post`).
    plain_post: bool,
    /// Merges every thread's debug draws into each frame's packet (M2 T1).
    debug_draw: Collector,
    /// `--debug-draw`'s draws.
    #[cfg(feature = "samples")]
    debug_draw_demo: Option<DebugDrawDemo>,
    /// The player's sharpening instead of the cvar's (`--sharpening`).
    sharpening: Option<f32>,
    /// A fixed focus for look-dev (`--focus`, M5 L8), in place of whatever the show's timeline keys.
    focus: Option<sapphire_render::Focus>,
    /// Light shafts for look-dev (`--shafts-look`, M5 L13), in place of whatever the day's keys ask.
    shafts: Option<sapphire_render::LightShafts>,
    /// Every inset's soft backdrop for look-dev and benches (`--soft-backdrop`, M5 L8), in place of none.
    soft_backdrop: Option<f32>,
    /// How the characters fade (`--fade`, `--proximity-fade`).
    fade: Fade,
    foliage_fade: DepthFade,
    /// [`Self::set_solid_fade`].
    solid_fade: DepthFade,
    /// What the characters' materials are driven by (`--dissolve`, `--emission-scale`,
    /// `--flash`; M5 L11).
    drive: MaterialDrive,
    /// The frame is a cutscene's or a cut-in's shot: every character draws whole (M5 D5).
    close_up: bool,
    /// Who may draw coarser, for comparing (`--character-lods`, M5 D5).
    character_lods: CharacterLods,
    /// The post variants of the presets [`Self::push_effect`] pushed (`--post-effect`).
    pushed_effects: PostVariants,
    /// The effects `--vfx` plays (M2 E2), boxed: only `--vfx` runs have one, and a scene must stay small enough to
    /// move on the main thread (`a_scene_is_small_enough_to_move_on_the_main_thread`).
    vfx: Option<Box<VfxPlayer>>,
    /// One effect still at a time (M6 T14, `--effect`, the editor's effects pane), drawn in place of `vfx`'s.
    effect: Option<EffectPlayer>,
    /// The look-dev preview's atlas. In-place renderer tier changes retain it.
    preview_atlas: Option<(sapphire_assets::texture::AtlasTop, crate::vfx::LoadedAtlas)>,
    /// Width over height of the last frame drawn, which puts a hit's point on screen.
    view_aspect: f32,
}

impl Scene {
    /// A scene around a character with the object-space `bounds`, and with the skinned stalk
    /// beside it if `skinned`. The character and stalk draw once they have meshes
    /// ([`Self::set_character_mesh`], [`Self::set_stalk_mesh`]).
    pub(crate) fn new(bounds: [[f32; 3]; 2], skinned: bool) -> Self {
        let mut ecs = Ecs::new();
        let world = ecs.world_mut();
        world.insert_resource(OrbitCamera::framing(bounds));
        world.insert_resource(SlowMotion::default());
        world.insert_resource(RenderExtract::default());
        let day_clock = world.resource_mut::<WorldClock>().0.new_local_clock();
        let time_of_day = TimeOfDay::new(tod::default_day(), day_clock, DEFAULT_TIME_OF_DAY)
            .expect("the default day sets every group");
        world.insert_resource(time_of_day);
        world.insert_resource(LightRigs(sapphire_world::light_rig::default_rigs()));
        let effects_clock = world.resource_mut::<WorldClock>().0.new_local_clock();
        world.insert_resource(EffectStack::new(effects_clock));
        world.insert_resource(EffectLibrary::default_effects());
        let clock = world.resource_mut::<WorldClock>().new_entity_clock();
        let figure = Figure::MANNEQUIN;
        let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: figure.head };
        let character = world.spawn((Turntable::default(), clock, rig)).id();
        let stalk = skinned.then(|| {
            let clock = world.resource_mut::<WorldClock>().new_entity_clock();
            let place = RenderTransform(skinned::placement(bounds));
            world.spawn((Sway::default(), clock, place, skinned::rest_pose())).id()
        });
        ecs.add_systems(FixedFirst, (tick_time_of_day, tick_screen_effects).after(SimSet::Clocks))
            .add_systems(FixedCombat, turntable::spin)
            .add_systems(
                Extract,
                (turntable::pose, extract::extract_instances, extract::extract_lights).chain(),
            );
        if skinned {
            ecs.add_systems(FixedCombat, skinned::sway).add_systems(
                Extract,
                (skinned::pose, extract::extract_poses).chain().after(extract::extract_lights),
            );
        }
        ecs.startup();
        let frame_start = SystemState::new(ecs.world_mut());
        let frame_characters = SystemState::new(ecs.world_mut());
        let frame_insets = SystemState::new(ecs.world_mut());
        let cutin_stands = ecs.world_mut().query();
        let screen_effects = SystemState::new(ecs.world_mut());
        let lamps = ecs.world_mut().query();
        let lit_lights = ecs.world_mut().query();
        let lit_circles = ecs.world_mut().query();
        let players = ecs.world_mut().query();
        let graph_players = ecs.world_mut().query();
        // The lightning's flash look (M6 W8b), parsed here once so the first strike's frame allocates nothing.
        let _ = sapphire_world::weather::lightning::flash_look();
        Self {
            ecs,
            character,
            stalk,
            #[cfg(feature = "samples")]
            swatches: None,
            #[cfg(feature = "samples")]
            layer_samples: None,
            #[cfg(feature = "samples")]
            garments: None,
            #[cfg(feature = "samples")]
            glass: None,
            #[cfg(feature = "samples")]
            faces: Vec::new(),
            #[cfg(feature = "samples")]
            face_layout: FaceLayout::default(),
            rim_figures: Vec::new(),
            rim_backdrop: Vec::new(),
            #[cfg(feature = "samples")]
            courtyard: None,
            fog_cards: Vec::new(),
            #[cfg(feature = "samples")]
            foliage: Vec::new(),
            #[cfg(feature = "samples")]
            foliage_view: None,
            wind: Wind::default(),
            wind_volumes: WindCandidates {
                list: Vec::new(),
                zone: 0,
                cap: usize::MAX,
                follow: false,
                riding: Vec::new(),
            },
            fog_volumes: FogVolumeCount {
                tier: sapphire_render::FOG_VOLUME_SLOTS,
                lifts: sapphire_render::FOG_LIFT_SLOTS,
                arm: None,
                scratch: Vec::new(),
            },
            #[cfg(feature = "samples")]
            arcade: None,
            probe_hours: Vec::new(),
            reflection_hours: Vec::new(),
            #[cfg(feature = "samples")]
            outline_row: None,
            #[cfg(feature = "samples")]
            hard_edges: None,
            #[cfg(feature = "samples")]
            shadow_party: Vec::new(),
            #[cfg(feature = "samples")]
            shadow_party_framed: false,
            studio: Vec::new(),
            studio_layout: None,
            town_stand: None,
            town_over: None,
            #[cfg(any(test, feature = "dev"))]
            town_day_source: None,
            #[cfg(any(test, feature = "dev"))]
            town_rigs_source: None,
            town_weather: None,
            zone: None,
            zone_walk: None,
            stream_ahead: ([Vec3::ZERO; sapphire_world::streaming::AHEAD], 0),
            next_zones: Vec::new(),
            ground_layers: None,
            zone_air: zone::ZoneAir::default(),
            prefetch_time: Duration::ZERO,
            layout: None,
            town_plants: Vec::new(),
            town_mountains: Vec::new(),
            view_cut: false,
            whole_textures: Vec::new(),
            worn_parts: Box::default(),
            character_plays_graph: false,
            held_face: None,
            preview_models: Vec::new(),
            character_waits: false,
            figure,
            animating: false,
            players,
            graph_show: None,
            graph_players,
            anim_stats: AnimStats::default(),
            lines: Vec::new(),
            finished: None,
            joined: joined::Joined::default(),
            book: joined::HoldBook::shipped(),
            own: own::OwnPass::default(),
            ambient: Box::default(),
            spring_quality: SpringQuality::DESKTOP_HIGH,
            tier: TierId::DesktopHigh,
            ragdoll_slots: RagdollSlots::new(ragdoll_cap(TierId::DesktopHigh)),
            graph_fall: None,
            graph_fell: false,
            graph_powered: None,
            powered_off: false,
            spring_turn: 0,
            spring_floor: true,
            spring_wind: true,
            spring_air: SpringAir::CALM,
            spring_turns: 0,
            anim_levels: AnimLevels::DESKTOP_HIGH,
            anim_levels_on: true,
            anim_jobs: true,
            aspect: 16.0 / 9.0,
            ground: Arc::default(),
            ik_blocks: Vec::new(),
            ik_height: 0.0,
            scenery_blocks: Vec::new(),
            ik_look: None,
            poses: skinned,
            bounds,
            frame_start,
            frame_characters,
            frame_insets,
            showcases: Vec::new(),
            cutin: None,
            cutin_ready: None,
            cutin_stands,
            screen_effects,
            lamps,
            dark: Box::new(Dark {
                lit_lights,
                lit_circles,
                carried: CarriedLight::default(),
                lift_scratch: Vec::new(),
                lift_candidates: Vec::new(),
            }),
            sky_material: None,
            cloud_cover: None,
            plain_sky: false,
            fog: true,
            weather: None,
            sea: None,
            still_water: false,
            frost: None,
            water_twin: WaterTwin::default(),
            water_stamp: 0,
            water_stats: WaterTwinStats::default(),
            floaters: Box::default(),
            prop_meshes: PropMeshes::default(),
            wakes: Box::default(),
            // No weather until a zone's plan, the tool or a cutscene names a state (M6 W8a).
            weather_system: WeatherSystem::default(),
            flagged_weather: None,
            flags_unasked: false,
            world_effects: Box::new(WorldEffects::new(
                sapphire_vfx::EffectLibrary::default_effects(),
                world_budget(TierId::DesktopHigh),
            )),
            world_effects_on: true,
            shedding: Box::new(Shedding::new(leaf_budget(TierId::DesktopHigh))),
            shedding_on: true,
            caustics_on: true,
            sways: false,
            shed_generation: 0,
            precipitation_on: true,
            storm_sky_on: true,
            sky_optics_on: true,
            moon_phase: None,
            beams_on: true,
            froxels: None,
            froxel_sun_share: None,
            froxel_lookups: true,
            shelter: shelter::ShelterWindow::default(),
            water_heights: Box::default(),
            stateless_motes: false,
            motes: Vec::new(),
            walk_camps: None,
            stateless_particles: 0,
            wet_characters_on: true,
            soaking: soaking::Soaking::default(),
            ambient_life: Box::new(AmbientLife::new(0)),
            life_falling: [0.0; 4],
            life_falling_framed: false,
            cold_characters_on: true,
            breathing: breath::Breathing::default(),
            footprints: footprints::Footprints::default(),
            ground_starts_over: false,
            weather_audio: WeatherAudio::default(),
            lightning: Box::default(),
            bolts: Vec::with_capacity(world_budget(TierId::DesktopHigh).max_effects as usize),
            ambience_air: (0.0, 0.0, 0.0),
            plain_post: false,
            debug_draw: Collector::new(),
            #[cfg(feature = "samples")]
            debug_draw_demo: None,
            sharpening: None,
            focus: None,
            shafts: None,
            soft_backdrop: None,
            fade: Fade::Off,
            foliage_fade: DepthFade::NONE,
            solid_fade: DepthFade::NONE,
            drive: MaterialDrive::NONE,
            close_up: false,
            character_lods: CharacterLods::On,
            pushed_effects: PostVariants::NONE,
            vfx: None,
            effect: None,
            preview_atlas: None,
            view_aspect: 16.0 / 9.0,
        }
    }

    /// [`Self::new`] with the character drawing `mesh`.
    pub fn with_character(mesh: MeshHandle, bounds: [[f32; 3]; 2], skinned: bool) -> Self {
        let mut scene = Self::new(bounds, skinned);
        scene.set_character_mesh(mesh);
        scene
    }

    /// Spawns three colored local lights around the character, placed by its bounds so they
    /// fall where the sun leaves shadow: a warm lantern beside its head on the right, a cyan
    /// light behind its left arm, and a narrow pink spot from above onto the floor in front of
    /// it. The golden scene `turntable-lights` shows them.
    #[cfg(feature = "samples")]
    pub fn spawn_demo_lights(&mut self) {
        let [min, max] = self.bounds.map(Vec3::from);
        let height = (max.y - min.y).max(0.1);
        let base = Vec3::new((min.x + max.x) * 0.5, min.y, (min.z + max.z) * 0.5);
        // In units of the character's height, from the middle of its feet.
        let at = |x: f32, y: f32, z: f32| base + Vec3::new(x, y, z) * height;
        let spot_position = at(-0.3, 1.1, 0.55);
        let spot_target = at(-0.08, 0.1, 0.16);
        let lights = [
            LocalLight {
                position: at(0.32, 0.78, 0.12),
                color: Vec3::new(1.0, 0.42, 0.12),
                intensity: 1.8,
                range: 0.55 * height,
                kind: LightKind::Point,
            },
            LocalLight {
                position: at(-0.28, 0.24, -0.22),
                color: Vec3::new(0.2, 0.75, 1.0),
                intensity: 2.0,
                range: 0.42 * height,
                kind: LightKind::Point,
            },
            LocalLight {
                position: spot_position,
                color: Vec3::new(1.0, 0.3, 0.65),
                intensity: 2.5,
                range: 1.8 * height,
                kind: LightKind::Spot {
                    direction: spot_target - spot_position,
                    inner_angle: 0.12,
                    outer_angle: 0.16,
                    shadow: false,
                },
            },
        ];
        for light in lights {
            self.ecs.world_mut().spawn(RenderLight(light));
        }
    }

    /// Spawns a street lamp (`--street-lamp`, M5 L16): a warm spot light flagged to cast a shadow,
    /// high in front of the character and off to its right, placed by its bounds, so the character
    /// and whatever stands beside it cast away from it on the floor and on each other. The golden
    /// scenes `shadows-spot-lamp` and `shadows-spot-lamp-low` show it at night.
    #[cfg(feature = "samples")]
    pub fn spawn_street_lamp(&mut self) {
        let [min, max] = self.bounds.map(Vec3::from);
        let height = (max.y - min.y).max(0.1);
        let base = Vec3::new((min.x + max.x) * 0.5, min.y, (min.z + max.z) * 0.5);
        let at = |x: f32, y: f32, z: f32| base + Vec3::new(x, y, z) * height;
        let position = at(0.7, 1.9, 0.9);
        let light = LocalLight {
            position,
            color: Vec3::new(1.0, 0.72, 0.42),
            intensity: 3.0,
            range: 4.0 * height,
            kind: LightKind::Spot {
                direction: at(-0.25, 0.0, -0.3) - position,
                inner_angle: 40f32.to_radians(),
                outer_angle: 50f32.to_radians(),
                shadow: true,
            },
        };
        self.ecs.world_mut().spawn(RenderLight(light));
    }

    /// Sets the turntable's speed in radians per second (`--spin`): fast spins show how edges and
    /// outlines hold up in motion under temporal AA.
    pub fn set_spin(&mut self, speed: f32) {
        if let Some(mut turntable) = self.ecs.world_mut().get_mut::<Turntable>(self.character) {
            turntable.speed = speed;
        }
    }

    /// Sets the hour, and runs a day in `day_length` seconds of world time (or stops the cycle
    /// with `None`).
    pub fn set_day(&mut self, hours: f32, day_length: Option<f32>) {
        let mut time_of_day = self.time_of_day_mut();
        let clock = time_of_day.clock_mut();
        clock.set_hours(hours);
        clock.set_day_length(day_length);
    }

    /// Lights the character with the light rig preset called `name`, from the scene's presets.
    /// Fails with the presets' names if there is none of that name.
    pub fn set_character_rig(&mut self, name: &str) -> Result<(), String> {
        let world = self.ecs.world_mut();
        let rigs = world.resource::<LightRigs>();
        let Some(rig) = rigs.find(name) else {
            let names: Vec<&str> = rigs.names().collect();
            return Err(format!("no character light rig preset {name:?}; presets: {}", names.join(", ")));
        };
        if let Some(mut character) = world.get_mut::<CharacterLightRig>(self.character) {
            character.rig = rig;
        }
        Ok(())
    }

    /// Draws the sky with `material` (a sky material on the current renderer): at startup, and
    /// again after GPU device loss.
    pub fn set_sky_material(&mut self, material: MaterialHandle) {
        self.sky_material = Some(material);
    }

    /// Holds both cloud layers at `cover` (0 to 1; 0 is a clear sky) whatever time of day says,
    /// or lets time of day drive them again with `None`.
    pub fn set_cloud_cover(&mut self, cover: Option<f32>) {
        self.cloud_cover = cover;
    }

    /// Draws the sky's gradient alone, without the discs, glows, stars and clouds time of day
    /// gives it: a backdrop that stays the same at any hour, for scenes about something else.
    pub fn set_plain_sky(&mut self, plain: bool) {
        self.plain_sky = plain;
    }

    /// Draws time of day's fog (M1 W3), or none at all with `false`: every frame then draws as it
    /// did before fog, for scenes about something else (`--fog off`).
    pub fn set_fog(&mut self, fog: bool) {
        self.fog = fog;
    }

    /// Draws `weather` whatever the zone and its day say (M5 L4), or theirs again with `None`: the last of the
    /// three places the frame's weather comes from, for captures and benches (`--weather`). A trip keeps it.
    pub fn set_weather(&mut self, weather: Option<Weather>) {
        self.weather = weather;
    }

    /// Draws the weather's cover with `frost` as its frost whatever the weather keys (M6 V5), or the weather's
    /// again with `None`: `--weather dry`'s 0, so a scene pinned dry lays no rime. A tool's shares alone
    /// ([`Self::set_weather`]) keep the state's keyed frost, as the weather pane's scrub does.
    pub fn set_frost(&mut self, frost: Option<f32>) {
        self.frost = frost.map(|frost| if frost.is_finite() { frost.clamp(0.0, 1.0) } else { 0.0 });
    }

    /// Draws every water body's waves at `share` of a storm's (0 calm to 1, M6 H1a) whatever the weather says, or
    /// at the weather's again with `None`: the tool's, for captures, benches and the water's probe (`--sea`).
    pub fn set_sea(&mut self, share: Option<f32>) {
        self.sea = share.map(|share| if share.is_finite() { share.clamp(0.0, 1.0) } else { 0.0 });
    }

    /// Draws a river running (`true`, the default) or every water body still (M6 H3b, [`FramePacket::still_water`]):
    /// the running water's probe (`--river-flow`).
    pub fn set_river_flow(&mut self, on: bool) {
        self.still_water = !on;
    }

    /// The zone's water's waves on the CPU (M6 H1a): the twin of what the renderer draws, at the share and the tier's
    /// count the last packet drew them at, for what reads the surface where it's drawn (the swim's bob). A copy
    /// follows every later frame's share; one made after the zone's water changes samples its new bodies
    /// ([`WaterTwin::same_bodies`]). Sample it on the shaders' clock, `shader_time(FramePacket::time_seconds)`.
    #[must_use]
    pub fn water_twin(&self) -> &WaterTwin {
        &self.water_twin
    }

    /// What the water twin did over the last frame (rule R9, M6 H1a).
    #[must_use]
    pub fn water_twin_stats(&self) -> WaterTwinStats {
        self.water_stats
    }

    /// What the zone's floaters did over the last frame (rule R9, M6 H5).
    #[must_use]
    pub fn floater_stats(&self) -> FloaterStats {
        self.floaters.stats
    }

    /// Lets the zone's floaters ride the water (`true`, the default) or holds every one at its rest pose (M6 H5): the
    /// floaters' probe (`--floaters`, development builds).
    pub fn set_floaters(&mut self, on: bool) {
        self.floaters.on = on;
    }

    /// Lets the riding floaters push apart, stop at the water's edge and the ground the stage stands on, and give way
    /// to bodies in the water (`true`, the default), or rides each as M6 H5 alone (M6 H5b): the collisions' measure
    /// (`--floater-collisions`, development builds).
    pub fn set_floater_collisions(&mut self, on: bool) {
        self.floaters.collisions.on = on;
    }

    /// Marks the water at `at`, on its surface, with `mark` this frame (M6 W5, the [`wakes`](crate::wakes) module): a
    /// ring there, and its splash among the world's effects where it has one. A show calls it while it presents,
    /// from what its fight drained, `age` seconds after the mark happened (from a step no frame presented): its
    /// ring starts that long ago, and none past its life, nor a splash later than [`wakes::SPLASH_LATE`]. Only
    /// water the stage draws is marked: over none of its bodies (a stage that draws no zone's water, as
    /// `--zone-blocks` in the square), or under `--water off`, nothing. Allocates nothing.
    ///
    /// [`wakes::SPLASH_LATE`]: crate::wakes::SPLASH_LATE
    pub fn mark_water(&mut self, mark: WaterMark, at: Vec3, age: f32) {
        if !self.draws_water_at(at) {
            return;
        }
        let effects = self.world_effects_on.then_some(&mut *self.world_effects);
        self.wakes.mark(mark, at, age, effects);
    }

    /// Counts what the show's swim events' list has dropped over its life, `total` (M6 W5): the frame's counters
    /// take what it dropped since it was last read. Allocates nothing.
    pub fn count_swim_events_dropped(&mut self, total: u64) {
        self.wakes.count_swim_events_dropped(total);
    }

    /// Follows swimmer `id` at the surface at `at` this frame, for its wake (M6 W5): a show calls it while it
    /// presents, for each swimmer at the surface; one it doesn't call for, or one over no water the stage draws,
    /// is forgotten. The swimmer pushes floaters off its place too (M6 H5b). Allocates nothing.
    pub fn follow_swimmer(&mut self, id: u64, at: Vec3) {
        let place = at + self.zone.as_ref().map_or(Vec3::ZERO, |zone| zone.stand);
        self.floaters.collisions.follow(id, Some(place));
        if self.draws_water_at(at) {
            self.wakes.follow(id, at);
        }
    }

    /// Follows body `id` on its own feet at `feet` this frame, for what it stirs in the water (M6 H6b, the
    /// [`wakes`](crate::wakes) module): `surface` is the water's height over its feet where they stand in a body,
    /// `None` out of any. Wading in water [`wakes::WADE_LEAST`] or more over its feet, its legs ring the water, it
    /// leaves a wake, and stepping or landing in splashes. A show calls it while it presents, for each body it
    /// moves that isn't swimming or diving (those are [`Self::follow_afloat`]'s), by an id of its own drawn entity
    /// ([`Entity::to_bits`]); the stage follows its own character itself where no show followed it. Water the stage
    /// doesn't draw counts as none. A body with its feet under the surface pushes floaters off its place (M6 H5b),
    /// the water drawn or not, but not on ice (M6 Z3). Allocates nothing.
    ///
    /// [`wakes::WADE_LEAST`]: crate::wakes::WADE_LEAST
    pub fn follow_wader(&mut self, id: u64, feet: Vec3, surface: Option<f32>) {
        // Not on ice (M6 Z3): a body standing on it pushes no floater frozen in it.
        let place = feet + self.zone.as_ref().map_or(Vec3::ZERO, |zone| zone.stand);
        let in_water =
            surface.is_some_and(|surface| surface > feet.y) && self.water_twin.open_water(place.x, place.z);
        self.floaters.collisions.follow(id, in_water.then_some(place));
        let surface = surface.filter(|_| self.draws_water_at(feet));
        let effects = self.world_effects_on.then_some(&mut *self.world_effects);
        self.wakes.wade(id, feet, surface, effects);
    }

    /// Follows body `id` (its drawn entity's bits, as [`Self::follow_wader`] takes) this frame while it swims or
    /// dives (M6 H6b): no wader's marks (its swim's are [`Self::mark_water`]'s and [`Self::follow_swimmer`]'s), but
    /// the stage knows a show follows it, and back on its feet it starts afresh, marking nothing. Allocates nothing.
    pub fn follow_afloat(&mut self, id: u64) {
        self.floaters.collisions.follow(id, None);
        self.wakes.afloat(id);
    }

    /// Lets the stage's waders ring the water and splash (`true`, the default), or follows none (M6 H6b): the
    /// interaction's probe and a pin for scenes older than it (`--wading`).
    pub fn set_wading(&mut self, on: bool) {
        self.wakes.wading = on;
    }

    /// The stage's own character as a wader (M6 H6b), where no show followed it this frame: the zone stage's,
    /// standing or walking its rail. Its water is the rest surface of the body over its feet, up to the default
    /// movement profile's swim line under it: a rail that goes deeper (diving under the sea) is out of the waders'.
    /// Followed with the waders off too, since it pushes floaters off its place (M6 H5b) and the waders' switch
    /// isn't theirs.
    fn follow_own_wader(&mut self) {
        let id = self.character.to_bits();
        if self.floaters.collisions.follows(id) || self.wakes.follows_wader(id) {
            return;
        }
        let world = self.ecs.world();
        let Some(transform) = world.get::<RenderTransform>(self.character) else { return };
        let figure = world.get::<Figure>(self.character).copied().unwrap_or(self.figure);
        let feet = transform.0.transform_point3(figure.feet);
        self.follow_wader(id, feet, self.wading_surface(feet));
    }

    /// The water a body the simulation doesn't stand at `feet` wades in there, for [`Self::follow_wader`]: the rest
    /// surface of the body over them, unless they're deeper than the default movement profile wades.
    #[must_use]
    pub fn wading_surface(&self, feet: Vec3) -> Option<f32> {
        let stand = self.zone.as_ref().map_or(Vec3::ZERO, |zone| zone.stand);
        let place = feet + stand;
        let profile = sapphire_moves::ControllerProfile::default();
        self.water_twin
            .column(place.x, place.z)
            .map(|(rest, _)| rest - stand.y)
            .filter(|surface| surface - feet.y < profile.swim_depth * profile.height)
    }

    /// The floor the water twin reads under its bodies' surfaces for the camera (after M6 Z3's review).
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn water_floor(&self) -> GroundFloor<'_> {
        GroundFloor(&self.ground)
    }

    /// Whether one of the stage's bodies holds `at` (in the world; the zone's own place is `at` and its stand) as
    /// open water, not ice (after M6 Z3's review), and the stage draws its water.
    pub(crate) fn draws_water_at(&self, at: Vec3) -> bool {
        if !self.wakes.water_drawn {
            return false;
        }
        let place = at + self.zone.as_ref().map_or(Vec3::ZERO, |zone| zone.stand);
        self.water_twin.open_water(place.x, place.z)
    }

    /// What the water's rings and splashes did over the last frame (rule R9, M6 W5).
    #[must_use]
    pub fn wake_stats(&self) -> WakeStats {
        self.wakes.stats
    }

    /// Lets swimmers ring the water and splash (`true`, the default), or makes neither (M6 W5): the wakes' probe
    /// (`--wakes`, development builds).
    pub fn set_wakes(&mut self, on: bool) {
        self.wakes.on = on;
    }

    /// Takes `document`'s weather states and `plan` over them in place of the zone's (M6 W8a): the stage's own
    /// weather. The next frame shows the plan's state at once; a zone that arrives takes its own plan, and one
    /// with none gives this one back, as it gives back the stage's own day. Under the tool's plan
    /// ([`Self::set_tool_weather_plan`]) it waits beneath it.
    pub fn set_weather_plan(&mut self, document: Arc<WeatherDocument>, plan: Option<WeatherPlan>) {
        self.zone_air.keep_weather(&document, plan.as_ref());
        self.lay_weather_plan(document, plan);
    }

    /// Lays `setup`'s weather states and plan over any zone's and the stage's own (M6 Y9), or gives back the plan
    /// beneath it with `None`, either at once, as a zone's arrival lays its own: the tool's, as the sandbox's
    /// `--weather-plan` lays the exit run's day over the nature zone's plan, which its units and goldens stand on.
    /// It holds across a zone's arrival, whose plan waits beneath it, and a trip declares what it may show beside
    /// the coming zone's own. Presentation only, as every plan.
    pub fn set_tool_weather_plan(&mut self, setup: Option<WeatherSetup>) {
        let beneath = match self.zone_air.tool_plan.take().map(|tool| *tool) {
            Some((_, beneath)) => beneath,
            None => (Arc::clone(self.weather_system.document()), self.weather_system.plan().cloned()),
        };
        let (document, plan) = match setup {
            Some(setup) => {
                let laid = (Arc::clone(&setup.document), Some(setup.plan.clone()));
                self.zone_air.tool_plan = Some(Box::new((setup, beneath)));
                laid
            }
            None => beneath,
        };
        self.weather_system.set_plan(document, plan);
        self.flags_unasked = true;
        self.life_falling_framed = false;
    }

    /// The tool's weather plan, if one is laid ([`Self::set_tool_weather_plan`], M6 Y9).
    pub fn tool_weather_plan(&self) -> Option<&WeatherSetup> {
        self.zone_air.tool_plan.as_deref().map(|(tool, _)| tool)
    }

    /// Lays `document`'s states and `plan` as the weather's (a zone's, or the stage's own), or keeps them beneath
    /// the tool's plan while one is laid (M6 Y9).
    fn lay_weather_plan(&mut self, document: Arc<WeatherDocument>, plan: Option<WeatherPlan>) {
        match self.zone_air.tool_plan.as_deref_mut() {
            Some((_, beneath)) => *beneath = (document, plan),
            None => {
                self.weather_system.set_plan(document, plan);
                // A new plan's beats name their states in its own document: the next frame's flags ask again.
                self.flags_unasked = true;
                self.life_falling_framed = false;
            }
        }
    }

    /// Shows `blend`'s weather states whatever the plan, a story flag or a cutscene says (M6 W8a), or theirs
    /// again with `None`: the tool's, for captures, benches and the overlay (`--weather-state`). Refused for a
    /// state the weather's document hasn't.
    pub fn set_weather_state(&mut self, blend: Option<WeatherBlend>) -> Result<(), WeatherError> {
        self.weather_system.set_tool(blend)
    }

    /// The weather (M6 W8a): its states, plan and last frame.
    pub fn weather_system(&self) -> &WeatherSystem {
        &self.weather_system
    }

    /// The weather, to set an override by hand (a tool's, a test's): a story flag's comes through
    /// [`Self::follow_flags`].
    pub fn weather_system_mut(&mut self) -> &mut WeatherSystem {
        &mut self.weather_system
    }

    /// Lays the story's weather over the weather's plan (M6 Y6): the state of the first of the plan's story beats
    /// whose flag `flags` holds set ([`WeatherPlan::flagged`]), by a transition, and the plan's own back, by
    /// another, once none is. Whatever keeps the story asks each frame (a game's fight, from its simulation's
    /// flags); a load keeps no override, so the first frame after one asks again from the flags the save kept, and
    /// the beat holds across it. A beat belongs to its zone's plan: each new plan asks again, and a trip to a zone
    /// that names none gives the plan back. Otherwise only a change in what the flags ask moves the override, so
    /// one set by hand holds until they do.
    /// Presentation: nothing here reaches the simulation. Allocates only when the override changes.
    pub fn follow_flags(&mut self, flags: &Flags) {
        let asked = self.weather_system.plan().and_then(|plan| plan.flagged(|flag| flags.get(flag)));
        let unasked = std::mem::take(&mut self.flags_unasked);
        // A new plan asks again (a state's place in its document may be another's in the last), but where no beat
        // was or is, it leaves an override set by hand.
        if asked == self.flagged_weather && !(unasked && asked.is_some()) {
            return;
        }
        self.flagged_weather = asked;
        if let Err(error) = self.weather_system.set_override(asked) {
            tracing::warn!(target: LOG_TARGET, %error, "a story flag's weather didn't take");
        }
    }

    /// Draws post as it was before its compositing layers (M1 P2): no diffusion glow, character
    /// bloom, gradient layers, lens flare, vignette tint or sharpening, whatever time of day and
    /// the player's settings give. For scenes about something else, as `--plain-sky` is for the
    /// sky.
    pub fn set_plain_post(&mut self, plain: bool) {
        self.plain_post = plain;
    }

    /// Sharpens by `amount` (0 to 1) instead of the `post.sharpening` cvar, or by the cvar again
    /// with `None`.
    pub fn set_sharpening(&mut self, amount: Option<f32>) {
        self.sharpening = amount;
    }

    /// Holds depth of field at `focus` for look-dev (`--focus`, M5 L8), over whatever the show's timeline keys,
    /// or lets the show's through again with `None`. A tier without depth of field ignores it.
    pub fn set_focus(&mut self, focus: Option<sapphire_render::Focus>) {
        self.focus = focus;
    }

    /// Draws light shafts as `shafts` says for look-dev (`--shafts-look`, M5 L13), over whatever the day's keys ask,
    /// or lets the day's through again with `None`. A tier without shafts ignores it, and so does a frame whose
    /// bloom doesn't run.
    pub fn set_shafts(&mut self, shafts: Option<sapphire_render::LightShafts>) {
        self.shafts = shafts;
    }

    /// Softens every inset's backdrop by `blur` (`--soft-backdrop`, M5 L8: a radius over the picture's height,
    /// at most `sapphire_render::MAX_FOCUS_BLUR`), or by none again with `None`. A tier without soft
    /// backdrops ignores it.
    pub fn set_soft_backdrop(&mut self, blur: Option<f32>) {
        self.soft_backdrop = blur;
    }

    /// Fades the characters (but the face rig's heads) as `fade` says (M1 C7).
    pub fn set_fade(&mut self, fade: Fade) {
        self.fade = fade;
    }

    /// Fades foliage near the eye as `fade` says ([`ViewData::foliage_fade`]).
    pub fn set_foliage_fade(&mut self, fade: DepthFade) {
        self.foliage_fade = fade;
    }

    /// Fades the environment's surfaces near the eye as `fade` says ([`ViewData::solid_fade`]): what the camera passes
    /// close by, but for floors ([`OrbitCamera::follow_feet`]) and a zone's backdrop.
    pub fn set_solid_fade(&mut self, fade: DepthFade) {
        self.solid_fade = fade;
    }

    /// Drives the characters' materials (but the face rig heads') by `drive` (M5 L11): how far
    /// they have dissolved, their emission's scale and a flash.
    pub fn set_material_drive(&mut self, drive: MaterialDrive) {
        self.drive = drive;
    }

    /// Marks the frames from now on as a cutscene's or a cut-in's shot, or not (M5 D5): in one,
    /// every character draws at its meshes' first level, whatever its [`CharacterLevels`], as the
    /// reference games' close-ups do. The fight sets it each frame from its timeline's shot.
    pub fn set_close_up(&mut self, close_up: bool) {
        self.close_up = close_up;
    }

    /// Sets who may draw coarser (M5 D5): the sandbox's `--character-lods`, to count what the
    /// characters' levels save, or to look at the hero's model as a crowd's would draw it.
    pub fn set_character_lods(&mut self, lods: CharacterLods) {
        self.character_lods = lods;
    }

    /// Pushes the screen effect preset called `name` onto the effect stack (M1 P3): playing from
    /// its start, or held `at` seconds into it, which shows that frame of it however long the
    /// scene runs (`--post-effect <preset>@<seconds>`, for captures and benches). Fails with the
    /// presets' names if there is none of that name.
    pub fn push_effect(&mut self, name: &str, at: Option<f32>) -> Result<(), String> {
        let variants = self.with_screen_effects(|stack, library| {
            let Some(preset) = library.find(name).and_then(|id| library.preset(id)) else {
                let names: Vec<&str> = library.names().collect();
                return Err(format!("no screen effect preset {name:?}; presets: {}", names.join(", ")));
            };
            let push = stack.push(preset);
            if at.is_some() {
                stack.hold(push, at);
            }
            Ok(preset.post_variants())
        })?;
        self.pushed_effects |= variants;
        Ok(())
    }

    /// The post variants of the screen effects this scene may push (M1 P3), which the app has
    /// the renderer prewarm ([`Renderer::prewarm_post`](sapphire_render::Renderer::prewarm_post))
    /// whenever it makes one or the presets change, so an effect shows on the frame it fires: in
    /// `dev` builds every preset's, since the overlay's effects panel fires any of them, and
    /// otherwise those [`Self::push_effect`] pushed (`--post-effect`), the only ones the sandbox
    /// fires without the overlay. A golden scene without effects so builds none of their
    /// pipelines.
    pub fn effect_variants(&self) -> PostVariants {
        if cfg!(feature = "dev") {
            self.ecs.world().resource::<EffectLibrary>().post_variants() | self.pushed_effects
        } else {
            self.pushed_effects
        }
    }

    /// Runs `f` on the effect stack and the presets. Allocation-free, so it may run inside fixed
    /// steps (the overlay's effect controls do, rule R6).
    pub fn with_screen_effects<T>(&mut self, f: impl FnOnce(&mut EffectStack, &EffectLibrary) -> T) -> T {
        let (mut stack, library) = self
            .screen_effects
            .get_mut(self.ecs.world_mut())
            .expect("the scene inserts the effect stack and its presets");
        f(&mut stack, &library)
    }

    /// The effect stack and the presets, for the overlay.
    #[cfg(feature = "dev")]
    pub fn screen_effects(&self) -> (&EffectStack, &EffectLibrary) {
        let world = self.ecs.world();
        (world.resource(), world.resource())
    }

    /// Replaces the screen effect presets (hot reload, `dev` builds). Effects playing keep the
    /// layers they were pushed with.
    #[cfg(feature = "dev")]
    pub fn set_effect_library(&mut self, library: EffectLibrary) {
        self.ecs.world_mut().insert_resource(library);
    }

    /// Configure the town's optional document overrides for both pushed and watched edits.
    #[cfg(any(test, feature = "dev"))]
    pub fn set_town_sources(&mut self, day: Option<&std::path::Path>, rigs: Option<&std::path::Path>) {
        let name = |path: &std::path::Path| path.file_name().map(|name| name.to_string_lossy().into_owned());
        self.town_day_source = day.and_then(name);
        self.town_rigs_source = rigs.and_then(name);
    }

    /// Replaces the character light rig presets with `rigs`, read from `origin` (a path or a file
    /// name), if `origin` is the presets' file for the day the scene runs on
    /// ([`Day::light_rigs_file_name`]: the shipped presets, or the look-dev stage's own), and says
    /// which; otherwise keeps them. Characters keep their preset IDs; one past the new presets' end
    /// is lit with their default. Hot reload and live link both come through here. While a zone's
    /// own presets are live, the stage's wait for a zone that names none (Z3 review F5); a save of
    /// the zone's own file reaches the stage as the zone recooks ([`Scene::follow_content`]).
    #[cfg(any(test, feature = "dev"))]
    pub fn replace_light_rigs(&mut self, origin: &str, rigs: LightRigLibrary) -> Result<Day, String> {
        let day = self.day();
        let name = std::path::Path::new(origin).file_name().and_then(std::ffi::OsStr::to_str);
        let expected = self
            .town_rigs_source
            .as_deref()
            .filter(|_| day == Day::LookDev)
            .unwrap_or(day.light_rigs_file_name());
        if name != Some(expected) {
            return Err(format!("the scene's light rigs come from {expected}, which alone replaces them"));
        }
        self.take_stage_light_rigs(rigs);
        Ok(day)
    }

    /// Places the shader swatches (`--swatches`) in a column beside the character, drawing
    /// `meshes`, top to bottom. They never move, so they are extracted once.
    #[cfg(feature = "samples")]
    pub fn spawn_swatches(&mut self, meshes: [MeshHandle; SWATCHES]) {
        let bounds = self.bounds;
        let world = self.ecs.world_mut();
        let mut index = 0;
        self.swatches = Some(meshes.map(|mesh| {
            let place = RenderTransform(swatches::placement(bounds, index));
            index += 1;
            world.spawn((RenderMesh(mesh), place)).id()
        }));
    }

    /// Sets the meshes the swatches draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_swatch_meshes(&mut self, meshes: [MeshHandle; SWATCHES]) {
        debug_assert!(self.swatches.is_some(), "no swatches were spawned");
        for (entity, mesh) in self.swatches.into_iter().flatten().zip(meshes) {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Places the material layer samples (`--materials`, M1 C7) on the character's right,
    /// drawing `meshes` in [`layers::MATERIALS`] order. They never move, so they are extracted
    /// once.
    #[cfg(feature = "samples")]
    pub fn spawn_layer_samples(&mut self, meshes: [MeshHandle; SAMPLES]) {
        let bounds = self.bounds;
        let world = self.ecs.world_mut();
        let mut index = 0;
        self.layer_samples = Some(meshes.map(|mesh| {
            let place = RenderTransform(layers::placement(bounds, index));
            index += 1;
            world.spawn((RenderMesh(mesh), place)).id()
        }));
    }

    /// Sets the meshes the material layer samples draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_layer_sample_meshes(&mut self, meshes: [MeshHandle; SAMPLES]) {
        debug_assert!(self.layer_samples.is_some(), "no material samples were spawned");
        for (entity, mesh) in self.layer_samples.into_iter().flatten().zip(meshes) {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Places the garment samples (`--two-sided`, M1 C8) on the character's left, drawing
    /// `meshes` in [`garments::SAMPLES`] order. They never move, so they are extracted once.
    #[cfg(feature = "samples")]
    pub fn spawn_garments(&mut self, meshes: [MeshHandle; garments::SAMPLES]) {
        let bounds = self.bounds;
        let world = self.ecs.world_mut();
        let mut index = 0;
        self.garments = Some(meshes.map(|mesh| {
            let place = RenderTransform(garments::placement(bounds, index));
            index += 1;
            world.spawn((RenderMesh(mesh), place)).id()
        }));
    }

    /// Sets the meshes the garment samples draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_garment_meshes(&mut self, meshes: [MeshHandle; garments::SAMPLES]) {
        debug_assert!(self.garments.is_some(), "no garment samples were spawned");
        for (entity, mesh) in self.garments.into_iter().flatten().zip(meshes) {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Places the glass samples (`--glass`, M5 L11) on the character's left, drawing `meshes` in
    /// [`glass::SAMPLES`] order. They never move, so they are extracted once.
    #[cfg(feature = "samples")]
    pub fn spawn_glass(&mut self, meshes: [MeshHandle; glass::SAMPLES]) {
        let bounds = self.bounds;
        let world = self.ecs.world_mut();
        let mut index = 0;
        self.glass = Some(meshes.map(|mesh| {
            let place = RenderTransform(glass::placement(bounds, index));
            index += 1;
            world.spawn((RenderMesh(mesh), place)).id()
        }));
    }

    /// Sets the meshes the glass samples draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_glass_meshes(&mut self, meshes: [MeshHandle; glass::SAMPLES]) {
        debug_assert!(self.glass.is_some(), "no glass samples were spawned");
        for (entity, mesh) in self.glass.into_iter().flatten().zip(meshes) {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Places the face look-dev rig (`--faces`) in `layout` well beside the character, its heads
    /// drawing `mesh` posed by their rigs' lids and gaze (M1 C6), and frames it with the camera
    /// instead of the character. The heads never move, so they and their poses are extracted
    /// once.
    #[cfg(feature = "samples")]
    pub fn spawn_face_rig(&mut self, mesh: MeshHandle, layout: FaceLayout) {
        self.extract_poses();
        let camera = faces::camera(self.bounds, layout);
        let heads = faces::heads(self.bounds, layout, &camera);
        let world = self.ecs.world_mut();
        world.insert_resource(camera);
        self.face_layout = layout;
        self.faces = heads
            .into_iter()
            .map(|(rig, place)| {
                world.spawn((rig, RenderMesh(mesh), RenderTransform(place), rig.render_pose())).id()
            })
            .collect();
    }

    /// Places the rim look-dev rig (`--rim-rig`) in `layout` on the character's other side,
    /// drawing `meshes`: its figures, each a character lit by the default light rig with its key
    /// turned by `layout`, before the backdrop's panels. The camera frames it instead of the
    /// character. Nothing moves, so it is extracted once.
    pub fn spawn_rim_rig(&mut self, layout: RimLayout, meshes: RimRigMeshes) {
        let camera = rims::camera(self.bounds);
        let figures = rims::figures(self.bounds, layout, &camera);
        let panels = rims::panels(self.bounds, &camera);
        let world = self.ecs.world_mut();
        world.insert_resource(camera);
        let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: self.figure.head };
        let figure = RenderMesh(meshes.figure);
        self.rim_figures = figures
            .into_iter()
            .map(|(key, place)| world.spawn((key, rig, figure, RenderTransform(place))).id())
            .collect();
        self.rim_backdrop = panels
            .into_iter()
            .map(|(panel, place)| {
                (world.spawn((RenderMesh(meshes.panel(panel)), RenderTransform(place))).id(), panel)
            })
            .collect();
    }

    /// Sets the meshes the rim rig draws again: after GPU device loss.
    pub fn set_rim_rig_meshes(&mut self, meshes: RimRigMeshes) {
        let world = self.ecs.world_mut();
        for &entity in &self.rim_figures {
            world.entity_mut(entity).insert(RenderMesh(meshes.figure));
        }
        for &(entity, panel) in &self.rim_backdrop {
            world.entity_mut(entity).insert(RenderMesh(meshes.panel(panel)));
        }
    }

    /// Builds the studio (`--stage`) around the subject, the face rig with `--faces` or else the
    /// character, drawing `meshes`: the character without its pedestal, which stands on the
    /// floor of its own (or on a stone plinth, with [`StudioLayout::Plinth`]), and with
    /// [`StudioLayout::Pillar`] a pillar placed for the key light at the scene's hour.
    /// Call after the hour is set. The pieces never move, so they are extracted once.
    pub fn spawn_studio(&mut self, layout: StudioLayout, meshes: StudioMeshes) {
        self.set_character_mesh(meshes.figure);
        let mut packet = FramePacket::default();
        let eye = self.ecs.world().resource::<OrbitCamera>().eye();
        self.time_of_day_mut().resolve(eye, 1.0).write(&mut packet);
        self.studio_layout = Some((layout, -packet.sun.direction));
        self.place_studio(meshes);
    }

    /// Stands the studio's pieces for `meshes`, in place of any it has, around the subject as it is now,
    /// for the key light it was built for. A piece's placement can follow the pedestal, which a new
    /// version of the character may have made another size, or given or taken away.
    fn place_studio(&mut self, meshes: StudioMeshes) {
        let Some((layout, toward_light)) = self.studio_layout else { return };
        let floor = self.bounds[0][1];
        let subject = match self.face_rig_center() {
            // Every head's shadow from far enough to stay out of the rig's view.
            Some((center, half_height)) => Subject {
                base: Vec3::new(center.x, floor, center.z),
                shade_height: center.y + half_height + 0.1,
                pillar_distance: 4.5,
                pillar_width: 0.3,
            },
            // From the feet to the chest, so the shadow's edge crosses the body.
            None => Subject {
                base: Vec3::new(0.0, floor, 0.0),
                shade_height: self.figure.feet.y + 0.65 * (self.figure.head.y - self.figure.feet.y),
                pillar_distance: 2.2,
                pillar_width: 0.5,
            },
        };
        let world = self.ecs.world_mut();
        for (entity, _) in self.studio.drain(..) {
            world.despawn(entity);
        }
        let pedestal = meshes.pedestal.map(|(_, bounds)| bounds);
        for (piece, place) in studio::placements(layout, &subject, pedestal, toward_light) {
            let entity = world.spawn((RenderMesh(meshes.get(piece)), RenderTransform(place))).id();
            self.studio.push((entity, piece));
        }
    }

    /// Where the face rig stands and half its height (`--faces`), if it has heads: what a studio stands
    /// round instead of the character.
    #[cfg(feature = "samples")]
    fn face_rig_center(&self) -> Option<(Vec3, f32)> {
        (!self.faces.is_empty()).then(|| faces::rig_center(self.bounds, self.face_layout))
    }

    /// No face rig without the `samples` feature.
    #[cfg(not(feature = "samples"))]
    fn face_rig_center(&self) -> Option<(Vec3, f32)> {
        None
    }

    /// Sets the meshes the studio draws again, the character's figure among them, its pieces standing
    /// where they say: after GPU device loss, and for a new version of the character.
    pub fn set_studio_meshes(&mut self, meshes: StudioMeshes) {
        self.set_character_mesh(meshes.figure);
        self.place_studio(meshes);
    }

    /// Sets the mesh the face rig's heads draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_face_mesh(&mut self, mesh: MeshHandle) {
        debug_assert!(!self.faces.is_empty(), "no face rig was spawned");
        for &head in &self.faces {
            self.ecs.world_mut().entity_mut(head).insert(RenderMesh(mesh));
        }
    }

    /// Places the courtyard (`--environment`), drawing `mesh`, around the character, and frames the
    /// character from farther back to show it. It never moves, so it is extracted once.
    #[cfg(feature = "samples")]
    pub fn spawn_environment(&mut self, mesh: MeshHandle) {
        let camera = environment::camera(self.bounds);
        let world = self.ecs.world_mut();
        world.insert_resource(camera);
        self.courtyard = Some(world.spawn((RenderMesh(mesh), RenderTransform(Mat4::IDENTITY))).id());
    }

    /// Sets the mesh the courtyard draws again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_courtyard_mesh(&mut self, mesh: MeshHandle) {
        debug_assert!(self.courtyard.is_some(), "no courtyard was spawned");
        if let Some(courtyard) = self.courtyard {
            self.ecs.world_mut().entity_mut(courtyard).insert(RenderMesh(mesh));
        }
    }

    /// Places the courtyard's fog cards (M1 W3), drawing `meshes` (in
    /// [`environment::FOG_CARDS`] order). They never move, so they are extracted once.
    #[cfg(feature = "samples")]
    pub fn spawn_fog_cards(&mut self, meshes: [MeshHandle; environment::FOG_CARDS.len()]) {
        let world = self.ecs.world_mut();
        self.fog_cards = environment::fog_cards()
            .map(|(mesh, place)| (world.spawn((RenderMesh(meshes[mesh]), RenderTransform(place))).id(), mesh))
            .collect();
    }

    /// Sets the meshes the fog cards draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_fog_card_meshes(&mut self, meshes: [MeshHandle; environment::FOG_CARDS.len()]) {
        debug_assert!(!self.fog_cards.is_empty(), "no fog cards were placed");
        for &(card, mesh) in &self.fog_cards {
            self.ecs.world_mut().entity_mut(card).insert(RenderMesh(meshes[mesh]));
        }
    }

    /// Plants the foliage samples (`--foliage`) in the courtyard, drawing `meshes`, for `view`,
    /// which [`Self::frame_foliage`] frames. They never move but for the wind, so they are
    /// extracted once. The field's stand spawns as entities only where the renderer's foliage field
    /// doesn't hold it ([`foliage::place_stand`]).
    #[cfg(feature = "samples")]
    pub fn spawn_foliage(&mut self, view: FoliageView, meshes: FoliageMeshes) {
        let world = self.ecs.world_mut();
        let places: Vec<(Plant, Mat4)> = match view {
            _ if view.is_stand() && meshes.in_field => Vec::new(),
            _ if view.is_stand() => {
                foliage::stand().into_iter().map(|(plant, look)| (plant, look.world_from_object())).collect()
            }
            _ => foliage::placements().collect(),
        };
        for (plant, place) in places {
            let entity = world.spawn((RenderMesh(meshes.get(plant)), RenderTransform(place))).id();
            self.foliage.push((entity, plant));
        }
        self.foliage_view = Some(view);
    }

    /// Points the camera at the plants as their view asks, the backlit view toward the key light
    /// at the scene's hour; nothing without foliage. Call after the hour is set.
    #[cfg(feature = "samples")]
    pub fn frame_foliage(&mut self) {
        let Some(view) = self.foliage_view else { return };
        let mut packet = FramePacket::default();
        let eye = self.ecs.world().resource::<OrbitCamera>().eye();
        self.time_of_day_mut().resolve(eye, 1.0).write(&mut packet);
        self.ecs.world_mut().insert_resource(foliage::camera(view, -packet.sun.direction));
    }

    /// Sets the meshes the plants draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_foliage_meshes(&mut self, meshes: FoliageMeshes) {
        for &(entity, plant) in &self.foliage {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(meshes.get(plant)));
        }
    }

    /// Sets the wind foliage moves in.
    pub fn set_wind(&mut self, wind: Wind) {
        self.wind = wind;
    }

    /// Sets the app's local wind volumes (M6 Y1), a burst's owner's or a bench's, in place of those it set before:
    /// each frame the field takes as many of these and the zone's, in one list, as
    /// [`Self::follow_render_settings`] allows, the strongest for their distance from the camera first. A zone's
    /// volumes stay as they are.
    pub fn set_wind_volumes(&mut self, volumes: &[WindVolume]) {
        self.wind_volumes.set_app(volumes);
    }

    /// Whether the app's wind volumes ride on the eye (M6 Y1c): each frame they stand as set about the world's
    /// origin, moved to the ground under the camera, so a bench walks with them over the plants nearest it, as a
    /// burst at the player blows. A bench's switch (the sandbox's `--wind-volumes-follow`); off by default.
    pub fn set_wind_volumes_follow(&mut self, follow: bool) {
        self.wind_volumes.follow = follow;
    }

    /// The wind field's candidates this frame (M6 Y1b): the zone's volumes, by ascending ID, then the app's.
    #[must_use]
    pub fn wind_candidates(&self) -> &[WindVolume] {
        &self.wind_volumes.list
    }

    /// Follows the renderer's `settings` from the next frame on: each frame's wind field takes at most
    /// their tier's `wind.cpu_volumes` volumes (M6 Y1). A stage calls it with its renderer's before
    /// each frame's packet, so a tier change moves it with no call of the app's. Until then the field
    /// takes as many as it holds (8).
    pub fn follow_render_settings(&mut self, settings: &RenderSettings) {
        self.wind_volumes.cap = settings.wind.cpu_volumes as usize;
        self.stateless_particles = settings.stateless_particles;
        let (limit, sea_limit) = crate::water::wave_limits(&settings.water);
        self.water_twin.follow(self.water_twin.share(), limit, sea_limit);
        self.fog_volumes.tier = settings.fog_volumes.volumes as usize;
        self.fog_volumes.lifts = settings.fog_volumes.lifts as usize;
        self.water_twin.follow_coast(crate::water::coast_drawn(&settings.water));
        self.floaters.cap = usize::from(settings.water.floaters);
        self.wakes.cap = settings.water.ring_event_count();
    }

    /// Draws fog volumes' darkness, the lights that lift it and the party's carried light (M6 V3, the
    /// [`darkness`](crate::darkness) module), or none of them (`--darkness off` in a development sandbox, the
    /// `cave-darkness` probe's other arm): every volume then draws as if it had no darkness. On unless told
    /// otherwise.
    pub fn set_darkness(&mut self, on: bool) {
        self.dark.carried.off = !on;
    }

    /// Takes at most `count` of the zone's fog volumes a frame, under the tier's own count (M6 V2's measure:
    /// `--fog-volumes 0|4|most` in a development sandbox), or the tier's count again (`None`).
    pub fn set_fog_volume_arm(&mut self, count: Option<usize>) {
        self.fog_volumes.arm = count;
    }

    /// The zone's fog volumes (M6 V2), in its space, by ascending ID: what each frame takes its nearest of.
    #[must_use]
    pub fn zone_fog_volumes(&self) -> &[fog_volumes::PlacedFogVolume] {
        &self.zone_air.fog_volumes
    }

    /// Places the courtyard's arcade (`--probes`), drawing `mesh`, where its probe grid was baked
    /// with it, turns the camera to it, and takes the grid's key `hours`. It never moves, so it is
    /// extracted once.
    #[cfg(feature = "samples")]
    pub fn spawn_arcade(&mut self, mesh: MeshHandle, hours: &[f32]) {
        let camera = environment::arcade_camera(self.bounds);
        let world = self.ecs.world_mut();
        world.insert_resource(camera);
        self.arcade = Some(world.spawn((RenderMesh(mesh), RenderTransform(Mat4::IDENTITY))).id());
        self.set_probe_hours(hours);
    }

    /// Sets the mesh the arcade draws again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_arcade_mesh(&mut self, mesh: MeshHandle) {
        if let Some(arcade) = self.arcade {
            self.ecs.world_mut().entity_mut(arcade).insert(RenderMesh(mesh));
        }
    }

    /// The hours the renderer's probe grid was baked at, which each frame's packet picks its
    /// bounce keys by: after a new grid (hot reload). Allocates nothing while they stay the same.
    pub(crate) fn set_probe_hours(&mut self, hours: &[f32]) {
        if self.probe_hours != hours {
            self.probe_hours.clear();
            self.probe_hours.extend_from_slice(hours);
        }
    }

    /// Takes in what this frame's loading changed, after [`Content::update`] and before the
    /// frame's packet: the probe grid's key hours; a mesh replaced in place, whose instances the
    /// renderer starts over in their bind pose, sends every pose again with this frame's packet,
    /// so the frame that first draws the new mesh already draws it posed; and a new version of the
    /// look-dev character's mesh, rig or skeleton holds it anew, since its palette indexes their
    /// joints, and a new version of them or of the clip gives the clip a new pose to play on. While
    /// only some have landed the character may not fit: it keeps the pose it has, which the renderer
    /// ignores if the new mesh's palette is another length, until the others land. The enemy's mesh and
    /// skeleton do the same for it (`Self::replace_enemy`). A studio's pieces stand again for a new
    /// version of the character it copied (`Content::take_new_studio`). In `dev` builds a new version of
    /// the zone on stage brings its look again, as a save of the day or rigs it names recooks it (Z3
    /// review F5). Allocates nothing while nothing changed.
    pub fn follow_content(&mut self, content: &mut Content, show: &mut impl SceneShow) {
        self.follow_models(content);
        self.set_probe_hours(content.probe_hours());
        // The zone's trees that shed (M6 G5), laid again whenever its foliage's kinds or cells change.
        if content.zone_field_generation() != self.shed_generation {
            self.shed_generation = content.zone_field_generation();
            content.lay_shedding(&mut self.shedding, &self.world_effects);
            self.take_zone_sheds(content);
        }
        // Whether the stage may lay a cover, for deep snow's press (M6 V8a): its plan's, or a tool's weather.
        content.set_zone_covers(self.may_cover());
        // The water twin's bodies, read again only when the zone's water changed (M6 H1a).
        if content.water_stamp() != self.water_stamp {
            self.water_stamp = content.water_stamp();
            self.water_twin = self.water_twin.with_bodies(content.water_bodies());
            self.soaking.set_water(content.water_volumes());
            self.wakes.zone_water = self.wakes.water_drawn && content.holds_zone_water();
        }
        if self.reflection_hours != content.reflection_hours() {
            self.reflection_hours.clear();
            self.reflection_hours.extend_from_slice(content.reflection_hours());
        }
        self.zone_air.sky = content.zone_sky_material();
        if content.take_meshes_replaced() {
            self.ecs.world_mut().resource_mut::<RenderExtract>().resend_poses();
        }
        if let Some((meshes, bounds)) = content.take_new_studio() {
            // A face rig stands where the bounds it was placed by put it, and the studio goes round that.
            if self.face_rig_center().is_none() {
                self.bounds = bounds;
            }
            self.set_studio_meshes(meshes);
        }
        let clip_changed = content.take_clip_changed();
        // A kind's own motion saved again is taken up in place: its tails stay where they are (M5 C4).
        if content.take_motions_changed() {
            self.set_character_motion(content);
        }
        let character_changed = content.take_character_changed();
        if character_changed
            && self.ecs.world().get::<ClipPlayer>(self.character).is_none()
            && self.ecs.world().get::<GraphDriver>(self.character).is_none()
        {
            match lookdev::character_kind(content).and_then(|kind| lookdev::held(content, kind)) {
                Ok((mut pose, mut figure)) => {
                    if let Some(face) = self.held_face {
                        face.apply(content, &mut pose, &mut figure);
                    }
                    self.hold_character(pose, figure);
                }
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, error, "the look-dev character keeps its pose");
                }
            }
        }
        if self.animating && (character_changed || clip_changed) {
            self.replace_player(content);
        }
        let graph_changed = content.take_graph_changed();
        let ground = self.follow_ground(content);
        let changes = ContentChanges { character: character_changed, graphs: graph_changed, ground };
        // A show can swap before the streamer runs. Invalidate old destinations before it asks.
        self.refresh_destinations(content);
        show.follow_content(self, content, changes);
        // The show may have made the character draw as another kind: a party's swap to a member of another
        // kind (M5 C8), whose pose it starts from where the last one was.
        let character_changed = content.take_character_changed() || character_changed;
        if (self.graph_show.is_some() || self.character_plays_graph) && (character_changed || graph_changed) {
            self.replace_graph(content, character_changed);
        }
        #[cfg(feature = "dev")]
        self.follow_zone_look(content);
        self.stream_zone(content);
        // A worn look's new version (hot reload) frees the mesh the character drew: it draws the new one, whose
        // parts it then holds (M6 W19b). A party's members drawn by the show are the show's. A cut-in's stand
        // drew the character's mesh too.
        for (old, new) in content.take_replaced_looks() {
            for entity in [Some(self.character), self.cutin].into_iter().flatten() {
                if let Some(mut mesh) = self.ecs.world_mut().get_mut::<RenderMesh>(entity)
                    && mesh.0 == old
                {
                    mesh.0 = new;
                }
            }
        }
        self.follow_worn_parts(content);
    }

    /// Holds the parts the look the character draws in attaches (M6 W19b, [`Content::parts_of`]) on their joints,
    /// once the show has given it its mesh this frame: whatever put that look on (the wardrobe's wear, a party's
    /// swap, a capture's `--look`) and whatever takes it off, its parts come and go with the mesh, and a mesh with
    /// none holds none. They're placed with the weapon's path each frame ([`held::place`], after the show presents).
    /// Allocates nothing while the parts it holds are the ones wanted.
    fn follow_worn_parts(&mut self, content: &Content) {
        let world = self.ecs.world_mut();
        let mesh = world.get::<RenderMesh>(self.character).map(|mesh| mesh.0);
        let wanted = mesh.map_or(&[][..], |mesh| content.parts_of(mesh));
        if self.worn_parts.0.iter().map(|(part, _)| part).eq(wanted) {
            return;
        }
        for (_, item) in self.worn_parts.0.drain(..) {
            world.despawn(item.entity);
        }
        if wanted.is_empty() {
            return;
        }
        // Where its held pose has each joint, for while nothing poses it: a whole held pose, allocated, but only when
        // the look changes (a party's swap between a member wearing parts and one without, at most). Were swaps
        // held to allocating nothing, this would be kept by kind.
        let rest = lookdev::character_kind(content).and_then(|kind| lookdev::held_joints(content, kind));
        let rest = rest.unwrap_or_else(|error| {
            tracing::warn!(target: LOG_TARGET, error, "a worn look's parts sit at the character's origin at rest");
            Vec::new()
        });
        for &part in wanted {
            // `Content::wear` refuses a part past the kind's skeleton; one a new version moved there (a hot reload)
            // sits at the character's origin, said once, as the look changes.
            if !rest.is_empty() && part.joint >= rest.len() {
                tracing::warn!(
                    target: LOG_TARGET,
                    mesh = ?part.mesh,
                    joint = part.joint,
                    joints = rest.len(),
                    "a worn look's part is on a joint its kind's skeleton lacks, and sits at the character's origin"
                );
            }
            let at = rest.get(part.joint).copied().unwrap_or(Mat4::IDENTITY);
            let grip = Grip::Joint(part.joint);
            let item = held::spawn(world, self.character, self.figure, part.mesh, grip, at, part.socket);
            self.worn_parts.0.push((part, item));
        }
    }

    /// The parts the character's worn look attaches, each held on its joint (M6 W19b): what draws each and where.
    pub fn worn_parts(&self) -> impl ExactSizeIterator<Item = &HeldItem> {
        self.worn_parts.0.iter().map(|(_, item)| item)
    }

    /// Plays a clip on the character from now on, instead of holding it still: from its transform
    /// as it stands, with its turntable gone, since root motion writes its transform now. The clip
    /// runs on its clock: hitstop and pause freeze its pose.
    pub fn play_clip(&mut self, player: ClipPlayer) {
        self.leave_partner();
        self.graph_show = None;
        self.character_plays_graph = false;
        self.character_waits = false;
        self.start_clip(self.character, player);
    }

    /// Starts `player`'s clip on `entity`, which draws a skinned mesh and is lit by a light rig.
    fn start_clip(&mut self, entity: Entity, mut player: ClipPlayer) {
        let figure = self.figure;
        let world = self.ecs.world_mut();
        let mut character = world.entity_mut(entity);
        let start = character.get::<EntityClock>().map_or(0.0, |clock| clock.0.presented_ticks(1.0));
        let base = character.get::<RenderTransform>().map_or(Mat4::IDENTITY, |transform| transform.0);
        if let Some(mut old) = character.get_mut::<ClipPlayer>()
            && let Some(ragdoll) = old.ragdoll_mut()
        {
            ragdoll.release(&mut self.ragdoll_slots);
        }
        player.start_at(start, base);
        let pose = player.render_pose();
        character.remove::<Turntable>();
        character.remove::<GraphDriver>();
        character.insert((player, pose, figure));
        self.animating = true;
        self.extract_poses();
    }

    /// Sets the character up for IK (`--ik on`, [`crate::ik`]): the ground's blocks drawn with `block`,
    /// and the character standing on them where the controller's capsule would. Call it before
    /// [`Self::play_clip`], whose root motion starts from where the character stands, and give the
    /// player it returns to that.
    pub fn start_ik(
        &mut self,
        options: &IkOptions,
        block: MeshHandle,
        content: &Content,
        pose: &sapphire_anim::CharacterPose,
    ) -> Result<IkDriver, String> {
        let ground = options.ground.world();
        let height = IkGround::stand(&ground, 0.0, 0.0);
        self.stand_on(&ground);
        let driver = self.ik_on(options.look.map(|look| (look, height)), content, pose)?;
        self.set_demo_ground(block, options.ground.blocks(), height);
        Ok(driver)
    }

    /// IK for the character, with `pose` a pose of it, looking at `look` for a character standing at its height:
    /// what [`Self::start_ik`] does, for a stage with a ground of its own ([`Self::stand_on`]). Give it to what plays
    /// the character.
    pub fn ik_on(
        &mut self,
        look: Option<(IkLook, f32)>,
        content: &Content,
        pose: &sapphire_anim::CharacterPose,
    ) -> Result<IkDriver, String> {
        let kind = lookdev::character_kind(content)?;
        let (motion, body) = (content.character_motion_of(kind), content.body_tuning());
        let rig = lookdev::ik_rig(content, kind, pose)?;
        let driver = IkDriver::new(rig, IkControls::of(motion), motion, body);
        self.ik_look = look;
        Ok(driver)
    }

    /// Sets the look-dev character up to fall as a ragdoll onto `bed` (`--ragdoll-drop`, M6 A10): the bed's
    /// blocks drawn with `block` (where IK's go), and the character standing on it. Call it before
    /// [`Self::play_clip`], give the driver it returns to the player ([`ClipPlayer::with_ragdoll`]) and
    /// ask it for the drop ([`RagdollDriver::ask`]).
    pub fn start_ragdoll_drop(
        &mut self,
        bed: RagdollBed,
        block: MeshHandle,
        content: &Content,
        pose: &sapphire_anim::CharacterPose,
    ) -> Result<RagdollDriver, String> {
        let kind = lookdev::character_kind(content)?;
        let none = || format!("playable kind {kind} cooked no ragdoll or no body profile");
        let driver = content.ragdoll_of(kind, pose)?.ok_or_else(none)?;
        self.stand_bed(bed, block);
        Ok(driver)
    }

    /// Stands the look-dev character on `bed`, its blocks drawn with `block` where IK's go: what a graph's script asks for
    /// ([`GraphScript::bed`](crate::anim_graph::GraphScript::bed)).
    pub fn stand_bed(&mut self, bed: RagdollBed, block: MeshHandle) {
        let ground = bed.world();
        self.stand_on(&ground);
        self.set_demo_ground(block, bed.blocks(), IkGround::stand(&ground, 0.0, 0.0));
    }

    fn set_demo_ground(&mut self, block: MeshHandle, places: Vec<Mat4>, height: f32) {
        let world = self.ecs.world_mut();
        for old in self.ik_blocks.drain(..) {
            world.despawn(old);
        }
        for place in places {
            self.ik_blocks.push(world.spawn((RenderMesh(block), RenderTransform(place))).id());
        }
        let rise = height - std::mem::replace(&mut self.ik_height, height);
        if let Some(mut transform) = world.get_mut::<RenderTransform>(self.character) {
            transform.0 = Mat4::from_translation(Vec3::Y * rise) * transform.0;
        }
        world.resource_mut::<OrbitCamera>().raise_target(rise);
    }

    /// Draws a stone block with `block` at each of `places`, each the transform of a unit box standing on its
    /// base's middle, beside the IK ground's (M6 A16b): a zone code builds, drawn by its boxes, which has no
    /// meshes of its own. [`Self::set_ik_block_mesh`] draws them again after a device loss.
    pub fn stand_blocks(&mut self, block: MeshHandle, places: impl IntoIterator<Item = Mat4>) {
        let world = self.ecs.world_mut();
        for place in places {
            self.scenery_blocks.push(world.spawn((RenderMesh(block), RenderTransform(place))).id());
        }
    }

    /// Has the look-dev character's graph fall as `fall` when its defeat lands (M6 A11), thrown as a
    /// heavy blow from in front throws a fighter ([`DeathFall::throw`]), and hold the reaction its script's
    /// heavy hit forces on it powered (M6 A12, [`RagdollReactions::strike`]), as a fight's enemy does: give
    /// it the driver [`Self::start_ragdoll_drop`] made, after [`Self::play_graph`].
    pub fn fall_on_defeat(&mut self, fall: RagdollDriver) {
        // Read now, so the defeat's and the hit's frames allocate nothing.
        let _ = (DeathFall::shipped(), RagdollReactions::shipped());
        if let Some(mut old) = self.graph_fall.replace(Box::new(fall)) {
            old.release(&mut self.ragdoll_slots);
        }
        self.graph_fell = false;
        self.graph_powered = None;
    }

    /// Holds the look-dev character's heavy-hit reaction on its ragdoll powered (M6 A12, on unless told),
    /// or, off, plays it as the graph has it (`--powered-reactions`, a dev flag).
    pub fn set_powered_reactions(&mut self, on: bool) {
        self.powered_off = !on;
    }

    /// Sets the mesh the IK ground's blocks draw again: after GPU device loss.
    pub fn set_ik_block_mesh(&mut self, mesh: MeshHandle) {
        for &block in self.ik_blocks.iter().chain(&self.scenery_blocks) {
            self.ecs.world_mut().entity_mut(block).insert(RenderMesh(mesh));
        }
    }

    /// A clip player for the character's new mesh, rig or skeleton: its clip plays on from where it was,
    /// with what its IK was told.
    fn replace_player(&mut self, content: &Content) {
        let kind = lookdev::character_kind(content);
        let replacement = kind.clone().and_then(|kind| lookdev::player(content, kind));
        let character = self.character;
        let Some(mut playing) = self.ecs.world_mut().get_mut::<ClipPlayer>(character) else { return };
        match replacement {
            Ok(mut player) => {
                player.continue_from(&playing);
                if let (Some(controls), Ok(kind)) = (playing.ik_mut().map(|ik| ik.controls()), kind) {
                    match lookdev::ik_rig(content, kind, player.pose_to_fit()) {
                        Ok(rig) => {
                            let (motion, body) = (content.character_motion_of(kind), content.body_tuning());
                            player = player.with_ik(IkDriver::new(rig, controls, motion, body));
                        }
                        Err(error) => {
                            tracing::warn!(target: LOG_TARGET, error, "the look-dev character's new rig has no IK");
                        }
                    }
                }
                // A new version of the character stands up again: its clip poses it.
                if let Some(ragdoll) = playing.ragdoll_mut() {
                    ragdoll.release(&mut self.ragdoll_slots);
                }
                let pose = player.render_pose();
                let figure = player.render_figure();
                self.publish_character_driver(player, pose, figure);
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, error, "the look-dev character keeps its clip's pose");
            }
        }
    }

    /// Plays a graph on the character from now on, instead of holding it still, from what `show`'s
    /// simulation says ([`crate::anim_graph`]): from its transform as it stands, with its turntable gone,
    /// since its actor places it now.
    pub fn play_graph(&mut self, driver: GraphDriver, show: GraphShow) {
        self.leave_partner();
        let figure = self.figure;
        let character = self.character;
        let world = self.ecs.world_mut();
        let mut character = world.entity_mut(character);
        let base = character.get::<RenderTransform>().map_or(Mat4::IDENTITY, |transform| transform.0);
        let driver = driver.at(base);
        let pose = driver.render_pose();
        character.remove::<Turntable>();
        character.remove::<ClipPlayer>();
        character.insert((driver, pose, figure));
        self.animating = self.players.iter(world).next().is_some();
        self.character_plays_graph = false;
        self.character_waits = false;
        self.graph_show = Some(Box::new(show));
        // A new graph stands the character anew: a fall it had gives its slot back and waits for this
        // graph's defeat.
        if let Some(fall) = &mut self.graph_fall {
            fall.release(&mut self.ragdoll_slots);
        }
        self.graph_fell = false;
        self.graph_powered = None;
        self.extract_poses();
    }

    /// The simulation a graph plays from, with `--graph`.
    #[cfg(feature = "dev")]
    pub fn graph_show(&self) -> Option<&GraphShow> {
        self.graph_show.as_deref()
    }

    /// Gives the graph show a live edit of the document with this file name, if it plays that (M2 T2).
    #[cfg(feature = "dev")]
    pub fn tune_show(
        &mut self,
        document: &str,
        set: sapphire_moves::MoveSet,
    ) -> Option<(sapphire_gameplay::MoveSetId, sapphire_gameplay::Tuned)> {
        self.graph_show.as_mut()?.tune(document, set)
    }

    /// The character, if it plays a graph here (`--look-dev <shot> --graph <script>`, or a fight's player):
    /// whose graph live link's graph trace reads and its overrides set (M6 A9).
    #[must_use]
    pub fn graph_character(&self) -> Option<Entity> {
        let posed = self.graph_show.is_some() || self.character_plays_graph;
        (posed && self.ecs.world().get::<GraphDriver>(self.character).is_some()).then_some(self.character)
    }

    /// Writes what the [graph character](Self::graph_character)'s graph is doing as of the last frame into `out`
    /// ([`GraphPlayer::debug_snapshot`]), which the caller keeps: the editor's graph pane reads it each frame the
    /// viewport draws (M6 T17b). `false`, leaving `out` as it was, when no character here plays a graph on a
    /// presentation player. Read only, and allocates nothing.
    ///
    /// [`GraphPlayer::debug_snapshot`]: sapphire_anim::GraphPlayer::debug_snapshot
    pub fn graph_snapshot(&self, out: &mut sapphire_anim::GraphSnapshot) -> bool {
        let Some(character) = self.graph_character() else { return false };
        let Some(player) = self.graph_drawn(character) else { return false };
        player.debug_snapshot(out);
        true
    }

    /// Takes an edited graph (M2 T2), compiled as the cook compiles it
    /// ([`Target::COOKED`](sapphire_anim::Target::COOKED)): its clips loaded, bound against the character, and from then on what
    /// binds it, until a pack brings another. It takes effect at the next state's start
    /// ([`GraphPlayer::replace`]). What fails leaves what's playing alone, and an edit that comes while
    /// the character waits for the rest of a new version, whose pose has joints a binding may not, either ends
    /// the wait or waits with it ([`Content::end_wait_on`]).
    ///
    /// [`GraphPlayer::replace`]: sapphire_anim::GraphPlayer::replace
    #[cfg(feature = "dev")]
    pub fn replace_graph_program(
        &mut self,
        graph: sapphire_anim::GraphProgram,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &sapphire_rhi::GpuContext,
    ) -> Result<(), String> {
        let posed = self.graph_show.is_some() || self.character_plays_graph;
        let world = self.ecs.world();
        if !posed || world.get::<GraphDriver>(self.character).is_none() {
            return Err("no character here plays a graph: `--look-dev <shot> --graph <script>` and `--arena --fight` \
                 have one"
                .to_owned());
        }
        let kind = lookdev::character_kind(content)?;
        let owner = GraphKey::playable(kind);
        content.hold_clips_of(owner, &graph, &self.clips_in_use(Some(self.character)), renderer, gpu)?;
        let binding = lookdev::graph_binding_of(content, kind, &graph);
        if self.character_waits {
            return content.end_wait_on(owner, graph, binding.map(drop), |content| {
                self.replace_graph(content, false);
                self.character_waits
            });
        }
        let binding = binding?;
        content.set_live_graph(owner, Some(graph));
        if let Some(mut playing) = self.ecs.world_mut().get_mut::<GraphDriver>(self.character) {
            playing.replace_graph(Arc::new(binding));
        }
        Ok(())
    }

    /// The clips `entity`'s graph player may still read, which whatever replaces its graph has to keep.
    pub fn clips_in_use(&self, entity: Option<Entity>) -> Vec<sapphire_assets::AssetId> {
        let playing = entity.and_then(|entity| self.ecs.world().get::<GraphDriver>(entity));
        playing.map_or_else(Vec::new, |driver| driver.clips_in_use().collect())
    }

    /// Takes in a new version of the character, the graph or a clip it names. A new character's joints
    /// are others, so its driver starts from where the old one was, once it can: its parts and its clips
    /// can land frames apart, so until all of them fit it keeps what it has, tries again as each lands,
    /// and hands its old pose no binding to other joints. Otherwise a new graph or clip binds now and
    /// takes effect at the next state's start ([`GraphPlayer::replace`]). What doesn't bind leaves
    /// what's playing alone until something else lands or an edit corrects it.
    ///
    /// [`GraphPlayer::replace`]: sapphire_anim::GraphPlayer::replace
    fn replace_graph(&mut self, content: &mut Content, character_changed: bool) {
        let kind = match lookdev::character_kind(content) {
            Ok(kind) => kind,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, error, "the character keeps the graph it has");
                return;
            }
        };
        if character_changed {
            self.leave_partner();
        }
        let in_use = self.clips_in_use(Some(self.character));
        if let Err(error) = content.hold_graph_clips(&[(GraphKey::playable(kind), &in_use)]) {
            tracing::warn!(target: LOG_TARGET, %error, "the character's graph lost a clip");
        }
        let character = self.character;
        let start_over = character_changed || self.character_waits;
        let Some(mut playing) = self.ecs.world_mut().get_mut::<GraphDriver>(character) else { return };
        if start_over {
            // A kind drawn before (a party's swap back, M5 C8) has its clearance fit kept, rather than fitted
            // again on this frame.
            let fit = content.take_fit(kind).map(lookdev::ClearanceFit::fitted);
            match lookdev::graph_driver_fitted(content, kind, fit) {
                Ok(mut driver) => {
                    self.character_waits = false;
                    if let Some(drawn) = playing.kind().filter(|&drawn| drawn != kind)
                        && let Some(fit) = playing.take_clearance()
                    {
                        content.keep_fit(drawn, fit);
                    }
                    driver.continue_from(&playing);
                    if let Some(controls) = playing.ik_mut().map(|ik| ik.controls()) {
                        match lookdev::ik_rig(content, kind, driver.pose_to_fit()) {
                            Ok(rig) => {
                                let (motion, body) =
                                    (content.character_motion_of(kind), content.body_tuning());
                                driver = driver.with_ik(IkDriver::new(rig, controls, motion, body));
                            }
                            Err(error) => {
                                tracing::warn!(target: LOG_TARGET, error, "the look-dev character's new rig has no IK");
                            }
                        }
                    }
                    // Its ragdoll is made for the old version's joints: the graph poses the new one, as a clip does.
                    if let Some(mut fall) = self.graph_fall.take() {
                        fall.release(&mut self.ragdoll_slots);
                        tracing::info!(target: LOG_TARGET, "the character's new version falls no more until a restart");
                    }
                    let pose = driver.render_pose();
                    let figure = driver.render_figure();
                    self.publish_character_driver(driver, pose, figure);
                }
                Err(error) => {
                    self.character_waits = true;
                    tracing::warn!(target: LOG_TARGET, error, "the character keeps its pose until the rest of it lands");
                }
            }
        } else {
            match lookdev::graph_binding(content, kind) {
                Ok(binding) => playing.replace_graph(Arc::new(binding)),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, error, "the character keeps the graph it has")
                }
            }
        }
    }

    /// The character's graph player, for hot reload's tests.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn graph_player(&self) -> Option<&sapphire_anim::GraphPlayer> {
        self.graph_drawn(self.character)
    }

    /// What animation did in the last frame, the zone's crowd (M5 C10) with everyone else.
    pub fn anim_stats(&self) -> AnimStats {
        ambient::sum(self.anim_stats, self.ambient.anim_stats())
    }

    /// Runs spring bones as a quality tier does, from the next frame on.
    pub fn set_spring_quality(&mut self, quality: SpringQuality) {
        self.spring_quality = quality;
    }

    /// How spring bones run: the motion tier's ([`Self::set_motion_tier`]) or what [`Self::set_spring_quality`] set.
    #[must_use]
    pub fn spring_quality(&self) -> SpringQuality {
        self.spring_quality
    }

    /// Runs secondary motion and thins animation as `tier` does, from the next frame on: its springs'
    /// quality, its animation levels (M5 C1), its ragdolls' cap (M6 A10), the tier its voices are capped by (M6 U3),
    /// and, through [`Self::set_world_tier`], how many ambient characters it draws (M5 C10) and the world's
    /// effects' row (M6 N10).
    pub fn set_motion_tier(&mut self, tier: TierId) {
        self.tier = tier;
        self.ragdoll_slots.set_cap(ragdoll_cap(tier));
        self.spring_quality = spring_quality(tier);
        self.anim_levels = anim_levels(tier);
        self.set_world_tier(tier);
        if let Some(player) = &mut self.vfx {
            player.set_tier(tier);
        }
    }

    /// The tier whose motion the stage runs ([`Self::set_motion_tier`]): Desktop-High's until a stage sets one.
    #[must_use]
    pub fn motion_tier(&self) -> TierId {
        self.tier
    }

    /// Plays the zone's crowd and the world's effects as `tier` does, from the next step on: how many ambient
    /// characters it draws and their animation levels (M5 C10), the world's effects' row of caps and levels by
    /// distance (M6 N10, [`world_budget`]), whose change ends what plays but ground decals alone and starts the placed
    /// loops that ended again, and the ambient motes its zone's ambience lays within (M6 V9, [`ambient_motes`]) and the
    /// prints its footprints' pool holds (M6 V7, [`footprint_cap`]), together, so a tier change can't take one without
    /// the other: the trimmed copies of a drop end with the rest. And how the picture wobbles under water (M6 H4): the
    /// desktops bend it, the phones sway the drawn camera. A stage's build, a zone stage's setup and the editor's tier
    /// picker call it; [`Self::set_motion_tier`] calls it with the springs, ragdolls and the stage's own animation
    /// levels.
    pub fn set_world_tier(&mut self, tier: TierId) {
        self.set_ambient_tier(tier);
        if self.world_effects.budget() != world_budget(tier) {
            self.world_effects.set_budget(world_budget(tier));
        }
        self.ambient_life.set_motes(ambient_motes(tier));
        self.footprints.set_cap(footprint_cap(tier));
        self.shedding.set_budget(leaf_budget(tier));
        self.sways = matches!(tier, TierId::MobileHigh | TierId::MobileLow);
    }

    /// The stage's ragdolls against its tier's cap (M6 A10), for whoever poses characters that fall as
    /// ragdolls outside the scene's own paths (a fight's, M6 A11): its slots are taken on the frame's thread.
    pub fn ragdoll_slots_mut(&mut self) -> &mut RagdollSlots {
        &mut self.ragdoll_slots
    }

    /// How the tier steps its ragdolls.
    #[must_use]
    pub fn ragdoll_quality(&self) -> sapphire_ragdoll::RagdollQuality {
        ragdoll_quality(self.tier)
    }

    /// Thins a crowd's animation by `levels` from the next frame on (M5 C1).
    pub fn set_anim_levels(&mut self, levels: AnimLevels) {
        self.anim_levels = levels;
    }

    /// Thins a crowd's animation by distance and sight, or poses everyone every frame, from the next frame
    /// on (M5 C1, `--anim-levels`): on unless told otherwise. Nothing the simulation reads moves either way.
    pub fn set_anim_levels_on(&mut self, on: bool) {
        self.anim_levels_on = on;
    }

    /// Poses a crowd's characters in jobs, or one after another on the frame's thread (M5 C1,
    /// `--anim-jobs`): in jobs unless told otherwise. The poses are the same either way.
    pub fn set_anim_jobs(&mut self, jobs: bool) {
        self.anim_jobs = jobs;
    }

    /// Whether a crowd's characters are posed in jobs ([`Self::set_anim_jobs`]).
    pub fn anim_jobs(&self) -> bool {
        self.anim_jobs
    }

    /// What decides each character's animation level this frame (M5 C1): the camera of the last frame's
    /// shape, the sun of the last frame drawn, and the tier's bands.
    pub fn level_view(&self) -> LevelView {
        let camera = self.camera().camera_data(self.aspect);
        LevelView::new(&camera, self.packet().sun.direction, self.anim_levels, self.anim_levels_on)
    }

    /// Lays springs and cloth on the ground under the feet, or not, from the next frame on (M5 C2): on
    /// unless told otherwise. A golden from before it pins it off.
    pub fn set_spring_floor(&mut self, floor: bool) {
        self.spring_floor = floor;
    }

    /// Leans springs into the frame's air, or keeps them in calm air, from the next frame on (M6 Y3,
    /// `--spring-wind`): on unless told otherwise. Off is the path from before the wind, to the bit, which a
    /// golden from before it pins and the probe's calm arm runs. Nothing the simulation reads moves either way.
    pub fn set_spring_wind(&mut self, wind: bool) {
        self.spring_wind = wind;
    }

    /// Puts the character playing a clip or a graph here in a rotation of `characters`, itself the first,
    /// as a party member off the field would be, from the next frame on (M5 C2), or in the lead for 0 or
    /// 1: to see a waiting character's chains on the one character a look-dev scene has.
    pub fn set_spring_turns(&mut self, characters: u32) {
        self.spring_turns = characters;
    }

    /// Runs everything standing here by what `content` says it moves by from now on: its hair and cloth and
    /// how much of its IK shows, wherever they've got to. A playable kind moves by its own motion where its
    /// document names one and by `Content::character_motion` where it doesn't (M5 C4,
    /// `Content::character_motion_of`); a character of no playable kind, an enemy, by the latter. What's built
    /// later takes it from the same place. Call it after `Content::set_character_motion`.
    pub fn set_character_motion(&mut self, content: &Content) {
        let character_kind = lookdev::character_kind(content).ok();
        let motion_of = |kind: Option<sapphire_assets::AssetId>| match kind {
            Some(kind) => (content.character_motion_of(kind), content.rig_of(kind)),
            None => (content.character_motion(), None),
        };
        let world = self.ecs.world_mut();
        for mut player in world.query::<&mut ClipPlayer>().iter_mut(world) {
            let (motion, rig) = motion_of(character_kind);
            player.set_motion(motion, rig);
        }
        for mut driver in world.query::<&mut GraphDriver>().iter_mut(world) {
            let (motion, rig) = motion_of(driver.kind());
            driver.set_motion(motion, rig);
        }
    }

    /// Solves the IK of everything standing here by `body` from now on, wherever its feet and gaze have got
    /// to. What's built later takes it from `Content::body_tuning`; a fight's simulation keeps the table its
    /// bodies were bound on.
    pub fn set_body_tuning(&mut self, body: &sapphire_anim::BodyTuning) {
        let world = self.ecs.world_mut();
        for mut player in world.query::<&mut ClipPlayer>().iter_mut(world) {
            player.set_body(body);
        }
        for mut driver in world.query::<&mut GraphDriver>().iter_mut(world) {
            driver.set_body(body);
        }
    }

    /// The character's entity, which a show may place and pose as it does its own.
    pub fn character(&self) -> Entity {
        self.character
    }

    /// Stands a showcase of the character `of` for inset `inset` (M3 U6, [`crate::showcase`]): drawn only
    /// in that inset, wearing `of`'s mesh, rig and pose each frame, at the inset's stand. `of` must be
    /// a character, with a mesh and a light rig.
    pub fn spawn_showcase(&mut self, of: Entity, inset: u16) -> Entity {
        let world = self.ecs.world_mut();
        let source = world.entity(of);
        let mesh = *source.get::<RenderMesh>().expect("a showcase shows a character with a mesh");
        let rig = *source.get::<CharacterLightRig>().expect("a showcase shows a character with a light rig");
        let (figure, pose) = (source.get::<Figure>().copied(), source.get::<RenderPose>().cloned());
        let place = RenderTransform(Mat4::from_translation(showcase::stand(inset)));
        let mut showcase = world.spawn((Showcased { inset, of }, mesh, rig, place));
        if let Some(figure) = figure {
            showcase.insert(figure);
        }
        if let Some(pose) = pose {
            showcase.insert(pose);
        }
        let showcase = showcase.id();
        self.showcases.push(showcase);
        showcase
    }

    /// Takes a showcase away, as a game does when it closes the screen that showed it.
    pub fn despawn_showcase(&mut self, showcase: Entity) {
        self.showcases.retain(|&shown| shown != showcase);
        self.ecs.world_mut().despawn(showcase);
    }

    /// Makes a cut-in's stand of the playable kind `kind` ready off the frame (M5 L10): its springs' clearance
    /// fits on the warm-up pool, which takes tens of milliseconds, so the stand that takes them doesn't hitch. A
    /// show that can play a cut-in calls it every frame; it does nothing once they're ready, and starts again
    /// for another kind.
    pub fn prepare_cutin(&mut self, content: &Content, kind: sapphire_assets::AssetId) {
        let ready = match self.cutin_ready.take() {
            Some((made, ready)) if made == kind => ready,
            _ => match lookdev::ClearanceFit::start(content, kind) {
                Ok(fit) => CutInSprings::Fitting(fit),
                Err(error) => {
                    tracing::debug!(target: LOG_TARGET, %error, "a cut-in's stand can't be readied yet");
                    return;
                }
            },
        };
        let ready = match ready {
            CutInSprings::Fitting(mut fit) => match fit.is_fitted() {
                true => match lookdev::cutin_springs(content, kind, Some(fit)) {
                    Ok(springs) => CutInSprings::Fitted(springs.map(Box::new)),
                    Err(error) => {
                        tracing::debug!(target: LOG_TARGET, %error, "a cut-in's stand can't be readied yet");
                        return;
                    }
                },
                false => CutInSprings::Fitting(fit),
            },
            fitted => fitted,
        };
        self.cutin_ready = Some((kind, ready));
    }

    /// Stands a cut-in's stand of the character `of` as the playable kind `kind`, playing `cutin`'s clip from its
    /// start (M5 L10, [`crate::cutin`]): drawn only in the cut-in's view, wearing `of`'s mesh and rig, then posed
    /// by [`Self::pose_cutin`]. A stand already standing goes first. Fails, standing nothing, if the kind's graph
    /// holds no clip of the name, or `of` isn't a character with a mesh and a light rig.
    pub fn stand_cutin(
        &mut self,
        content: &Content,
        of: Entity,
        kind: sapphire_assets::AssetId,
        cutin: &sapphire_world::cutin::CutIn,
    ) -> Result<(), String> {
        self.end_cutin();
        let look = content.playable(kind).ok_or_else(|| format!("no playable kind {kind} is loaded"))?;
        let name = lookdev::ClipName::Named(cutin.clip.name.clone());
        let clip = name.resolve(content, look).map_err(|error| error.to_string())?;
        if sapphire_anim::ClipSource::clip(&content.graph_clips_of(GraphKey::playable(kind)), clip).is_none()
        {
            return Err(format!("kind {kind}'s graph holds no clip {:?}", cutin.clip.name));
        }
        // Springs readied off the frame, else fitted now, which a stand asked for before they're ready pays for.
        let springs = match &self.cutin_ready {
            Some((made, CutInSprings::Fitted(springs))) if *made == kind => springs.as_deref().cloned(),
            _ => lookdev::cutin_springs(content, kind, None)?,
        };
        let (player, joints) = lookdev::cutin_player(content, kind, springs)?;
        let world = self.ecs.world_mut();
        let source = world.get_entity(of).map_err(|_| "the cut-in's character is gone".to_owned())?;
        let mesh = *source.get::<RenderMesh>().ok_or("the cut-in's character has no mesh")?;
        let rig = *source.get::<CharacterLightRig>().ok_or("the cut-in's character has no light rig")?;
        let (figure, pose) = (player.render_figure(), player.render_pose());
        let at = cutin::stand();
        let stand = CutInStand {
            player,
            kind,
            clip,
            start: cutin.clip.start,
            rate: cutin.clip.rate,
            joints,
            joint: cutin.camera.joint,
            reach: Vec3::from(cutin.camera.offset).length(),
            framed: at,
        };
        let rig = CharacterLightRig { head: figure.head, ..rig };
        let transform = RenderTransform(Mat4::from_translation(at));
        self.cutin = Some(world.spawn((stand, mesh, rig, transform, figure, pose)).id());
        self.extract_poses();
        Ok(())
    }

    /// Poses the cut-in's stand `seconds` into its cut-in, on the presentation's clock: its clip at its start
    /// and rate, holding the last pose past the clip's end, its springs run. Allocates nothing.
    pub fn pose_cutin(&mut self, content: &Content, seconds: f32) {
        let Some(entity) = self.cutin else { return };
        let world = self.ecs.world_mut();
        let Ok((mut stand, render, figure, rig, transform)) = self.cutin_stands.get_mut(world, entity) else {
            return;
        };
        let clips = content.graph_clips_of(GraphKey::playable(stand.kind));
        let Some(clip) = sapphire_anim::ClipSource::clip(&clips, stand.clip) else { return };
        let end = clip.ticks.to_native() as f32;
        let at = (stand.start + seconds.max(0.0) * stand.rate) * clip.rate.to_native() as f32;
        let position = if end > 0.0 { at.clamp(0.0, end) } else { 0.0 };
        let ticks = f64::from(seconds.max(0.0)) * f64::from(TICK_HZ);
        let place = transform.0;
        let stand = &mut *stand;
        let wind = stand.player.springs_air_at(&self.spring_air, &place, &figure);
        let frame =
            crate::bodies::StandFrame::new(ticks, place, &self.spring_quality, stand.reach).in_air(wind);
        stand.player.pose_at(clip, position, frame, &mut Drawn::new(render, figure, rig));
        let framed = stand.framed_joint().and_then(|joint| stand.player.joint_position(joint));
        stand.framed = framed.map_or(place.w_axis.truncate(), |joint| place.transform_point3(joint));
    }

    /// Takes the cut-in's stand away: its cut-in ended or was cut. Nothing happens without one.
    pub fn end_cutin(&mut self) {
        if let Some(stand) = self.cutin.take() {
            self.ecs.world_mut().despawn(stand);
        }
    }

    /// Draws the cut-in's stand with its mesh on a new renderer, after GPU device loss or for a new tier, once the
    /// character has its own: the character's while it draws as the stand's kind, which may be a party's recolor,
    /// else the mesh of the stand's kind. Nothing without a stand.
    pub fn follow_cutin_mesh(&mut self, content: &Content) {
        let Some(entity) = self.cutin else { return };
        let world = self.ecs.world_mut();
        let Some(kind) = world.get::<CutInStand>(entity).map(|stand| stand.kind) else { return };
        let mesh = if content.character_kind() == Some(kind) {
            world.get::<RenderMesh>(self.character).copied()
        } else {
            content.playable_mesh_on_renderer(kind).map(RenderMesh)
        };
        if let Some(mesh) = mesh {
            world.entity_mut(entity).insert(mesh);
        }
    }

    /// Draws the character in the look the playable kind `kind` now wears, if it draws as `kind`
    /// ([`crate::Stage::wear`]), and a cut-in's stand of the kind too if it drew `before`, the mesh the kind drew
    /// until then: a look taken off is freed. A stand in a party's recolor keeps it.
    pub(crate) fn follow_wear(
        &mut self,
        content: &Content,
        kind: sapphire_assets::AssetId,
        before: Option<MeshHandle>,
    ) {
        let Some(mesh) = content.playable_mesh_on_renderer(kind) else { return };
        if content.character_kind() == Some(kind) {
            self.set_character_mesh(mesh);
        }
        let Some(entity) = self.cutin else { return };
        let world = self.ecs.world_mut();
        if world.get::<CutInStand>(entity).is_some_and(|stand| stand.kind == kind)
            && let Some(mut drawn) = world.get_mut::<RenderMesh>(entity)
            && before == Some(drawn.0)
        {
            drawn.0 = mesh;
        }
    }

    /// The cut-in's stand, while one stands.
    pub fn cutin_stand(&self) -> Option<Entity> {
        self.cutin
    }

    /// Dresses each showcase as the character it stands for is this frame: its mesh, rig and pose, written
    /// only where they differ, so one standing still extracts nothing and a warm frame allocates nothing.
    fn follow_showcases(&mut self) {
        let world = self.ecs.world_mut();
        for &showcase in &self.showcases {
            let Some(&Showcased { of, .. }) = world.get::<Showcased>(showcase) else { continue };
            let Ok(source) = world.get_entity(of) else { continue };
            let mesh = source.get::<RenderMesh>().copied();
            let rig = source.get::<CharacterLightRig>().copied();
            let figure = source.get::<Figure>().copied();
            let mut shown = world.entity_mut(showcase);
            if let Some(mesh) = mesh
                && let Some(mut shown_mesh) = shown.get_mut::<RenderMesh>()
            {
                shown_mesh.set_if_neq(mesh);
            }
            if let Some(rig) = rig
                && let Some(mut shown_rig) = shown.get_mut::<CharacterLightRig>()
            {
                shown_rig.set_if_neq(rig);
            }
            if let Some(figure) = figure
                && let Some(mut shown_figure) = shown.get_mut::<Figure>()
            {
                shown_figure.set_if_neq(figure);
            }
            // Lent out of the character for the copy, unmarked, so the character isn't extracted again.
            let Some(mut source_pose) = world.get_mut::<RenderPose>(of) else { continue };
            let pose = std::mem::take(source_pose.bypass_change_detection());
            if let Some(mut shown_pose) = world.get_mut::<RenderPose>(showcase)
                && *shown_pose != pose
            {
                shown_pose.clone_from(&pose);
            }
            if let Some(mut source_pose) = world.get_mut::<RenderPose>(of) {
                *source_pose.bypass_change_detection() = pose;
            }
        }
    }

    /// Where the character's light rig finds its head and body, for a character without a [`Figure`] of its
    /// own.
    pub fn figure(&self) -> Figure {
        self.figure
    }

    /// Spawns `mesh` held by the character on `grip` at `socket`, where its held pose has the joint (`rest`) until
    /// the first [`Self::place_held`]: the path a show's weapon and the worn look's parts share (M6 W19b), lit by the
    /// character's light rig and fading with it.
    pub fn spawn_held(&mut self, mesh: MeshHandle, grip: Grip, rest: Mat4, socket: Mat4) -> HeldItem {
        held::spawn(self.ecs.world_mut(), self.character, self.figure, mesh, grip, rest, socket)
    }

    /// Moves `item`, which the character holds, to where the character's pose has its joint this frame: the path
    /// a show's weapon and the worn look's parts share (M6 W19b). Call it after whatever poses and places the
    /// character, and before extraction. Allocates nothing.
    pub fn place_held(&mut self, item: &HeldItem) {
        held::place(self.ecs.world_mut(), self.finished.as_ref(), self.character, self.figure, item);
    }

    /// The scene's world, for what a show keeps there.
    pub fn world(&self) -> &World {
        self.ecs.world()
    }

    /// [`Self::world`], to spawn and to place in.
    pub fn world_mut(&mut self) -> &mut World {
        self.ecs.world_mut()
    }

    /// What decides whether a character's springs run this frame: the camera of the last frame's shape, at
    /// the tier's quality.
    pub fn spring_view(&self) -> SpringView {
        let camera = self.camera().camera_data(self.aspect);
        SpringView::new(&camera, self.spring_quality, self.spring_turn, self.spring_floor, self.spring_air)
    }

    /// Says what animation did in this frame, for a show that evaluates its own (rule R9).
    pub fn set_anim_stats(&mut self, stats: AnimStats) {
        self.anim_stats = stats;
    }

    /// Width over height of the last frame drawn, which puts a point in the world on screen.
    pub fn view_aspect(&self) -> f32 {
        self.view_aspect
    }

    /// Tells the next view that the camera jumped since the last, for temporal AA and the shadows.
    pub fn cut_view(&mut self) {
        self.view_cut = true;
    }

    /// Holds the textures `meshes` draw whole from the next frame, whatever the views read of them, until
    /// called again (M5 M5): the party, or what a timeline's next shot frames, ahead of its cut so it opens
    /// sharp. The stage's character is always held whole.
    pub fn keep_textures_whole(&mut self, meshes: impl IntoIterator<Item = MeshHandle>) {
        self.whole_textures.clear();
        self.whole_textures.extend(meshes);
    }

    /// The meshes [`Self::keep_textures_whole`] holds.
    pub fn textures_kept_whole(&self) -> &[MeshHandle] {
        &self.whole_textures
    }

    /// Says which post variants the screen effects a show fires on this scene go through, so they're among
    /// [`Self::effect_variants`]. Its effects' own pipelines it declares ([`SceneShow::declare_pipelines`]).
    pub fn will_push_effects(&mut self, variants: PostVariants) {
        self.pushed_effects |= variants;
    }

    /// Publishes a prepared driver and the palette, morph weights and lighting shape that fit
    /// it. Binding and continuation preparation must finish before any of these change.
    fn publish_character_driver(&mut self, driver: impl Bundle, pose: RenderPose, figure: Figure) {
        self.figure = figure;
        let mut character = self.ecs.world_mut().entity_mut(self.character);
        character.insert((driver, pose, figure));
        if let Some(mut rig) = character.get_mut::<CharacterLightRig>() {
            rig.head = figure.head;
        }
    }

    /// Shows `face` on the held character from now on (`--face`, `--face-mouth`, `--face-said`), and on every new
    /// version of it. Nothing for a character a clip or a graph plays, whose face its driver has, and
    /// nothing at all if it neither had a face nor gets one: the held character stays as it was held.
    pub fn set_held_face(&mut self, face: Option<lookdev::HeldFace>, content: &Content) {
        if std::mem::replace(&mut self.held_face, face).is_none() && face.is_none() {
            return;
        }
        let world = self.ecs.world();
        if world.get::<ClipPlayer>(self.character).is_some()
            || world.get::<GraphDriver>(self.character).is_some()
        {
            return;
        }
        match lookdev::character_kind(content).and_then(|kind| lookdev::held(content, kind)) {
            Ok((mut pose, mut figure)) => {
                if let Some(face) = face {
                    face.apply(content, &mut pose, &mut figure);
                }
                self.hold_character(pose, figure);
            }
            Err(error) => tracing::warn!(target: LOG_TARGET, error, "the look-dev character keeps its face"),
        }
    }

    /// Holds the character in `pose`, making `figure`: `Extract` sends it if it differs from the
    /// one the character has.
    fn hold_character(&mut self, pose: RenderPose, figure: Figure) {
        self.figure = figure;
        let mut character = self.ecs.world_mut().entity_mut(self.character);
        if let Some(mut held) = character.get_mut::<RenderPose>() {
            held.set_if_neq(pose);
        }
        if let Some(mut held) = character.get_mut::<Figure>() {
            held.set_if_neq(figure);
        }
        if let Some(mut rig) = character.get_mut::<CharacterLightRig>() {
            rig.head = figure.head;
        }
    }

    /// Rebinds held previews after a renderer switch and revisits their poses when their inputs change.
    pub fn follow_models(&mut self, content: &mut Content) {
        for &entity in &self.preview_models {
            lookdev::model::follow(self.ecs.world_mut(), entity, content);
        }
    }

    /// Makes `Extract` write poses from now on, once: scenes without any pose don't run it.
    pub fn extract_poses(&mut self) {
        if !self.poses {
            self.ecs.add_systems(Extract, extract::extract_poses.after(extract::extract_lights));
            self.poses = true;
        }
    }

    /// Builds the look-dev stage (`--look-dev`, [`crate::lookdev`]): the town, its plants and its
    /// far mountains around the character, its fog cards and lamps, the character held in
    /// `look.pose` (its turntable stopped, its light rig finding its head and body by
    /// `look.figure`) and the `shot`'s camera. Time of day runs on the stage's own day
    /// ([`lookdev::day`]), characters are lit by the stage's light rigs
    /// ([`lookdev::light_rigs`], M1 C8) and the wind blows the stage's breeze. The town, its
    /// plants, mountains and cards never move, so they are extracted once.
    pub fn spawn_look_dev(&mut self, shot: Shot, look: LookDev) {
        self.ecs.world_mut().insert_resource(shot.camera());
        self.spawn_town(shot.stand(), look);
    }

    /// Poses the character by `driver` from now on: for a [`SceneShow`] that plays it, which says where it
    /// stands and what it does each frame, and which evaluates it. The character takes in new versions of
    /// itself and of its graph from then on, as it does with [`Self::play_graph`].
    pub fn pose_character_by_graph(&mut self, driver: GraphDriver) {
        self.leave_partner();
        let figure = self.figure;
        let mut character = self.ecs.world_mut().entity_mut(self.character);
        character.remove::<ClipPlayer>();
        character.remove::<Turntable>();
        if character.get::<RenderPose>().is_some_and(|pose| driver.fits(pose)) {
            // Keep the held pose and the figure it draws until the show advances.
            if !character.contains::<Figure>() {
                character.insert(figure);
            }
        } else {
            let figure = driver.render_figure();
            character.insert((driver.render_pose(), figure));
            if let Some(mut rig) = character.get_mut::<CharacterLightRig>() {
                rig.head = figure.head;
            }
        }
        character.insert(driver);
        self.extract_poses();
        self.animating = self.players.iter(self.ecs.world()).next().is_some();
        self.graph_show = None;
        self.character_waits = false;
        self.character_plays_graph = true;
    }

    /// The town, its plants and its far mountains around the character, its fog cards and lamps, on
    /// the stage's day under its light rigs, the character held in `look.pose`. It's drawn moved by
    /// `-stand`, so the character, at the origin, stands at `stand` in it.
    pub fn spawn_town(&mut self, stand: Vec3, look: LookDev) {
        self.figure = look.figure;
        self.extract_poses();
        self.time_of_day_mut().set_timeline(lookdev::day()).expect("the look-dev day sets every group");
        self.wind = lookdev::WIND;
        let world = self.ecs.world_mut();
        world.insert_resource(LightRigs(lookdev::light_rigs()));
        let mut character = world.entity_mut(self.character);
        character.insert(look.pose);
        if let Some(mut turntable) = character.get_mut::<Turntable>() {
            turntable.speed = 0.0;
        }
        if let Some(mut rig) = character.get_mut::<CharacterLightRig>() {
            rig.head = look.figure.head;
        }
        // The town moves so the character, at the origin, stands where the shot has it.
        let town = Mat4::from_translation(-stand);
        self.town_stand = Some(stand);
        self.town_plants = lookdev::plantings()
            .map(|(plant, place)| {
                (world.spawn((RenderMesh(look.town.plant(plant)), RenderTransform(town * place))).id(), plant)
            })
            .collect();
        self.town_mountains = look
            .town
            .mountains
            .iter()
            .map(|&mesh| world.spawn((RenderMesh(mesh), RenderTransform(town))).id())
            .collect();
        for mut light in lookdev::lamps() {
            light.position -= stand;
            world.spawn((Lamp { intensity: light.intensity }, RenderLight(light)));
        }
        if let Some(meshes) = look.fog_cards {
            self.fog_cards = environment::place_cards(&lookdev::CARDS)
                .map(|(mesh, place)| {
                    (world.spawn((RenderMesh(meshes[mesh]), RenderTransform(town * place))).id(), mesh)
                })
                .collect();
        }
    }

    /// Runs the look-dev town on `look` in place of its own day and light rigs (M6 T15a: the editor's look pane, and
    /// the sandbox's `--day` and `--light-rigs`): its day as the base timeline, which must be complete, its rigs as
    /// the characters' presets (characters keep theirs by ID), and its partial day, if it has one, laid over the
    /// whole town at full strength, as an atmosphere volume's look is wherever the camera stands in one; and its
    /// weather, if it has some, in place of the stage's own (M6 Y8): its states, their blend as the tool's and its
    /// shares as the frame's, which a look with none gives back; the characters' weather settles to it at once
    /// (M6 W9). Nothing is built or loaded. Fails, keeping what it
    /// had, on a day that isn't complete, a blend naming a state its library hasn't, or a town that isn't stood.
    pub fn set_town_look(&mut self, look: TownLook) -> Result<(), String> {
        if self.town_stand.is_none() {
            return Err("the look-dev town isn't on stage".to_owned());
        }
        if let Some(group) = tod::TodGroups::REQUIRED.first_missing_from(look.day.groups()) {
            return Err(tod::TodError::Incomplete(group).to_string());
        }
        if let Some(weather) = &look.weather {
            let states = weather.states.states().len();
            if weather.blend.to >= states || weather.blend.from.is_some_and(|from| from >= states) {
                let blend = weather.blend;
                return Err(format!("the weather's blend {blend:?} names a state its {states} haven't"));
            }
        }
        self.take_stage_day(look.day)?;
        self.take_stage_light_rigs(look.rigs);
        self.replace_town_overlay(look.over);
        match look.weather {
            Some(TownWeather { states, blend, shares }) => {
                let system = &self.weather_system;
                self.town_weather
                    .get_or_insert_with(|| (Arc::clone(system.document()), system.plan().cloned()));
                let own = self.weather_system.document();
                if !Arc::ptr_eq(own, &states) && **own != *states {
                    self.set_weather_plan(states, None);
                }
                self.set_weather_state(Some(blend)).map_err(|error| error.to_string())?;
                self.set_weather(Some(shares));
            }
            None => self.give_town_weather_back(),
        }
        // The look's weather is laid at once, as its shares are, never weathered into: each character settles
        // where it would have brought them (M6 W9), as a look-dev capture's first frame does.
        self.soaking.clear();
        Ok(())
    }

    fn replace_town_overlay(&mut self, timeline: Option<tod::TodTimeline>) {
        let was = self.town_over.take();
        let over = {
            let mut time_of_day = self.time_of_day_mut();
            if let Some(id) = was {
                time_of_day.remove_volume(id);
            }
            let everywhere = tod::VolumeShape::Sphere { center: Vec3::ZERO, radius: TOWN_OVER_REACH };
            timeline.map(|over| time_of_day.add_volume(tod::TodVolume::new(everywhere, Arc::new(over))))
        };
        self.town_over = over;
    }

    /// The stage's own weather again, after a look's on the town (M6 Y8).
    fn give_town_weather_back(&mut self) {
        if let Some((states, plan)) = self.town_weather.take() {
            self.set_weather_plan(states, plan);
            self.weather_system.set_tool(None).expect("no blend is always taken");
            self.set_weather(None);
        }
    }

    /// Takes down what [`Self::spawn_town`] placed by hand, which no zone holds: a change of zone (M3 W4). The
    /// lamps go by what they are, so what's left of a zone's goes too: close that first.
    pub(crate) fn leave_town(&mut self) {
        if self.town_stand.take().is_none() {
            return;
        }
        if let Some(id) = self.town_over.take() {
            self.time_of_day_mut().remove_volume(id);
        }
        self.give_town_weather_back();
        let world = self.ecs.world_mut();
        for entity in self.town_plants.drain(..).map(|(entity, _)| entity) {
            world.despawn(entity);
        }
        for entity in self.town_mountains.drain(..) {
            world.despawn(entity);
        }
        for entity in self.fog_cards.drain(..).map(|(entity, _)| entity) {
            world.despawn(entity);
        }
        let lamps: Vec<Entity> = world.query_filtered::<Entity, With<Lamp>>().iter(world).collect();
        for entity in lamps {
            world.despawn(entity);
        }
    }

    /// The ground everyone here is on, with the props where the last frame drew them: nothing before anyone said where
    /// the scene stands. The same one a frame gives whoever it lists and poses
    /// ([`List::ground`](crate::bodies::List::ground)).
    #[must_use]
    pub fn ground(&self) -> &Ground {
        &self.ground
    }

    /// Stands everything here on `place` from the next frame: a zone's own statics, in the zone's space, or a stage's.
    /// Feet start over there, and the zone's floaters stop at it (M6 H5b).
    ///
    /// It's said between frames. A debug build panics if anyone is listed or posed, who'd be on the old one: in a
    /// release build they stay there until the next frame.
    pub fn stand_on(&mut self, place: &PhysicsWorld) {
        to_change(&mut self.ground).stand_on(place);
    }

    /// Gives each of the ground's colliders the height field beside it, between frames as [`Self::stand_on`]: a terrain
    /// edited as a game runs. All of them or none ([`Ground::edit`]). Feet start over there. With none to give, nothing
    /// changed. Allocates.
    pub fn edit_ground(&mut self, cells: Vec<(ColliderId, HeightField)>) -> Result<(), WorldError> {
        if cells.is_empty() {
            return Ok(());
        }
        to_change(&mut self.ground).edit(cells)
    }

    /// Sets the meshes the look-dev town's plants and its mountains draw again: after GPU device loss.
    pub fn set_town_mesh(&mut self, meshes: TownMeshes) {
        for &(entity, plant) in &self.town_plants {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(meshes.plant(plant)));
        }
        for (&entity, &mesh) in self.town_mountains.iter().zip(&meshes.mountains) {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Places the outline row (`--outline-row`) behind the character, drawing `mesh` (the
    /// character's), each a character lit by the default light rig, and lowers the camera to
    /// see them all. They never move, so they are extracted once.
    #[cfg(feature = "samples")]
    pub fn spawn_outline_row(&mut self, mesh: MeshHandle) {
        let places = outlines::row(self.bounds);
        let world = self.ecs.world_mut();
        world.insert_resource(outlines::row_camera(self.bounds));
        let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: self.figure.head };
        self.outline_row =
            Some(places.map(|place| world.spawn((RenderMesh(mesh), RenderTransform(place), rig)).id()));
    }

    /// Makes the character one of a shadow party of `count` (`--shadow-party`, M5 L12; 1 to 3), its
    /// others drawing `mesh` (the character's), each a character lit by the default light rig.
    /// [`Self::frame_shadow_party`] places them and the camera at the scene's hour.
    #[cfg(feature = "samples")]
    pub fn spawn_shadow_party(&mut self, count: usize, mesh: MeshHandle) {
        let world = self.ecs.world_mut();
        let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: self.figure.head };
        self.shadow_party_framed = true;
        self.shadow_party = (1..count.clamp(1, OTHERS.len() + 1))
            .map(|_| world.spawn((RenderMesh(mesh), RenderTransform(Mat4::IDENTITY), rig)).id())
            .collect();
    }

    /// Stands the shadow party's others toward the sun at the scene's hour, and points the camera
    /// at the three from the sun's side; nothing without them. Call after the hour is set.
    #[cfg(feature = "samples")]
    pub fn frame_shadow_party(&mut self) {
        if !self.shadow_party_framed {
            return;
        }
        let mut packet = FramePacket::default();
        let eye = self.ecs.world().resource::<OrbitCamera>().eye();
        self.time_of_day_mut().resolve(eye, 1.0).write(&mut packet);
        let toward_sun = -packet.sun.direction;
        let world = self.ecs.world_mut();
        for (&entity, place) in self.shadow_party.iter().zip(shadow_party::places(self.bounds, toward_sun)) {
            world.entity_mut(entity).insert(RenderTransform(place));
        }
        world.insert_resource(shadow_party::camera(self.bounds, toward_sun));
    }

    /// Sets the mesh the shadow party's others draw again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_shadow_party_mesh(&mut self, mesh: MeshHandle) {
        for &entity in &self.shadow_party {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Sets the mesh the outline row draws again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_outline_row_mesh(&mut self, mesh: MeshHandle) {
        for entity in self.outline_row.into_iter().flatten() {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Places the hard-edged outline sample (`--hard-edges`) well beside the character, drawing
    /// `mesh`, and frames it with the camera instead of the character.
    #[cfg(feature = "samples")]
    pub fn spawn_hard_edges(&mut self, mesh: MeshHandle) {
        let world = self.ecs.world_mut();
        world.insert_resource(outlines::hard_edges_camera(self.bounds));
        let place = RenderTransform(outlines::hard_edges(self.bounds));
        self.hard_edges = Some(world.spawn((RenderMesh(mesh), place)).id());
    }

    /// Sets the mesh the hard-edged sample draws again: after GPU device loss.
    #[cfg(feature = "samples")]
    pub fn set_hard_edges_mesh(&mut self, mesh: MeshHandle) {
        if let Some(entity) = self.hard_edges {
            self.ecs.world_mut().entity_mut(entity).insert(RenderMesh(mesh));
        }
    }

    /// Applies input queued since the last fixed step. Call before the frame's steps.
    pub fn apply(&mut self, actions: SceneActions) {
        let world = self.ecs.world_mut();
        if actions.toggle_slow_motion {
            let held = world.resource_mut::<SlowMotion>().0.take();
            let mut clock = world.resource_mut::<WorldClock>();
            let pushed = match held {
                Some(handle) => {
                    clock.0.pop_scale(handle);
                    None
                }
                None => clock.0.push_scale(ScaleSource::PerfectDodge, SLOW_MOTION).ok(),
            };
            tracing::info!(target: LOG_TARGET, world_scale = clock.0.effective_scale(), "slow motion toggled");
            world.resource_mut::<SlowMotion>().0 = pushed;
        }
        if actions.hitstop
            && let Some(mut clock) = world.get_mut::<EntityClock>(self.character)
        {
            clock.0.apply_hitstop(HITSTOP_TICKS);
            tracing::debug!(target: LOG_TARGET, ticks = HITSTOP_TICKS, "hitstop");
        }
    }

    /// One fixed simulation step. Must not allocate (rule R6): debug draws inside it are held for
    /// the step (`debug_draw::begin_step`), and allocate nothing on this thread, which turned
    /// drawing on.
    pub fn step(&mut self) {
        debug_draw::begin_step();
        self.ecs.fixed_step();
        self.step_zone_walk();
        #[cfg(feature = "samples")]
        if let Some(demo) = self.debug_draw_demo {
            demo.draw_in_step();
        }
        if self.vfx.is_some() {
            self.step_vfx();
        }
        if self.world_effects_on {
            self.step_world_effects();
        }
        if let Some(show) = &mut self.graph_show {
            show.step();
        }
        debug_draw::end_step_with_clock(
            debug_draw::enabled()
                && self.ecs.world().resource::<WorldClock>().0.last_delta().as_subticks() != 0,
        );
    }

    /// Prepares the entity clock query after assembling the scene, before the first step.
    /// This may allocate during setup. It leaves the scene at its current time.
    pub fn prepare_clock_query(&mut self) {
        self.ecs.prepare_clock_query();
    }

    /// Runs the schedules of a fixed step once, when everything's spawned and before the first step
    /// anything holds to rule R6. A query learns of the archetypes made since it last ran when it next
    /// runs, and its lists can grow there: a town's and a fight's spawns are enough to, which made the
    /// first step of every debug build's window fail its count. It costs the clocks one tick and
    /// plays no show, and captures don't call it, so their frames stay as they were.
    pub fn warm_fixed_step(&mut self) {
        self.ecs.fixed_step();
    }

    /// Turns debug draw on and draws `demo` from now on (`--debug-draw`).
    #[cfg(feature = "samples")]
    pub fn set_debug_draw_demo(&mut self, demo: DebugDrawDemo) {
        debug_draw::set_enabled(true);
        self.debug_draw_demo = Some(demo);
        demo.draw_once();
    }

    /// Plays `show` within `budget` from now on (`--vfx`, M2 E2).
    pub fn play_vfx(&mut self, show: VfxShow, budget: VfxBudget) {
        self.vfx = Some(Box::new(VfxPlayer::new(show, budget)));
    }

    /// Shows one effect still at a time within `budget` (M6 T14, [`EffectAt`]), in place of what `--vfx` plays, or
    /// none: the same effect at a later time steps on from where it is, an earlier one steps again from its start.
    /// What it may draw is declared from its library ([`Self::declared_pipelines`]), so a live change to another
    /// time or another of its effects needs nothing built. Fails, keeping what it shows, on an effect its library
    /// doesn't have. Use [`Self::preview_effect`] for look-dev playback with automatic atlas ownership,
    /// or bind a caller-owned atlas with [`Self::set_vfx_sheets`] after this low-level call.
    pub fn show_effect(&mut self, effect: Option<EffectAt>, budget: VfxBudget) -> Result<(), String> {
        match (effect, &mut self.effect) {
            (None, _) => self.effect = None,
            (Some(effect), Some(player)) => player.show(effect, budget)?,
            (Some(effect), None) => self.effect = Some(EffectPlayer::new(effect, budget)?),
        }
        Ok(())
    }

    /// Shows a look-dev preview with its painted sheets. Keep the current preview intact
    /// until a replacement library's atlas is ready. Scrubbing an unchanged library needs no load.
    pub fn preview_effect(
        &mut self,
        effect: Option<EffectAt>,
        tier: TierId,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &sapphire_rhi::GpuContext,
    ) -> Result<(), String> {
        let budget = crate::vfx::budget(tier);
        let top = crate::vfx::atlas_top(tier);
        let library = effect.as_ref().map(|shown| &shown.library).filter(|library| library.has_sheets());
        let replace = match (&self.preview_atlas, library) {
            (None, None) => false,
            (Some((level, loaded)), Some(library)) if *level == top => {
                !self.effect.as_ref().is_some_and(|player| player.same_library(library))
                    && !loaded.sheets.iter().map(|(id, _)| *id).eq(library.sheets())
            }
            _ => true,
        };
        let next = if replace && let Some(library) = library {
            content.load_effect_atlas(library, top, renderer, gpu).map_err(|error| error.to_string())?
        } else {
            None
        };
        let rebind = self.effect.is_none() && library.is_some();
        if let Err(error) = self.show_effect(effect, budget) {
            if let Some(next) = next {
                renderer.release_effect_atlas(next.atlas.id);
            }
            return Err(error);
        }
        if replace {
            if let Some((_, old)) = self.preview_atlas.take() {
                renderer.release_effect_atlas(old.atlas.id);
            }
            self.preview_atlas = next.map(|loaded| (top, loaded));
        }
        if (replace || rebind)
            && let Some(player) = &mut self.effect
        {
            let sheets = self.preview_atlas.as_ref().map_or(&[][..], |(_, loaded)| loaded.sheets.as_slice());
            player.set_sheets(sheets);
        }
        Ok(())
    }

    /// The library currently drawing painted sheets, for [`Self::set_vfx_sheets`].
    pub fn vfx_library_with_sheets(&self) -> Option<&sapphire_vfx::EffectLibrary> {
        if let Some(player) = &self.effect {
            return player.library().has_sheets().then_some(player.library());
        }
        self.vfx.as_deref().filter(|player| player.has_sheets()).map(VfxPlayer::library)
    }

    /// Binds the active player's sheets as [`Content::load_effect_atlas`] loaded them.
    pub fn set_vfx_sheets(&mut self, sheets: &[(sapphire_assets::AssetId, sapphire_render::VfxSheet)]) {
        if let Some(player) = &mut self.effect {
            player.set_sheets(sheets);
        } else if let Some(player) = &mut self.vfx {
            player.set_sheets(sheets);
        }
    }

    /// Whether the show's bends draw (`--distortion`, M5 L6): on where it starts. Off, they play unseen and
    /// nothing of them is declared, which keeps a frame that predates them as it was.
    pub fn set_vfx_distortion(&mut self, on: bool) {
        if let Some(player) = &mut self.vfx {
            player.set_distortion(on);
        }
    }

    /// One step of the effects, by the clocks' last steps: the world's, and the character's for the
    /// attacker's and the victim's, which stops through its hitstop. A hit starts one on it.
    fn step_vfx(&mut self) {
        let world = self.ecs.world();
        let world_step = world.resource::<WorldClock>().0.last_delta().as_secs_f32();
        let clock = world.get::<EntityClock>(self.character);
        let character_step = clock.map_or(world_step, |clock| clock.0.last_delta().as_secs_f32());
        let Some(player) = self.vfx.as_mut() else { return };
        let hitstop = player.step(world_step, character_step);
        if let Some(ticks) = hitstop
            && let Some(mut clock) = self.ecs.world_mut().get_mut::<EntityClock>(self.character)
        {
            clock.0.apply_hitstop(ticks);
        }
    }

    /// One step of the world's own effects (M6 N9) by the world clock's last step, their windows of hours
    /// read at the hour time of day stands at, in the field's air at the eye (set as the packet is built),
    /// and the zone's ambient life laid about the eye before it (M6 V9), its kinds chosen by that hour and
    /// what fell in the last frame; then the zone's trees shed into them (M6 G5), after the placed effects
    /// have taken their places, in the last packet's wind field at the world clock's presented time, which
    /// carries what falls and nothing else. Allocates nothing.
    fn step_world_effects(&mut self) {
        let world = self.ecs.world();
        let clock = &world.resource::<WorldClock>().0;
        let (seconds, tick) = (clock.last_delta().as_secs_f32(), clock.ticks());
        let hour = world.resource::<TimeOfDay>().clock().hours(1.0);
        // The zone's atmosphere volumes are in the world's space, as time of day's are (`take_zone_look`).
        let eye = world.resource::<OrbitCamera>().eye();
        // The wind field at the world clock's presented time, scaled as the trees' sway is drawn at
        // (`FramePacket::time_seconds`), so a gust that bends a crown is the gust that sheds from it.
        let wind = self.packet().wind.resolve(clock.presented_ticks(1.0) / f64::from(TICK_HZ));
        self.world_effects.set_hour(hour);
        let falling = if self.life_falling_framed {
            self.life_falling
        } else {
            let clock = WeatherClock::of(world.resource::<TimeOfDay>(), 0.0, 1.0);
            let zone_stand = self.zone.as_ref().map_or(Vec3::ZERO, |zone| zone.stand);
            heading_falling(self.weather_system.heading_precipitation(clock, eye + zone_stand))
        };
        let air = AmbienceAir { eye, hour, falling };
        self.ambient_life.step(&mut self.world_effects, &air);
        if self.stateless_motes {
            self.lay_motes();
        }
        self.keep_walk_camps();
        self.world_effects.step(seconds);
        if self.shedding_on {
            self.shedding.step(&mut self.world_effects, &wind, tick, seconds);
        }
    }

    /// The bolts of this frame's lightning strikes (M6 W8b), among the world's own effects where each fell, facing the
    /// camera: they draw from the next frame, as anything spawned there does. None while the world's effects are off
    /// (`--world-effects off`), whose flashes and thunders still come. Allocates nothing.
    fn spawn_bolts(&mut self) {
        if !self.world_effects_on {
            return;
        }
        self.bolts.retain(|&handle| self.world_effects.is_playing(handle));
        if self.lightning.bolts().next().is_none() {
            return;
        }
        let Some(bolt) = self.world_effects.find(BOLT_EFFECT) else { return };
        for strike in self.lightning.bolts() {
            let placement = sapphire_vfx::Placement::turned(strike.place, strike.facing);
            // A world full of effects counts the bolt dropped (`WorldEffectStats::vfx`).
            self.bolts.extend(self.world_effects.spawn(bolt, placement));
        }
    }

    /// The weather's lightning (M6 W8b): its strikes, flash and thunders as of the last frame written.
    pub fn lightning(&self) -> &Lightning {
        &self.lightning
    }

    /// What the weather's lightning did as of the last frame written (rule R9).
    pub fn lightning_stats(&self) -> LightningStats {
        self.lightning.stats()
    }

    /// Lays `strike` beside the weather's (M6 W8b, [`Lightning::strike`]): it falls when the world's clock next passes
    /// its time, whatever the weather's rate, its flash, bolt and thunder as any strike's. How a capture or a script
    /// forces a strike (the sandbox's `--strike`).
    pub fn strike(&mut self, strike: Strike) {
        self.lightning.strike(strike);
    }

    /// Rules the weather's lightning's flash over the whole frame by a fight's flash limiter (M6 Z3, as the flash had
    /// bypassed it; [`Lightning::set_screen_rule`]), for a stage to call each frame its fight's cues play: `rule` for
    /// the next frame's strikes, and `admit` asked of each strike waiting whether its flash, stroke and return stroke
    /// together ([`FLASH_SECONDS`] long), may show as one ordinary flash. One it holds, and every one under a rule at
    /// reduced flashes, still lights the clouds as one swell, its flash over the frame drawn under the flash threshold.
    /// At reduced flashes nothing is asked: a strike drawn under the threshold takes none of the limiter's room from
    /// the fight's own flashes (M6 Z3, a fix after its weather fixes' review).
    pub fn rule_lightning(&mut self, rule: ScreenRule, mut admit: impl FnMut(f32) -> bool) {
        if rule.reduced {
            self.lightning.set_screen_rule(rule);
            return;
        }
        let mut waiting = [None; MAX_FRAME_STRIKES];
        for (slot, strike) in waiting.iter_mut().zip(self.lightning.unruled()) {
            *slot = Some(strike.at);
        }
        for at in waiting.into_iter().flatten() {
            self.lightning.rule(at, admit(FLASH_SECONDS));
        }
        self.lightning.set_screen_rule(rule);
    }

    /// Keeps the motes' arm's copies of `drift_motes` playing (M6 N8b): ceil(the tier's stateless particles / a
    /// copy's slots), at least one and within the world's `max_stateless` (6, 12, 30 and 45 copies of 540 up the
    /// tiers), so the tier's particles are all drawn, under a copy's slots left out (240 on Mobile-Low). Allocates
    /// nothing once its handles have held as many. Each copy is laid at the eye, as a zone's ambient life is (M6 V9):
    /// the world's levels by distance measure a new copy's first frame from where it's placed, so one laid at the
    /// origin would draw that frame thinned or empty with the eye far from it.
    fn lay_motes(&mut self) {
        let eye = self.ecs.world().resource::<OrbitCamera>().eye();
        let effects = &mut self.world_effects;
        let Some(id) = effects.find("drift_motes") else { return };
        let slots: u32 = effects.library().effect(id).map_or(0, |effect| {
            effect
                .emitters
                .iter()
                .filter_map(sapphire_vfx::EmitterDesc::stateless)
                .map(|motes| motes.slots())
                .sum()
        });
        let copies =
            self.stateless_particles.div_ceil(slots.max(1)).min(effects.budget().max_stateless).max(1);
        self.motes.retain(|&motes| effects.is_playing(motes));
        while self.motes.len() < copies as usize {
            let Some(motes) = effects.spawn(id, sapphire_vfx::Placement::at(eye)) else { break };
            self.motes.push(motes);
        }
    }

    /// Lays the zone's ambient life as `arm` says (`--ambience`, M6 V9, the `ambient-life` probe's arms): off, its
    /// kinds stop at the next step, what they put out playing out; `cap`, the tier's whole motes.
    #[doc(hidden)]
    pub fn set_ambient_life(&mut self, arm: AmbienceArm) {
        self.ambient_life.set_arm(arm);
    }

    /// What the zone's ambient life laid as of the last step (M6 V9, rule R9): its kinds live and their motes.
    pub fn ambient_life_stats(&self) -> AmbienceStats {
        self.ambient_life.stats()
    }

    /// The world's own effects (M6 N9): what a system playing an effect in the world spawns it in
    /// ([`WorldEffects::spawn`], its effects found by [`WorldEffects::find`]), on the world's clock.
    pub fn world_effects_mut(&mut self) -> &mut WorldEffects {
        &mut self.world_effects
    }

    /// What the world's own effects held and did as of the last frame's packet (rule R9).
    pub fn world_effect_stats(&self) -> WorldEffectStats {
        self.world_effects.stats()
    }

    /// Steps and draws the world's own effects, or neither (`--world-effects off`, M6 N9): the arm a bench prices
    /// them against. Their places still come and go with their cells, so turning them on again plays what's in.
    pub fn set_world_effects(&mut self, on: bool) {
        self.world_effects_on = on;
        if !on {
            self.breathing.clear();
        }
    }

    /// Lets the zone's trees shed their leaves and petals, or none (`--shedding off`, M6 G5): off, nothing falls
    /// and the frame is as it was before them, the arm a probe prices them against. Those falling fall on.
    pub fn set_shedding(&mut self, on: bool) {
        self.shedding_on = on;
    }

    /// Wobbles the picture while the camera is under water, or leaves it still (`--caustics off`, M6 H4): the
    /// stage's side of the caustics, whose light is the water's own setting (`WaterSettings::caustics`). Off, the
    /// frame is as it was before them.
    pub fn set_caustics(&mut self, on: bool) {
        self.caustics_on = on;
    }

    /// A blow landed at `place`, in the world (M6 G5): a shedding tree it lands in, near the eye, bursts its
    /// leaves loose at the next step. What a fight's show calls with each hit's place.
    pub fn blow_canopy(&mut self, place: Vec3) {
        if self.shedding_on {
            self.shedding.blow(place);
        }
    }

    /// What the zone's trees shed as of the last step (M6 G5, rule R9).
    pub fn shed_stats(&self) -> ShedStats {
        self.shedding.stats()
    }

    /// Lets the weather's precipitation fall, every kind (rain, snow, hail, a blizzard's snow and a sandstorm's
    /// dust), or none (`--precipitation off`, M6 W6 and Y5): off, the frame carries no layer and declares no
    /// pipeline, and nothing falls on the characters or fills a footprint. The zone's shelter still reaches the
    /// frame, for the wet surfaces, the cover and the characters' weather that read it beside the drops: off takes
    /// the drops, not the roofs (M6 Z3: off had taken the roofs too).
    pub fn set_precipitation(&mut self, on: bool) {
        self.precipitation_on = on;
    }

    /// Lays footprints where feet land on ground that takes them (on, the default), or none (`--footprints off`,
    /// M6 V7): off, a frame lists no stamp, the frame before them exactly. Presentation alone either way.
    pub fn set_footprints(&mut self, on: bool) {
        self.footprints.set_on(on);
    }

    /// A foot landing where it prints (M6 V7), for the next frame's footprints: the game hands its footsteps'
    /// contacts here ([`Footfall::on`] makes one of a contact's ground), and the next frame keeps it if it's among
    /// the nearest within reach of the camera. Nothing while footprints are off.
    pub fn offer_footfall(&mut self, footfall: Footfall) {
        self.footprints.offer(footfall);
    }

    /// Lets the last run go as a game's run starts over in the same zone (M6 V7, after M6 Z3's review), whose ground
    /// is the same but whose steps and story aren't. Clears prints, trenches, bent and cut grass, wakes, the carried
    /// light, soaking, frost, breath, and the storm's flashes and thunders on their way. The weather arrives in the
    /// plan laid as a load's does, snapped and its shares re-warmed ([`WeatherSystem::start_over`]), the new run's
    /// flags laying its beat, or none, before that resolve ([`Self::follow_flags`]), so the new run's first frame is a
    /// freshly stood stage's. A zone's look taken or its close clears the prints and lays its plan on its own.
    /// Allocates nothing: the sandbox's restarts reach it inside a fixed step (rule R6).
    pub fn start_run_over(&mut self) {
        self.end_groups();
        self.footprints.clear();
        self.ground_starts_over = true;
        self.wakes.start_over();
        self.dark.carried.on = 0.0;
        self.dark.carried.seconds = None;
        self.soaking.clear();
        self.breathing.clear();
        for bolt in self.bolts.drain(..) {
            self.world_effects.end(bolt);
        }
        self.lightning.forget();
        self.weather_system.start_over();
        self.life_falling_framed = false;
    }

    /// What the footprints' pool came to (M6 V7): prints held, laid and filled back in.
    #[must_use]
    pub fn footprint_stats(&self) -> FootprintStats {
        self.footprints.stats()
    }

    /// Lets the weather wet the characters, dust them with snow and soak them below a waterline, or none
    /// (`--wet-characters off`, M6 W9): off, every character draws dry, the frame before it exactly.
    pub fn set_wet_characters(&mut self, on: bool) {
        self.wet_characters_on = on;
        if !on {
            self.soaking.clear();
        }
    }

    /// Draws lights' beams, or none (`--beams off`, M6 V10, beside `Content::without_beams`): off, the frame carries
    /// no beam.
    pub fn set_beams(&mut self, on: bool) {
        self.beams_on = on;
    }

    /// Lights froxel fog in every frame (`Some(true)`, `--froxels on`), in none (`Some(false)`) or as the zone on
    /// stage says (`None`, the default; M6 V14a, beside `Content::set_froxels`): the frame's
    /// [`FramePacket::froxels`](sapphire_render::FramePacket::froxels), which a tier with them lights.
    pub fn set_froxels(&mut self, froxels: Option<bool>) {
        self.froxels = froxels;
    }

    /// Lights froxel fog with this sun share in place of the zone's (`Some`, `--froxel-sun-share`), or with the
    /// zone's (`None`, the default; 0 in a zone that doesn't opt in), from here on (M6 V14a): the frame's
    /// [`FroxelAir::sun_share`](sapphire_render::FroxelAir::sun_share).
    pub fn set_froxel_sun_share(&mut self, sun_share: Option<f32>) {
        self.froxel_sun_share = sun_share;
    }

    /// Lets the draws after froxel fog's composite look its grid up, or not (M6 V14b, the sandbox's
    /// `--froxel-lookups on|off`, a measurement's switch): [`FroxelAir::lookups_off`](sapphire_render::FroxelAir).
    /// On by default.
    pub fn set_froxel_lookups(&mut self, lookups: bool) {
        self.froxel_lookups = lookups;
    }

    /// The air this scene's frames light in froxels ([`Self::set_froxels`], [`Self::set_froxel_sun_share`]), if they
    /// light it: what the frame's packet carries.
    fn froxel_air(&self) -> Option<FroxelAir> {
        let zone = self.zone_air.froxels;
        self.froxels.unwrap_or(zone.is_some()).then(|| FroxelAir {
            sun_share: self.froxel_sun_share.or(zone.map(|air| air.sun_share)).unwrap_or(0.0),
            lookups_off: !self.froxel_lookups,
        })
    }

    /// Whether this scene's frames light froxel fog: what it declares their pipelines by.
    fn lights_froxels(&self) -> bool {
        self.froxel_air().is_some()
    }

    /// Lets the cold show on the characters, or not (`--cold-characters off`, M6 Y7): off, no character breathes
    /// and the cold gathers no frost on them (snow still dusts them, W9's), the frame before it exactly: what
    /// gathered is cleared, and each character starts again settled in the weather as it is.
    pub fn set_cold_characters(&mut self, on: bool) {
        self.cold_characters_on = on;
        if !on {
            self.soaking.clear();
            self.breathing.clear();
        }
    }

    /// What the characters' breath did as of the last frame's packet (M6 Y7, rule R9): characters breathing and
    /// their puffs playing among the world's effects.
    pub fn breath_stats(&self) -> BreathStats {
        self.breathing.stats()
    }

    /// The switches over what a zone may start among the world's effects (M6 line 51,
    /// [`zone::EffectPipelines::zone_starts`]).
    pub(crate) const fn effects_on(&self) -> zone::EffectsOn {
        zone::EffectsOn {
            world: self.world_effects_on,
            cold_characters: self.cold_characters_on,
            wakes: self.wakes.on,
        }
    }

    /// Whether a character's breath may show in this scene's frames (M6 Y7): the cold characters and the world's
    /// effects are on and the weather may show a cold state ([`WeatherSystem::may_chill`]). What its breathing
    /// steps by; the breath's pipelines are declared by the same test (`zone::EffectPipelines::zone_starts`).
    pub fn may_breathe(&self) -> bool {
        self.cold_characters_on && self.world_effects_on && self.weather_system.may_chill()
    }

    /// Whether rain or snow may fall in this scene's frames (M6 W6): the weather's tool, override or plan (the
    /// zone's, or the stage's) may show a state that lets them, and they're on. What it declares the
    /// precipitation pipeline by; a trip into a zone where they may fall declares it as the zone comes.
    pub fn may_precipitate(&self) -> bool {
        self.precipitation_on && self.weather_system.may_precipitate()
    }

    /// Lays the shipped stateless motes about the camera in the world's own effects, or stops them (M6 N8b, a dev
    /// sandbox's `--stateless on`): the stateless path's measure on a walk whose zone places none. Declared with the
    /// scene's pipelines while on.
    #[doc(hidden)]
    pub fn set_stateless_motes(&mut self, on: bool) {
        self.stateless_motes = on;
        if !on {
            for motes in self.motes.drain(..) {
                self.world_effects.stop(motes);
            }
        }
    }

    /// Stands lamps with beams and camps' embers along the zone's walk (M6 V17, a dev sandbox's `--walk-camps on`),
    /// laid at the next step of a walk: the beams' and the effects' measure where a zone places neither, as in the
    /// nature zone's valley and its mist. Set before the walk starts. The beams' pipeline is the zone's to declare.
    #[doc(hidden)]
    pub fn set_walk_camps(&mut self, on: bool) {
        if self.walk_camps.is_some() != on {
            self.clear_walk_camps();
            self.walk_camps = on.then(zone::WalkCamps::default);
        }
    }

    /// Draws the weather's storm sky, or none (`--storm-sky off`, M6 Y4): off, the frame carries no deck and
    /// declares no storm variant, the sky as it drew before it.
    pub fn set_storm_sky(&mut self, on: bool) {
        self.storm_sky_on = on;
    }

    /// Whether a storm deck may draw in this scene's frames (M6 Y4): the weather's tool, override, cutscene or
    /// plan may show a state with one, and it's on. What it declares the sky's storm variants by.
    pub fn may_storm(&self) -> bool {
        self.storm_sky_on && self.weather_system.may_storm()
    }

    /// Draws the sky's optics, or none (`--sky-optics off`, M6 V11): off, the frame carries no rainbow, halo or
    /// aurora and a full moon, and declares no optics variant, the sky as it drew before them.
    pub fn set_sky_optics(&mut self, on: bool) {
        self.sky_optics_on = on;
    }

    /// Draws the moon in `phase` whatever the day keys (`--moon-phase`, M6 V11), or the day's again with `None`.
    pub fn set_moon_phase(&mut self, phase: Option<MoonPhase>) {
        self.moon_phase = phase;
    }

    /// Whether the sky's optics may draw in this scene's frames (M6 V11), and they're on: a rainbow where its
    /// frames may go wet ([`Self::may_be_wet`]), a halo or an aurora where the weather's tool, override, cutscene
    /// or plan may show a state with one, or a moon that isn't full where the tool keys one, else the day or a
    /// look volume (as [`Self::may_be_wet`] reads them). What it declares the sky's optics variants by.
    pub fn may_show_optics(&self) -> bool {
        let keyed = || {
            let time_of_day = self.time_of_day();
            time_of_day.timeline().keys_a_moon_phase()
                || time_of_day.volumes().any(|(_, volume)| volume.timeline.keys_a_moon_phase())
        };
        let moon = self.moon_phase.map_or_else(keyed, |phase| !phase.is_full());
        self.sky_optics_on
            && !self.plain_sky
            && (self.may_be_wet() || self.weather_system.may_show_halo_or_aurora() || moon)
    }

    /// What this scene and `show` may draw through that no pack's table can say (M3 K1): the post variants of the
    /// screen effects it may push, its effects if it plays any, its sky, its characters' fades if they fade or
    /// dissolve (M5 L11: a dissolve draws through the fades' pipelines), its debug lines if it draws any, its wet
    /// surfaces if its frames may go wet ([`Self::may_be_wet`]), its rain and snow if they may fall
    /// ([`Self::may_precipitate`]), its storm sky if it may storm ([`Self::may_storm`]), its footprints if feet may
    /// print ([`Self::may_print`]), a swimmer's splashes where it draws water (M6 W5), and what the show declares.
    pub fn declared_pipelines(&self, show: &impl SceneShow) -> PipelineInventory {
        #[cfg(feature = "samples")]
        let demo = self.debug_draw_demo.is_some();
        #[cfg(not(feature = "samples"))]
        let demo = false;
        let effect = self.effect.as_ref().map_or((false, false, false, false), EffectPlayer::declares);
        let mut inventory = PipelineInventory {
            post: self.effect_variants(),
            effects: self.vfx.is_some() || self.effect.is_some(),
            effect_meshes: self.vfx.as_deref().is_some_and(VfxPlayer::has_meshes) || effect.0,
            decals: self.vfx.as_deref().is_some_and(VfxPlayer::has_decals) || effect.1,
            distortion: self.vfx.as_deref().is_some_and(VfxPlayer::has_distortion) || effect.2,
            effect_sheets: self.vfx_library_with_sheets().is_some(),
            effect_bands: self.vfx.as_deref().is_some_and(VfxPlayer::has_banded)
                || self.effect.as_ref().is_some_and(EffectPlayer::has_banded),
            effect_mesh_bands: self.vfx.as_deref().is_some_and(VfxPlayer::has_banded_meshes)
                || self.effect.as_ref().is_some_and(EffectPlayer::has_banded_meshes),
            effect_strip_bands: self.vfx.as_deref().is_some_and(VfxPlayer::has_banded_strips)
                || self.effect.as_ref().is_some_and(EffectPlayer::has_banded_strips),
            stateless_effects: self.vfx.as_deref().is_some_and(VfxPlayer::has_stateless)
                || effect.3
                || self.stateless_motes,
            sky: self.sky_material.into_iter().chain(self.zone_air.sky).collect(),
            fades: self.fade != Fade::Off || self.drive.dissolved() > 0.0,
            solid_fades: self.solid_fade != DepthFade::NONE,
            focus: self.focus.is_some_and(|focus| focus.drawn()),
            debug_draw: demo || debug_draw::enabled(),
            color_vision: COLOR_VISION.get().dichromacy().into_iter().collect(),
            wet_surfaces: self.may_be_wet(),
            cover_surfaces: self.may_cover(),
            precipitation: self.may_precipitate(),
            fog_volumes: !self.zone_air.fog_volumes.is_empty(),
            storm_sky: self.may_storm(),
            sky_optics: self.may_show_optics(),
            footprints: self.may_print(),
            froxels: self.lights_froxels(),
            ..PipelineInventory::default()
        };
        // What the zone may start among the world's effects (M6 Z1c, line 51), by the rule a trip declares them by as
        // it comes: its placed effects and motes (M6 N9, V9), the lightning's bolt while the weather may strike (M6
        // W8b), the characters' breath while it may turn cold (M6 Y7) and a swimmer's splashes while the stage draws
        // water to swim in (M6 W5).
        let water = self.wakes.water_drawn && (self.wakes.zone_water || !self.water_twin.bodies().is_empty());
        let system = &self.weather_system;
        let strikes = system.may_strike()
            || self.lightning.pending_strike()
            || self.bolts.iter().any(|&handle| self.world_effects.is_playing(handle));
        let starts = zone::ZoneStarts { strikes, chills: system.may_chill(), water };
        let library = self.world_effects.library();
        zone::EffectPipelines::zone_starts(self.zone_air.effects, starts, self.effects_on(), library)
            .declare(&mut inventory);
        // What the zone's trees shed (M6 G5), while they may.
        if self.world_effects_on && self.shedding_on {
            self.zone_air.sheds.declare(&mut inventory);
        }
        show.declare_pipelines(&mut inventory);
        inventory
    }

    /// Whether this scene's frames may draw wet (M5 L4): a tool's weather if it set one, or else the weather's
    /// shares and states while a plan is live (M6 Y2), the zone's fixed weather then shadowed, or the zone's fixed
    /// weather and the shares with none; or any its day or a volume's look keys (M6 V1). A trip into a zone that
    /// may go wet declares it as the zone comes.
    pub fn may_be_wet(&self) -> bool {
        match self.weather {
            Some(weather) => weather.is_wet(),
            None => {
                let system = &self.weather_system;
                let own = match self.zone_air.weather {
                    Some(zone) if !self.zone_air.shares_lead(system) => zone.is_wet(),
                    _ => system.may_be_wet(),
                };
                let time_of_day = self.time_of_day();
                own || time_of_day.timeline().may_be_wet()
                    || time_of_day.volumes().any(|(_, volume)| volume.timeline.may_be_wet())
            }
        }
    }

    /// Whether this scene's frames may draw footprints (M6 V7): with them on, on a zone whose ground takes a print,
    /// whichever feet land on it. Ground no zone's look names (the stock arena's) takes none.
    pub fn may_print(&self) -> bool {
        self.footprints.on() && self.zone_air.prints
    }

    /// Whether this scene's frames may take a cover (M6 V5): snow, sand or frost by a tool's weather if it set one,
    /// or by the weather's shares, tool, override, cutscene or plan (the zone's, or the stage's), the weather's
    /// own question ([`WeatherSystem::may_cover`]); a zone's fixed weather and a day's keyed weather are wetness and
    /// puddles alone. What it declares the environment's cover surfaces by; a trip into a zone whose plan may cover
    /// declares them as the zone comes.
    pub fn may_cover(&self) -> bool {
        let system = &self.weather_system;
        let tool = self.weather.is_some_and(|weather| weather.is_covered() || weather.ice > 0.0);
        tool || system.may_cover()
    }

    /// Readies `renderer` for what this scene and `show` declare ([`Self::declared_pipelines`]), so none of it
    /// compiles on the frame it first shows. The app calls it whenever it makes a renderer.
    pub fn prewarm(&self, show: &impl SceneShow, renderer: &mut Renderer) {
        renderer.prewarm(&self.declared_pipelines(show));
    }

    /// The frame's darkness (M6 V3, the [`darkness`](crate::darkness) module), after time of day and the fog
    /// volumes are written and before extraction: each zone light's flicker and night over its intensity and lit
    /// circle at the presentation clock, the carried light at the lead's presented hip, on as far as the lead has
    /// stood in the dark the frame draws, and the lifts the frame's dark volumes take, in the packet's `fog_lifts`.
    fn light_the_dark(&mut self, day_night: f32) {
        let world = self.ecs.world_mut();
        let seconds = world.resource::<RenderExtract>().packet().time_seconds;
        let Dark { lit_lights, lit_circles, carried, lift_scratch, lift_candidates } = &mut *self.dark;
        for (lamp, mut lit, mut light) in lit_lights.iter_mut(world) {
            let night = if lamp.is_some() { day_night } else { 1.0 };
            let flicker = lit.flicker;
            lit.share = fog_volumes::flicker(flicker.amplitude, flicker.rate, flicker.seed, seconds);
            light.0.intensity = lit.intensity * night * lit.share;
        }
        // The lead's hip as it's drawn this frame: presentation's, never the simulation's. A turntable's light trails
        // its pose by a frame, since a turntable is posed at the head of `Extract`, after this.
        let hip =
            world.get::<RenderTransform>(self.character).map(|place| place.0.transform_point3(CARRIED_AT));
        // In the dark the frame draws, as the lifts are: none with the volumes or their darkness off, or thinned out.
        let drawn = &world.resource::<RenderExtract>().packet().fog_volumes;
        let inside =
            hip.is_some_and(|hip| fog_volumes::darkness_at(drawn, hip) >= sapphire_zone::CARRIED_DARKNESS);
        let on = carried.step(inside, seconds);
        carried.place(world, hip.unwrap_or(Vec3::ZERO), on);
        // Lifts only where a drawn volume is dark: a frame anywhere else gathers no light (the packet's reset left
        // its `fog_lifts` empty).
        let count = if carried.off { 0 } else { self.fog_volumes.lifts };
        let packet = world.resource::<RenderExtract>().packet();
        if count == 0
            || !packet.fog_volumes.iter().any(|volume| volume.darkness > 0.0 && volume.density > 0.0)
        {
            return;
        }
        let candidates = lift_candidates;
        candidates.clear();
        candidates.extend(lit_circles.iter(world).map(
            |(light, place, (lamp, flicker, circle), priority)| {
                let position = place.0.transform_point3(light.0.position);
                let night = if lamp.is_some() { day_night } else { 1.0 };
                (FogLift { position, radius: lit_radius(light.0.range, circle, flicker, night) }, priority)
            },
        ));
        let mut extract = world.resource_mut::<RenderExtract>();
        let packet = extract.packet_mut();
        let eye = packet.main_view().map_or(Vec3::ZERO, |view| view.camera.position);
        let FramePacket { fog_volumes: drawn, fog_lifts, .. } = packet;
        let lights = candidates.iter().copied();
        fog_volumes::lifts(lights, (drawn, eye, count), (fog_lifts, lift_scratch));
    }

    /// Runs presentation and extraction, then returns this frame's packet, with the main view
    /// drawing into a target of `target_size`. Call it every frame: on frames that draw nothing,
    /// pass `None`; their packets have no view but still carry instance deltas, which the renderer
    /// must see.
    ///
    /// `alpha` means one thing (review WA-3): `alpha` of the way from the previous fixed step to the
    /// latest, for transforms, poses and clocks alike (time of day, cutscenes, screen effects, effects'
    /// particles and trails, `FramePacket::time_seconds`). So an effect stays with the pose it accents,
    /// and shown time never steps back on entering pause or slow motion.
    pub fn frame_packet(
        &mut self,
        alpha: f32,
        target_size: Option<(u32, u32)>,
        show: &mut impl SceneShow,
    ) -> &FramePacket {
        self.aspect = drawable_aspect(target_size).unwrap_or(self.aspect);
        self.ecs.presentation(alpha);
        // The water's marks this frame start at its presented clock (M6 W5), whatever the show marks as it presents.
        let now = self.ecs.world().resource::<WorldClock>().0.presented_ticks(alpha) / f64::from(TICK_HZ);
        self.wakes.begin(now);
        show.present(self, alpha, drawable_aspect(target_size));
        // The worn look's parts on their joints (M6 W19b), once the show has placed the character, as a fight's
        // blade follows its hand in the show's present.
        for (_, item) in &self.worn_parts.0 {
            held::place(self.ecs.world_mut(), self.finished.as_ref(), self.character, self.figure, item);
        }
        // The stage's own character wading, if the show didn't follow it (M6 H6b): the zone stage's.
        self.follow_own_wader();
        // The zone's floaters on the twin (M6 H5), on the shaders' clock (`FramePacket::time_seconds`, below), the
        // tier's nearest the eye riding, before the twin's evaluations are taken, so this frame's count holds theirs.
        // Their collision steps count the presented ticks themselves (M6 H5b), never the hourly-wrapped seconds.
        let world = self.ecs.world();
        let ticks = world.resource::<WorldClock>().0.presented_ticks(alpha);
        let eye = world.resource::<OrbitCamera>().eye();
        self.floaters.pose(self.ecs.world_mut(), (&self.water_twin, &self.ground), eye, ticks);
        // What the water twin answered since the last packet: this frame's animation and presentation (M6 H1a).
        let bodies = self.water_twin.bodies().len() as u32;
        self.water_stats = WaterTwinStats { bodies, evaluations: self.water_twin.take_evaluations() };
        let (sky_material, cloud_cover, plain_sky) = (self.sky_material, self.cloud_cover, self.plain_sky);
        let (fog, weather, sea, still_water, frost) =
            (self.fog, self.weather, self.sea, self.still_water, self.frost);
        let water_twin = &self.water_twin;
        let water_floor = GroundFloor(&self.ground);
        let wakes = &mut self.wakes;
        let (plain_post, sharpening, wind) = (self.plain_post, self.sharpening, self.wind);
        let (focus, shafts) = (self.focus, self.shafts);
        let (foliage_fade, solid_fade) = (self.foliage_fade, self.solid_fade);
        let (probe_hours, reflection_hours) = (&self.probe_hours, &self.reflection_hours);
        let (zone_air, zone_origin) = (&self.zone_air, self.zone.as_ref().map_or(0.0, |zone| -zone.stand.y));
        let zone_stand = self.zone.as_ref().map_or(Vec3::ZERO, |zone| zone.stand);
        let wind_volumes = &mut self.wind_volumes;
        let (placed_fog, fog_count) = (&self.zone_air.fog_volumes, &mut self.fog_volumes);
        let dark_off = self.dark.carried.off;
        let vfx = &mut self.vfx;
        let effect = &self.effect;
        let world_effects = self.world_effects_on.then_some(&mut *self.world_effects);
        let life_falling = &mut self.life_falling;
        let life_falling_framed = &mut self.life_falling_framed;
        let shedding = &mut *self.shedding;
        let (caustics_on, sways) = (self.caustics_on, self.sways);
        let precipitation_on = self.precipitation_on;
        let storm_sky_on = self.storm_sky_on;
        let (sky_optics_on, moon_phase) = (self.sky_optics_on && !plain_sky, self.moon_phase);
        let shelter = self.shelter.map().cloned();
        let water_heights = &mut self.water_heights;
        // What falls on the characters (M6 W9), and what fills the footprints back in (M6 V7): the layers drawn,
        // none with them off; and the air's temperature, none with the cold characters off (M6 Y7).
        let mut falling = soaking::Falling::default();
        let mut temperature = None;
        let cold_characters_on = self.cold_characters_on;
        let mut fills = footprints::Fills::default();
        let view_cut = &mut self.view_cut;
        let ground_starts_over = &mut self.ground_starts_over;
        let weather_system = &mut self.weather_system;
        let weather_audio = &mut self.weather_audio;
        let lightning = &mut self.lightning;
        let ambience_air = &mut self.ambience_air;
        if let Some(aspect) = drawable_aspect(target_size) {
            self.view_aspect = aspect;
        }
        {
            let (mut extract, camera, clock, mut time_of_day, mut effects) = self
                .frame_start
                .get_mut(self.ecs.world_mut())
                .expect("the scene inserts what a frame starts from");
            let packet = extract.begin();
            // Every field, by who fills it. With no `..`, one added to the packet doesn't compile until it's said
            // here who does, instead of drawing what the reset left in it.
            let FramePacket {
                // The world's entities, as extraction finds them.
                frame: _,
                instances: _,
                skinned: _,
                palettes: _,
                morph_weights: _,
                lights: _,
                priority_lights: _,
                beams: _,
                // The camera, the clock and the character's own.
                views: _,
                time_seconds: _,
                characters: _,
                stamps: _,
                // The day, and a zone's air over it.
                sun: _,
                sky: _,
                celestial: _,
                sky_layers: _,
                sky_material: _,
                ambient: _,
                probe_keys: _,
                reflection_keys: _,
                fog: _,
                fog_volumes: _,
                fog_lifts: _,
                froxels: _,
                shadow_tint: _,
                character_light: _,
                day_night: _,
                emission_scale: _,
                post: _,
                // The weather, the wind and the water.
                weather: _,
                frost: _,
                precipitation: _,
                storm: _,
                sky_optics: _,
                wind: _,
                sea: _,
                still_water: _,
                underwater: _,
                ring_events: _,
                // Effects, and what the show draws over the world.
                vfx: _,
                debug: _,
                ui: _,
                insets: _,
                inset_instances: _,
                // What the frame says of itself.
                hold_scene: _,
                ground_starts_over: _,
            } = &*packet;
            // A wrapping stateless emitter's box follows the eye (M6 N8b): its motes are always about the camera. And
            // each effect's level by its distance is measured from it (M6 N10).
            let eye = camera.eye();
            // What sheds is by it too, and which way it looks (M6 G5).
            shedding.set_view(Some(eye), camera.forward());
            if let Some(effect) = effect {
                effect.copy_into(&mut packet.vfx);
            } else if let Some(vfx) = vfx {
                vfx.set_eye(eye);
                vfx.write(&mut packet.vfx, alpha);
            }
            show.write_effects(&mut packet.vfx, alpha);
            if let Some(aspect) = drawable_aspect(target_size) {
                let cut = std::mem::take(view_cut);
                packet.views.push(ViewData {
                    cut,
                    foliage_fade,
                    solid_fade,
                    feet: camera.feet(),
                    ..ViewData::new(camera.camera_data(aspect))
                });
            }
            packet.ground_starts_over = std::mem::take(ground_starts_over);
            let probe = camera.eye();
            // Interpolated like everything else drawn this frame.
            packet.time_seconds = clock.0.presented_ticks(alpha) / f64::from(TICK_HZ);
            // The weather's state (M6 W8a), chosen on the same clocks, its regions in the zone's space, and
            // laid into time of day's look over the day and under its volumes.
            let weather_clock = WeatherClock::of(&time_of_day, packet.time_seconds, alpha);
            let shot_weather = time_of_day.cutscene_weather(alpha);
            let weather_frame = *weather_system.resolve(weather_clock, probe + zone_stand, shot_weather);
            // What falls, by kind, for the ambience's next step to shun (M6 V9).
            *life_falling = falling_by_kind(&weather_frame.precipitation);
            *life_falling_framed = true;
            weather_system.write(&mut time_of_day);
            // Clip only the strikes contributed by a region, even across a transition.
            let view = LightningView {
                seconds: packet.time_seconds,
                per_minute: weather_frame.lightning,
                seed: weather_system.plan().map_or(0, |plan| u64::from(plan.schedule().seed())),
                camera: probe,
                looking: camera.listener().forward,
            };
            lightning.update_by(view, |draw, place| {
                weather_system
                    .lightning_region(draw)
                    .is_none_or(|region| region.shape.distance(place + zone_stand) <= 0.0)
            });
            time_of_day.set_lightning_flash(lightning.flash());
            // The shares stand for the day's keyed weather while the zone's plan (or the stage's) is live.
            let shares_lead = zone_air.shares_lead(weather_system);
            time_of_day.set_weather_shares(shares_lead);
            let today = time_of_day.resolve(probe, alpha);
            today.write(packet);
            let keyed_weather = today.look.weather;
            // The probe grid's bounce keys for the hour (M1 W5): none without a grid.
            packet.probe_keys = time_of_day.probe_keys(probe_hours);
            // And the reflection probes' keys, by the same blend (M5 L3): none without probes.
            packet.reflection_keys = time_of_day.probe_keys(reflection_hours);
            packet.post.filter_strength = crate::cvars::filter_strength();
            packet.post.sharpening = sharpening.unwrap_or_else(crate::cvars::sharpening);
            // A zone's weather, fog and sky (M5 M6): what names none of them leaves the stage's. With a weather
            // plan live, the weather's accumulated shares lie over the day's keyed weather and the zone's fixed
            // weather, the volumes' and a cutscene's over them (M6 Y2); with none, the zone's fixed weather over
            // the shares and the day's keyed weather over both (M5 L4). A tool's lies over all.
            let shares = (weather_system.shares(), shares_lead);
            zone_air.write(packet, sky_material, zone_origin, keyed_weather, shares);
            if let Some(weather) = weather {
                packet.weather = weather;
            }
            // The frost the cover draws (M6 V5): the weather's keyed frost, or the ice its shares (or a tool's) lay,
            // whichever is more; ice draws as frost's rime until it has a glaze of its own. A tool's frost in place
            // of both (`--weather dry`'s 0) over all; a tool's shares (and the weather pane's) keep the keyed frost.
            packet.frost = frost.unwrap_or_else(|| weather_frame.environment.frost.max(packet.weather.ice));
            // What the zone's ambience hears of the day (M6 U7): the hour, the ground's wetness as drawn, the clock.
            *ambience_air = (time_of_day.clock().hours(alpha), packet.weather.wetness, packet.time_seconds);
            if let Some(cover) = cloud_cover {
                packet.sky_layers.clouds.coverage = cover;
                packet.sky_layers.clouds.cirrus = cover;
            }
            if plain_sky {
                packet.sky_layers = SkyLayers::default();
            }
            // The zone's fog volumes (M6 V2): the tier's nearest, the weather's fog density in each.
            let taken = if fog { fog_count.count() } else { 0 };
            let (out, scratch) = (&mut packet.fog_volumes, &mut fog_count.scratch);
            fog_volumes::choose(
                placed_fog,
                probe,
                taken,
                weather_frame.environment.fog_density,
                (out, scratch),
            );
            // Darkness off draws every volume as if it had none (M6 V3).
            if dark_off {
                packet.fog_volumes.iter_mut().for_each(|volume| volume.darkness = 0.0);
            }
            if !fog {
                packet.fog = Fog::default();
            }
            if plain_post {
                packet.post = packet.post.plain();
            }
            // The sea's share the water's waves are drawn at (M6 H1a): the tool's, or the weather's. The twin
            // follows it for the next frame's samples, which come before the next packet's weather resolves.
            packet.sea = sea.unwrap_or(weather_frame.sea);
            packet.still_water = still_water;
            water_twin.follow(packet.sea, water_twin.limit(), water_twin.sea_limit());
            // The water the camera is in (M6 W4): the twin's surface over the eye's column at this share, on the
            // shaders' clock, in the world, with the floor of the ground the stage stands on (after M6 Z3's review).
            let seconds = shader_time(packet.time_seconds);
            packet.underwater =
                water_twin.under(eye + zone_stand, seconds, water_floor).map(|under| Underwater {
                    surface_y: under.surface_y - zone_stand.y,
                    tint: under.look.tint,
                    density: under.look.density,
                    frozen: under.frozen,
                });
            // The rings on the water (M6 W5): the live ones, the tier's that show most.
            wakes.write(eye, &mut packet.ring_events);
            packet.wind = WindField::new(wind);
            // The weather's wind over the zone's, before its volumes over both.
            weather_frame.wind_over(&mut packet.wind);
            let wind_cap = wind_volumes.cap;
            packet.wind.choose(wind_volumes.around(probe), probe, wind_cap);
            // The world's own effects after combat's, each culled by its own bounds, and then what the show's
            // settings take out of both (M6 N9). They all drift in the field's wind at the eye, the one wind (M6
            // V9): the ambient motes and the placed effects alike.
            if let Some(world_effects) = world_effects {
                let velocity = packet.wind.sample(eye, packet.time_seconds);
                world_effects.set_wind(sapphire_vfx::WindSample { velocity });
                world_effects.set_wrap_center(eye);
                world_effects.set_eye(Some(eye));
                world_effects.append_frame(&mut packet.vfx, alpha);
            }
            // Under water the picture wobbles (M6 H4), by the eye's depth under the surface: a bend among the effects,
            // which the settings just below scale or take out, or the drawn camera's sway. Not under ice (M6 Z3),
            // which no caustics light.
            if let Some(under) = packet.underwater.filter(|under| caustics_on && !under.frozen)
                && let Some(view) = packet.views.first_mut()
            {
                let share = under_water::share(under.surface_y, view.camera.position.y);
                if sways {
                    under_water::sway(&mut view.camera, share * show.camera_motion(), packet.time_seconds);
                } else {
                    packet.vfx.distortions.extend(under_water::bend(
                        &view.camera,
                        share,
                        packet.time_seconds,
                    ));
                }
            }
            show.filter_effects(&mut packet.vfx);
            // What the audio hears of the weather (M6 Y3): the states' keys and the air at the listener, from the
            // field everything else reads this frame.
            *weather_audio =
                weather_frame.audio.with_air(&packet.wind, camera.listener().position, packet.time_seconds);
            // The storm's sky (M6 Y4): the weather's deck drifting with the wind, its cells by the zone's seed and
            // the hour, lit by the strikes still flashing; none with it off.
            if storm_sky_on {
                let seed = weather_system.plan().map_or(0, |plan| u64::from(plan.schedule().seed()));
                let wind = packet.wind.global.direction * packet.wind.global.strength;
                let hours = time_of_day.clock().hours(alpha);
                packet.storm = StormSky::new(weather_frame.deck, seed, hours, wind);
                packet.storm.light(probe, lightning.flashes());
            }
            // The sky's optics (M6 V11): a rainbow where the streets the frame draws are wet under a low sun that
            // the clouds and the deck let through, the weather's halo and aurora, and the tool's moon phase over the
            // day's; none, and a full moon, with them off.
            if sky_optics_on {
                if let Some(phase) = moon_phase {
                    packet.sky_layers.moon_phase = phase;
                }
                let toward_sun = -packet.celestial.sun.direction;
                let cover = packet.sky_layers.clouds.coverage.max(packet.storm.deck.cover);
                let rainbow = weather_system.rainbow(packet.weather, toward_sun, cover);
                packet.sky_optics = SkyOptics::new(rainbow, weather_frame.environment, toward_sun);
            } else {
                packet.sky_layers.moon_phase = MoonPhase::FULL;
            }
            // The shelter about the eye (M6 W6), whatever falls: the wet surfaces (W7), the cover (V5), foliage's
            // snow (G4) and water's rings (H6) read it too (M6 Z3: it had gone with the drops).
            packet.precipitation.shelter = shelter;
            // What falls (M6 W6): the weather's layers as resolved, and how much the rain rings puddles (M6 W7),
            // none with them off.
            if precipitation_on {
                packet.precipitation.layers = weather_frame.precipitation;
                packet.precipitation.rings = weather_frame.environment.rings;
                // And the water's rest surface about the eye, where drops end (M6 H6b): none where the stage draws
                // no water or nothing falls.
                let falls = weather_frame.precipitation.iter().flatten().any(|layer| layer.density > 0.0);
                if wakes.water_drawn && falls {
                    water_heights.follow(water_twin, eye, zone_stand);
                } else {
                    water_heights.clear();
                }
                packet.precipitation.water = water_heights.map().cloned();
                falling = soaking::Falling::of(&weather_frame.precipitation, weather_frame.temperature);
                fills = footprints::Fills::of(&weather_frame.precipitation, weather_frame.temperature);
            }
            if cold_characters_on {
                temperature = weather_frame.temperature;
            }
            // The effects gameplay pushed, over whatever post's look is (M1 P3).
            packet.post.effects = effects.resolve(alpha);
            show.adjust_post(&mut packet.post);
            if let Some(focus) = focus {
                packet.post.focus = focus;
            }
            if let Some(shafts) = shafts {
                packet.post.shafts = shafts;
            }
        }
        self.spawn_bolts();
        // Lamps by night, before extraction writes the lights.
        let day_night = self.ecs.world().resource::<TimeOfDay>().frame().look.day_night;
        for (lamp, mut light) in self.lamps.iter_mut(self.ecs.world_mut()) {
            light.0.intensity = lamp.intensity * day_night;
        }
        self.light_the_dark(day_night);
        self.follow_showcases();
        self.ecs.extract();
        let scene_figure = self.figure;
        let (fade, drive, close_up) = (self.fade, self.drive, self.close_up);
        let (character_lods, scene_character) = (self.character_lods, self.character);
        // Whether the zone's ground takes prints (M6 V7), read before the frame's borrows.
        let printing = self.may_print();
        let froxel_air = self.froxel_air();
        // The weather on the characters (M6 W9), stepped on the world's clock about the shelter the frame's
        // rain stops at.
        let soaking = self.wet_characters_on.then_some(&mut self.soaking);
        let footprints = &mut self.footprints;
        let shelter = self.shelter.map();
        // Their breath in the cold (M6 Y7), among the world's own effects while they play, the tier's nearest.
        // In warmer air nobody is listed or stepped, and a breath comes back staggered as it started.
        let breathes = self.world_effects_on && temperature.is_some_and(Temperature::is_cold);
        if !breathes {
            self.breathing.clear();
        }
        let breathing =
            breathes.then_some((&mut self.breathing, &mut self.world_effects, breathers(self.tier)));
        #[cfg(feature = "samples")]
        let face_layout = self.face_layout;
        let (mut extract, time_of_day, rigs, characters, heads) = self
            .frame_characters
            .get_mut(self.ecs.world_mut())
            .expect("the scene inserts what a frame lists its characters from");
        #[cfg(not(feature = "samples"))]
        let () = heads;
        let packet = extract.packet_mut();
        // Lights' beams (M6 V10), none with them off.
        if !self.beams_on {
            packet.beams.clear();
        }
        // Floaters cast into the fresh cascades alone (M6 H5), so their riding never draws a cached one again.
        self.floaters.cast_near(&mut packet.instances.reaches);
        // Froxel fog (M6 V14a), as the zone on stage or the stage says.
        packet.froxels = froxel_air;
        // The rigs are resolved for the camera; without one nothing draws.
        if let Some(camera) = packet.main_view().map(|view| view.camera) {
            let frame = time_of_day.frame();
            let listed = packet.characters.len();
            let mut soaking = soaking;
            if let Some(soaking) = soaking.as_deref_mut() {
                soaking.begin(packet.time_seconds);
            }
            let mut breathing = breathing;
            if let Some((breathing, ..)) = breathing.as_mut() {
                breathing.begin(packet.time_seconds);
            }
            for (entity, character, transform, key, figure, near, ambient, levels, graph, breathless) in
                &characters
            {
                let figure = figure.copied().unwrap_or(scene_figure);
                let head = transform.0.transform_point3(character.head);
                let mut lighting = frame.character_lighting(rigs.rig(character.rig), &camera, head);
                // A rim rig figure's key light turns to its angles around it, or for a folded
                // key, as far as its rig's limits let it (M1 C8).
                if let Some(key) = key {
                    let direction = -key.toward(camera.position, head);
                    lighting.key.direction = if key.folded {
                        rigs.rig(character.rig).key.direction(direction, &camera, head)
                    } else {
                        direction
                    };
                }
                // The head turns with the model, and by the figure's held pose.
                let pose = HeadBasis {
                    forward: transform.0.transform_vector3(figure.face * Vec3::Z),
                    up: transform.0.transform_vector3(figure.face * Vec3::Y),
                };
                let face = CharacterFace { head: pose, expression: figure.expression };
                // What it stands on presses its snow and lays its grass down: a character no graph poses never
                // leaves its floor but by its pose.
                let grounded = graph.is_none_or(GraphDriver::grounded);
                let body = CharacterBody::capsule(
                    figure.feet + Vec3::new(0.0, figure.body_radius, 0.0),
                    figure.head,
                    figure.body_radius,
                )
                .with_footing(if grounded { Footing::On(figure.floor) } else { Footing::Air })
                .transformed(transform.0);
                // A zone's crowd casts its capsule alone and takes no other character's shadow (M5 C10).
                let body = if ambient.is_some() { body.with_role(ShadowRole::Ambient) } else { body };
                // Who may draw coarser (M5 D5): resolved here, never guessed by the renderer.
                let detail = match character_lods {
                    CharacterLods::Off => CharacterDetail::Whole,
                    CharacterLods::Hero if entity == scene_character && !close_up => CharacterDetail::ByError,
                    CharacterLods::On | CharacterLods::Hero => {
                        CharacterLevels::resolve(levels, ambient.is_some(), close_up)
                    }
                };
                let body = body.with_detail(detail);
                let opacity = fade.opacity(camera.position, &body, near);
                // Its face's expressions' material binds over the scene's drive (M6 A21), and the weather on it
                // (M6 W9).
                let feet = transform.0.transform_point3(figure.feet);
                let weather = match soaking.as_deref_mut() {
                    Some(soaking) => {
                        let air = (falling, temperature);
                        soaking.weather(entity, (head, feet), air, shelter.map(|map| &**map), zone_stand)
                    }
                    None => drive.weather,
                };
                // Its breath, from the middle of its head as its figure poses it, unless it has faded out, is
                // something held (a blade's figure stands at its holder's head), has fallen in a fight or is of a
                // kind that never breathes (M6 Y9); its root's speed read on its own clock where a fight keeps one.
                let owner = graph.and_then(GraphDriver::owner);
                if let Some((breathing, ..)) = breathing.as_mut()
                    && !breathless
                    && opacity > 0.0
                    && !matches!(near, Some(NearFade::With(_)))
                    && !owner.is_some_and(|(_, defeated)| defeated)
                {
                    let middle = transform.0.transform_point3(figure.head);
                    let root = transform.0.w_axis.truncate();
                    let clock = owner.map(|(ticks, _)| ticks / f64::from(TICK_HZ));
                    breathing.list(entity, (middle, pose.forward, pose.up), (root, clock), camera.position);
                }
                let drive = MaterialDrive { binds: figure.binds, weather, ..drive };
                packet.characters.push(CharacterInstance {
                    id: extract::instance_id(entity),
                    lighting,
                    face,
                    body,
                    opacity,
                    drive,
                });
            }
            if let Some(soaking) = soaking {
                soaking.end();
            }
            // The footprints (M6 V7): what feet laid since the last frame, nearest the camera first, and each print
            // older, filled by what falls about the shelter the frame's rain stops at.
            // Listed only while the zone on stage declares them: a walk stepped on past its zone's close lays prints
            // still, over no ground, and none of them draws undeclared.
            if footprints.on() {
                let shelter = shelter.map(|map| &**map);
                let listed = packet.stamps.len();
                footprints.frame(packet.time_seconds, camera.position, fills, shelter, &mut packet.stamps);
                if !printing {
                    packet.stamps.truncate(listed);
                }
            }
            if let Some((breathing, effects, most)) = breathing {
                breathing.end(effects, temperature, most);
            }
            // What fades with its holder takes the holder's opacity, once every holder's is known: the
            // query lists them in the same order again, so nothing is gathered.
            if matches!(fade, Fade::Proximity(_)) {
                let listed = listed..packet.characters.len();
                for (at, (.., near, _, _, _, _)) in listed.clone().zip(&characters) {
                    let Some(&NearFade::With(holder)) = near else { continue };
                    let holder = extract::instance_id(holder);
                    let held = packet.characters[listed.clone()].iter().find(|listed| listed.id == holder);
                    if let Some(opacity) = held.map(|holder| holder.opacity) {
                        packet.characters[at].opacity = opacity;
                    }
                }
            }
            // The face rig's heads, in the default preset turned to each head's angles, or by its
            // GI alone in the GI layouts.
            #[cfg(feature = "samples")]
            let preset = rigs.rig(LightRigId::DEFAULT);
            #[cfg(feature = "samples")]
            for (entity, rig, transform) in &heads {
                let center = transform.0.transform_point3(Vec3::ZERO);
                let lighting = frame.character_lighting(preset, &camera, center);
                let (lighting, face) = faces::character(face_layout, rig, transform.0, lighting);
                let body = CharacterBody::capsule(center, center, HEAD_BODY_RADIUS);
                packet.characters.push(CharacterInstance {
                    id: extract::instance_id(entity),
                    lighting,
                    face,
                    body,
                    opacity: 1.0,
                    drive: MaterialDrive::NONE,
                });
            }
        }
        if let Some(size) = target_size {
            let soft_backdrop = self.soft_backdrop;
            let mut extract = self.ecs.world_mut().resource_mut::<RenderExtract>();
            let packet = extract.packet_mut();
            show.draw_interface(size, &mut packet.ui);
            // Whether the scene is held under it (M6 F7): the renderer decides whether it can be.
            packet.hold_scene = show.holds_scene();
            // The insets it drew, each from its own camera, after the characters they show are listed.
            let (mut extract, rigs, showcases, stands) = self
                .frame_insets
                .get_mut(self.ecs.world_mut())
                .expect("the scene inserts what insets shoot from");
            let packet = extract.packet_mut();
            show.inset_shots(&mut |shot| shoot_inset(packet, &rigs, &showcases, &shot));
            if let Some(blur) = soft_backdrop {
                packet.insets.iter_mut().for_each(|view| view.soft_backdrop = blur);
            }
            if let Some(shot) = show.cutin_shot() {
                shoot_cutin(packet, &rigs, &stands, &shot);
            }
        }
        // Debug draws, from every thread (M2 T1). Timed ones run on the world clock, which pausing
        // and single-stepping the world holds, so what they mark stays to be looked at.
        profiling::scope!("debug draw");
        #[cfg(feature = "samples")]
        if let Some(demo) = self.debug_draw_demo {
            demo.draw_in_frame();
        }
        show.draw_debug(self);
        #[cfg(feature = "dev")]
        crate::hold_views::draw(self);
        let now = self.ecs.world().resource::<WorldClock>().0.now().as_secs_f64();
        let mut extract = self.ecs.world_mut().resource_mut::<RenderExtract>();
        self.debug_draw.collect(now, &mut extract.packet_mut().debug);
        self.ecs.world().resource::<RenderExtract>().packet()
    }

    /// Makes the next packet add every instance again, changed or not, for a renderer that
    /// starts empty (after GPU device loss).
    pub fn resend_instances(&mut self) {
        self.ecs.world_mut().resource_mut::<RenderExtract>().resend_all();
    }

    /// Ends the frame (the ECS `Cleanup` schedule). Call once per frame, after rendering.
    pub fn end_frame(&mut self) {
        self.ecs.cleanup();
    }

    pub fn camera(&self) -> &OrbitCamera {
        self.ecs.world().resource()
    }

    pub fn camera_mut(&mut self) -> Mut<'_, OrbitCamera> {
        self.ecs.world_mut().resource_mut()
    }

    /// What the audio hears of the weather in the last frame written (M6 Y3): its states' keyed
    /// precipitation, wind and thunder, and the air's speed and gust at the listener, from the frame's wind
    /// field. It rides on [`Self::sound`] for the zone's ambience (U7).
    pub fn weather_audio(&self) -> WeatherAudio {
        self.weather_audio
    }

    /// What the audio system hears of the scene this frame (M2 E1): the camera, the world's clock,
    /// where the character stands and whether hitstop holds it, the weather's audio (M6 Y3), and the zone's
    /// ambience with the hour, wetness and clock it plays by (M6 U7).
    pub fn sound(&self) -> SceneSound {
        let world = self.ecs.world();
        let place = world.get::<RenderTransform>(self.character);
        SceneSound {
            listener: world.resource::<OrbitCamera>().listener(),
            world_time_scale: world.resource::<WorldClock>().0.effective_scale(),
            character: place.map_or(Vec3::ZERO, |place| place.0.w_axis.truncate()),
            hitstop: world
                .get::<EntityClock>(self.character)
                .is_some_and(|clock| clock.0.hitstop_ticks() > 0),
            tier: self.tier,
            rooms: self.zone.as_ref().map(|_| Arc::clone(&self.zone_air.rooms)),
            rooms_origin: self.zone.as_ref().map_or(Vec3::ZERO, |zone| -zone.stand),
            weather: self.weather_audio,
            ambience: (self.zone.as_ref())
                .filter(|_| !self.zone_air.sounds.is_empty())
                .map(|_| Arc::clone(&self.zone_air.sounds)),
            hour: self.ambience_air.0,
            wetness: self.ambience_air.1,
            seconds: self.ambience_air.2,
            thunders: {
                let mut thunders: [Option<Thunder>; sapphire_world::weather::lightning::MAX_THUNDERS] =
                    Default::default();
                for (slot, thunder) in thunders.iter_mut().zip(self.lightning.thunders()) {
                    *slot = Some(thunder);
                }
                thunders
            },
        }
    }

    /// The cues the zone on stage's ambience names (M6 U7) and those of the zones coming ([`Self::coming_sounds`],
    /// line 51), and the weather's thunder while its weather, or a zone coming's, may strike (M6 W8b, Z3;
    /// [`Self::may_thunder`]), sorted, without repeats: what an app's
    /// [`ShowSounds::ambience`](crate::audio::ShowSounds::ambience) loads for it. Empty with no zone, none coming
    /// with a sound and no lightning.
    pub fn ambience_cues(&self) -> Vec<sapphire_assets::AssetId> {
        let sounds = self.zone.as_ref().map(|_| self.zone_air.sounds.as_ref());
        let coming = self.coming_sounds().map(Arc::as_ref);
        crate::audio::ambience_cues(sounds.into_iter().chain(coming), self.may_thunder())
    }

    /// The world clock, for lifecycle pauses and time controls.
    pub fn world_clock_mut(&mut self) -> Mut<'_, WorldClock> {
        self.ecs.world_mut().resource_mut()
    }

    #[cfg(feature = "dev")]
    pub fn world_clock(&self) -> &sapphire_time::ScaledClock {
        &self.ecs.world().resource::<WorldClock>().0
    }

    pub fn time_of_day(&self) -> &TimeOfDay {
        self.ecs.world().resource()
    }

    /// The characters of the last packet, with their resolved light rigs.
    #[cfg(feature = "dev")]
    pub fn characters(&self) -> &[CharacterInstance] {
        &self.ecs.world().resource::<RenderExtract>().packet().characters
    }

    /// This frame's packet, for what the overlay shows of it.
    pub fn packet(&self) -> &FramePacket {
        self.ecs.world().resource::<RenderExtract>().packet()
    }

    pub fn time_of_day_mut(&mut self) -> Mut<'_, TimeOfDay> {
        self.ecs.world_mut().resource_mut()
    }

    /// The day time of day runs on: the look-dev stage's own once the stage is built (it sets
    /// the timeline with the town, [`Scene::spawn_look_dev`]), the default day otherwise.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn day(&self) -> Day {
        if self.town_stand.is_some() { Day::LookDev } else { Day::Default }
    }

    /// Replaces the day's timeline with `timeline`, read from `origin` (a path or a file name),
    /// if `origin` is the selected document. Only a custom town day may be partial, as at startup.
    /// Returns the day it replaced. Hot reload and live link both
    /// come through here. While a zone's own day is live, the stage's waits for a zone that names
    /// none (Z3 review F5); a save of the zone's own day reaches the stage as the zone recooks
    /// ([`Scene::follow_content`]).
    #[cfg(any(test, feature = "dev"))]
    pub fn replace_day(&mut self, origin: &str, timeline: tod::TodTimeline) -> Result<Day, String> {
        let day = self.day();
        let name = std::path::Path::new(origin).file_name().and_then(std::ffi::OsStr::to_str);
        let custom = self.town_day_source.as_deref().filter(|_| day == Day::LookDev);
        let expected = custom.unwrap_or(day.file_name());
        if name != Some(expected) {
            return Err(format!(
                "the scene runs on the {} ({expected}), which only that file replaces",
                day.name()
            ));
        }
        if custom.is_some() {
            if timeline.is_complete() {
                self.take_stage_day(timeline)?;
                self.replace_town_overlay(None);
            } else {
                self.take_stage_day(lookdev::day())?;
                self.replace_town_overlay(Some(timeline));
            }
        } else {
            self.take_stage_day(timeline)?;
        }
        Ok(day)
    }

    /// Gives every light rig preset a camera rim (`--camera-rim`, M1 C8) taking `share` of the
    /// rim's gating, from the presets' own direction (behind the character on the camera's right,
    /// and above, unless a preset says otherwise), whatever the weather: the share a preset takes under a lid of
    /// cloud (`LightRigRim::sky`, M6 W24) is `share` too, so 0 draws no camera rim in a storm either.
    pub fn set_camera_rim(&mut self, share: f32) -> Result<(), String> {
        let library = self.ecs.world().resource::<LightRigs>();
        let rigs = library
            .names()
            .map(|name| {
                let rig = library.rig(library.find(name).expect("a listed preset"));
                let camera_rim = LightRigRim { share, sky: share, ..rig.camera_rim };
                NamedLightRig { name: name.to_owned(), rig: LightRig { camera_rim, ..*rig } }
            })
            .collect();
        let library = LightRigLibrary::new(rigs).map_err(|error| error.to_string())?;
        self.ecs.world_mut().insert_resource(LightRigs(library));
        Ok(())
    }

    /// Keys characters' shadow sides to keep `shade`'s hue by its share (`--shade-hue`, M1 C8):
    /// sets it in every key of the day the scene runs on.
    pub fn set_shade_hue(&mut self, shade: tod::CharacterShadeKey) -> Result<(), String> {
        let keys = self.time_of_day().timeline().keys().iter();
        let keys = keys.map(|key| tod::TodKey { character_shade: Some(shade), ..key.clone() }).collect();
        let timeline = tod::TodTimeline::new(keys).map_err(|error| error.to_string())?;
        self.time_of_day_mut().set_timeline(timeline).map_err(|error| error.to_string())
    }

    /// Sets the mesh the character draws: at startup, again after GPU device loss, and for another look (M6 W19).
    pub fn set_character_mesh(&mut self, mesh: MeshHandle) {
        self.ecs.world_mut().entity_mut(self.character).insert(RenderMesh(mesh));
    }

    /// Sets the mesh the skinned stalk draws (the scene has one with `--skinned`): at startup,
    /// and again after GPU device loss.
    pub fn set_stalk_mesh(&mut self, mesh: MeshHandle) {
        debug_assert!(self.stalk.is_some(), "the scene was made without the skinned stalk");
        if let Some(stalk) = self.stalk {
            self.ecs.world_mut().entity_mut(stalk).insert(RenderMesh(mesh));
        }
    }
}

/// Pushes inset `shot`'s view, naming the showcases standing in it, and lights them for its camera by its
/// own rig and light, not the hour's. A second shot of one inset is the first's.
fn shoot_inset(
    packet: &mut FramePacket,
    rigs: &LightRigLibrary,
    showcases: &Query<'_, '_, (Entity, &Showcased, &CharacterLightRig, &RenderTransform)>,
    shot: &InsetShot<'_>,
) {
    if packet.insets.iter().any(|view| view.inset == shot.inset) {
        return;
    }
    let camera = showcase::camera(shot, showcase::stand(shot.inset));
    let rig = rigs.rig(rigs.find(&shot.setup.rig).unwrap_or(LightRigId::DEFAULT));
    let (key, light) = showcase::lights(shot.setup);
    let standing = || showcases.iter().filter(|(_, showcased, ..)| showcased.inset == shot.inset);
    for (entity, _, character, transform) in standing() {
        let id = extract::instance_id(entity);
        let head = transform.0.transform_point3(character.head);
        if let Some(listed) = packet.characters.iter_mut().find(|listed| listed.id == id) {
            listed.lighting = rig.resolve(&key, &light, &camera, head);
            listed.opacity = 1.0;
        }
    }
    let ids = standing().map(|(entity, ..)| extract::instance_id(entity));
    packet.push_inset(showcase::view(shot, camera), ids);
}

/// Pushes the cut-in `shot`'s view, naming its stand, and lights the stand for its camera by the cut-in's own rig
/// and light (M5 L10). Without a stand, nothing.
fn shoot_cutin(
    packet: &mut FramePacket,
    rigs: &LightRigLibrary,
    stands: &Query<'_, '_, (Entity, &CutInStand, &CharacterLightRig)>,
    shot: &CutInShot<'_>,
) {
    let Some((entity, stand, character)) = stands.iter().next() else { return };
    let camera = cutin::camera(shot, stand.framed);
    let light = &shot.cutin.light;
    let rig = rigs.rig(rigs.find(&light.rig).unwrap_or(LightRigId::DEFAULT));
    let (key, character_light) = cutin::lights(shot.cutin);
    let id = extract::instance_id(entity);
    let head = cutin::stand() + character.head;
    if let Some(listed) = packet.characters.iter_mut().find(|listed| listed.id == id) {
        listed.lighting = rig.resolve(&key, &character_light, &camera, head);
        listed.opacity = 1.0;
    }
    packet.push_inset(cutin::view(shot, camera), [id]);
}

/// Width over height of a target the main view can draw into: none without a target, or for
/// an empty one (a minimized window).
fn drawable_aspect(target_size: Option<(u32, u32)>) -> Option<f32> {
    let (width, height) = target_size.filter(|&(width, height)| width > 0 && height > 0)?;
    Some(width as f32 / height as f32)
}

/// A mesh's object-space bounds as the scene frames them: `[min, max]`.
pub(crate) fn mesh_bounds(mesh: &ArchivedMesh) -> [[f32; 3]; 2] {
    let bounds = mesh.streams.bounds.to_native();
    [bounds.min, bounds.max]
}

mod ambient;
pub use ambient::{AmbientCap, AmbientPerson, AmbientStats, Greeter, ambient_cap};
// The footprints' pool (M6 V7).
mod footprints;
pub use footprints::{Footfall, FootprintStats};
mod layout;
// Everyone's poses, in order, and the stage's own characters' part of it.
mod animate;
mod book;
pub mod joined;
mod own;
mod partner;
// The characters' breath in the cold (M6 Y7).
mod breath;
mod under_water;
pub use breath::{BreathStats, breathers};
// What the character holds on its joints: a weapon, and a worn look's parts (M6 W19b).
mod held;
pub use held::{Grip, HeldItem};
// The shelter about the camera (M6 W6).
mod shelter;
// The water's rest surface about the camera (M6 H6b).
mod water_heights;
// The weather on the characters (M6 W9).
mod soaking;
pub use layout::{LaidOut, Layout};
mod zone;
/// What [`stream_settings`] gives and a show hears at a tier change.
pub use sapphire_world::streaming::StreamSettings;
pub use zone::{
    ArrivedZone, ZoneEntity, ZoneLoad, ZoneShow, ZoneStage, ZoneStanding, ZoneTarget, stream_settings,
};
pub(crate) use zone::{WeatherReach, takes_prints, weather_reach};

/// The look-dev character's place in `view`'s rotation: the lead, or the first of `characters` taking
/// turns ([`Scene::set_spring_turns`]), the others entered as if they stood beside it.
fn look_dev_key(view: &mut SpringView, characters: u32) -> SpringKey {
    if characters < 2 {
        return SpringKey::LEAD;
    }
    for place in 0..characters {
        view.enter(SpringKey::new(SpringRole::Party, place));
    }
    SpringKey::new(SpringRole::Party, 0)
}

#[cfg(test)]
mod spring_tests;
#[cfg(test)]
mod weather_tests;
#[cfg(all(test, feature = "dev"))]
mod zone_tests;

/// How much of the one kind a state lets fall, 0 to 1, in `Falling::ALL`'s order (M6 V9).
fn heading_falling(heading: Option<(sapphire_look::PrecipitationKind, f32)>) -> [f32; 4] {
    let layer =
        heading.map(|(kind, density)| sapphire_look::Precipitation { kind, density, ..Default::default() });
    falling_by_kind(&[layer])
}

/// How much of each kind falls in a weather frame's `layers`, 0 to 1, in `Falling::ALL`'s order (M6 V9): the
/// densest layer of each.
fn falling_by_kind(layers: &[Option<sapphire_look::Precipitation>]) -> [f32; 4] {
    let mut falling = [0.0_f32; 4];
    for layer in layers.iter().flatten() {
        let index = match layer.kind {
            sapphire_look::PrecipitationKind::Rain => 0,
            sapphire_look::PrecipitationKind::Snow => 1,
            sapphire_look::PrecipitationKind::Hail => 2,
            sapphire_look::PrecipitationKind::Dust => 3,
        };
        falling[index] = falling[index].max(layer.density);
    }
    falling
}

/// The wind field's candidates (M6 Y1, Y1b): one list, the zone's volumes first, by ascending ID, while its look is
/// on ([`Scene::take_zone_look`], every one of them, since a zone holds at most the field's most), then the app's
/// ([`Scene::set_wind_volumes`]), a burst's owner's or a bench's. Each frame the field takes the `cap` strongest of
/// them all for their distance from the camera (`WindField::choose`), so a near burst outweighs a far draught of the
/// zone's and the other way round; of two equally strong, the zone's. Each half is replaced alone, and only a change
/// allocates.
#[derive(Debug)]
struct WindCandidates {
    list: Vec<WindVolume>,
    /// How many of `list`'s first are the zone's.
    zone: usize,
    /// How many the field takes: the tier's CPU readers' (`wind.cpu_volumes`), every one until a stage follows its
    /// renderer.
    cap: usize,
    /// Whether the app's volumes ride on the eye (M6 Y1c, a bench's switch, [`Scene::set_wind_volumes_follow`]),
    /// and the frame's list with them moved there.
    follow: bool,
    riding: Vec<WindVolume>,
}

impl WindCandidates {
    /// The zone's volumes in place of the last zone's, the app's kept after them.
    fn set_zone(&mut self, volumes: &[WindVolume]) {
        self.list.splice(..self.zone, volumes.iter().copied());
        self.zone = volumes.len();
    }

    /// The app's volumes in place of those it set before, the zone's kept.
    fn set_app(&mut self, volumes: &[WindVolume]) {
        self.list.truncate(self.zone);
        self.list.extend_from_slice(volumes);
    }

    /// The frame's candidates for an eye at `eye`: the list, or with [`Self::follow`] the app's moved from the
    /// world's origin to under the eye, by [`FOLLOW_EYE_HEIGHT`], the zone's as they are. Allocates nothing once
    /// the list has been ridden.
    fn around(&mut self, eye: Vec3) -> &[WindVolume] {
        if !self.follow {
            return &self.list;
        }
        let under = eye - Vec3::Y * FOLLOW_EYE_HEIGHT;
        self.riding.clear();
        self.riding.extend_from_slice(&self.list);
        for volume in &mut self.riding[self.zone..] {
            volume.center += under;
        }
        &self.riding
    }
}

/// How far above the ground a following eye stands, in metres, so the app's volumes laid about the world's origin
/// (the grove's, `foliage::wind_volumes`) ride about the ground under it (M6 Y1c).
const FOLLOW_EYE_HEIGHT: f32 = 1.6;

/// Darkness and the carried light's state (M6 V3, the [`darkness`](crate::darkness) module).
struct Dark {
    /// The zone's lights' flicker and night over their lit circles, and every lit circle.
    lit_lights: LitLights,
    lit_circles: LitCircles,
    /// The party's carried light.
    carried: CarriedLight,
    /// The frame's lifts' candidates, kept between frames.
    lift_scratch: fog_volumes::LiftScratch,
    lift_candidates: Vec<(FogLift, bool)>,
}

/// How many of the zone's fog volumes a frame takes (M6 V2), and the choice's scratch.
struct FogVolumeCount {
    /// The tier's (`fog_volumes.volumes`), the renderer's every slot until a stage follows its renderer.
    tier: usize,
    /// The lights that lift a dark volume's darkness a frame (M6 V3, `fog_volumes.lifts`), likewise.
    lifts: usize,
    /// A development measure's count under the tier's, which takes the fewer of the two.
    arm: Option<usize>,
    /// The candidates' distances, kept between frames.
    scratch: Vec<(f32, usize)>,
}

impl FogVolumeCount {
    /// How many a frame takes.
    fn count(&self) -> usize {
        self.arm.map_or(self.tier, |arm| arm.min(self.tier))
    }
}

/// A scene's ground, for a change to it. No frame has it between two.
fn to_change(ground: &mut Arc<Ground>) -> &mut Ground {
    assert_settled("the ground changed while others are listed or posed on it: change it between frames");
    if Arc::get_mut(ground).is_none() {
        *ground = Arc::new(ground.scenery_copy());
    }
    Arc::get_mut(ground).expect("just made where a frame had the last one")
}

#[cfg(test)]
mod tests {
    use crate::anim_graph::ClipTable;
    use sapphire_render::InstanceId;

    use super::*;

    const BOUNDS: [[f32; 3]; 2] = [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]];

    /// The sun the sandbox drew with before time of day.
    const SUN: sapphire_render::DirectionalLight = sapphire_render::DirectionalLight {
        direction: Vec3::new(0.55, -0.7, -0.45),
        color: Vec3::new(1.0, 0.97, 0.92),
        intensity: 1.0,
    };

    fn scene() -> Scene {
        Scene::new(BOUNDS, false)
    }

    /// A swimmer's marks (M6 W5): a stage over a body's water declares the four splashes' pipelines, none with no
    /// water, with `--wakes off` or with its water not drawn (`--water off`); a mark over the body rings and spawns
    /// its splash among the world's effects, counted, and one off it, or on water not drawn, makes neither; a mark
    /// from a step long past rings no more and splashes no later than `SPLASH_LATE`.
    #[test]
    fn a_swims_marks_ring_and_splash_on_drawn_water_alone_and_declare_the_splashes_with_it() {
        use crate::wakes::{SPLASH_LATE, WaterMark};
        use crate::water::{TwinBody, UnderLook};
        use sapphire_look::water::ResolvedWaves;
        use sapphire_zone::WaterShape;
        struct Marks(Vec<(WaterMark, Vec3, f32)>);
        impl SceneShow for Marks {
            fn place_props(
                &mut self,
                _: f32,
                _: Option<sapphire_assets::AssetId>,
                _: &mut sapphire_ground::Placing<'_>,
            ) -> bool {
                false
            }

            fn present(&mut self, scene: &mut Scene, _alpha: f32, _aspect: Option<f32>) {
                for &(mark, at, age) in &self.0 {
                    scene.mark_water(mark, at, age);
                }
            }
        }
        let frame = |scene: &mut Scene, marks: Vec<(WaterMark, Vec3, f32)>| {
            let mut show = Marks(marks);
            let rings = scene.frame_packet(1.0, None, &mut show).ring_events.len();
            scene.end_frame();
            (rings, scene.wake_stats())
        };
        let mut scene = scene();
        let dry = scene.declared_pipelines(&());
        let on = Vec3::new(1.0, 0.0, 2.0);
        assert_eq!(frame(&mut scene, vec![(WaterMark::Enter, on, 0.0)]).0, 0, "no water, no ring");
        let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let pool = TwinBody {
            shape: WaterShape::Lake { outline, height: 0.0 },
            storm: ResolvedWaves::default(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        scene.water_twin = scene.water_twin.with_bodies(vec![pool]);
        let wet = scene.declared_pipelines(&());
        assert!(wet.effects && wet != dry, "the splashes are declared over water");
        scene.set_wakes(false);
        assert_eq!(scene.declared_pipelines(&()), dry, "none with the wakes off");
        scene.set_wakes(true);
        scene.wakes.water_drawn = false;
        assert_eq!(scene.declared_pipelines(&()), dry, "none with the water not drawn");
        assert_eq!(frame(&mut scene, vec![(WaterMark::Enter, on, 0.0)]).1.marks, 0, "nor a mark");
        scene.wakes.water_drawn = true;

        let off = Vec3::new(30.0, 0.0, 2.0);
        let (rings, stats) =
            frame(&mut scene, vec![(WaterMark::Enter, on, 0.0), (WaterMark::Stroke, off, 0.0)]);
        assert_eq!((rings, stats.marks, stats.splashes, stats.splashes_dropped), (1, 1, 1, 0), "{stats:?}");
        // A mark from steps no frame presented: its ring that much older, a late one's splash let go, and one past
        // its life neither.
        let late = SPLASH_LATE + 0.1;
        let marks =
            vec![(WaterMark::Dive, on, late), (WaterMark::Leave, on, sapphire_render::RING_EVENT_LIFE)];
        let (_, stats) = frame(&mut scene, marks);
        assert_eq!((stats.marks, stats.splashes), (1, 0), "{stats:?}");
    }

    /// What a zone's plants shed is declared as the zone is given to the stage (M6 N16), before any of its foliage is
    /// laid: leaves are banded mesh particles, whose pipelines nothing else in a zone need ask for. Nor is it while
    /// nothing may fall.
    #[test]
    fn what_a_zones_plants_shed_is_declared_before_a_leaf_falls() {
        let mut scene = scene();
        let bare = scene.declared_pipelines(&());
        let sheds =
            |scene: &Scene, effect| zone::EffectPipelines::of([effect], scene.world_effects.library());
        for effect in ["falling_leaf", "petal"] {
            scene.zone_air.sheds = sheds(&scene, effect);
            let declared = scene.declared_pipelines(&());
            assert!(declared.effect_meshes && declared.effect_mesh_bands, "{effect}: {declared:?}");
            assert_eq!(scene.shed_stats().leaves, 0, "none has fallen");
        }
        scene.set_shedding(false);
        assert_eq!(scene.declared_pipelines(&()), bare, "none with the shedding off");
    }

    /// Ice (M6 V6) takes no marks (after M6 Z3's review): a diver's strokes and surfacing under a frozen pond, a
    /// swimmer followed over it and a body standing on it ring nothing and splash nothing, where the same pond thawed
    /// does.
    #[test]
    fn nothing_rings_or_splashes_on_ice() {
        use crate::wakes::WaterMark;
        use crate::water::{TwinBody, UnderLook};
        use sapphire_look::water::ResolvedWaves;
        use sapphire_zone::WaterShape;
        struct OnThePond;
        impl SceneShow for OnThePond {
            fn place_props(
                &mut self,
                _: f32,
                _: Option<sapphire_assets::AssetId>,
                _: &mut sapphire_ground::Placing<'_>,
            ) -> bool {
                false
            }

            fn present(&mut self, scene: &mut Scene, _alpha: f32, _aspect: Option<f32>) {
                let on = Vec3::new(1.0, 0.0, 2.0);
                scene.mark_water(WaterMark::Stroke, on, 0.0);
                scene.mark_water(WaterMark::Surface, on, 0.0);
                scene.follow_swimmer(7, on);
                scene.follow_wader(8, Vec3::new(-2.0, -0.4, 1.0), Some(0.0));
            }
        }
        let pond = |frozen| {
            let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
            let shape = WaterShape::Lake { outline, height: 0.0 };
            TwinBody {
                shape,
                storm: ResolvedWaves::default(),
                coast: None,
                under: UnderLook::default(),
                frozen,
            }
        };
        let mut scene = scene();
        let frame = |scene: &mut Scene| {
            let rings = scene.frame_packet(1.0, None, &mut OnThePond).ring_events.len();
            scene.end_frame();
            (rings, scene.wake_stats())
        };
        scene.water_twin = scene.water_twin.with_bodies(vec![pond(true)]);
        let (rings, stats) = frame(&mut scene);
        assert_eq!((rings, stats.marks, stats.splashes), (0, 0, 0), "on ice: {stats:?}");
        scene.water_twin = scene.water_twin.with_bodies(vec![pond(false)]);
        let (rings, stats) = frame(&mut scene);
        assert!(rings > 0 && stats.marks == 2, "on open water: {rings}, {stats:?}");
    }

    /// Waders (M6 H6b): a show's body stepping into a drawn pool rings it and splashes, counted as a wader's; the
    /// stage follows its own character where no show did, and not twice where one did; out of the water, with
    /// `--wading off` or over water not drawn, none wades; and the splashes declared are the swimmers' alone.
    #[test]
    fn a_wader_rings_and_splashes_on_drawn_water_and_the_stage_follows_its_own_character() {
        use crate::water::{TwinBody, UnderLook};
        use sapphire_look::water::ResolvedWaves;
        use sapphire_zone::WaterShape;
        struct Walker(Option<(u64, Vec3, Option<f32>)>);
        impl SceneShow for Walker {
            fn place_props(
                &mut self,
                _: f32,
                _: Option<sapphire_assets::AssetId>,
                _: &mut sapphire_ground::Placing<'_>,
            ) -> bool {
                false
            }

            fn present(&mut self, scene: &mut Scene, _alpha: f32, _aspect: Option<f32>) {
                if let Some((id, feet, surface)) = self.0 {
                    scene.follow_wader(id, feet, surface);
                }
            }
        }
        let frame = |scene: &mut Scene, walker: Option<(u64, Vec3, Option<f32>)>| {
            let rings = scene.frame_packet(1.0, None, &mut Walker(walker)).ring_events.len();
            scene.end_frame();
            (rings, scene.wake_stats())
        };
        let mut scene = scene();
        let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let pool = TwinBody {
            shape: WaterShape::Lake { outline, height: 0.0 },
            storm: ResolvedWaves::default(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        let dry_pool = scene.declared_pipelines(&());
        scene.water_twin = scene.water_twin.with_bodies(vec![pool]);
        let declared = scene.declared_pipelines(&());
        // The stage's own character, placed nowhere yet, wades none.
        assert_eq!(frame(&mut scene, None).1.waders, 0);
        let id = 99;
        assert_eq!(frame(&mut scene, Some((id, Vec3::new(12.0, 0.0, 0.0), None))).1.waders, 0, "on the bank");
        let (rings, stats) = frame(&mut scene, Some((id, Vec3::new(9.0, -0.5, 0.0), Some(0.0))));
        assert_eq!(
            (rings, stats.waders, stats.wading_marks, stats.splashes, stats.marks),
            (1, 1, 1, 1, 0),
            "stepped in: {stats:?}"
        );
        // The stage's character, put in the water and followed by the stage itself (first seen there, so it marks
        // nothing), then by a show; with the waders off, only the walker's ring is left.
        let character = scene.character();
        let feet = scene.figure.feet;
        let place = Mat4::from_translation(Vec3::new(-2.0, -0.4, 0.0) - feet);
        scene.ecs.world_mut().entity_mut(character).insert(RenderTransform(place));
        assert_eq!(frame(&mut scene, None).1.waders, 1, "the stage follows its own");
        let own = Some((character.to_bits(), Vec3::new(-2.0, -0.4, 0.0), Some(0.0)));
        assert_eq!(frame(&mut scene, own).1.waders, 1, "once, by the show's call");
        scene.set_wading(false);
        assert_eq!(frame(&mut scene, own).1, WakeStats { live: 1, sent: 1, ..WakeStats::default() });
        scene.set_wading(true);
        scene.wakes.water_drawn = false;
        assert_eq!(frame(&mut scene, own).1.waders, 0, "water not drawn");
        scene.wakes.water_drawn = true;
        assert_eq!(scene.declared_pipelines(&()), declared, "nothing more declared");
        assert_ne!(declared, dry_pool);
    }

    #[test]
    fn preview_sheets_are_declared_and_rebound_on_held_and_resized_frames() {
        use sapphire_render::{VfxAtlasId, VfxSheet, VfxSheetTiming};
        let mut library = sapphire_vfx::EffectLibrary::default_effects();
        crate::vfx::lay_placeholder_sheets(&mut library);
        let shown = EffectAt {
            library: Arc::new(library),
            effect: "hit_spark".into(),
            place: crate::vfx::EffectPlace::Hit,
            ticks: 3,
        };
        let mut scene = scene();
        scene.show_effect(Some(shown.clone()), VfxBudget::DESKTOP_HIGH).unwrap();
        assert!(scene.declared_pipelines(&()).effect_sheets);
        let ids = scene.vfx_library_with_sheets().unwrap().sheets();
        for atlas in [VfxAtlasId(1), VfxAtlasId(2)] {
            let sheet = VfxSheet { atlas, first_layer: 0, frames: 1, timing: VfxSheetTiming::Life };
            scene.set_vfx_sheets(&ids.iter().map(|&id| (id, sheet)).collect::<Vec<_>>());
            for budget in [VfxBudget::DESKTOP_HIGH, VfxBudget::MOBILE_LOW] {
                scene.show_effect(Some(shown.clone()), budget).unwrap();
                let frame = scene.effect.as_ref().unwrap().frame();
                assert!(frame.sprites.iter().any(|sprite| sprite.sheet.is_some_and(|s| s.atlas == atlas)));
            }
        }
    }

    /// An effect's preview (the editor's pane, M6 T14) declares the banded variant's ribbon path when its library holds
    /// banded strips (M6 N6b), whichever of its effects it shows, so the editor warms it before a banded strip's
    /// first frame; the shipped library, none banded, declares none of it. Without the presets (M6 N11), whose own
    /// banded quads would declare the bands' sprites, so a banded strip is seen to declare no banded quad.
    #[test]
    fn an_effect_preview_of_banded_strips_declares_their_ribbon_path() {
        use crate::vfx::{EffectAt, EffectPlace};
        let shipped = crate::vfx::without_presets(&sapphire_vfx::EffectLibrary::default_effects());
        let mut banded = shipped.clone();
        assert!(crate::vfx::lay_banded_strips(&mut banded) > 0);
        let declared = |library: &sapphire_vfx::EffectLibrary, effect: &str| {
            let mut scene = scene();
            let at = EffectAt {
                library: Arc::new(library.clone()),
                effect: effect.to_owned(),
                place: EffectPlace::Hit,
                ticks: 10,
            };
            scene.show_effect(Some(at), VfxBudget::DESKTOP_HIGH).expect("a shipped effect");
            let inventory = scene.declared_pipelines(&());
            (inventory.effects, inventory.effect_bands, inventory.effect_strip_bands)
        };
        assert_eq!(declared(&banded, "arc_beam"), (true, false, true));
        assert_eq!(declared(&banded, "hit_spark"), (true, false, true), "the library's, whichever it shows");
        assert_eq!(declared(&shipped, "arc_beam"), (true, false, false));
    }

    /// The storm sky's declaration (M6 Y4): the sky's storm variants are declared while the weather may show a
    /// storm, by the tool's blend, an override or the plan, and not with `--storm-sky off`, even under a plan that
    /// storms; nor with weather that has no deck.
    #[test]
    fn the_storm_sky_is_declared_while_the_weather_may_storm_and_it_is_on() {
        use sapphire_world::tod::weather::WeatherBlend;
        use sapphire_world::weather::WeatherOverride;
        let shipped = sapphire_world::weather::default_weather();
        let (storm, rain) =
            (shipped.state("storm").expect("shipped"), shipped.state("rain").expect("shipped"));
        let declared = |scene: &Scene| scene.declared_pipelines(&()).storm_sky;
        let mut scene = scene();
        scene.set_weather_plan(Arc::clone(&shipped), Some(WeatherPlan::always(rain)));
        assert!(!declared(&scene), "rain keys no deck");
        scene.weather_system_mut().set_tool(Some(WeatherBlend::settled(storm))).expect("a state");
        assert!(declared(&scene), "the tool's storm");
        scene.weather_system_mut().set_tool(None).expect("none");
        let held = WeatherOverride { state: storm, seconds: None };
        scene.weather_system_mut().set_override(Some(held)).expect("a state");
        assert!(declared(&scene), "an override's storm");
        scene.weather_system_mut().set_override(None).expect("none");
        assert!(!declared(&scene));
        scene.set_weather_plan(Arc::clone(&shipped), Some(WeatherPlan::always(storm)));
        assert!(declared(&scene), "a plan that storms");
        scene.set_storm_sky(false);
        assert!(!declared(&scene), "off, even under a plan that storms");
        scene.set_storm_sky(true);
        assert!(declared(&scene));
    }

    /// A zone stage set up on a tier plays the world's effects at that tier's row (M6 N10), as the sandbox's zone
    /// walks and the look-dev stand set it, and leaves the springs to the motion tier.
    #[test]
    fn a_zone_stage_set_up_on_a_tier_plays_the_worlds_effects_at_its_row() {
        for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
            let mut scene = scene();
            scene.set_world_tier(tier);
            assert_eq!(scene.world_effects_mut().budget(), world_budget(tier), "{tier:?}");
            assert_eq!(scene.spring_quality, SpringQuality::DESKTOP_HIGH, "{tier:?}");
        }
        assert_ne!(world_budget(TierId::MobileLow), world_budget(TierId::DesktopHigh));
    }

    /// The sky's optics' declaration (M6 V11): their variants are declared while the weather may show a rainbow
    /// (its frames may go wet), a halo or an aurora, by the tool's blend, an override or the plan, or the moon is
    /// in a phase, by the tool, the day or a look volume; and not with `--sky-optics off`, even under a plan that
    /// shows them.
    #[test]
    fn the_sky_optics_are_declared_while_the_air_or_the_moon_may_show_them() {
        use sapphire_world::tod::weather::WeatherBlend;
        use sapphire_world::weather::WeatherOverride;
        let shipped = sapphire_world::weather::default_weather();
        let state = |name: &str| shipped.state(name).expect("shipped");
        let declared = |scene: &Scene| scene.declared_pipelines(&()).sky_optics;
        let mut scene = scene();
        scene.set_weather_plan(Arc::clone(&shipped), Some(WeatherPlan::always(state("clear"))));
        assert!(!declared(&scene), "a clear plan shows none");
        scene.weather_system_mut().set_tool(Some(WeatherBlend::settled(state("veil")))).expect("a state");
        assert!(declared(&scene), "the tool's halo");
        scene.weather_system_mut().set_tool(None).expect("none");
        let held = WeatherOverride { state: state("aurora"), seconds: None };
        scene.weather_system_mut().set_override(Some(held)).expect("a state");
        assert!(declared(&scene), "an override's aurora");
        scene.weather_system_mut().set_override(None).expect("none");
        assert!(!declared(&scene));
        scene.set_weather_plan(Arc::clone(&shipped), Some(WeatherPlan::always(state("rain"))));
        assert!(declared(&scene), "a rainbow after the rain");
        scene.set_sky_optics(false);
        assert!(!declared(&scene), "off, even under a plan that shows them");
        scene.set_sky_optics(true);
        scene.set_weather_plan(Arc::clone(&shipped), Some(WeatherPlan::always(state("clear"))));
        scene.set_moon_phase(Some(MoonPhase(0.4)));
        assert!(declared(&scene), "a moon in its phase");
        scene.set_moon_phase(Some(MoonPhase::FULL));
        assert!(!declared(&scene), "a full moon draws as it always did");
        // A look volume keying a phase declares them, as its keyed weather wets.
        use sapphire_world::tod::{TodKey, TodVolume, VolumeShape};
        scene.set_moon_phase(None);
        assert!(!declared(&scene));
        let look =
            tod::TodTimeline::new(vec![TodKey { time: 0.0, moon_phase: Some(0.3), ..TodKey::default() }]);
        let everywhere = VolumeShape::Sphere { center: Vec3::ZERO, radius: 1.0e4 };
        scene.time_of_day_mut().add_volume(TodVolume::new(everywhere, Arc::new(look.expect("valid"))));
        assert!(declared(&scene), "a volume's crescent");
    }

    /// The look-dev town's weather (M6 Y8): a look with weather puts its library, its blend as the tool's and its
    /// shares as the frame's in place of the stage's own; a look with none gives every one back, and so does leaving
    /// the town; a blend naming a state the library hasn't is refused with nothing taken.
    #[test]
    fn a_town_looks_weather_is_given_back() {
        let mut scene = scene();
        scene.town_stand = Some(Vec3::ZERO);
        let own = Arc::clone(scene.weather_system().document());
        let text = include_str!("../../../content/weather/presets.weather.ron").replacen(
            "stars: 0.2,",
            "stars: 0.3,",
            1,
        );
        let library = Arc::new(WeatherDocument::from_ron(&text).expect("a library"));
        assert_ne!(*library, *own, "a library of its own");
        let blend = WeatherBlend { from: Some(1), to: 3, weight: 0.5 };
        let shares = Weather { wetness: 0.8, puddles: 0.3, ..Weather::DRY };
        let weather = TownWeather { states: Arc::clone(&library), blend, shares };
        let with = || TownLook { weather: Some(weather.clone()), ..TownLook::default() };
        let given_back = |scene: &Scene, what: &str| {
            assert!(Arc::ptr_eq(scene.weather_system().document(), &own), "{what}: the stage's own states");
            assert_eq!(scene.weather_system().tool(), None, "{what}: no tool's blend");
            assert_eq!(scene.weather, None, "{what}: no frame's weather");
        };
        scene.set_town_look(with()).expect("a look");
        assert!(Arc::ptr_eq(scene.weather_system().document(), &library));
        assert_eq!(scene.weather_system().tool(), Some(blend));
        assert_eq!(scene.weather, Some(shares));
        scene.set_town_look(TownLook::default()).expect("a look");
        given_back(&scene, "a look with none");
        scene.set_town_look(with()).expect("a look");
        scene.leave_town();
        given_back(&scene, "leaving the town");
        scene.town_stand = Some(Vec3::ZERO);
        let wrong = TownWeather { states: library, blend: WeatherBlend::settled(99), shares };
        let why = scene
            .set_town_look(TownLook { weather: Some(wrong), ..TownLook::default() })
            .expect_err("refused");
        assert!(why.contains("names a state"), "{why}");
        given_back(&scene, "a refused blend");
    }

    /// A look set outright (the weather pane's scrub, M6 Y8) lays its weather at once, as it lays its shares: the
    /// characters' weather settles where the new weather brings them on the next frame, never weathered into from
    /// the last look's over the world's clock (M6 W9), as a look-dev capture's first frame settles them.
    #[test]
    fn a_town_look_settles_the_characters_weather_at_once() {
        let mut scene = scene();
        scene.town_stand = Some(Vec3::ZERO);
        let hero = Entity::from_raw_u32(7).expect("an index");
        let rain = soaking::Falling { rain: 1.0, snow: 0.0 };
        let frame = |scene: &mut Scene, seconds: f64, falling| {
            scene.soaking.begin(seconds);
            let drawn = scene.soaking.weather(hero, (Vec3::Y, Vec3::ZERO), (falling, None), None, Vec3::ZERO);
            scene.soaking.end();
            drawn.wetness
        };
        // Dry in the morning, then a frame into the rain with no time between: kept, it stays dry.
        assert_eq!(frame(&mut scene, 1.0, soaking::Falling::default()), 0.0);
        assert_eq!(frame(&mut scene, 1.0, rain), 0.0, "weathered into over no time");
        // A look set outright: the next frame settles it in the rain at once.
        assert_eq!(frame(&mut scene, 2.0, soaking::Falling::default()), 0.0);
        scene.set_town_look(TownLook::default()).expect("a look");
        assert_eq!(scene.soaking.kept(), 0, "forgotten");
        assert_eq!(frame(&mut scene, 2.0, rain), 1.0, "settled in the rain");
    }

    #[test]
    fn only_who_the_stage_names_draws_coarser() {
        use CharacterDetail::{ByError, Whole};
        let resolve = CharacterLevels::resolve;
        // Unmarked: the hero, its party, what they hold and anyone else stay whole; a zone's
        // ambient characters choose by error.
        assert_eq!(resolve(None, false, false), Whole);
        assert_eq!(resolve(None, true, false), ByError);
        // A mark wins: an enemy chooses by error until a fight pins it, and an ambient
        // character can be kept whole.
        let (by_error, whole) = (CharacterLevels(ByError), CharacterLevels(Whole));
        assert_eq!(resolve(Some(&by_error), false, false), ByError);
        assert_eq!(resolve(Some(&whole), true, false), Whole);
        // A cutscene's or a cut-in's shot draws everyone whole.
        assert_eq!(resolve(Some(&by_error), false, true), Whole);
        assert_eq!(resolve(None, true, true), Whole);
    }

    /// The frame's darkness (M6 V3, `Scene::light_the_dark`) through the whole path: a dark volume about the lead and a
    /// flickering lamp at night. Inside, the carried light comes on over its fade at the lead's presented hip, first
    /// in the packet's lights and its one priority light, the first lift, the lamp's intensity its steady one times
    /// the night and its flicker at the packet's clock, and the lamp's lift its lit circle likewise. Outside, the
    /// light goes out and nothing lifts; where the frame draws no volume it does too, and with darkness off no volume
    /// is dark, nothing lifts and nothing is carried.
    #[test]
    fn a_frame_lights_the_dark_with_the_carried_light_first_and_flickering_lamps() {
        use crate::darkness::{CARRIED_AT, CARRIED_INTENSITY, CARRIED_LIT};
        use sapphire_render::{FogVolume, LightKind, LocalLight};
        use sapphire_world::fog_volumes::{LIT_SHARE, PlacedFogVolume, flicker};
        use sapphire_zone::{CookedFlicker, CookedFogVolume, ZoneShape};

        /// What a frame's packet says of the dark.
        struct Seen {
            lights: Vec<LocalLight>,
            priority_lights: u32,
            day_night: f32,
            time_seconds: f64,
            fog_volumes: Vec<FogVolume>,
            fog_lifts: Vec<FogLift>,
        }

        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        // It holds still, so its hip is where the frame placed the light.
        let character = scene.character;
        scene.ecs.world_mut().entity_mut(character).remove::<Turntable>();
        scene.set_day(23.0, None);
        let cave = |x: f32| {
            PlacedFogVolume::from_zone(&CookedFogVolume {
                id: 1,
                name: "cave".to_owned(),
                position: [x, 1.0, 0.0],
                shape: ZoneShape::Box { half_extents: [10.0, 4.0, 10.0], yaw: 0.0 },
                density: 0.1,
                color: None,
                falloff: 0.0,
                edge: 0.0,
                darkness: 0.9,
            })
        };
        scene.zone_air.fog_volumes = vec![cave(0.0)];
        let (steady, range) = (4.0, 10.0);
        let flickering = CookedFlicker { amplitude: 0.4, rate: 8.0, seed: 7 };
        let lamp = LocalLight {
            position: Vec3::new(3.0, 2.0, 0.0),
            color: Vec3::ONE,
            intensity: steady,
            range,
            kind: LightKind::Point,
        };
        // As a zone places a cooked light that's lit at night and flickers.
        zone::spawn_light(scene.ecs.world_mut(), RenderLight(lamp), true, Some(flickering));
        // Frames a second apart in ticks, past the carried light's fade.
        let frames = |scene: &mut Scene| {
            for _ in 0..TICK_HZ {
                scene.step();
                scene.frame_packet(1.0, Some((64, 64)), &mut ());
                scene.end_frame();
            }
            scene.step();
            let packet = scene.frame_packet(1.0, Some((64, 64)), &mut ());
            Seen {
                lights: packet.lights.clone(),
                priority_lights: packet.priority_lights,
                day_night: packet.day_night,
                time_seconds: packet.time_seconds,
                fog_volumes: packet.fog_volumes.clone(),
                fog_lifts: packet.fog_lifts.clone(),
            }
        };

        let packet = frames(&mut scene);
        let world = scene.ecs.world();
        let hip = world.get::<RenderTransform>(scene.character).unwrap().0.transform_point3(CARRIED_AT);
        // 23:00: a lamp is lit, short of its full night (1.0 at midnight).
        assert!(packet.day_night > 0.0 && packet.day_night < 1.0, "a night: {}", packet.day_night);
        assert_eq!((packet.lights.len(), packet.priority_lights), (2, 1));
        assert_eq!((packet.lights[0].position, packet.lights[0].intensity), (hip, CARRIED_INTENSITY));
        let share = flicker(0.4, 8.0, 7, packet.time_seconds);
        assert!(share < 1.0, "it flickers at this clock: {share}");
        assert_eq!(packet.lights[1].intensity, steady * packet.day_night * share);
        let lit = range * LIT_SHARE * share * packet.day_night;
        let carried = FogLift { position: hip, radius: CARRIED_LIT };
        assert_eq!(packet.fog_lifts, [carried, FogLift { position: Vec3::new(3.0, 2.0, 0.0), radius: lit }]);
        scene.end_frame();

        // Out of the dark, the light goes out and nothing lifts.
        scene.zone_air.fog_volumes = vec![cave(60.0)];
        let packet = frames(&mut scene);
        assert_eq!((packet.lights.len(), packet.priority_lights), (1, 0));
        assert!(packet.fog_volumes.iter().any(|volume| volume.darkness > 0.0), "drawn dark, but far");
        assert!(packet.fog_lifts.is_empty());
        scene.end_frame();

        // In the cave's place with no volume drawn (`--fog-volumes 0`): the zone's dark isn't drawn, so nothing is
        // carried.
        scene.zone_air.fog_volumes = vec![cave(0.0)];
        scene.set_fog_volume_arm(Some(0));
        let packet = frames(&mut scene);
        assert!(packet.fog_volumes.is_empty());
        assert_eq!((packet.lights.len(), packet.priority_lights), (1, 0));
        assert!(packet.fog_lifts.is_empty());
        scene.set_fog_volume_arm(None);
        scene.end_frame();

        // Back in, with darkness off: nothing is dark, lifted or carried.
        scene.zone_air.fog_volumes = vec![cave(0.0)];
        scene.set_darkness(false);
        let packet = frames(&mut scene);
        assert!(
            !packet.fog_volumes.is_empty() && packet.fog_volumes.iter().all(|volume| volume.darkness == 0.0)
        );
        assert_eq!((packet.lights.len(), packet.priority_lights), (1, 0));
        assert!(packet.fog_lifts.is_empty());
        scene.end_frame();
    }

    /// A scene moves by value through the app's startup on the main thread, which has 1 MiB on iOS,
    /// as a renderer does (`a_renderer_is_small_enough_to_move_on_the_main_thread`). What only some
    /// runs use is boxed: box the next one rather than raise this. The limit is tightest with `dev` and
    /// the game crates' features on (the orchestrator's `dev-libs` gate, not a package's own tests):
    /// M6 line 49 (N16's ambient-life slots, Z3's weather clock, two new boxes) took it to 12,304
    /// bytes, and boxing the zone's ambient life brought it back to about 11,904. Later fields, and
    /// then Jolt's slightly larger ragdoll, took it to 12,320 (Linux), and boxing the look-dev
    /// character's ragdoll brought it to 11,136 (macOS), so 1,152 to spare. It prints its size.
    #[test]
    #[allow(clippy::print_stdout, reason = "the size a package reads before it adds a field")]
    fn a_scene_is_small_enough_to_move_on_the_main_thread() {
        let size = size_of::<Scene>();
        println!("a scene takes {size} of its {} bytes", 12 * 1024);
        assert!(size <= 12 * 1024, "a scene takes {size} bytes");
    }

    fn angle(scene: &Scene) -> f32 {
        scene.ecs.world().get::<Turntable>(scene.character).expect("character").angle(1.0)
    }

    #[test]
    fn hitstop_and_slow_motion_scale_the_spin() {
        let mut scene = scene();
        scene.apply(SceneActions { hitstop: true, ..SceneActions::default() });
        for _ in 0..HITSTOP_TICKS {
            scene.step();
        }
        assert_eq!(angle(&scene), 0.0, "frozen by hitstop");

        scene.apply(SceneActions { toggle_slow_motion: true, ..SceneActions::default() });
        for _ in 0..TICK_HZ {
            scene.step();
        }
        assert!((angle(&scene) - 0.35 * 0.2).abs() < 1e-4, "one second at 0.2× is 0.2 s of spin");
    }

    /// A show's hit stops the character's clock, as a game's would: its turntable and its effects
    /// hold through the hitstop, and only that long.
    #[test]
    fn a_shows_hit_holds_the_character_and_its_effects() {
        let mut scene = scene();
        scene.play_vfx(VfxShow::Hit, VfxBudget::DESKTOP_LOW);
        let hit = 6;
        for _ in 0..=hit {
            scene.step();
        }
        // The hit's own step, which a frame draws up to the end of; what freezes holds there.
        let on_its_way = scene.frame_packet(0.5, Some((1, 1)), &mut ()).vfx.clone();
        scene.end_frame();
        let before = scene.frame_packet(1.0, Some((1, 1)), &mut ()).vfx.clone();
        scene.end_frame();
        assert!(!before.ribbon_points.is_empty() && !before.sprites.is_empty(), "the trail and the spark");
        assert!(on_its_way.ribbon_points.len() < before.ribbon_points.len(), "the blade's still on its way");
        let spun = angle(&scene);
        // Five of its six ticks, which the world's dust goes on through.
        for _ in 0..5 {
            scene.step();
        }
        let held = scene.frame_packet(0.5, Some((1, 1)), &mut ()).vfx.clone();
        scene.end_frame();
        assert_eq!(angle(&scene), spun, "the turntable");
        assert_eq!(held.ribbon_points, before.ribbon_points, "the trail");
        assert_ne!(held.sprites, before.sprites, "the dust moves on");
        for _ in 0..3 {
            scene.step();
        }
        assert!(angle(&scene) > spun, "and it moves on after them");
        let after = scene.frame_packet(0.5, Some((1, 1)), &mut ()).vfx.clone();
        assert_ne!(after.ribbon_points, before.ribbon_points);
    }

    /// The dev motes' copies are laid at the eye (M6 N8b's `lay_motes`, as V9 lays ambient life): the world's levels
    /// by distance measure a new copy's first frame from where it's placed, so with the eye a kilometre from the
    /// origin, copies laid there would draw that frame stopped. Each copy draws its first frame whole.
    #[test]
    fn the_dev_motes_are_laid_at_the_eye_and_draw_their_first_frame() {
        let mut scene = scene();
        scene.ecs.world_mut().resource_mut::<OrbitCamera>().set_target(Vec3::new(1000.0, 0.0, 0.0));
        // A frame first, which sets the world's eye where the camera now stands.
        scene.frame_packet(1.0, Some((1, 1)), &mut ());
        scene.end_frame();
        scene.set_stateless_motes(true);
        scene.step();
        let frame = scene.frame_packet(1.0, Some((1, 1)), &mut ()).vfx.clone();
        scene.end_frame();
        assert!(!scene.motes.is_empty(), "copies laid");
        assert!(
            frame.stateless.len() >= scene.motes.len(),
            "each copy draws its first frame: {} instances of {} copies",
            frame.stateless.len(),
            scene.motes.len()
        );
    }

    /// A hitstop holds combat's effects and not the world's (M6 N9): a show's hit stops the character's clock, which
    /// its spark and its blade's trail step on, while the world's own effects step on the world clock
    /// (`Scene::step_world_effects`), which no hitstop reaches. The embers stand 40 m off, so their sprites are
    /// told from combat's by where they are.
    #[test]
    fn a_hitstop_holds_combats_effects_and_not_the_worlds() {
        let mut scene = scene();
        scene.play_vfx(VfxShow::Hit, VfxBudget::DESKTOP_LOW);
        let world = scene.world_effects_mut();
        let embers = world.find("ember_drift").expect("the shipped library's");
        world.spawn(embers, sapphire_vfx::Placement::at(Vec3::new(40.0, 0.0, 0.0))).expect("room for it");
        // Combat's trail and spark (the show's dust is on the world's clock too), and the world's embers.
        let split = |scene: &mut Scene| {
            let frame = scene.frame_packet(1.0, Some((1, 1)), &mut ()).vfx.clone();
            scene.end_frame();
            let (world, combat): (Vec<sapphire_render::VfxSprite>, Vec<_>) =
                frame.sprites.iter().partition(|s| s.position.x > 20.0);
            let spark: Vec<_> = combat.into_iter().filter(|s| s.position.y >= 0.5).collect();
            (frame.ribbon_points, spark, world)
        };
        let hit = 6;
        for _ in 0..=hit {
            scene.step();
        }
        let (trail, spark, embers) = split(&mut scene);
        assert!(!trail.is_empty() && !spark.is_empty(), "the trail and the spark");
        assert!(!embers.is_empty(), "the embers");
        // The hitstop's ticks but its last, a frame each.
        let mut last = embers;
        for tick in 0..5 {
            scene.step();
            let (held_trail, held_spark, embers) = split(&mut scene);
            assert_eq!(held_trail, trail, "tick {tick}: the trail holds");
            assert_eq!(held_spark, spark, "tick {tick}: the spark holds");
            assert_ne!(embers, last, "tick {tick}: the embers move on");
            last = embers;
        }
    }

    #[test]
    fn a_shows_steps_do_not_allocate_from_the_first() {
        for show in VfxShow::ALL {
            let mut scene = scene();
            scene.play_vfx(show, VfxBudget::DESKTOP_LOW);
            let ((), steps) = sapphire_core::alloc::count_in_scope(|| {
                for _ in 0..240 {
                    scene.step();
                }
            });
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(steps.allocations, 0, "rule R6: {show:?}");
            }
        }
    }

    #[cfg(feature = "samples")]
    #[test]
    fn fixed_steps_do_not_allocate_from_the_first() {
        // As the app runs it: steps from the first frame on, with frames in between.
        let mut scene = Scene::new(BOUNDS, true);
        scene.set_stalk_mesh(MeshHandle::from_raw(1));
        scene.spawn_face_rig(MeshHandle::from_raw(2), FaceLayout::Turn);
        scene.spawn_environment(MeshHandle::from_raw(3));
        scene.spawn_demo_lights();
        let mut allocations = 0;
        for _ in 0..60 {
            let ((), steps) = sapphire_core::alloc::count_in_scope(|| {
                scene.step();
                scene.step();
            });
            allocations += steps.allocations;
            let _ = scene.frame_packet(0.5, Some((1, 1)), &mut ());
            scene.end_frame();
        }
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocations, 0, "rule R6");
        }
    }

    /// A town's and a fight's spawns make more shapes of entity than a query's lists start with. The
    /// first step after them is what `SandboxApp` warms: without it, a debug build's window panicked on
    /// its first frame (found on the iOS simulator, I3), because nothing that counted steps had spawned
    /// this much.
    #[test]
    fn a_window_warms_its_steps_once_everything_is_spawned() {
        #[derive(Component)]
        struct Shape<const N: u8>;
        fn spawn_every_shape(scene: &mut Scene) {
            for bits in 0u8..64 {
                let clock = scene.world_clock_mut().new_entity_clock();
                let mut entity = scene.ecs.world_mut().spawn(clock);
                if bits & 1 != 0 {
                    entity.insert(Shape::<0>);
                }
                if bits & 2 != 0 {
                    entity.insert(Shape::<1>);
                }
                if bits & 4 != 0 {
                    entity.insert(Shape::<2>);
                }
                if bits & 8 != 0 {
                    entity.insert(Shape::<3>);
                }
                if bits & 16 != 0 {
                    entity.insert(Shape::<4>);
                }
                if bits & 32 != 0 {
                    entity.insert(Shape::<5>);
                }
            }
        }

        let mut cold = scene();
        spawn_every_shape(&mut cold);
        let ((), first) = sapphire_core::alloc::count_in_scope(|| cold.step());
        assert!(first.allocations > 0, "the case this exists for has gone: {first:?}");

        let mut warmed = scene();
        spawn_every_shape(&mut warmed);
        warmed.warm_fixed_step();
        let ((), steps) = sapphire_core::alloc::count_in_scope(|| {
            for _ in 0..60 {
                warmed.step();
            }
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(steps.allocations, 0, "rule R6");
        }
    }

    #[test]
    fn screen_effect_controls_before_fixed_steps_do_not_allocate_from_the_first() {
        // As `dev` builds run the steps: the overlay's screen effect controls reach the stack
        // before every one (`DevTools::before_fixed_step`), from the very first, and one fires a
        // preset partway through.
        let mut scene = scene();
        let library = EffectLibrary::default_effects();
        let name = library.names().next().expect("the default presets");
        let fire = library.find(name).expect("a preset of that name");
        let layers = library.preset(fire).expect("a preset").layers.len() as u64;
        let mut allocations = 0;
        for frame in 0..30 {
            let ((), steps) = sapphire_core::alloc::count_in_scope(|| {
                for step in 0..2 {
                    scene.with_screen_effects(|stack, library| {
                        if (frame, step) == (10, 0)
                            && let Some(preset) = library.preset(fire)
                        {
                            stack.push(preset);
                        }
                    });
                    scene.step();
                }
            });
            allocations += steps.allocations;
            let _ = scene.frame_packet(0.5, Some((1, 1)), &mut ());
            scene.end_frame();
        }
        assert_eq!(scene.with_screen_effects(|stack, _| stack.stats().pushed), layers, "the preset fired");
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocations, 0, "rule R6");
        }
    }

    #[test]
    fn the_stalk_is_posed_while_it_sways_and_not_while_paused() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, true);
        scene.set_stalk_mesh(MeshHandle::from_raw(1));
        let stalk = InstanceId(scene.stalk.expect("skinned").to_bits());
        let pose = |scene: &mut Scene| {
            scene.step();
            let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
            let poses: Vec<_> = packet
                .skinned
                .iter()
                .map(|skinned| (skinned.id, packet.palette(skinned).expect("in range").to_vec()))
                .collect();
            scene.end_frame();
            poses
        };
        let first = pose(&mut scene);
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].0, first[0].1.len()), (stalk, 6));
        let second = pose(&mut scene);
        assert_ne!(second[0].1, first[0].1, "it sways every step");

        scene.world_clock_mut().0.push_scale(ScaleSource::Pause, 0).expect("a free scale slot");
        pose(&mut scene);
        assert!(pose(&mut scene).is_empty(), "paused, it holds its pose and sends none");
    }

    #[cfg(feature = "samples")]
    #[test]
    fn demo_lights_surround_the_character() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        scene.spawn_demo_lights();
        for _ in 0..2 {
            let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
            assert_eq!(packet.lights.len(), 3, "every frame");
            let [min, max] = BOUNDS.map(Vec3::from);
            for light in &packet.lights {
                let nearest = light.position.clamp(min, max);
                assert!(
                    light.position.distance(nearest) < light.range * 0.5,
                    "{light:?} reaches the character"
                );
            }
            let LightKind::Spot { direction, .. } = packet.lights[2].kind else { panic!("a spot") };
            let to_floor = Vec3::new(-0.16, 0.2, 0.32) - packet.lights[2].position;
            assert!(direction.normalize().dot(to_floor.normalize()) > 0.999, "aimed in front of the feet");
            scene.end_frame();
        }
    }

    #[test]
    fn the_look_dev_stage_holds_the_pose_and_lights_its_lamps_by_night() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        let lifted = sapphire_math::Affine3A::from_translation(Vec3::Y);
        let pose = RenderPose::new(vec![lifted; 2], vec![0.5]);
        let figure = Figure {
            head: Vec3::new(0.0, 1.45, 0.0),
            feet: Vec3::ZERO,
            floor: 0.0,
            body_radius: 0.16,
            face: Quat::IDENTITY,
            expression: FaceExpression::default(),
            binds: ExpressionBinds::NONE,
        };
        let town = TownMeshes {
            plants: [MeshHandle::from_raw(2); 8],
            mountains: [MeshHandle::from_raw(3); lookdev::MOUNTAINS.len()],
        };
        let look = LookDev { town, fog_cards: None, pose: pose.clone(), figure };
        scene.spawn_look_dev(Shot::Hero, look);
        assert_eq!(scene.time_of_day().timeline(), &lookdev::day(), "the stage runs on its own day");
        assert_eq!(scene.town_plants.len(), lookdev::PLANTINGS.len());
        assert_eq!(scene.town_mountains.len(), lookdev::MOUNTAINS.len());
        let character = InstanceId(scene.character.to_bits());
        let frame = |scene: &mut Scene, hours: f32| {
            scene.set_day(hours, None);
            scene.step();
            let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
            let lamps: f32 = packet.lights.iter().map(|light| light.intensity).sum();
            let posed: Vec<_> = packet.skinned.iter().map(|skinned| skinned.id).collect();
            let head = packet.characters[0].lighting.gi.head;
            scene.end_frame();
            (lamps, posed, head)
        };
        let (noon, posed, head) = frame(&mut scene, 13.0);
        assert_eq!(noon, 0.0, "lamps are out by day");
        assert_eq!(posed, [character], "the held pose, sent once");
        assert_eq!(head, Some(figure.head), "the rig finds the figure's head");
        let (midnight, posed, _) = frame(&mut scene, 0.0);
        let full = lookdev::LAMP_INTENSITY * lookdev::LAMPS.len() as f32;
        assert!((midnight - full).abs() < 1e-3, "lamps at full by night: {midnight}");
        assert!(posed.is_empty(), "a held pose isn't sent again");
    }

    /// Review RC-1: the character's palette indexes its mesh's joints, and its figure comes from
    /// them.
    #[test]
    fn a_character_held_anew_sends_a_new_pose_once_and_takes_its_figure() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        let lifted = sapphire_math::Affine3A::from_translation(Vec3::Y);
        let pose = RenderPose::new(vec![lifted; 2], vec![0.5]);
        let figure = Figure {
            head: Vec3::new(0.0, 1.45, 0.0),
            feet: Vec3::ZERO,
            floor: 0.0,
            body_radius: 0.16,
            face: Quat::IDENTITY,
            expression: FaceExpression::default(),
            binds: ExpressionBinds::NONE,
        };
        let town = TownMeshes {
            plants: [MeshHandle::from_raw(2); 8],
            mountains: [MeshHandle::from_raw(3); lookdev::MOUNTAINS.len()],
        };
        scene.spawn_look_dev(Shot::Hero, LookDev { town, fog_cards: None, pose: pose.clone(), figure });
        let frame = |scene: &mut Scene| {
            scene.step();
            let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
            let palettes: Vec<usize> = packet
                .skinned
                .iter()
                .map(|skinned| packet.palette(skinned).expect("in range").len())
                .collect();
            let head = packet.characters[0].lighting.gi.head;
            scene.end_frame();
            (palettes, head)
        };
        assert_eq!(frame(&mut scene), (vec![2], Some(figure.head)));
        assert_eq!(frame(&mut scene), (vec![], Some(figure.head)), "a held pose is sent once");

        // The same pose again sends nothing, only a replaced mesh does.
        scene.hold_character(pose.clone(), figure);
        assert_eq!(frame(&mut scene).0, Vec::<usize>::new());
        scene.ecs.world_mut().resource_mut::<RenderExtract>().resend_poses();
        assert_eq!(frame(&mut scene).0, [2], "a replaced mesh's instance starts over");
        assert_eq!(frame(&mut scene).0, Vec::<usize>::new());

        // Another skeleton's pose and figure go out in the next frame, once.
        let taller = Figure { head: Vec3::new(0.0, 1.6, 0.0), ..figure };
        scene.hold_character(RenderPose::new(vec![lifted; 3], vec![0.5]), taller);
        assert_eq!(frame(&mut scene), (vec![3], Some(taller.head)), "the rig finds the new head");
        assert_eq!(frame(&mut scene).0, Vec::<usize>::new());
    }

    /// A small humanoid for clips: hips, a spine, a head, and two feet, each a joint of the palette, and the rest of a
    /// body's limbs, which no skin is on.
    pub(super) mod clips {
        use sapphire_anim::{
            CharacterPose, Clip, Joint, JointTransform, PackedRotation, RotationTrack, Skeleton, SpringBones,
            VectorRange, VectorTrack,
        };
        use sapphire_assets::AssetId;
        use sapphire_assets::clip::{DEFAULT_RATE, RootMotion, WeightRange, WeightTrack};
        use sapphire_assets::mesh::SkinBind;
        use sapphire_assets::rig::{CharacterRig, Spring, SpringJoint, SpringTip};
        use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
        use sapphire_render::{InstanceId, MeshHandle};
        use sapphire_world::light_rig::{CharacterLightRig, LightRigId};

        use super::*;
        use crate::anim_graph::GraphScript;
        use crate::bodies::ClipPlayer;
        use crate::bodies::RenderPose;
        use crate::extract::RenderMesh;
        use crate::limbed::limbed;
        use crate::lookdev::FigureJoints;

        const HIPS: [f32; 3] = [0.0, 0.8, 0.0];
        const JOINTS: u32 = 17;

        fn skeleton() -> Skeleton {
            with_body().0
        }

        /// Its bones, and the body that its ragdolls are held to.
        fn with_body() -> (Skeleton, sapphire_body::Body) {
            let joint = |name: &str, parent: Option<u16>, translation: [f32; 3]| Joint {
                name: name.to_owned(),
                parent,
                rest: JointTransform { translation, ..JointTransform::IDENTITY },
            };
            limbed(vec![
                joint("hips", None, HIPS),
                joint("spine", Some(0), [0.0, 0.4, 0.0]),
                joint("head", Some(1), [0.0, 0.3, 0.0]),
                joint("left foot", Some(0), [0.1, -0.7, 0.0]),
                joint("right foot", Some(0), [-0.1, -0.7, 0.0]),
            ])
        }

        /// Over 60 ticks: the head turning a quarter about Y, the hips dropping 0.2 m and
        /// leaning, the second morph target from 0 to 1, and 3 m of root motion.
        pub(in crate::scene) fn clip() -> Clip {
            let half = core::f32::consts::FRAC_1_SQRT_2;
            let drop = VectorRange::enclosing([HIPS, [0.0, 0.6, 0.0]]);
            let root = VectorRange::enclosing([[0.0; 3], [0.0, 0.0, 3.0]]);
            let weight = WeightRange::enclosing([0.0, 1.0]);
            Clip {
                name: "turn".into(),
                skeleton: Some(AssetId::from_bytes([9; 16])),
                joint_count: JOINTS,
                morph_target_count: 2,
                rate: DEFAULT_RATE,
                ticks: 60,
                rotations: vec![
                    RotationTrack { joint: 1, count: 2, first: 0 },
                    RotationTrack { joint: 2, count: 2, first: 2 },
                ],
                translations: vec![VectorTrack { joint: 0, count: 2, first: 0, range: drop }],
                weights: vec![WeightTrack { target: 1, count: 2, first: 0, range: weight }],
                root: Some(RootMotion {
                    joint: 0,
                    translation: VectorTrack { joint: 0, count: 2, first: 2, range: root },
                    rotation: RotationTrack { joint: 0, count: 1, first: 4 },
                }),
                rotation_ticks: vec![0, 60, 0, 60, 0],
                rotation_keys: vec![
                    PackedRotation::encode([0.0, 0.0, 0.0, 1.0]),
                    PackedRotation::encode(Quat::from_rotation_x(0.4).to_array()),
                    PackedRotation::encode([0.0, 0.0, 0.0, 1.0]),
                    PackedRotation::encode([0.0, half, 0.0, half]),
                    PackedRotation::encode([0.0, 0.0, 0.0, 1.0]),
                ],
                vector_ticks: vec![0, 60, 0, 60],
                vector_keys: vec![
                    drop.encode(HIPS),
                    drop.encode([0.0, 0.6, 0.0]),
                    root.encode([0.0; 3]),
                    root.encode([0.0, 0.0, 3.0]),
                ],
                weight_ticks: vec![0, 60],
                weight_keys: vec![weight.encode(0.0), weight.encode(1.0)],
                ..Clip::default()
            }
        }

        fn player() -> ClipPlayer {
            let bytes = skeleton().to_cooked().expect("cooked");
            let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
            let binds: Vec<SkinBind> = (0..5)
                .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
                .collect();
            let pose = CharacterPose::new(skeleton, &binds, &[], vec![0.25, 0.0]);
            ClipPlayer::new(pose, FigureJoints::of_joints(&skeleton_pose_rest(), 2, 0.0, [3, 4]))
        }

        fn skeleton_pose_rest() -> CharacterPose {
            let bytes = skeleton().to_cooked().expect("cooked");
            let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
            CharacterPose::new(skeleton, &[], &[], Vec::new())
        }

        /// The look-dev stage holding the character still.
        fn stage() -> Scene {
            let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
            let pose = RenderPose::new(vec![Affine3A::IDENTITY; 5], vec![0.25, 0.0]);
            let figure = Figure {
                head: Vec3::new(0.0, 1.6, 0.0),
                feet: Vec3::ZERO,
                floor: 0.0,
                body_radius: 0.16,
                face: Quat::IDENTITY,
                expression: FaceExpression::default(),
                binds: ExpressionBinds::NONE,
            };
            let town = TownMeshes {
                plants: [MeshHandle::from_raw(2); 8],
                mountains: [MeshHandle::from_raw(3); lookdev::MOUNTAINS.len()],
            };
            scene.spawn_look_dev(Shot::Hero, LookDev { town, fog_cards: None, pose, figure });
            scene
        }

        /// What one frame's packet says of `id`.
        #[derive(Clone, Debug, PartialEq)]
        struct Drawn {
            palette: Option<Vec<[f32; 12]>>,
            weights: Option<Vec<f32>>,
            moved_to: Option<Vec3>,
            head: Option<Vec3>,
            forward: Vec3,
            body: CharacterBody,
            binds: ExpressionBinds,
            removed: bool,
        }

        fn frame(scene: &mut Scene, clip: &sapphire_anim::ArchivedClip, alpha: f32, id: InstanceId) -> Drawn {
            scene.animate_clip(Some((clip, 0)), alpha);
            let drawn = drawn(scene, alpha, id);
            scene.end_frame();
            drawn
        }

        /// What this frame's packet says of `id`.
        fn drawn(scene: &mut Scene, alpha: f32, id: InstanceId) -> Drawn {
            let packet = scene.frame_packet(alpha, Some((1920, 1080)), &mut ());
            let posed = packet.skinned.iter().find(|skinned| skinned.id == id);
            let palette = posed.map(|skinned| {
                packet.palette(skinned).expect("in range").iter().map(Affine3A::to_cols_array).collect()
            });
            let weights = posed.map(|skinned| packet.morph_weights(skinned).expect("in range").to_vec());
            let moved_to = packet
                .instances
                .changed
                .iter()
                .find(|instance| instance.id == id)
                .map(|instance| instance.transform.transform_point3(Vec3::ZERO));
            let entry = packet.characters.iter().find(|character| character.id == id);
            Drawn {
                palette,
                weights,
                moved_to,
                head: entry.and_then(|entry| entry.lighting.gi.head),
                forward: entry.map_or(Vec3::ZERO, |entry| entry.face.head.forward),
                body: entry.map_or(CharacterBody::default(), |entry| entry.body),
                binds: entry.map_or(ExpressionBinds::NONE, |entry| entry.drive.binds),
                removed: packet.instances.removed.contains(&id),
            }
        }

        /// A graph with `clip()` for its only clip, playing it standing and for the show's moves.
        fn graph() -> sapphire_anim::GraphProgram {
            let mut graph = sapphire_anim::AnimGraph::from_document(
                r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
                    clips: [(name: "turn", source: "15af86bb-67b3-4208-bc54-1618aabf450b")],
                    locomotion: (
                        start: "ground",
                        states: [(name: "ground", plays: Clip(clip: "turn", looping: true))],
                    ),
                    combat: (decay: 5, exit: 5, moves: [
                        (move: "strike", clip: "turn"),
                        (move: "dodge_back", clip: "turn"),
                    ]),
                ))"#,
            )
            .expect("a good document");
            graph.resolve(|_| GRAPH_CLIP);
            graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles")
        }

        pub(in crate::scene) const GRAPH_CLIP: AssetId = AssetId::from_bytes([8; 16]);

        fn driver(table: &ClipTable<'_>) -> GraphDriver {
            let bytes = skeleton().to_cooked().expect("cooked");
            let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
            let binds: Vec<SkinBind> = (0..5)
                .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
                .collect();
            let binding = sapphire_anim::GraphBinding::from_program(&graph(), skeleton, None, 2, table)
                .expect("it binds");
            let pose = CharacterPose::new(skeleton, &binds, &[], vec![0.25, 0.0]);
            let player = sapphire_anim::GraphPlayer::new(Arc::new(binding), pose, 1);
            GraphDriver::new(player, FigureJoints::of_joints(&skeleton_pose_rest(), 2, 0.0, [3, 4]))
        }

        #[test]
        fn replacing_a_rooted_clip_with_a_rootless_clip_restores_its_base() {
            let bytes = clip().to_cooked().expect("cooked");
            let rooted = Clip::read(&bytes).expect("rooted clip");
            let mut rootless = clip();
            rootless.root = None;
            rootless.rotation_ticks.truncate(4);
            rootless.rotation_keys.truncate(4);
            rootless.vector_ticks.truncate(2);
            rootless.vector_keys.truncate(2);
            let bytes = rootless.to_cooked().expect("cooked");
            let rootless = Clip::read(&bytes).expect("rootless clip");
            let mut scene = stage();
            scene.play_clip(player().with_root_motion(true));
            let character = scene.character;
            let base = scene.ecs.world().get::<RenderTransform>(character).expect("transform").0;
            for _ in 0..15 {
                scene.step();
            }
            scene.animate_clip(Some((rooted, 0)), 1.0);
            assert_ne!(scene.ecs.world().get::<RenderTransform>(character).expect("transform").0, base);
            scene.animate_clip(Some((rootless, 1)), 1.0);
            assert_eq!(scene.ecs.world().get::<RenderTransform>(character).expect("transform").0, base);
        }

        /// A frame of `driver`'s ragdoll under a clip: from the start of `starts`, still, for a drop that waits to begin.
        fn drop_frame(
            driver: &mut RagdollDriver,
            pose: &mut CharacterPose,
            starts: Option<&sapphire_anim::ArchivedClip>,
            ticks: f64,
            place: (&Mat4, &Ground),
            quality: sapphire_ragdoll::RagdollQuality,
        ) -> (bool, sapphire_ragdoll::RagdollWork) {
            if let Some(clip) = starts {
                pose.sample(clip, 0.0);
                driver.keep_motion(ticks, None, |_, _| ());
            }
            driver.frame_posed(pose, (starts.is_some(), None), ticks, place, quality)
        }

        /// The test skeleton's hips and spine as a ragdoll of two bodies (M6 A10).
        fn ragdoll() -> RagdollDriver {
            use sapphire_assets::ragdoll::{BodyShape, RagdollBody, RagdollJoint};
            let profile = sapphire_ragdoll::RagdollProfile {
                bodies: vec![
                    RagdollBody {
                        joint: 0,
                        shape: BodyShape::Box { half_extents: Vec3::new(0.15, 0.1, 0.1) },
                        offset: Vec3::ZERO,
                        turn: Quat::IDENTITY,
                    },
                    RagdollBody {
                        joint: 1,
                        shape: BodyShape::Capsule { half_height: 0.1, radius: 0.1 },
                        offset: Vec3::new(0.0, 0.2, 0.0),
                        turn: Quat::IDENTITY,
                    },
                ],
                joints: vec![RagdollJoint {
                    parent: 0,
                    child: 1,
                    anchor_in_parent: Vec3::new(0.0, 0.4, 0.0),
                    anchor_in_child: Vec3::new(0.0, -0.2, 0.0),
                }],
            };
            RagdollDriver::new(&profile, with_body().1.into(), &skeleton_pose_rest())
                .expect("a valid ragdoll")
        }

        /// A terrain's height field 16 m square, rising 1 in 10 along +X, in a world of its own.
        fn terrain_world() -> (PhysicsWorld, sapphire_ragdoll::RagdollShape) {
            use sapphire_physics::{ColliderId, Group, HeightField, Pose, StaticCollider, StaticShape};
            // 0.1 m a column: a sample is a ten-thousandth of a metre.
            let (columns, rows) = (17_u32, 17_u32);
            let heights = (0..rows).flat_map(|_| (0..columns).map(|i| (i * 1_000) as u16)).collect();
            let field = HeightField {
                spacing: 1.0,
                columns,
                rows,
                height_min: 0.0,
                height_max: 6.5535,
                heights,
                holes: vec![0; HeightField::hole_words(columns, rows)].into(),
            };
            let world = PhysicsWorld::new(
                vec![StaticCollider {
                    id: ColliderId(0),
                    shape: StaticShape::HeightField(field),
                    pose: Pose::at(Vec3::new(-8.0, 0.0, -8.0)),
                    memberships: Group::World.mask(),
                }],
                0,
            )
            .expect("a valid field");
            let normal = Vec3::new(-0.1, 1.0, 0.0).normalize();
            let surface = sapphire_ragdoll::RagdollShape::Plane {
                normal,
                offset: normal.dot(Vec3::new(0.0, 0.8, 0.0)),
            };
            (world, surface)
        }

        /// Thrown down at 6 m/s and along the terrain's rise at 3 m/s over its height field of 1 m
        /// squares, in frames of 1/15 s, from heights a centimetre apart across more than a gather's
        /// cycle of fall (the model's origin 0 to 1.5 m over the terrain), so that for some the landing
        /// frame starts inside what was last gathered and ends on ground below it, a ragdoll gathers its
        /// ground ahead of each frame's travel, so every probe ends every frame above the terrain and it
        /// sleeps on it, at Desktop-High's quality and Mobile-Low's (M6 A10's reviews: gathering only
        /// once the ragdoll's box left what was gathered let such a frame step onto ground it never
        /// gathered, and through it). A frame this long is six steps, and a box landing askew may end one 31.8 mm in;
        /// the engine's older solver kept it to 20 mm.
        #[test]
        fn a_ragdoll_thrown_over_a_terrain_sleeps_on_it() {
            use crate::ragdolls::{Blow, RagdollSlots};
            use sapphire_ragdoll::RagdollQuality;
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("clip");
            let (world, surface) = terrain_world();
            let ground = Ground::on(&world);
            let frame_ticks = f64::from(TICK_HZ) / 15.0;
            let throw = Blow { velocity: Vec3::new(3.0, -6.0, 0.0), spin: Vec3::ZERO };
            let heights = (0..=150).map(|centimetres| centimetres as f32 / 100.0);
            let qualities = [RagdollQuality::DESKTOP_HIGH, RagdollQuality::MOBILE_LOW];
            for (up, quality) in heights.flat_map(|up| qualities.map(|quality| (up, quality))) {
                let height = format!("{quality:?} from {up} m up");
                let mut driver = ragdoll();
                let (mut slots, mut pose) = (RagdollSlots::new(1), skeleton_pose_rest());
                let place = Mat4::from_translation(Vec3::new(-2.0, 0.6 + up, 0.0));
                driver.ask(throw);
                assert!(driver.take_slot(&mut slots));
                drop_frame(&mut driver, &mut pose, Some(clip), 0.0, (&place, &ground), quality);
                assert!(driver.is_active(), "{height}: started");
                let mut frames = 0_u32;
                while driver.is_due(&place, &ground) {
                    frames += 1;
                    let ticks = f64::from(frames) * frame_ticks;
                    drop_frame(&mut driver, &mut pose, None, ticks, (&place, &ground), quality);
                    assert!(frames < 15 * 8, "{height}: never slept");
                    let above = driver.ragdoll().clearance(&surface);
                    assert!(above > -0.035, "{height}: {above} m under the terrain at frame {frames}");
                }
                let lowest = driver.ragdoll().clearance(&surface);
                assert!(driver.is_active() && lowest < 0.02, "{height}: slept {lowest} m over the terrain");
            }
        }

        #[test]
        fn a_drop_takes_the_current_clips_travel_and_launch_speed() {
            use crate::ragdolls::Blow;
            let bytes = clip().to_cooked().unwrap();
            let clip = Clip::read(&bytes).unwrap();
            let launch = |moving| {
                let mut scene = stage();
                let driver = ragdoll();
                scene.play_clip(player().with_root_motion(moving).with_ragdoll(driver));
                let entity = scene.character;
                for _ in 0..8 {
                    scene.step();
                }
                scene.animate_clip(Some((clip, 0)), 1.0);
                let mut player = scene.world_mut().get_mut::<ClipPlayer>(entity).unwrap();
                player.ragdoll_mut().unwrap().ask(Blow::default());
                [0, 1].map(|_| {
                    scene.step();
                    scene.animate_clip(Some((clip, 0)), 1.0);
                    let mut player = scene.world_mut().get_mut::<ClipPlayer>(entity).unwrap();
                    player.ragdoll_mut().unwrap().ragdoll().bodies().next().unwrap().0.z
                })
            };
            let [at, next] = launch(true);
            let [still, after] = launch(false);
            assert!((at - still - 0.45).abs() < 0.001, "nine ticks of root travel");
            assert!((next - after - (at - still) - 0.05).abs() < 0.005, "another tick in flight");
        }

        /// Poses a clip's character `ticks` in, where its owner stands it and not its clip.
        fn run_owned(
            scene: &mut Scene,
            entity: Entity,
            clip: &sapphire_anim::ArchivedClip,
            ticks: f64,
            root: Mat4,
        ) {
            use crate::bodies::{ClipEvaluation, Drawn, Listed, SpringTurn};
            let world = scene.ecs.world_mut();
            let mut query = world.query::<(
                &mut ClipPlayer,
                &mut RenderPose,
                &mut Figure,
                &mut CharacterLightRig,
                &mut RenderTransform,
            )>();
            let (mut player, render, figure, rig, transform) = query.get_mut(world, entity).unwrap();
            if let Some(fall) = player.ragdoll_mut() {
                fall.take_slot(&mut scene.ragdoll_slots);
            }
            let turn = SpringTurn { run: false, floor: false, wind: Vec3::ZERO };
            let frame = (Some((ticks % 60.0) as f32), ticks, turn);
            let (drawn, listed) = (Drawn::new(render, figure, rig), Listed::standing(entity, root));
            let quality = sapphire_ragdoll::RagdollQuality::MOBILE_LOW;
            ClipEvaluation::new(player, drawn, transform, listed, frame, quality).run(clip, &scene.ground);
        }

        /// A clip's drop sets off as fast at any frame rate, turning and travelling as its clip did: a key's motion over
        /// a key's time. So does one its owner moves, by that travel alone, whatever root its clip has.
        #[test]
        fn a_drop_sets_off_as_fast_at_any_frame_rate() {
            use crate::ragdolls::Blow;
            let bytes = clip().to_cooked().unwrap();
            let clip = Clip::read(&bytes).unwrap();
            let sets_off = |lengths: &[f64], moved: Option<bool>| {
                let mut scene = stage();
                let driver = ragdoll();
                scene.play_clip(player().with_root_motion(moved != Some(false)).with_ragdoll(driver));
                let entity = scene.character;
                let (mut at, mut steps, mut asked) = (0.0_f64, 0, false);
                let (mut first, mut last) = (None, None);
                for length in lengths.iter().cycle() {
                    at += length;
                    while f64::from(steps) < at.floor() + 1.0 {
                        scene.step();
                        steps += 1;
                    }
                    let mut player = scene.world_mut().get_mut::<ClipPlayer>(entity).unwrap();
                    if at >= 20.0 && !std::mem::replace(&mut asked, true) {
                        player.ragdoll_mut().unwrap().ask(Blow::default());
                    }
                    if moved.is_some() {
                        // Its owner has it at 4 m/s the other way.
                        let place = Mat4::from_translation(Vec3::Z * (at / -15.0) as f32);
                        run_owned(&mut scene, entity, clip, at, place);
                    } else {
                        scene.animate_clip(Some((clip, 0)), at.fract() as f32);
                    }
                    let mut player = scene.world_mut().get_mut::<ClipPlayer>(entity).unwrap();
                    let fall = player.ragdoll_mut().unwrap();
                    if !fall.is_active() {
                        continue;
                    }
                    let bodies: Vec<Vec3> = fall.ragdoll().bodies().map(|(place, _)| place).collect();
                    let (from, _) = first.get_or_insert_with(|| (at, bodies.clone()));
                    if at - *from > 8.5 {
                        break;
                    }
                    last = Some((at, bodies));
                }
                let ((from, first), (to, last)) = (first.unwrap(), last.unwrap());
                let seconds = ((to - from) / 60.0) as f32;
                let along = Vec3::new(1.0, 0.0, 1.0);
                let speeds = first.iter().zip(&last).map(|(from, to)| (*to - *from) / seconds * along);
                speeds.collect::<Vec<Vec3>>()
            };
            for moved in [None, Some(false), Some(true)] {
                let even = sets_off(&[1.0], moved);
                let goes_on =
                    |speed: &Vec3| if moved.is_some() { (speed.z + 4.0).abs() < 0.3 } else { speed.z > 2.0 };
                assert!(even.iter().all(goes_on), "moved {moved:?}, it goes on: {even:?}");
                for lengths in [&[4.0][..], &[2.0], &[60.0 / 144.0], &[0.4, 1.3, 2.1, 0.7, 3.2]] {
                    for (speed, even) in sets_off(lengths, moved).iter().zip(&even) {
                        let off = speed.distance(*even) / even.length();
                        assert!(off < 0.03, "{lengths:?}, moved {moved:?}: {speed} for {even}");
                    }
                }
            }
        }

        /// A clip that's held still stands where its owner has it on each frame. So a drop as it's let go sets off as it
        /// has just been moved: on, or not at all once it has stopped.
        #[test]
        fn a_held_clips_drop_sets_off_as_its_owner_has_just_moved_it() {
            use crate::anim_levels::AnimPace;
            let bytes = clip().to_cooked().unwrap();
            let clip = Clip::read(&bytes).unwrap();
            for stops in [false, true] {
                let mut scene = stage();
                let driver = ragdoll();
                scene.play_clip(player().with_root_motion(false).with_ragdoll(driver));
                let entity = scene.character;
                let mut hips = Vec::new();
                for tick in 1..=112_u8 {
                    scene.step();
                    if tick == 110 {
                        let mut player = scene.world_mut().get_mut::<ClipPlayer>(entity).unwrap();
                        player.ragdoll_mut().unwrap().ask(crate::ragdolls::Blow::default());
                    }
                    // 4 m/s, for a second at least.
                    let ran = if stops { tick.min(60) } else { tick };
                    let place = Mat4::from_translation(Vec3::X * f32::from(ran) / 15.0);
                    scene.pose_frame(
                        &mut (),
                        |_, _, _| false,
                        |scene, (), list| {
                            scene.list_own(list, Some((clip, 0)), false, 1.0);
                            list.stand(entity, place);
                            if (20..110).contains(&tick) {
                                list.set_pace(entity, AnimPace::Hold { off_screen: true });
                            }
                        },
                        |scene, (), listed| scene.pose_own(listed, Some(clip), None),
                        |_, (), _| (),
                    );
                    let mut player = scene.world_mut().get_mut::<ClipPlayer>(entity).unwrap();
                    let fall = player.ragdoll_mut().unwrap();
                    hips.extend(fall.is_active().then(|| fall.ragdoll().bodies().next().unwrap().0.x));
                }
                assert_eq!(hips.len(), 3);
                let speed = (hips[2] - hips[0]) * 30.0;
                let wanted = if stops { 0.0 } else { 4.0 };
                assert!((speed - wanted).abs() < 0.2, "stops {stops}: {speed} m/s");
            }
        }

        #[test]
        fn a_lost_fall_restores_a_zero_tick_clip() {
            use crate::ragdolls::Blow;
            let held = Clip {
                name: "held".into(),
                skeleton: clip().skeleton,
                joint_count: JOINTS,
                morph_target_count: 2,
                rate: DEFAULT_RATE,
                ..Clip::default()
            };
            let bytes = held.to_cooked().unwrap();
            let clip = Clip::read(&bytes).unwrap();
            let mut scene = stage();
            let mut driver = ragdoll();
            driver.ask(Blow::default());
            scene.play_clip(player().with_ragdoll(driver));
            for _ in 0..500 {
                scene.step();
                scene.animate_clip(Some((clip, 0)), 1.0);
                if scene.anim_stats().ragdolls_lost == 1 {
                    break;
                }
            }
            assert_eq!(scene.anim_stats().ragdolls_lost, 1);
            let pose = scene.world().get::<RenderPose>(scene.character).unwrap().palette();
            assert!((pose[0].translation.y - HIPS[1]).abs() < 0.001);
        }

        /// The one root a pose moves: a clip that gets its character back from a lost fall draws it that same frame
        /// where the clip has got to, and everyone who reads the frame is told so.
        #[test]
        fn a_lost_fall_leaves_its_character_where_the_clip_has_it() {
            use crate::ragdolls::Blow;
            let bytes = clip().to_cooked().unwrap();
            let clip = Clip::read(&bytes).unwrap();
            let [mut falling, mut walking] = [true, false].map(|falls| {
                let mut scene = stage();
                let mut driver = ragdoll();
                if falls {
                    driver.ask(Blow::default());
                }
                scene.play_clip(player().with_ragdoll(driver));
                scene
            });
            let place = |scene: &Scene| {
                let listed = scene.finished().unwrap().root_of(scene.character).unwrap();
                let drawn = scene.world().get::<RenderTransform>(scene.character).unwrap().0;
                assert_eq!(listed, drawn);
                listed
            };
            let mut apart = false;
            for _ in 0..500 {
                for scene in [&mut falling, &mut walking] {
                    scene.step();
                    scene.animate_clip(Some((clip, 0)), 1.0);
                }
                if falling.anim_stats().ragdolls_lost == 1 {
                    assert!(apart, "a fall keeps its place while the clip walks on");
                    assert_eq!(place(&falling), place(&walking));
                    return;
                }
                apart |= place(&falling) != place(&walking);
            }
            panic!("it never fell past everything");
        }

        /// A drop falling past everything (a world with nothing in it) is ended after `LOST_AFTER` in
        /// the air: its slot goes back and it is counted once; a pose gone to NaN is ended at once, the
        /// same way, stepping nothing (M6 A10).
        #[test]
        fn a_lost_drop_gives_its_slot_back_and_is_counted() {
            use crate::ragdolls::{Blow, LOST_AFTER, RagdollSlots};
            use sapphire_ragdoll::RagdollQuality;
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("clip");
            let empty = Ground::default();
            let quality = RagdollQuality::DESKTOP_HIGH;
            let frame_ticks = f64::from(TICK_HZ) / 30.0;
            let (mut driver, mut slots, mut pose) = (ragdoll(), RagdollSlots::new(1), skeleton_pose_rest());
            driver.ask(Blow::default());
            assert!(driver.take_slot(&mut slots));
            drop_frame(&mut driver, &mut pose, Some(clip), 0.0, (&Mat4::IDENTITY, &empty), quality);
            assert_eq!((driver.is_active(), slots.held()), (true, 1));
            let mut frames = 0_u32;
            while driver.is_active() {
                frames += 1;
                let ticks = f64::from(frames) * frame_ticks;
                drop_frame(&mut driver, &mut pose, None, ticks, (&Mat4::IDENTITY, &empty), quality);
                assert!(frames <= 30 * 4, "never ended");
            }
            let seconds = frames as f32 / 30.0;
            assert!((LOST_AFTER..LOST_AFTER + 0.05).contains(&seconds), "ended after {seconds} s");
            assert_eq!((slots.held(), driver.take_lost(), driver.take_lost()), (0, true, false));
            assert!(!driver.is_due(&Mat4::IDENTITY, &empty), "nothing waits");

            // Started where nothing is finite: the next frame steps nothing and ends it.
            let nowhere = Mat4::from_translation(Vec3::NAN);
            driver.ask(Blow::default());
            assert!(driver.take_slot(&mut slots));
            drop_frame(&mut driver, &mut pose, Some(clip), 0.0, (&nowhere, &empty), quality);
            assert!(driver.is_active());
            let (wrote, work) =
                drop_frame(&mut driver, &mut pose, None, frame_ticks, (&Mat4::IDENTITY, &empty), quality);
            assert!(!wrote && !work.stepped, "{work:?}");
            assert_eq!((driver.is_active(), slots.held(), driver.take_lost()), (false, 0, true));
        }

        /// A sleeping ragdoll whose character's transform moves is placed again once, its pose written
        /// against the new transform without a step, and is then not due again (M6 A10).
        #[test]
        fn a_sleeping_ragdoll_is_placed_again_when_its_character_moves() {
            use crate::ragdolls::{Blow, RagdollBed, RagdollSlots};
            use sapphire_ragdoll::RagdollQuality;
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("clip");
            let quality = RagdollQuality::DESKTOP_HIGH;
            let frame_ticks = f64::from(TICK_HZ) / 30.0;
            let ground = Ground::on(&RagdollBed::Floor.world());
            let (mut driver, mut slots, mut pose) = (ragdoll(), RagdollSlots::new(1), skeleton_pose_rest());
            let place = Mat4::IDENTITY;
            driver.ask(Blow::default());
            assert!(driver.take_slot(&mut slots));
            drop_frame(&mut driver, &mut pose, Some(clip), 0.0, (&place, &ground), quality);
            let mut frames = 0_u32;
            while driver.is_due(&place, &ground) {
                frames += 1;
                let ticks = f64::from(frames) * frame_ticks;
                drop_frame(&mut driver, &mut pose, None, ticks, (&place, &ground), quality);
                assert!(frames < 30 * 8, "never slept");
            }
            assert!(driver.is_active() && driver.ragdoll().is_asleep());
            let moved = Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
            assert!(driver.is_due(&moved, &ground), "due once the character moved");
            let root = pose.locals()[0].translation;
            let ticks = f64::from(frames + 1) * frame_ticks;
            let (wrote, work) = drop_frame(&mut driver, &mut pose, None, ticks, (&moved, &ground), quality);
            assert!(wrote && !work.stepped, "{work:?}");
            assert!((pose.locals()[0].translation - root).length() > 0.5, "placed against the new transform");
            assert!(!driver.is_due(&moved, &ground), "then not again");
        }

        /// A drop asked for while the clip holds still (no new position to draw, as at a held clip's
        /// end) starts from where the clip was last drawn (M6 A10).
        #[test]
        fn a_drop_asked_while_the_clip_holds_still_starts() {
            use crate::ragdolls::RagdollBed;
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("clip");
            let mut scene = stage();
            scene.stand_on(&RagdollBed::Floor.world());
            let driver = ragdoll();
            scene.play_clip(player().with_root_motion(false).with_ragdoll(driver));
            let character = scene.character;
            scene.step();
            scene.animate_clip(Some((clip, 0)), 1.0);
            scene.end_frame();
            // The clock held: the clip gives no new position.
            let mut playing = scene.ecs.world_mut().get_mut::<ClipPlayer>(character).expect("a player");
            playing.ragdoll_mut().expect("its ragdoll").ask(RagdollBed::Floor.throw());
            scene.animate_clip(Some((clip, 0)), 1.0);
            scene.end_frame();
            let stats = scene.anim_stats();
            assert_eq!(stats.ragdolls, 1, "started: {stats:?}");
            let playing = scene.ecs.world().get::<ClipPlayer>(character).expect("a player");
            assert!(playing.ragdoll_holds());
        }

        /// On every tier a drop asked for past the cap is refused and the clip plays on; one asked for
        /// once a slot is free poses the character from that frame, a frozen clock holds it to the bit,
        /// and its frames allocate nothing (M6 A10).
        #[test]
        fn a_ragdoll_drop_holds_the_tiers_cap_and_a_frozen_clock() {
            use crate::ragdolls::RagdollBed;
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("clip");
            let world = RagdollBed::Floor.world();
            for (tier, cap) in [
                (TierId::DesktopHigh, 4),
                (TierId::DesktopLow, 2),
                (TierId::MobileHigh, 2),
                (TierId::MobileLow, 1),
            ] {
                let mut scene = stage();
                scene.set_motion_tier(tier);
                scene.stand_on(&world);
                // Every slot held by others' ragdolls.
                let mut others: Vec<_> =
                    (0..cap).map(|_| scene.ragdoll_slots.take().expect("room")).collect();
                let mut driver = ragdoll();
                driver.ask(RagdollBed::Floor.throw());
                scene.play_clip(player().with_root_motion(false).with_ragdoll(driver));
                let character = scene.character;
                let frame = |scene: &mut Scene, step: bool| {
                    if step {
                        scene.step();
                    }
                    scene.animate_clip(Some((clip, 0)), 1.0);
                    scene.end_frame();
                    scene.anim_stats()
                };
                let refused = frame(&mut scene, true);
                assert_eq!((refused.ragdolls, refused.ragdolls_refused), (cap, 1), "{tier:?}: past the cap");
                let was_active_asking_again = |scene: &mut Scene| {
                    let mut player =
                        scene.ecs.world_mut().get_mut::<ClipPlayer>(character).expect("a player");
                    let active = player.ragdoll_mut().expect("its ragdoll").is_active();
                    player.ragdoll_mut().expect("its ragdoll").ask(RagdollBed::Floor.throw());
                    active
                };
                assert!(!was_active_asking_again(&mut scene), "{tier:?}: refused, the clip plays on");

                // A slot given back, the drop asked for again starts.
                scene.ragdoll_slots.give_back(others.pop().expect("one"));
                let started = frame(&mut scene, true);
                assert_eq!((started.ragdolls, started.ragdolls_refused), (cap, 0), "{tier:?}");
                let stepped = frame(&mut scene, true);
                assert_eq!(
                    (stepped.ragdolls_stepped, stepped.ragdoll_bodies),
                    (1, 2),
                    "{tier:?}: {stepped:?}"
                );
                assert!(stepped.ragdoll_substeps >= 2, "{stepped:?}");

                // A frozen clock: no step, nothing moves.
                let palette = |scene: &Scene| {
                    scene.ecs.world().get::<RenderPose>(character).expect("a pose").palette().to_vec()
                };
                let held = palette(&scene);
                for _ in 0..5 {
                    assert_eq!(frame(&mut scene, false).ragdolls_stepped, 0, "{tier:?}");
                }
                assert_eq!(palette(&scene), held, "{tier:?}: a frozen clock moved the ragdoll");

                // Its frames allocate nothing.
                let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                    for _ in 0..30 {
                        frame(&mut scene, true);
                    }
                });
                if sapphire_core::alloc::PER_THREAD_COUNTS {
                    assert_eq!(counts.allocations, 0, "{tier:?}: {counts:?}");
                }
                for slot in others {
                    scene.ragdoll_slots.give_back(slot);
                }

                // Asked again while it holds the pose: thrown at once, nothing kept for after its release.
                let mut playing = scene.ecs.world_mut().get_mut::<ClipPlayer>(character).expect("a player");
                let driver = playing.ragdoll_mut().expect("its ragdoll");
                driver.ask(RagdollBed::Floor.throw());
                assert!(driver.is_due(&Mat4::IDENTITY, &scene.ground), "{tier:?}: the throw wakes it");
                driver.release(&mut scene.ragdoll_slots);
                assert!(
                    !driver.is_due(&Mat4::IDENTITY, &scene.ground),
                    "{tier:?}: released, nothing waits to drop it again"
                );
                let after = frame(&mut scene, true);
                assert_eq!((after.ragdolls, after.ragdolls_stepped), (0, 0), "{tier:?}: the clip has it");

                // A player removed while its ragdoll holds a slot (as a switch to the graph does, or a
                // despawn) gives the slot back: the next drop starts even on a cap of one.
                let mut driver = ragdoll();
                driver.ask(RagdollBed::Floor.throw());
                scene.play_clip(player().with_root_motion(false).with_ragdoll(driver));
                assert_eq!(frame(&mut scene, true).ragdolls, 1, "{tier:?}");
                scene.ecs.world_mut().entity_mut(character).remove::<ClipPlayer>();
                assert_eq!(scene.ragdoll_slots.held(), 0, "{tier:?}: the removed player's slot came back");
                scene.ragdoll_slots.set_cap(1);
                let mut driver = ragdoll();
                driver.ask(RagdollBed::Floor.throw());
                scene.play_clip(player().with_root_motion(false).with_ragdoll(driver));
                let again = frame(&mut scene, true);
                assert_eq!((again.ragdolls, again.ragdolls_refused), (1, 0), "{tier:?}: room for the next");
            }
        }

        /// A fighter the fight says is down breathes no more in the cold (M6 Y7): it isn't listed, so it takes no
        /// breather's slot (one character here: the slot left to the living follows from the listing, untested).
        #[test]
        fn a_fallen_fighter_breathes_no_more() {
            let clip = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&clip).expect("clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(clip))].into_iter());
            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Stand));
            let document = sapphire_world::weather::default_weather();
            let blizzard = document.state("blizzard").expect("shipped");
            scene.set_weather_plan(document, Some(WeatherPlan::always(blizzard)));
            let breathing = |scene: &mut Scene| {
                scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
                scene.end_frame();
                scene.breath_stats().breathing
            };
            assert_eq!(breathing(&mut scene), 1, "before a fight says anything");
            let character = scene.character;
            let mut graph = scene.ecs.world_mut().get_mut::<GraphDriver>(character).expect("a graph");
            graph.set_owner(60.0, false);
            assert_eq!(breathing(&mut scene), 1, "standing");
            let mut graph = scene.ecs.world_mut().get_mut::<GraphDriver>(character).expect("a graph");
            graph.set_owner(61.0, true);
            assert_eq!(breathing(&mut scene), 0, "fallen");
        }

        #[test]
        fn a_replacement_driver_inherits_ground_turns() {
            let bytes = clip().to_cooked().unwrap();
            let clip = Clip::read(&bytes).unwrap();
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(clip))].into_iter());
            let mut next = driver(&table);
            next.continue_from(&driver(&table).with_ground_turn());
            assert!(next.turns_on_ground());
            next.continue_from(&driver(&table));
            assert!(!next.turns_on_ground());
        }

        #[test]
        fn changing_demo_ground_replaces_blocks_and_height() {
            let block = MeshHandle::from_raw(4);
            let mut changed = stage();
            changed.stand_blocks(block, [Mat4::IDENTITY]);
            changed.set_demo_ground(block, IkGround::Step.blocks(), 0.5);
            let previous = changed.ik_blocks[0];
            changed.set_demo_ground(block, IkGround::Slope.blocks(), 0.25);
            let mut fresh = stage();
            fresh.set_demo_ground(block, IkGround::Slope.blocks(), 0.25);
            let place = |scene: &Scene| scene.world().get::<RenderTransform>(scene.character).unwrap().0;
            assert!(place(&changed).abs_diff_eq(place(&fresh), 1e-6));
            assert!(changed.camera().eye().abs_diff_eq(fresh.camera().eye(), 1e-6));
            assert!(changed.world().get_entity(previous).is_err());
            assert!(changed.world().get_entity(changed.scenery_blocks[0]).is_ok());
            assert_eq!(changed.ik_blocks.len(), fresh.ik_blocks.len());
        }

        #[test]
        fn switching_animation_modes_leaves_one_driver() {
            let clip = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&clip).expect("clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(clip))].into_iter());
            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Stand));
            scene.play_clip(player());
            assert!(scene.ecs.world().get::<GraphDriver>(scene.character).is_none());
            assert!(scene.graph_show.is_none());
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Stand));
            assert!(scene.ecs.world().get::<ClipPlayer>(scene.character).is_none());
            assert!(!scene.animating);
        }

        /// The graph pane's live state (M6 T17b): the character's player's own snapshot, read with no
        /// allocation, and none from a scene whose character plays no graph.
        #[test]
        fn the_graph_snapshot_is_the_players_own_and_allocates_nothing() {
            let clip = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&clip).expect("clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(clip))].into_iter());
            let mut scene = stage();
            let mut out = sapphire_anim::GraphSnapshot::default();
            assert!(!scene.graph_snapshot(&mut out), "no graph plays");
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Cancel));
            for _ in 0..3 {
                scene.animate_graph(&table, 1.0);
                scene.end_frame();
            }
            let (read, counts) = sapphire_core::alloc::count_in_scope(|| scene.graph_snapshot(&mut out));
            assert!(read);
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "{counts:?}");
            }
            let mut own = sapphire_anim::GraphSnapshot::default();
            scene
                .ecs
                .world()
                .get::<GraphDriver>(scene.character)
                .expect("the driver")
                .graph_player()
                .debug_snapshot(&mut own);
            assert_eq!(out, own);
            assert!(!out.layers().is_empty(), "a layer plays");
            scene.play_clip(player());
            assert!(!scene.graph_snapshot(&mut out), "a clip plays, not a graph");
        }

        fn graph_frame(scene: &mut Scene, table: &ClipTable<'_>, alpha: f32, id: InstanceId) -> Drawn {
            scene.animate_graph(table, alpha);
            let drawn = drawn(scene, alpha, id);
            scene.end_frame();
            drawn
        }

        #[test]
        fn direct_graph_setup_initializes_only_missing_or_mismatched_poses() {
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut fresh = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
            let id = extract::instance_id(fresh.character);
            fresh.pose_character_by_graph(driver(&table));
            assert_eq!(drawn(&mut fresh, 1.0, id).palette.expect("initial pose").len(), 5);

            let mut scene = stage();
            let entity = scene.character;
            let held = scene.world().get::<RenderPose>(entity).unwrap().clone();
            scene.pose_character_by_graph(driver(&table));
            assert_eq!(scene.world().get::<RenderPose>(entity), Some(&held));
            scene.world_mut().entity_mut(entity).insert(RenderPose::default());
            scene.pose_character_by_graph(driver(&table));
            let pose = scene.world().get::<RenderPose>(entity).unwrap();
            assert!(driver(&table).fits(pose));
        }

        #[test]
        fn clip_and_graph_work_share_one_set_of_ragdoll_events() {
            let bytes = clip().to_cooked().unwrap();
            let cooked = Clip::read(&bytes).unwrap();
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut scene = stage();
            let clock = scene.ecs.world_mut().resource_mut::<WorldClock>().new_entity_clock();
            let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: Vec3::Y };
            let other = scene
                .ecs
                .world_mut()
                .spawn((RenderMesh(MeshHandle::from_raw(0)), RenderTransform::default(), rig, clock))
                .id();
            scene.start_clip(other, player());
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Cancel));
            assert!(scene.animating);
            scene.ragdoll_slots.note_lost();
            for lost in [1, 0] {
                scene.step();
                scene.animate_own(Some((cooked, 0)), Some(&table), 1.0);
                let stats = scene.anim_stats();
                assert_eq!((stats.characters, stats.evaluated, stats.ragdolls_lost), (2, 2, lost));
            }
        }

        /// The graph writes what a clip does, and its actor places the character: the first frame
        /// is posed, and a move's root motion comes from the simulation, with no clip's in it.
        #[test]
        fn a_graph_poses_the_character_and_its_actor_places_it() {
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Cancel));
            let id = extract::instance_id(scene.character);

            let first = graph_frame(&mut scene, &table, 1.0, id);
            let palette = first.palette.clone().expect("posed at once");
            assert_eq!(palette.len(), 5);
            assert_eq!(scene.anim_stats().characters, 1);
            assert_eq!(scene.anim_stats().evaluated, 1);
            assert_eq!(scene.anim_stats().joints, JOINTS);

            // The clip's own root motion is 3 m over its 60 ticks: none of it shows. The strike's root
            // has it 0.35 m forward by tick 20 of the move, and then the dodge takes it 1.33 m back.
            let mut farthest = 0.0_f32;
            for _ in 0..50 {
                scene.step();
                let drawn = graph_frame(&mut scene, &table, 1.0, id);
                assert_ne!(drawn.palette.clone().expect("every tick"), palette, "the pose moved");
                if let Some(moved) = drawn.moved_to {
                    farthest = farthest.min(moved.z);
                    assert!(moved.z.abs() < 1.5, "the simulation's, not the clip's: {moved}");
                }
            }
            assert!(farthest < -0.5, "the dodge's travel: {farthest}");
        }

        /// What the snow and the grass are pressed by: the frame says the jumping character stands on the ground until
        /// it leaves it, in the air at the jump's top too, and on it again once it lands.
        #[test]
        fn a_jump_leaves_the_packets_character_in_the_air() {
            use sapphire_render::Footing;
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Jump));
            let id = extract::instance_id(scene.character);
            let (mut standing, mut highest) = (Vec::new(), (0.0_f32, None));
            for _ in 0..120 {
                scene.step();
                let body = graph_frame(&mut scene, &table, 1.0, id).body;
                let ground = match body.footing {
                    Footing::On(height) => Some(height),
                    Footing::Air => None,
                    Footing::Unknown => panic!("the stage always says"),
                };
                if standing.last() != Some(&ground.is_some()) {
                    standing.push(ground.is_some());
                }
                if body.base.y > highest.0 {
                    highest = (body.base.y, Some(body.footing));
                }
            }
            assert_eq!(standing, [true, false, true]);
            assert_eq!(highest.1, Some(Footing::Air), "at the top");
            assert!(highest.0 > 1.0, "{highest:?}");
        }

        /// M5 C5: a face asked for while the graph's clock stands still is drawn at once, over the pose's
        /// morph weights, which stay the pose's; and with nothing asked a frame touches nothing.
        #[test]
        fn a_face_draws_over_the_pose_and_leaves_the_pose_its_own() {
            use sapphire_anim::{FaceLayer, FaceOrder};
            use sapphire_assets::rig::{CharacterRig, Expression, ExpressionOverride, ExpressionPreset};

            let happy = Expression {
                name: "happy".to_owned(),
                preset: Some(ExpressionPreset::Happy),
                binary: false,
                override_blink: ExpressionOverride::None,
                override_look_at: ExpressionOverride::None,
                override_mouth: ExpressionOverride::None,
                morph_targets: vec![sapphire_assets::rig::MorphTargetWeight { target: 1, weight: 1.0 }],
                material_colors: vec![sapphire_assets::rig::MaterialColorBind {
                    slot: 0,
                    color: sapphire_assets::rig::MaterialColor::Base,
                    value: [1.0, 0.0, 0.0, 1.0],
                }],
                texture_transforms: Vec::new(),
            };
            let rig = CharacterRig {
                morph_target_count: 2,
                material_slot_count: 1,
                expressions: vec![happy],
                ..CharacterRig::default()
            };
            let rig = rig.to_cooked().expect("cooked");
            let face = FaceLayer::new(CharacterRig::read(&rig).expect("a rig"), 2, None);
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut scene = stage();
            // Into a hit's stop, as `a_stopped_clock_costs_a_graph_nothing` has it: frames with nothing to do.
            scene.play_graph(driver(&table).with_face(face), GraphShow::new(GraphScript::Hitstop));
            let id = extract::instance_id(scene.character);
            let character = scene.character;
            let mut weights = None;
            for _ in 0..32 {
                scene.step();
                weights = graph_frame(&mut scene, &table, 1.0, id).weights.or(weights);
            }
            let pose = scene.graph_drawn(character).expect("it plays").pose().weights().to_vec();
            assert_eq!(weights, Some(pose.clone()), "an idle face is the pose's to the bit");
            let drawn = graph_frame(&mut scene, &table, 1.0, id);
            assert_eq!((drawn.weights, scene.anim_stats().evaluated), (None, 0), "nothing to do");
            let order = FaceOrder {
                key: 1,
                expression: sapphire_core::Name::new("happy"),
                weight: 0.5,
                blend: 0.0,
                since: 0.0,
            };
            {
                let mut driver = scene.ecs.world_mut().get_mut::<GraphDriver>(character).expect("it plays");
                driver.face_mut().expect("a face").show(order);
            }
            let drawn = graph_frame(&mut scene, &table, 1.0, id);
            assert_eq!(scene.anim_stats().evaluated, 0, "the graph still has nothing to do");
            assert_eq!(drawn.binds.slots().len(), 1, "the face changed the material on a held pose");
            assert_eq!(drawn.weights, Some(vec![pose[0], (pose[1] + 0.5).min(1.0)]), "but the face did");
            let own = scene.graph_drawn(character).expect("it plays").pose().weights();
            assert_eq!(own, pose, "the pose's own are the pose's");
            assert_eq!(
                graph_frame(&mut scene, &table, 1.0, id).weights,
                None,
                "a settled face writes nothing"
            );
            for _ in 0..20 {
                scene.step();
                let moving = graph_frame(&mut scene, &table, 1.0, id);
                if scene.anim_stats().evaluated > 0 {
                    assert_eq!(moving.binds, drawn.binds, "a body update retains the material");
                    return;
                }
            }
            panic!("the graph never left hit stop");
        }

        /// A face of two presets on the test mesh's two targets: `aa` on the first, and `happy` on the second,
        /// which blends the mouth away by its weight, as the character's VRM's smile does.
        fn smiling_face() -> Option<sapphire_anim::FaceLayer> {
            use sapphire_assets::rig::{CharacterRig, Expression, ExpressionOverride, ExpressionPreset};
            let preset = |preset: ExpressionPreset, target: u32, mouth: ExpressionOverride| Expression {
                name: preset.name().to_owned(),
                preset: Some(preset),
                binary: false,
                override_blink: ExpressionOverride::None,
                override_look_at: ExpressionOverride::None,
                override_mouth: mouth,
                morph_targets: vec![sapphire_assets::rig::MorphTargetWeight { target, weight: 1.0 }],
                material_colors: Vec::new(),
                texture_transforms: Vec::new(),
            };
            let expressions = vec![
                preset(ExpressionPreset::Aa, 0, ExpressionOverride::None),
                preset(ExpressionPreset::Happy, 1, ExpressionOverride::Blend),
            ];
            let rig = CharacterRig { morph_target_count: 2, expressions, ..CharacterRig::default() };
            let rig = rig.to_cooked().expect("cooked");
            sapphire_anim::FaceLayer::new(CharacterRig::read(&rig).expect("a rig"), 2, None)
        }

        /// M6 A23's rule, on the stage: a smile keyed as a curve under a voiced line leaves the mouth to the line's
        /// visemes and shows the smile, where the same smile as a face key shuts the mouth by its VRM override.
        #[test]
        fn a_smile_curve_under_a_line_keeps_the_mouth_moving() {
            use sapphire_anim::{FaceOrder, Mouth};
            use sapphire_core::Name;

            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let drawn_with = |show: &dyn Fn(&mut sapphire_anim::FaceLayer)| {
                let mut scene = stage();
                scene.play_graph(
                    driver(&table).with_face(smiling_face()),
                    GraphShow::new(GraphScript::Hitstop),
                );
                let id = extract::instance_id(scene.character);
                for _ in 0..8 {
                    scene.step();
                    graph_frame(&mut scene, &table, 1.0, id);
                }
                let character = scene.character;
                {
                    let mut driver =
                        scene.ecs.world_mut().get_mut::<GraphDriver>(character).expect("it plays");
                    let face = driver.face_mut().expect("a face");
                    // The line says `aa`, fully.
                    face.set_mouth(Mouth::open(1.0));
                    show(face);
                }
                graph_frame(&mut scene, &table, 1.0, id).weights.expect("the face moved")
            };
            let curve = drawn_with(&|face| face.set_curves([(Name::new("happy"), 1.0)]));
            assert_eq!(curve, [1.0, 1.0], "the line's `aa` and the curve's smile");
            let keyed = drawn_with(&|face| {
                face.show(FaceOrder {
                    key: 1,
                    expression: Name::new("happy"),
                    weight: 1.0,
                    blend: 0.0,
                    since: 0.0,
                });
            });
            assert_eq!(
                keyed,
                [0.0, 1.0],
                "a face key's smile shuts the mouth, as it did before the face lane"
            );
        }

        /// M6 A23: a face clip, a clip block of the character's graph keying morph weights alone, plays its morph
        /// over the pose while the body plays its row: the pose's own weight on the target it doesn't key, and the
        /// body's joints, are the row's. A body clip, or a name the graph lacks, is refused and plays nothing.
        #[test]
        fn a_face_clip_plays_its_morphs_while_the_body_plays_its_row() {
            use sapphire_core::Name;
            const FACE_CLIP: AssetId = AssetId::from_bytes([7; 16]);
            let wince = {
                let weight = WeightRange::enclosing([0.0, 1.0]);
                Clip {
                    name: "wince".into(),
                    skeleton: Some(AssetId::from_bytes([9; 16])),
                    joint_count: JOINTS,
                    morph_target_count: 2,
                    rate: DEFAULT_RATE,
                    ticks: 60,
                    weights: vec![WeightTrack { target: 0, count: 2, first: 0, range: weight }],
                    weight_ticks: vec![0, 60],
                    weight_keys: vec![weight.encode(0.0), weight.encode(1.0)],
                    ..Clip::default()
                }
            };
            let mut graph = sapphire_anim::AnimGraph::from_document(
                r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
                    clips: [
                        (name: "turn", source: "15af86bb-67b3-4208-bc54-1618aabf450b"),
                        (name: "wince", source: "4b0b5e8e-8f0c-4d36-9b8f-3f7a3a1c2d10"),
                    ],
                    locomotion: (
                        start: "ground",
                        states: [(name: "ground", plays: Clip(clip: "turn", looping: true))],
                    ),
                    combat: (decay: 5, exit: 5, moves: [
                        (move: "strike", clip: "turn"),
                        (move: "dodge_back", clip: "turn"),
                    ]),
                ))"#,
            )
            .expect("a good document");
            graph.resolve(|clip| if clip.name == "wince" { FACE_CLIP } else { GRAPH_CLIP });
            let program = graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles");
            let (body, face) = (clip().to_cooked().expect("cooked"), wince.to_cooked().expect("cooked"));
            let table = ClipTable::new(
                0,
                [
                    (GRAPH_CLIP, Some(Clip::read(&body).expect("a clip"))),
                    (FACE_CLIP, Some(Clip::read(&face).expect("a clip"))),
                ]
                .into_iter(),
            );
            let bytes = skeleton().to_cooked().expect("cooked");
            let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
            let binds: Vec<SkinBind> = (0..5)
                .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
                .collect();
            let binding = sapphire_anim::GraphBinding::from_program(&program, skeleton, None, 2, &table)
                .expect("it binds");
            assert_eq!(binding.clip_named(Name::new("wince")), Some(FACE_CLIP));
            let pose = CharacterPose::new(skeleton, &binds, &[], vec![0.25, 0.0]);
            let player = sapphire_anim::GraphPlayer::new(Arc::new(binding), pose, 1);
            let driver =
                GraphDriver::new(player, FigureJoints::of_joints(&skeleton_pose_rest(), 2, 0.0, [3, 4]))
                    .with_face(smiling_face());

            let mut scene = stage();
            scene.play_graph(driver, GraphShow::new(GraphScript::Cancel));
            let (id, character) = (extract::instance_id(scene.character), scene.character);
            let face_clip = |scene: &mut Scene, clip: Option<(&str, f32)>| {
                let mut driver = scene.ecs.world_mut().get_mut::<GraphDriver>(character).expect("it plays");
                driver.set_face_clip(clip.map(|(name, at)| (Name::new(name), at)), &table)
            };
            let mut palettes = Vec::new();
            for frame in 1..=30_u16 {
                scene.step();
                let at = f32::from(frame) / 60.0;
                face_clip(&mut scene, Some(("wince", at))).expect("it plays");
                let drawn = graph_frame(&mut scene, &table, 1.0, id);
                let weights = drawn.weights.expect("the face moves every frame");
                let pose = scene.graph_drawn(character).expect("it plays").pose().weights().to_vec();
                assert!(
                    (weights[0] - at).abs() < 1e-3,
                    "frame {frame}: the clip's {at}, not the pose's: {weights:?}"
                );
                assert_eq!(weights[1], pose[1], "frame {frame}: the row's own morph");
                palettes.extend(drawn.palette);
            }
            assert!(
                palettes.len() >= 2 && palettes.windows(2).any(|pair| pair[0] != pair[1]),
                "the body plays"
            );
            assert_eq!(
                face_clip(&mut scene, Some(("turn", 0.1))),
                Err(sapphire_anim::FaceClipError::MovesJoints)
            );
            assert_eq!(
                face_clip(&mut scene, Some(("grin", 0.1))),
                Err(sapphire_anim::FaceClipError::Missing)
            );
            face_clip(&mut scene, None).expect("none is nothing to refuse");
            let driver = scene.ecs.world().get::<GraphDriver>(character).expect("it plays");
            assert!(driver.face().expect("a face").is_idle(), "a refused clip, then none, plays nothing");
        }

        /// A stopped clock sends the renderer nothing: no skin, no move, and nothing evaluated.
        #[test]
        fn a_stopped_clock_costs_a_graph_nothing() {
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Hitstop));
            let id = extract::instance_id(scene.character);
            for _ in 0..31 {
                scene.step();
                graph_frame(&mut scene, &table, 1.0, id);
            }
            scene.step();
            for alpha in [1.0, 0.25, 0.5, 1.0] {
                let drawn = graph_frame(&mut scene, &table, alpha, id);
                assert_eq!(drawn.palette, None, "nothing to skin");
                assert_eq!(drawn.weights, None);
                assert_eq!(drawn.moved_to, None, "nothing moved");
                assert_eq!(scene.anim_stats().characters, 1);
                assert_eq!(scene.anim_stats().evaluated, 0);
            }
        }

        /// A scene with no graph does no graph work, and a graph's frame allocates nothing once it's
        /// made: every step and frame of a script, a cancel's transition among them.
        #[test]
        fn a_graph_costs_nothing_unasked_and_allocates_nothing_when_it_plays() {
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());

            let mut unasked = stage();
            unasked.animate_graph(&table, 1.0);
            assert_eq!(unasked.anim_stats(), AnimStats::default());

            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Cancel));
            scene.step();
            scene.animate_graph(&table, 1.0);
            let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                for _ in 0..70 {
                    scene.step();
                    scene.animate_graph(&ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter()), 0.5);
                }
            });
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "{counts:?}");
            }
        }

        /// A graph's defeat falls as a ragdoll (M6 A11): the drop takes its slot, starts from the graph's
        /// pose and steps, the graph poses nothing while it lies there, and none of its frames allocates,
        /// the one it starts on and the one it lands on among them.
        #[test]
        fn a_graphs_defeat_falls_and_allocates_nothing() {
            use crate::ragdolls::RagdollBed;
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Defeat));
            scene.stand_on(&RagdollBed::Floor.world());
            scene.fall_on_defeat(ragdoll());
            scene.step();
            scene.animate_graph(&table, 1.0);
            let mut frames = Vec::with_capacity(120);
            let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                for _ in 0..120 {
                    scene.step();
                    scene.animate_graph(&table, 0.5);
                    frames.push(scene.anim_stats());
                }
            });
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "{counts:?}");
            }
            // The drop starts from the pose the graph made on its first frame, and holds it from the next.
            let first = frames.iter().position(|stats| stats.ragdolls == 1).expect("its defeat fell");
            assert_eq!(frames[first].evaluated, 1);
            for (frame, stats) in frames.iter().enumerate().skip(first + 1) {
                assert_eq!((stats.ragdolls, stats.evaluated), (1, 0), "frame {frame}: {stats:?}");
            }
            assert!(frames[first..].iter().any(|stats| stats.ragdolls_stepped == 1));
            assert!(frames.iter().all(|stats| stats.ragdolls_refused == 0 && stats.ragdolls_lost == 0));
        }

        /// A graph's drop lost in the air (a world with nothing in it) gives its slot back, is counted once,
        /// and the graph poses its defeat's end again on that same frame (M6 A11).
        #[test]
        fn a_lost_drop_gives_its_slot_back_on_the_graph_path() {
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let mut scene = stage();
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Defeat));
            scene.fall_on_defeat(ragdoll());
            let (mut fell, mut lost) = (false, None);
            for tick in 0..(TICK_HZ * 6) {
                scene.step();
                scene.animate_graph(&table, 1.0);
                let stats = scene.anim_stats();
                fell |= stats.ragdolls == 1;
                if stats.ragdolls_lost > 0 {
                    assert_eq!(
                        (stats.ragdolls_lost, stats.ragdolls, stats.evaluated),
                        (1, 0, 1),
                        "{stats:?}"
                    );
                    lost = Some(tick);
                    break;
                }
            }
            assert!(fell && lost.is_some(), "fell {fell}, lost at {lost:?}");
            assert_eq!(scene.ragdoll_slots_mut().held(), 0);
            // It doesn't fall again until it stands anew.
            for _ in 0..30 {
                scene.step();
                scene.animate_graph(&table, 1.0);
                let stats = scene.anim_stats();
                assert_eq!((stats.ragdolls, stats.ragdolls_lost, stats.ragdolls_refused), (0, 0, 0));
            }
            // A new graph stands it anew, and its defeat falls again.
            scene.play_graph(driver(&table), GraphShow::new(GraphScript::Defeat));
            let again = (0..TICK_HZ * 2).any(|_| {
                scene.step();
                scene.animate_graph(&table, 1.0);
                scene.anim_stats().ragdolls == 1
            });
            assert!(again, "a new graph's defeat fell");
        }

        /// Springs under a graph: they run while the clock does and write the pose, a stopped clock
        /// runs none and sends nothing, `--springs off` leaves them out, and a cut starts them over.
        #[test]
        fn a_graphs_springs_run_on_its_clock() {
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
            let rig = CharacterRig {
                joint_count: JOINTS,
                springs: vec![Spring {
                    name: "strand".into(),
                    joints: [1, 2]
                        .map(|joint| SpringJoint {
                            joint,
                            hit_radius: 0.01,
                            stiffness: 0.5,
                            gravity_power: 0.1,
                            gravity_dir: [0.0, -1.0, 0.0],
                            drag_force: 0.4,
                        })
                        .into(),
                    tip: SpringTip::Joint,
                    collider_groups: Vec::new(),
                    center: None,
                }],
                ..CharacterRig::default()
            };
            let rig_bytes = rig.to_cooked().expect("cooked");
            let rig = CharacterRig::read(&rig_bytes).expect("a valid rig");
            let sprung = || {
                let driver = driver(&table);
                let springs = SpringBones::new(rig, driver.pose_to_fit());
                assert!(springs.is_some(), "the rig has a chain");
                driver.with_springs(springs)
            };

            let mut scene = stage();
            scene.play_graph(sprung(), GraphShow::new(GraphScript::Hitstop));
            let id = extract::instance_id(scene.character);
            for frame in 0..31 {
                scene.step();
                graph_frame(&mut scene, &table, 1.0, id);
                // Their first frame only takes up where the pose is.
                assert_eq!(scene.anim_stats().spring_substeps > 0, frame > 0, "{:?}", scene.anim_stats());
                assert_eq!(scene.anim_stats().springs, 1, "they write the pose");
            }
            scene.step();
            let drawn = graph_frame(&mut scene, &table, 1.0, id);
            assert_eq!(scene.anim_stats().spring_substeps, 0, "the clock's stopped");
            assert_eq!(drawn.palette, None, "and nothing's sent");

            let mut off = stage();
            off.play_graph(sprung().with_springs_on(false), GraphShow::new(GraphScript::Stand));
            for _ in 0..3 {
                off.step();
                off.animate_graph(&table, 1.0);
                assert_eq!(off.anim_stats().spring_substeps, 0);
            }

            let mut cut = stage();
            cut.play_graph(sprung(), GraphShow::new(GraphScript::Cut));
            for _ in 0..30 {
                cut.step();
                cut.animate_graph(&table, 1.0);
            }
            assert_eq!(cut.anim_stats().teleports, 1, "the script's cut");
            let character = cut.character;
            let driver = cut.ecs.world_mut().get::<GraphDriver>(character).expect("playing");
            assert_eq!(driver.springs_saw(), 1, "the springs started over for it");
        }

        /// A loop of a clip with root motion jumps the character back, and says so; one without has
        /// nothing to jump.
        #[test]
        fn a_clips_loop_is_a_teleport_only_with_root_motion() {
            let bytes = clip().to_cooked().expect("cooked");
            let cooked = Clip::read(&bytes).expect("a valid clip");
            for (root_motion, teleports) in [(true, 2), (false, 0)] {
                let mut scene = stage();
                scene.play_clip(player().with_root_motion(root_motion));
                let id = extract::instance_id(scene.character);
                for _ in 0..150 {
                    scene.step();
                    frame(&mut scene, cooked, 1.0, id);
                }
                assert_eq!(scene.anim_stats().teleports, teleports, "root motion: {root_motion}");
            }
        }

        #[test]
        fn a_clip_poses_the_character_each_frame_and_everything_follows_the_skeleton() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(player());
            let id = extract::instance_id(scene.character);

            // The first frame already has the clip's pose, not the pose it was held in.
            let first = frame(&mut scene, clip, 1.0, id);
            let palette = first.palette.clone().expect("posed at once");
            assert_eq!(palette.len(), 5);
            assert_eq!(first.weights, Some(vec![0.25, 0.0]), "the rest weights, and the track's start");
            let rest_head = first.head.expect("the light rig finds the head");
            assert!(first.forward.abs_diff_eq(Vec3::Z, 1e-3), "{}", first.forward);

            for _ in 0..30 {
                scene.step();
            }
            let halfway = frame(&mut scene, clip, 1.0, id);
            assert_ne!(halfway.palette.clone().expect("posed"), palette, "the pose moved");
            let weights = halfway.weights.clone().expect("posed");
            assert_eq!(weights[0], 0.25);
            assert!((weights[1] - 0.5).abs() < 1e-3, "the track's weight: {weights:?}");
            // Root motion moves its transform: 1.5 m of the 3 by now.
            let moved = halfway.moved_to.expect("it moved");
            assert!(moved.abs_diff_eq(Vec3::new(0.0, 0.0, 1.5), 1e-3), "{moved}");
            // The head dropped with the hips and turned: the rig's head and the face's basis, in the
            // world, follow it and the root.
            let head = halfway.head.expect("the head");
            assert!((head.z - moved.z).abs() < 0.2, "{head} with the root at {moved}");
            assert!(head.y < rest_head.y - 0.05, "the head dropped: {head} from {rest_head}");
            let forward = halfway.forward.normalize();
            let eighth = Quat::from_rotation_y(core::f32::consts::FRAC_PI_4) * Vec3::Z;
            let tilt = Quat::from_rotation_x(0.2);
            let expected = (tilt * eighth).normalize();
            assert!(forward.abs_diff_eq(expected, 2e-2), "{forward} against {expected}");
            // The body runs from the feet, under the root, to the head.
            assert!((halfway.body.top - head).length() < 1e-4, "{:?} to {head}", halfway.body);
            assert!(
                (halfway.body.base - Vec3::new(0.0, halfway.body.radius, moved.z)).length() < 0.15,
                "{:?} with the root at {moved}",
                halfway.body
            );

            // Halfway through a step the pose lies halfway between that step's two poses.
            scene.step();
            let at = |scene: &mut Scene, alpha: f32| {
                frame(scene, clip, alpha, id);
                let character = scene.character;
                let transform = scene.ecs.world().get::<RenderTransform>(character).expect("placed");
                transform.0.transform_point3(Vec3::ZERO)
            };
            let (before, after) = (at(&mut scene, 0.0), at(&mut scene, 1.0));
            let middle = at(&mut scene, 0.5);
            assert!(middle.abs_diff_eq((before + after) * 0.5, 1e-4), "{before} {middle} {after}");
        }

        /// Hitstop and pause freeze the pose at its clock's time, and cost nothing: the job doesn't
        /// run, and the pose isn't sent, so the renderer doesn't skin the character either.
        #[test]
        fn a_frozen_clock_holds_the_pose() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(player());
            let id = extract::instance_id(scene.character);
            for _ in 0..10 {
                scene.step();
            }
            frame(&mut scene, clip, 1.0, id);
            assert_eq!(scene.anim_stats().evaluated, 1);

            scene.apply(SceneActions { hitstop: true, ..SceneActions::default() });
            // The hitstop's first step: time goes on to where it stopped, at most, whatever alpha.
            scene.step();
            let frozen = frame(&mut scene, clip, 0.25, id);
            assert_eq!(frozen.palette, None, "at the time the last frame drew, it doesn't move");
            for alpha in [0.0, 0.5, 1.0] {
                let held = frame(&mut scene, clip, alpha, id);
                assert_eq!(held.palette, None);
                assert_eq!(held.moved_to, None);
                assert_eq!(scene.anim_stats().evaluated, 0);
                assert_eq!(scene.anim_stats().characters, 1);
            }
            for _ in 1..HITSTOP_TICKS {
                scene.step();
                assert_eq!(frame(&mut scene, clip, 0.5, id).palette, None, "still frozen");
            }
            scene.step();
            assert!(frame(&mut scene, clip, 1.0, id).palette.is_some(), "the hitstop ended");

            // The world stopping does the same.
            scene.world_clock_mut().0.push_scale(ScaleSource::Debug, 0).expect("room");
            scene.step();
            frame(&mut scene, clip, 1.0, id);
            scene.step();
            let paused = frame(&mut scene, clip, 0.5, id);
            assert_eq!(paused.palette, None);
            assert_eq!(scene.anim_stats().evaluated, 0);
        }

        /// [`player`], looking at `target` over its clip, its head's joints turning with its neck.
        fn looking_player(target: Vec3) -> ClipPlayer {
            let plain = player();
            let bones = [
                (sapphire_assets::rig::HumanBone::Hips, 0),
                (sapphire_assets::rig::HumanBone::Neck, 1),
                (sapphire_assets::rig::HumanBone::Head, 2),
            ];
            let rig = sapphire_anim::IkRig::new(plain.pose_to_fit(), &bones, Vec3::ZERO, None, 0.0);
            let controls = IkControls { look_target: Some(target), ..IkControls::default() };
            let (motion, body) =
                (sapphire_anim::CharacterMotion::shipped(), sapphire_anim::BodyTuning::shipped());
            plain.with_ik(IkDriver::new(rig, controls, motion, body))
        }

        /// Tells the character's IK to look at `target`.
        fn look_at(scene: &mut Scene, target: Vec3) {
            let character = scene.character;
            let world = scene.ecs.world_mut();
            let mut player = world.get_mut::<ClipPlayer>(character).expect("it plays");
            let ik = player.ik_mut().expect("it solves IK");
            let controls = ik.controls();
            ik.set_controls(IkControls { look_target: Some(target), ..controls });
        }

        /// Whoever asks the scene for the ground part of the way through a frame hears what the frame says, not an
        /// empty one, and gets the same one back afterwards.
        #[test]
        fn the_scene_answers_for_the_ground_midway_as_its_frame_does() {
            let mut scene = stage();
            scene.stand_on(&IkGround::Flat.world());
            let ground = std::ptr::from_ref(scene.ground());
            assert_ne!(scene.ground().scenery_revision(), Ground::default().scenery_revision());
            scene.pose_frame(
                &mut (),
                |_, _, _| false,
                |scene, (), list| assert!(std::ptr::eq(scene.ground(), list.ground())),
                |scene, (), listed| assert!(std::ptr::eq(scene.ground(), listed.ground())),
                |scene, (), _| assert!(std::ptr::eq(scene.ground(), ground)),
            );
            assert!(std::ptr::eq(scene.ground(), ground), "no frame copied it");
        }

        /// Whoever's listed, posed or read finds this frame's props where they're drawn, and one that isn't placed has
        /// gone by the next. A frame that places nobody leaves the ground as it was.
        #[test]
        fn props_are_placed_before_anyone_is_listed() {
            use sapphire_ground::{GroundProp, PropNumber, Purpose, Weight};

            let mut scene = stage();
            scene.stand_on(&IkGround::Flat.world());
            let barrel = GroundProp {
                number: PropNumber(3),
                named: None,
                shape: sapphire_physics::Shape::Sphere { radius: 0.4 },
                pose: sapphire_physics::Pose::at(Vec3::new(2.0, 0.4, 0.0)),
                velocity: Vec3::ZERO,
                spin: Vec3::ZERO,
                weight: Weight::Heavy,
            };
            let ground = std::ptr::from_ref(scene.ground());
            for there in [false, true, true, false, false] {
                let everywhere =
                    |ground: &Ground| ground.look(Purpose::Fall, Vec3::splat(-9.0), Vec3::splat(9.0));
                let (before, was) =
                    (everywhere(scene.ground()), scene.ground().prop(barrel.number).is_some());
                scene.pose_frame(
                    &mut (),
                    |(), zone, props| {
                        assert_eq!(zone, None);
                        if there {
                            props.put(&barrel).expect("there's room");
                        }
                        true
                    },
                    |_, (), list| assert_eq!(list.ground().prop(barrel.number).is_some(), there),
                    |_, (), listed| assert_eq!(listed.ground().prop(barrel.number).is_some(), there),
                    |scene, (), _| assert_eq!(scene.ground().prop(barrel.number).is_some(), there),
                );
                assert_eq!(scene.ground().moved_since(&before), was != there);
                assert_eq!(everywhere(scene.ground()) == before, was == there, "no new revision for nothing");
                assert!(std::ptr::eq(scene.ground(), ground), "no frame copied it");
            }
        }

        /// The ground can't change under whoever's listed or posed on it. A debug build says so; in any other they stay
        /// on the one they were listed on, and the next frame is on the new one.
        #[test]
        fn a_ground_changed_midway_is_the_next_frames() {
            use std::panic::{AssertUnwindSafe, catch_unwind};

            let mut scene = stage();
            scene.stand_on(&IkGround::Flat.world());
            let old = scene.ground().scenery_revision();
            let step = IkGround::Step.world();
            scene.pose_frame(
                &mut (),
                |_, _, _| false,
                |scene, (), list| {
                    let caught = catch_unwind(AssertUnwindSafe(|| scene.stand_on(&step))).is_err();
                    assert_eq!(caught, cfg!(debug_assertions));
                    assert_eq!(list.ground().scenery_revision(), old);
                },
                |_, (), listed| assert_eq!(listed.ground().scenery_revision(), old),
                |_, (), _| {},
            );
            assert_eq!(scene.ground().scenery_revision() == old, cfg!(debug_assertions));
            scene.stand_on(&step);
            let new = scene.ground().scenery_revision();
            scene.pose_frame(
                &mut (),
                |_, _, _| false,
                |_, (), list| assert_eq!(list.ground().scenery_revision(), new),
                |_, (), _| {},
                |_, (), _| {},
            );
            assert_ne!(new, old);
        }

        /// The character's head joint's rotation, as its pose last had it.
        fn head_turn(scene: &Scene) -> Quat {
            let frame = scene.finished().expect("posed");
            let head = frame.joint(scene.ecs.world(), scene.character, 2).expect("it plays");
            let (_, rotation, _) = head.to_scale_rotation_translation();
            rotation
        }

        /// Hitstop's rule holds with IK on: a frozen clock evaluates nothing and sends nothing, however
        /// the target moves, and when it thaws the head takes up the new target at its limited speed
        /// rather than having snapped behind the freeze's back.
        #[test]
        fn a_frozen_clock_holds_ik_however_its_target_moves() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(looking_player(Vec3::new(3.0, 1.6, 3.0)));
            let id = extract::instance_id(scene.character);
            for _ in 0..30 {
                scene.step();
                frame(&mut scene, clip, 1.0, id);
                assert_eq!(scene.anim_stats().ik, 1);
            }
            scene.apply(SceneActions { hitstop: true, ..SceneActions::default() });
            scene.step();
            frame(&mut scene, clip, 0.25, id);
            let held = head_turn(&scene);
            for tick in 1..HITSTOP_TICKS {
                look_at(&mut scene, Vec3::new(-3.0 - tick as f32, 1.6, -1.0));
                scene.step();
                let drawn = frame(&mut scene, clip, 0.5, id);
                assert_eq!(drawn.palette, None, "tick {tick}: still frozen, nothing sent");
                assert_eq!(scene.anim_stats().evaluated, 0, "tick {tick}: nothing evaluated");
                assert_eq!(scene.anim_stats().ik, 0);
                assert_eq!(head_turn(&scene), held, "tick {tick}");
            }
            scene.step();
            assert!(frame(&mut scene, clip, 1.0, id).palette.is_some(), "the hitstop ended");
            let settings = sapphire_anim::BodyTuning::shipped().look;
            // At most a tick's worth of the head's speed, though the clip turned the head as well.
            let turned = head_turn(&scene).angle_between(held);
            assert!(turned < settings.rate / 60.0 + 0.06, "it turned {turned} rad on thawing");
        }

        /// A held position skips evaluation until a clock's running target has something new to say:
        /// a clip of no ticks costs nothing, then follows a moving target, then costs nothing again.
        #[test]
        fn a_target_moving_under_a_held_position_has_its_own_key() {
            let held = Clip {
                name: "held".into(),
                skeleton: Some(AssetId::from_bytes([9; 16])),
                joint_count: JOINTS,
                morph_target_count: 2,
                rate: DEFAULT_RATE,
                ticks: 0,
                ..Clip::default()
            };
            let bytes = held.to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(looking_player(Vec3::new(3.0, 1.6, 3.0)));
            let id = extract::instance_id(scene.character);
            let mut last = 1;
            for _ in 0..240 {
                scene.step();
                frame(&mut scene, clip, 1.0, id);
                last = scene.anim_stats().evaluated;
            }
            assert_eq!(last, 0, "settled on its target, with nothing to do");
            assert_eq!(frame(&mut scene, clip, 1.0, id).palette, None);
            look_at(&mut scene, Vec3::new(-3.0, 1.6, 3.0));
            scene.step();
            assert!(frame(&mut scene, clip, 1.0, id).palette.is_some(), "the target moved");
            assert_eq!(scene.anim_stats().evaluated, 1);
            for _ in 0..240 {
                scene.step();
                frame(&mut scene, clip, 1.0, id);
                last = scene.anim_stats().evaluated;
            }
            assert_eq!(last, 0, "settled again");
        }

        /// IK that has nothing to do leaves a clip's palette exactly as it would be with no IK at all.
        #[test]
        fn ik_with_no_weight_draws_the_same_bytes_as_none() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let run = |player: ClipPlayer| {
                let mut scene = stage();
                scene.play_clip(player);
                let id = extract::instance_id(scene.character);
                let mut palettes = Vec::new();
                for _ in 0..10 {
                    scene.step();
                    palettes.push(frame(&mut scene, clip, 0.5, id).palette);
                }
                palettes
            };
            let mut weightless = looking_player(Vec3::new(3.0, 1.6, 3.0));
            let ik = weightless.ik_mut().expect("it solves IK");
            ik.set_controls(IkControls { feet: 0.0, look: 0.0, ..ik.controls() });
            assert_eq!(run(weightless), run(player()));
        }

        /// The character's figure, which its light rig and face read, follows what IK did.
        #[test]
        fn a_figure_follows_the_solved_head() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let id_of = |scene: &Scene| extract::instance_id(scene.character);
            let run = |player: ClipPlayer| {
                let mut scene = stage();
                scene.play_clip(player);
                let id = id_of(&scene);
                for _ in 0..30 {
                    scene.step();
                    frame(&mut scene, clip, 1.0, id);
                }
                *scene.ecs.world().get::<Figure>(scene.character).expect("it moves")
            };
            let plain = run(player());
            let looking = run(looking_player(Vec3::new(3.0, 1.6, 1.0)));
            assert!(
                looking.face.angle_between(plain.face) > 0.3,
                "{:?} against {:?}",
                looking.face,
                plain.face
            );
        }

        /// A clip's pose and the effects a character owns stop on the same steps: an effect's owner
        /// step is its clock's last delta (`Scene::step_vfx`), and a delta of 0 is also what holds
        /// presented time on the clock's latest step. Here a hit from `--vfx hit` starts the hitstop.
        #[test]
        fn a_hit_stops_the_pose_on_the_steps_that_stop_the_characters_effects() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(player());
            scene.play_vfx(VfxShow::Hit, VfxBudget::DESKTOP_LOW);
            let id = extract::instance_id(scene.character);
            let character = scene.character;
            let mut frozen = 0;
            for tick in 0..120 {
                scene.step();
                let clock = scene.ecs.world().get::<EntityClock>(character).expect("a clock");
                let step = clock.0.last_delta().as_subticks();
                let drawn = frame(&mut scene, clip, 1.0, id);
                assert_eq!(drawn.palette.is_some(), step > 0, "tick {tick}: a step of {step}");
                assert_eq!(scene.anim_stats().evaluated == 1, step > 0, "tick {tick}");
                frozen += u32::from(step == 0);
            }
            assert!(frozen > 0, "the show's hit landed");
        }

        /// A character with no clip is never sampled: a scene without any does no animation work,
        /// and in a scene with one the others keep the pose they have.
        #[test]
        fn pose_work_costs_nothing_for_a_character_with_no_clip() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            for _ in 0..3 {
                scene.step();
                scene.animate_if_playing(Some((clip, 0)), 1.0);
                scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
                scene.end_frame();
                assert_eq!(scene.anim_stats(), AnimStats::default(), "no player, no work");
            }

            // Another character beside this one holds a pose of its own.
            let still = RenderPose::new(vec![Affine3A::IDENTITY; 2], Vec::new());
            let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: Vec3::Y };
            let beside = scene.ecs.world_mut().spawn((RenderMesh(MeshHandle::from_raw(0)), still, rig)).id();
            let beside = extract::instance_id(beside);
            scene.play_clip(player());
            assert!(frame(&mut scene, clip, 1.0, beside).palette.is_some(), "its pose, once");
            for _ in 0..5 {
                scene.step();
                assert_eq!(frame(&mut scene, clip, 1.0, beside).palette, None, "held");
                assert_eq!(scene.anim_stats().characters, 1, "only the one that plays");
                assert_eq!(scene.anim_stats().evaluated, 1);
            }
        }

        /// A character that joins mid-run starts its clip from its own first tick, posed in the
        /// frame it first draws; one that leaves stops costing anything and is reported gone once.
        #[test]
        fn a_character_can_join_and_leave_mid_run() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(player());
            let character = extract::instance_id(scene.character);
            for _ in 0..20 {
                scene.step();
            }
            frame(&mut scene, clip, 1.0, character);

            let clock = scene.ecs.world_mut().resource_mut::<WorldClock>().new_entity_clock();
            let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: Vec3::Y };
            let other = scene
                .ecs
                .world_mut()
                .spawn((RenderMesh(MeshHandle::from_raw(0)), RenderTransform::default(), rig, clock))
                .id();
            scene.start_clip(other, player());
            let id = extract::instance_id(other);
            let joined = frame(&mut scene, clip, 1.0, id);
            assert_eq!(scene.anim_stats().characters, 2);
            let weights = joined.weights.clone().expect("posed in its first frame");
            assert_eq!(weights[1], 0.0, "at its own first tick, not the first character's: {weights:?}");
            assert_eq!(joined.moved_to, Some(Vec3::ZERO), "drawn from where it stood");
            for _ in 0..30 {
                scene.step();
            }
            let later = frame(&mut scene, clip, 1.0, id);
            assert!((later.weights.expect("posed")[1] - 0.5).abs() < 1e-3);

            scene.ecs.world_mut().despawn(other);
            scene.step();
            let gone = frame(&mut scene, clip, 1.0, id);
            assert!(gone.removed, "reported gone");
            assert_eq!(gone.palette, None);
            assert_eq!(scene.anim_stats().characters, 1);
            assert_eq!(scene.anim_stats().evaluated, 1, "the first plays on");
            scene.step();
            assert!(!frame(&mut scene, clip, 1.0, id).removed, "once");
        }

        /// While a new version lands piece by piece, a clip for another skeleton holds the character.
        #[test]
        fn a_clip_for_another_skeleton_holds_the_character() {
            let bytes = Clip { joint_count: 6, ..clip() }.to_cooked().expect("cooked");
            let other = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(player());
            let id = extract::instance_id(scene.character);
            scene.step();
            let held = frame(&mut scene, other, 1.0, id);
            assert_eq!(scene.anim_stats().characters, 1);
            assert_eq!(scene.anim_stats().evaluated, 0);
            assert_eq!(held.moved_to, Some(Vec3::ZERO), "added at the place it stood");
        }

        /// Playing a clip allocates nothing once its query has run: what benches read of the rest of a
        /// frame shouldn't have this in it.
        #[test]
        fn a_frame_of_a_clip_allocates_nothing() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(player());
            scene.step();
            scene.animate_clip(Some((clip, 0)), 1.0);
            scene.step();
            let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                scene.animate_clip(Some((clip, 0)), 1.0);
            });
            assert_eq!(scene.anim_stats().evaluated, 1, "it evaluated");
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "{counts:?}");
            }
        }

        /// A clip's new version is drawn even by a frozen character.
        #[test]
        fn a_new_version_of_the_clip_moves_a_frozen_character() {
            let bytes = clip().to_cooked().expect("cooked");
            let clip = Clip::read(&bytes).expect("a valid clip");
            let mut scene = stage();
            scene.play_clip(player());
            scene.step();
            scene.animate_clip(Some((clip, 0)), 1.0);
            assert_eq!(scene.anim_stats().evaluated, 1);
            scene.animate_clip(Some((clip, 0)), 1.0);
            assert_eq!(scene.anim_stats().evaluated, 0, "drawn already");
            scene.animate_clip(Some((clip, 1)), 1.0);
            assert_eq!(scene.anim_stats().evaluated, 1, "the new version");
        }
    }

    /// Z3 review F5: in a zone whose own day and rigs are live, a save of the stage's day or rigs is the
    /// stage's own, for a zone that names none: the zone's look stays live, and the next zone that names
    /// none takes the save, not the day the stage had before.
    #[test]
    fn a_save_of_the_stages_day_under_a_zones_own_waits_for_a_zone_naming_none() {
        let mut scene = scene();
        assert_eq!(scene.day(), Day::Default);
        let rigs = |scene: &Scene| scene.ecs.world().resource::<LightRigs>().0.clone();
        let (zone_day, zone_rigs) = (lookdev::day(), lookdev::light_rigs());
        scene.take_zone_look(zone::ZoneLook::of(Some(zone_day.clone()), Some(zone_rigs.clone()))).unwrap();
        assert_eq!((scene.time_of_day().timeline(), &rigs(&scene)), (&zone_day, &zone_rigs));

        // An edit of the default day and the shipped rigs, standing for a save of either file.
        let default_day = tod::default_day();
        let halved = default_day.keys().iter().map(|key| tod::TodKey { time: key.time * 0.5, ..key.clone() });
        let saved_day = tod::TodTimeline::new(halved.collect()).expect("a day");
        assert_ne!(saved_day, tod::default_day());
        let saved_rigs =
            LightRigLibrary::new(vec![NamedLightRig { name: "saved".to_owned(), rig: LightRig::default() }])
                .expect("rigs");
        assert_eq!(
            scene.replace_day("crates/sapphire_world/default_day.ron", saved_day.clone()),
            Ok(Day::Default)
        );
        let replaced = scene.replace_light_rigs("default_light_rigs.ron", saved_rigs.clone());
        assert_eq!(replaced, Ok(Day::Default));
        assert_eq!(scene.time_of_day().timeline(), &zone_day, "the zone's day stays live");
        assert_eq!(rigs(&scene), zone_rigs, "and its rigs");

        // A zone that names none gives the stage its own back: the saved ones.
        scene.take_zone_look(zone::ZoneLook::of(None, None)).unwrap();
        assert_eq!(scene.time_of_day().timeline(), &saved_day, "the save, not the day before it");
        assert_eq!(rigs(&scene), saved_rigs);
        // And there, a save is live at once.
        let replaced = scene.replace_day("default_day.ron", tod::default_day());
        assert_eq!((replaced, scene.time_of_day().timeline()), (Ok(Day::Default), &tod::default_day()));
    }

    #[test]
    fn a_timeline_replaces_the_day_only_from_the_days_own_file() {
        let look = || {
            let town = TownMeshes {
                plants: [MeshHandle::from_raw(2); 8],
                mountains: [MeshHandle::from_raw(3); lookdev::MOUNTAINS.len()],
            };
            let pose = RenderPose::new(Vec::new(), Vec::new());
            let figure = Figure {
                head: Vec3::Y,
                feet: Vec3::ZERO,
                floor: 0.0,
                body_radius: 0.16,
                face: Quat::IDENTITY,
                expression: FaceExpression::default(),
                binds: ExpressionBinds::NONE,
            };
            LookDev { town, fog_cards: None, pose, figure }
        };
        // Two complete timelines that differ, standing for an edit of either file.
        let (default_day, stage_day) = (tod::default_day(), lookdev::day());
        assert_ne!(default_day, stage_day);

        // A scene on the default day: its own file replaces it (by name, from any directory); the
        // look-dev day's doesn't.
        let mut scene = scene();
        assert_eq!(scene.day(), Day::Default);
        let error =
            scene.replace_day("lookdev_day.ron", stage_day.clone()).expect_err("not this scene's day");
        assert!(error.contains("default day (default_day.ron)"), "names the day's file: {error}");
        assert_eq!(scene.time_of_day().timeline(), &default_day, "kept");
        let replaced = scene.replace_day("crates/sapphire_world/default_day.ron", stage_day.clone());
        assert_eq!(replaced, Ok(Day::Default));
        assert_eq!(scene.time_of_day().timeline(), &stage_day);

        // The look-dev stage runs on its own day: the default day's file, which the tool's `watch`
        // pushes whenever it changes, leaves it alone, and the stage's own file replaces it.
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        scene.spawn_look_dev(Shot::Hero, look());
        assert_eq!(scene.day(), Day::LookDev);
        let revision = scene.time_of_day().revision();
        let error =
            scene.replace_day("default_day.ron", default_day.clone()).expect_err("not the stage's day");
        assert!(error.contains("look-dev day (lookdev_day.ron)"), "{error}");
        assert_eq!(scene.time_of_day().timeline(), &stage_day, "the stage keeps its day");
        assert_eq!(scene.time_of_day().revision(), revision, "untouched");
        let replaced = scene.replace_day("content/lookdev/lookdev_day.ron", default_day.clone());
        assert_eq!(replaced, Ok(Day::LookDev));
        assert_eq!(scene.time_of_day().timeline(), &default_day);

        // The stage lights its character by its own light rigs (M1 C8), which the shipped
        // presets' file, which `watch` pushes too, leaves alone.
        let rigs = |scene: &Scene| scene.ecs.world().resource::<LightRigs>().0.clone();
        assert_eq!(rigs(&scene), lookdev::light_rigs());
        let shipped = sapphire_world::light_rig::default_rigs();
        let error =
            scene.replace_light_rigs("default_light_rigs.ron", shipped.clone()).expect_err("not the stage's");
        assert!(error.contains("lookdev_light_rigs.ron"), "{error}");
        assert_eq!(rigs(&scene), lookdev::light_rigs(), "kept");
        let replaced = scene.replace_light_rigs("content/lookdev/lookdev_light_rigs.ron", shipped.clone());
        assert_eq!((replaced, rigs(&scene)), (Ok(Day::LookDev), shipped.clone()));
        let mut plain = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        assert_eq!(rigs(&plain), shipped, "elsewhere, the shipped presets");
        plain
            .replace_light_rigs("lookdev_light_rigs.ron", lookdev::light_rigs())
            .expect_err("not this scene's");
        let replaced =
            plain.replace_light_rigs("crates/sapphire_world/default_light_rigs.ron", lookdev::light_rigs());
        assert_eq!(replaced, Ok(Day::Default));
    }

    #[test]
    fn a_custom_town_day_and_rigs_accept_only_their_own_sources_and_keep_the_base_under_partial_days() {
        let mut scene = scene();
        scene.town_stand = Some(Vec3::ZERO);
        scene.set_town_sources(Some("custom/day.ron".as_ref()), Some("custom/rigs.ron".as_ref()));
        assert!(scene.replace_day("lookdev_day.ron", tod::default_day()).is_err());
        assert!(scene.replace_light_rigs("lookdev_light_rigs.ron", lookdev::light_rigs()).is_err());
        let rigs = sapphire_world::light_rig::default_rigs();
        scene.replace_light_rigs("rigs.ron", rigs.clone()).unwrap();
        let cave =
            tod::TodTimeline::from_ron(include_str!("../../../content/looks/biomes/cave_day.ron")).unwrap();
        scene.replace_day("day.ron", cave).unwrap();
        assert_eq!(scene.time_of_day().timeline(), &lookdev::day());
        assert!(scene.town_over.is_some());
        scene.replace_day("day.ron", tod::default_day()).unwrap();
        assert_eq!(scene.time_of_day().timeline(), &tod::default_day());
        assert!(scene.town_over.is_none());
        assert_eq!(scene.ecs.world().resource::<LightRigs>().0, rigs);
    }

    #[test]
    fn shown_time_is_where_transforms_draw_and_never_steps_back() {
        // Review WA-3: clocks ran up to a tick ahead of the latest step, by the last step's delta,
        // so when that delta shrank, on a pause or into slow motion, shown time stepped back.
        fn shown(scene: &mut Scene, alpha: f32) -> f64 {
            let seconds = scene.frame_packet(alpha, Some((1920, 1080)), &mut ()).time_seconds;
            scene.end_frame();
            seconds
        }
        let tick = 1.0 / f64::from(TICK_HZ);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let mut scene = scene();
        for _ in 0..10 {
            scene.step();
        }
        assert!(close(shown(&mut scene, 1.0), 10.0 * tick), "the latest step");
        assert!(close(shown(&mut scene, 0.0), 9.0 * tick), "the one before");
        assert!(close(shown(&mut scene, 0.5), 9.5 * tick));

        let before = shown(&mut scene, 0.9);
        let pause = scene.world_clock_mut().0.push_scale(ScaleSource::Pause, 0).expect("room");
        scene.step();
        for alpha in [0.0, 0.5, 1.0] {
            let paused = shown(&mut scene, alpha);
            assert!(paused >= before, "paused at alpha {alpha}: {paused} after {before}");
            assert!(close(paused, 10.0 * tick), "and it holds on the latest step: {paused}");
        }
        scene.world_clock_mut().0.pop_scale(pause);

        scene.step();
        let before = shown(&mut scene, 0.9);
        scene.world_clock_mut().0.push_scale(ScaleSource::PerfectDodge, 100).expect("room");
        scene.step();
        let slowed = shown(&mut scene, 0.0);
        assert!(slowed >= before, "slowed: {slowed} after {before}");
    }

    /// A zone's ambient life lays within the world tier's motes from the first step, before any frame (M6 V9: a
    /// capture steps before it draws): a scene with no world tier set lays none, and one set to Mobile-Low lays two
    /// of pollen's 100-mote copies within its 250, never more than 250 kept and fading. It sets the tier itself, as
    /// `Stage::new_with_renderer` does: the stage's own call is pinned by the `ambient-fireflies` goldens (Metal
    /// only, so CI doesn't hold it), whose copies would otherwise start at the first frame rather than the first
    /// step.
    #[test]
    fn ambient_life_keeps_the_tiers_motes_before_the_first_frame() {
        let pollen = sapphire_zone::Ambience {
            effect: "ambient_pollen".to_owned(),
            motes: 600,
            hours: None,
            shuns: Vec::new(),
            reach: 0.0,
        };
        let zone =
            sapphire_world::ambience::ZoneAmbience { kinds: vec![pollen], own: Some(0), volumes: Vec::new() };
        let mut unfollowed = scene();
        unfollowed.ambient_life.set_zone(zone.clone());
        for _ in 0..59 {
            unfollowed.step();
        }
        assert_eq!(unfollowed.ambient_life_stats().motes, 0, "no tier set yet, none");
        let mut scene = scene();
        scene.ambient_life.set_zone(zone);
        scene.set_world_tier(TierId::MobileLow);
        for _ in 0..59 {
            scene.step();
            let stats = scene.ambient_life_stats();
            assert!(stats.motes + stats.fading <= 250, "{stats:?}");
        }
        assert_eq!(scene.ambient_life_stats().motes, 200, "{:?}", scene.ambient_life_stats());
    }

    /// A zone's ambience plays by its own weather from the first step after a trip, before any frame resolves it: motes
    /// that shun rain lie at once where a wet zone was left for a dry one, and none are laid for a step, to live out
    /// in the rain, the other way.
    #[test]
    fn a_zones_ambience_doesnt_play_by_the_last_zones_weather() {
        let shipped = sapphire_world::weather::default_weather();
        let always =
            |name: &str| Some(WeatherPlan::always(shipped.state(name).unwrap_or_else(|| panic!("{name}"))));
        let pollen = sapphire_zone::Ambience {
            effect: "ambient_pollen".to_owned(),
            motes: 200,
            hours: None,
            shuns: vec![sapphire_zone::Falling::Rain],
            reach: 0.0,
        };
        let zone =
            sapphire_world::ambience::ZoneAmbience { kinds: vec![pollen], own: Some(0), volumes: Vec::new() };
        for (left, entered, motes) in [("rain", "clear", 200), ("clear", "rain", 0)] {
            let mut scene = scene();
            scene.set_world_tier(TierId::MobileLow);
            scene.set_weather_plan(Arc::clone(&shipped), always(left));
            scene.step();
            scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
            scene.end_frame();
            // What an arrival takes of the next zone's look.
            scene.ambient_life.set_zone(zone.clone());
            scene.set_weather_plan(Arc::clone(&shipped), always(entered));
            scene.step();
            let stats = scene.ambient_life_stats();
            assert_eq!(stats.motes, motes, "{left} to {entered}: {stats:?}");
        }
    }

    #[test]
    fn the_wind_field_takes_as_many_volumes_as_the_renderer_s_tier() {
        // As a stage follows its renderer's settings each frame: a tier change moves the cap.
        let tiers = sapphire_render::quality::TierTable::shipped();
        let mut scene = scene();
        let draughts: Vec<WindVolume> = (0..8u8)
            .map(|index| WindVolume::directional(Vec3::new(f32::from(index) * 3.0, 0.0, 0.0), 5.0, Vec3::X))
            .collect();
        scene.set_wind_volumes(&draughts);
        let mut taken = |id: TierId| {
            scene.follow_render_settings(&tiers.get(id).render_settings());
            let count = scene.frame_packet(1.0, Some((1920, 1080)), &mut ()).wind.volumes().len();
            scene.end_frame();
            count
        };
        assert_eq!(taken(TierId::DesktopHigh), 8);
        assert_eq!(taken(TierId::MobileHigh), 4);
        assert_eq!(taken(TierId::MobileLow), 4, "its CPU readers take 4 where its GPU takes none");
        assert_eq!(taken(TierId::DesktopLow), 8);
    }

    /// A zone placing `volumes` as wind volumes (M6 Y1b), each kind's strengths read back off the field's own volume
    /// (a vortex's axis is its swirl, whose length is its speed), cooked from its document and read as the stage
    /// reads a zone's look. Every number is written as the shortest text that reads back as itself.
    fn windy_zone(volumes: &[WindVolume]) -> zone::ZoneLook {
        let entries: Vec<String> = volumes
            .iter()
            .enumerate()
            .map(|(index, volume)| {
                let kind = if volume.swirl != Vec3::ZERO {
                    let [x, y, z] = volume.swirl.to_array();
                    let (speed, inflow) = (volume.swirl.length(), -volume.radial);
                    format!("Vortex(axis: ({x:?}, {y:?}, {z:?}), speed: {speed:?}, inflow: {inflow:?})")
                } else if volume.radial != 0.0 {
                    format!("Burst(speed: {:?})", volume.radial)
                } else {
                    let [x, y, z] = volume.velocity.to_array();
                    format!("Directional(velocity: ({x:?}, {y:?}, {z:?}))")
                };
                let ([x, y, z], radius, falloff) = (volume.center.to_array(), volume.radius, volume.falloff);
                format!(
                    r#"(id: "air-{index}", name: "air_{index}", position: ({x:?}, {y:?}, {z:?}), shape: Sphere(radius: {radius:?}), falloff: {falloff:?}, kind: {kind})"#
                )
            })
            .collect();
        let document = sapphire_zone::ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), wind_volumes: [{}]))"#,
            entries.join(", ")
        ))
        .expect("a zone");
        let bytes = document
            .cook(sapphire_zone::ZoneGeometry::default())
            .expect("cooks")
            .to_cooked()
            .expect("writes");
        let cooked = sapphire_zone::Zone::read(&bytes).expect("reads");
        zone::ZoneLook::read(&cooked.presentation).expect("its look reads")
    }

    /// Each volume as the samplers read it, in bits, sorted: what the field resolves of them, whatever their order.
    fn resolved_bits(volumes: &[WindVolume]) -> Vec<[u32; 12]> {
        let mut bits: Vec<[u32; 12]> = volumes
            .iter()
            .map(|&volume| {
                let mut field = WindField::CALM;
                assert!(field.push(volume));
                let state = field.resolve(0.0).volumes[0];
                let lanes = [state.center, state.velocity, state.swirl].concat();
                std::array::from_fn(|lane| lanes[lane].to_bits())
            })
            .collect();
        bits.sort_unstable();
        bits
    }

    /// A zone's wind volumes (M6 Y1b) are the field's own: the bench's eight sample volumes placed by a zone, each
    /// kind through its document, fill the frame's wind field with the very volumes the generator gives at the same
    /// places, bit for bit once resolved. The generator is a sample's, so the test is too.
    #[cfg(feature = "samples")]
    #[test]
    fn a_zones_wind_volumes_are_the_generators_at_the_same_places() {
        let samples = foliage::wind_volumes(foliage::MAX_WIND_VOLUMES);
        let mut scene = scene();
        scene.take_zone_look(windy_zone(&samples)).expect("it takes");
        assert_eq!(resolved_bits(scene.wind_candidates()), resolved_bits(&samples), "the candidates");
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        let taken = packet.wind.volumes().to_vec();
        scene.end_frame();
        assert_eq!(taken.len(), samples.len(), "every one, with the field's room for all");
        assert_eq!(resolved_bits(&taken), resolved_bits(&samples), "and the frame's field");
    }

    /// The app's volumes ride on the eye when a bench asks (M6 Y1c): the frame's field takes them moved from about the
    /// world's origin to the ground under the camera, the zone's where they stand, and the candidates stay as set.
    #[test]
    fn the_apps_wind_volumes_ride_on_the_eye_when_asked() {
        let mut scene = scene();
        let eye = scene.ecs.world().resource::<OrbitCamera>().eye();
        let draught = WindVolume::directional(Vec3::new(1.0, 0.5, -2.0), 3.0, Vec3::X);
        scene.set_wind_volumes(&[draught]);
        scene.set_wind_volumes_follow(true);
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        let taken = packet.wind.volumes().to_vec();
        scene.end_frame();
        let under = eye - Vec3::Y * FOLLOW_EYE_HEIGHT;
        assert_eq!(taken, [WindVolume { center: draught.center + under, ..draught }]);
        assert_eq!(scene.wind_candidates(), [draught], "the candidates as set");
        scene.set_wind_volumes_follow(false);
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        assert_eq!(packet.wind.volumes(), [draught], "and back where they stand");
        scene.end_frame();
    }

    /// The zone's volumes and the app's share the field's one list (M6 Y1b): the zone's first, each half replaced
    /// alone; the field keeps the strongest of both for their distance from the camera, to the tier's cap; a zone's
    /// look takes the last zone's out, and closing it takes its own.
    #[test]
    fn a_zones_wind_volumes_and_the_apps_share_the_field() {
        let tiers = sapphire_render::quality::TierTable::shipped();
        let mut scene = scene();
        let eye = scene.ecs.world().resource::<OrbitCamera>().eye();
        let far = |index: u8| {
            WindVolume::directional(eye + Vec3::new(40.0 + f32::from(index) * 10.0, 0.0, 0.0), 4.0, Vec3::X)
        };
        let zone: Vec<WindVolume> = (0..4).map(far).collect();
        let burst = WindVolume::burst(eye, 3.0, 6.0);
        scene.set_wind_volumes(&[burst]);
        scene.take_zone_look(windy_zone(&zone)).expect("it takes");
        let candidates = scene.wind_candidates();
        assert_eq!(candidates.len(), 5);
        assert_eq!(resolved_bits(&candidates[..4]), resolved_bits(&zone), "the zone's first");
        assert_eq!(candidates[4], burst, "then the app's");

        scene.follow_render_settings(&tiers.get(TierId::MobileHigh).render_settings());
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        let taken = packet.wind.volumes().to_vec();
        scene.end_frame();
        assert_eq!(taken.len(), 4, "the tier's cap over both");
        assert_eq!(taken[0], burst, "the burst at the camera first");
        assert_eq!(
            resolved_bits(&taken[1..]),
            resolved_bits(&zone[..3]),
            "then the zone's nearest, the farthest left out"
        );

        scene.set_wind_volumes(&[]);
        assert_eq!(resolved_bits(scene.wind_candidates()), resolved_bits(&zone), "the app's alone replaced");
        scene.set_wind_volumes(&[burst]);
        scene.take_zone_look(windy_zone(&zone[..1])).expect("it takes");
        assert_eq!(scene.wind_candidates().len(), 2, "a zone's look takes the last zone's volumes out");
        let mut content = crate::content::new_renderer_tests::content();
        assert!(scene.close_zone(&mut content).is_none(), "no zone was open, only its look");
        assert_eq!(scene.wind_candidates(), [burst], "a closed zone's volumes go with it, the app's stay");
    }

    #[test]
    fn time_of_day_runs_on_the_world_clock() {
        let mut scene = scene();
        scene.set_day(18.0, Some(24.0));
        for _ in 0..TICK_HZ {
            scene.step();
        }
        let hours = |scene: &Scene| scene.time_of_day().clock().hours(1.0);
        assert!((hours(&scene) - 19.0).abs() < 1e-4, "an hour a second");
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        assert!(packet.day_night > 0.0, "past sunset");
        scene.end_frame();
        scene.apply(SceneActions { toggle_slow_motion: true, ..SceneActions::default() });
        for _ in 0..TICK_HZ {
            scene.step();
        }
        assert!((hours(&scene) - 19.2).abs() < 1e-4, "slowed with the world");
    }

    #[test]
    fn a_day_that_keys_the_emission_reaches_the_packet() {
        let mut scene = scene();
        let emission = |scene: &mut Scene, hours: f32| {
            scene.set_day(hours, None);
            scene.step();
            let scale = scene.frame_packet(1.0, Some((1920, 1080)), &mut ()).emission_scale;
            scene.end_frame();
            scale
        };
        assert_eq!(emission(&mut scene, 13.0), 1.0, "the default day shows emission as authored");
        // An edited day replaces it as hot reload and live link apply one
        // (`reload::Document::DefaultDay`): lanterns a tenth as bright from sunrise to sunset
        // (M1 W1's keyed emission).
        let day = tod::default_day();
        let keys = day.keys().iter().map(|key| {
            let scale = if (6.5..=18.75).contains(&key.time) { 0.1 } else { 1.0 };
            tod::TodKey { emission: Some(scale), ..key.clone() }
        });
        let keyed = tod::TodTimeline::new(keys.collect()).expect("valid");
        scene.time_of_day_mut().set_timeline(keyed).expect("complete");
        assert_eq!(emission(&mut scene, 13.0), 0.1, "dim by day");
        assert_eq!(emission(&mut scene, 23.0), 1.0, "full at night");
    }

    #[test]
    fn the_character_is_lit_by_its_light_rig() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        let character = InstanceId(scene.character.to_bits());
        scene.step();
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        let [lit] = packet.characters[..] else { panic!("one character: {:?}", packet.characters) };
        assert_eq!(lit.id, character);
        // At the default hour the gameplay preset's key is the sun the sandbox always drew with,
        // in time of day's character key, which equals it at 10:00.
        assert_eq!(lit.lighting.key, SUN);
        assert_eq!(lit.lighting.gi.head, Some(Figure::MANNEQUIN.head), "on the turntable's axis");
        let rigs = sapphire_world::light_rig::default_rigs();
        assert_eq!(lit.lighting.gi.camera_bias, rigs.rig(LightRigId::DEFAULT).gi.camera_bias);
        scene.end_frame();

        // A portrait key holds to the camera, wherever the sun is.
        scene.set_character_rig("portrait").expect("shipped");
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        assert_ne!(packet.characters[0].lighting.key.direction, SUN.direction);
        scene.end_frame();
        let error = scene.set_character_rig("noir").unwrap_err();
        assert!(error.contains("gameplay, portrait"), "{error}");

        // Without a view there is no camera to resolve the rig for, and nothing draws.
        assert!(scene.frame_packet(1.0, None, &mut ()).characters.is_empty());
        scene.end_frame();
    }

    /// In a blizzard every character in reach breathes, and what one holds doesn't: a blade's figure stands at
    /// its holder's head, and would puff beside them and take a tier's slot (M6 Y7).
    #[test]
    fn what_a_character_holds_never_breathes() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: Figure::MANNEQUIN.head };
        let character = scene.character;
        let world = scene.ecs.world_mut();
        let mesh = RenderMesh(MeshHandle::from_raw(1));
        let other = world.spawn((mesh, RenderTransform(Mat4::from_translation(Vec3::X)), rig)).id();
        world.spawn((mesh, RenderTransform::default(), rig, NearFade::With(character)));
        world.spawn((mesh, RenderTransform(Mat4::from_translation(Vec3::X)), rig, NearFade::With(other)));
        let breathing = |scene: &mut Scene| {
            scene.frame_packet(1.0, Some((16, 9)), &mut ());
            scene.end_frame();
            scene.breath_stats().breathing
        };
        assert_eq!(breathing(&mut scene), 0, "nobody breathes in mild air");
        let document = sapphire_world::weather::default_weather();
        let blizzard = document.state("blizzard").expect("shipped");
        scene.set_weather_plan(document, Some(WeatherPlan::always(blizzard)));
        assert_eq!(breathing(&mut scene), 2, "the two bodies, and neither blade");
        // A kind that never breathes (M6 Y9) puffs nothing beside its neighbour, who still does.
        scene.ecs.world_mut().entity_mut(other).insert(Breathless);
        assert_eq!(breathing(&mut scene), 1, "the character, and not its breathless neighbour");
        scene.ecs.world_mut().entity_mut(other).remove::<Breathless>();
        assert_eq!(breathing(&mut scene), 2);
        scene.set_cold_characters(false);
        assert_eq!(breathing(&mut scene), 0);
    }

    #[test]
    fn equipment_and_showcase_follow_the_current_rig_and_equipment_keeps_the_waterline() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        let holder = scene.character;
        let showcase = scene.spawn_showcase(holder, 0);
        let grip = Mat4::from_translation(Vec3::new(0.3, 1.2, 0.0));
        let item = scene.spawn_held(MeshHandle::from_raw(1), Grip::RightHand, grip, Mat4::IDENTITY);
        scene.set_character_rig("portrait").unwrap();
        scene.place_held(&item);
        scene.follow_showcases();
        let world = scene.world();
        let rig = |entity| world.get::<CharacterLightRig>(entity).unwrap().rig;
        assert_eq!(rig(item.entity), rig(holder));
        assert_eq!(rig(showcase), rig(holder));
        let figure = world.get::<Figure>(item.entity).unwrap();
        assert_eq!(figure.body_radius, 0.0);
        assert!(grip.transform_point3(figure.feet).distance(scene.figure.feet) < 1.0e-5);
        assert!(grip.transform_point3(figure.head).distance(scene.figure.head) < 1.0e-5);
    }

    #[test]
    fn restarting_clears_old_rings_and_the_carried_light_fade() {
        let mut scene = scene();
        scene.wakes.mark(WaterMark::Enter, Vec3::ZERO, 0.0, None);
        scene.wakes.forget();
        assert_eq!(
            scene.frame_packet(1.0, None, &mut ()).ring_events.len(),
            1,
            "ordinary travel keeps rings"
        );
        scene.end_frame();
        scene.dark.carried.step(true, 0.0);
        assert_eq!(scene.dark.carried.step(true, 1.0), 1.0);
        scene.dark.carried.place(scene.ecs.world_mut(), Vec3::ZERO, 1.0);
        let lamp = scene.dark.carried.entity.unwrap();
        scene.start_run_over();
        scene.step();
        assert!(scene.frame_packet(1.0, Some((16, 9)), &mut ()).ring_events.is_empty());
        assert!(scene.world().get::<RenderLight>(lamp).is_none());
        assert_eq!(scene.dark.carried.entity, Some(lamp));
        scene.end_frame();
        scene.wakes.mark(WaterMark::Enter, Vec3::ZERO, 0.0, None);
        assert_eq!(scene.frame_packet(1.0, None, &mut ()).ring_events.len(), 1);
    }

    /// The renderer holds the trenches and the grass's trail, so the packet after a restart asks it to start them
    /// over, and only that one.
    #[test]
    fn restarting_starts_the_ground_over_once() {
        let mut scene = scene();
        let asks = |scene: &mut Scene, size| {
            let asks = scene.frame_packet(1.0, size, &mut ()).ground_starts_over;
            scene.end_frame();
            asks
        };
        assert!(!asks(&mut scene, Some((16, 9))));
        for size in [Some((16, 9)), None] {
            scene.start_run_over();
            assert!(asks(&mut scene, size), "a skipped frame's packet reaches the renderer too");
            assert!(!asks(&mut scene, Some((16, 9))));
        }
    }

    /// A character's [`NearFade`] fades it from a wider capsule than its body, and what fades with a
    /// holder takes the holder's opacity, under the proximity fade only (M4 C7).
    #[test]
    fn a_near_fade_reaches_wider_and_what_is_held_fades_with_its_holder() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: Figure::MANNEQUIN.head };
        let range = ProximityFade { start: 2.0, end: 0.5 };
        let radius = Figure::MANNEQUIN.body_radius + 0.3;
        let world = scene.ecs.world_mut();
        let mesh = RenderMesh(MeshHandle::from_raw(1));
        let fighter =
            world.spawn((mesh, RenderTransform::default(), rig, NearFade::Reach { radius, range })).id();
        let held = world.spawn((mesh, RenderTransform::default(), rig, NearFade::With(fighter))).id();
        let character = scene.character;
        let opacities = |scene: &mut Scene, fade: Fade, aside: f32| {
            scene.set_fade(fade);
            let eye =
                scene.frame_packet(1.0, Some((16, 9)), &mut ()).main_view().expect("a view").camera.position;
            scene.end_frame();
            // Its feet a metre under the eye, so the eye is level with its capsule's straight part.
            let at = eye - Vec3::new(radius + aside, 1.0, 0.0);
            scene.ecs.world_mut().get_mut::<RenderTransform>(fighter).expect("placed").0 =
                Mat4::from_translation(at);
            let packet = scene.frame_packet(1.0, Some((16, 9)), &mut ());
            let opacity = |entity: Entity| {
                let id = InstanceId(entity.to_bits());
                packet.characters.iter().find(|listed| listed.id == id).expect("listed").opacity
            };
            let opacities = [opacity(fighter), opacity(held), opacity(character)];
            scene.end_frame();
            opacities
        };
        let proximity = Fade::Proximity(ProximityFade::default());
        // At the wide capsule's surface it's gone, and so is what it holds; the character, far off, is whole.
        assert_eq!(opacities(&mut scene, proximity, 0.0), [0.0, 0.0, 1.0]);
        // Within its range, partly, where the scene's range from its body would leave it whole.
        let [partly, held_partly, _] = opacities(&mut scene, proximity, 1.25);
        assert!(partly > 0.05 && partly < 0.95, "{partly}");
        assert_eq!(held_partly, partly);
        assert!(ProximityFade::default().start < 1.25 + 0.3);
        // Past its start, whole.
        assert_eq!(opacities(&mut scene, proximity, range.start + 0.1), [1.0; 3]);
        // Under a fixed fade or none, the scene's fade is everyone's.
        assert_eq!(opacities(&mut scene, Fade::Fixed(0.5), 0.0), [0.5; 3]);
        assert_eq!(opacities(&mut scene, Fade::Off, 0.0), [1.0; 3]);
    }

    #[test]
    fn the_sky_material_and_cloud_cover_reach_the_packet() {
        let mut scene = scene();
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        assert_eq!(packet.sky_material, None, "none until loaded");
        assert!(packet.sky_layers.clouds.coverage > 0.0, "the default day's clouds at 10:00");
        scene.end_frame();
        scene.set_sky_material(MaterialHandle::from_raw(4));
        scene.set_cloud_cover(Some(0.0));
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        assert_eq!(packet.sky_material, Some(MaterialHandle::from_raw(4)));
        assert_eq!(
            (packet.sky_layers.clouds.coverage, packet.sky_layers.clouds.cirrus),
            (0.0, 0.0),
            "a clear sky"
        );
        assert_eq!(packet.sky, sapphire_render::SkyGradient::default(), "the gradient is time of day's");
        scene.end_frame();
        scene.set_day(22.0, None);
        scene.set_plain_sky(true);
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        assert_eq!(packet.sky_layers, SkyLayers::default(), "no stars or moon at night either");
        scene.end_frame();
    }

    #[test]
    fn plain_post_drops_the_compositing_layers_and_sharpening_reaches_the_packet() {
        let mut scene = scene();
        scene.set_day(18.5, None);
        let layered = scene.frame_packet(1.0, Some((1920, 1080)), &mut ()).post;
        assert!(layered.diffusion.intensity > 0.0, "the default day's sunset glows");
        assert_eq!(layered.sharpening, 0.0, "off by default");
        scene.end_frame();
        scene.set_sharpening(Some(0.5));
        assert_eq!(scene.frame_packet(1.0, Some((1920, 1080)), &mut ()).post.sharpening, 0.5);
        scene.end_frame();
        scene.set_plain_post(true);
        let plain = scene.frame_packet(1.0, Some((1920, 1080)), &mut ()).post;
        assert_eq!(plain, layered.plain(), "time of day's post without the layers");
        scene.end_frame();
    }

    #[cfg(feature = "samples")]
    #[test]
    fn the_face_rig_lists_each_head_lit_from_its_own_angles() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        scene.spawn_face_rig(MeshHandle::from_raw(1), FaceLayout::Lights);
        let heads: Vec<_> = scene.faces.iter().map(|head| InstanceId(head.to_bits())).collect();
        let count = FaceLayout::Lights.heads();
        let (turntable, turntable_id) = (scene.character, InstanceId(scene.character.to_bits()));
        for frame in 0..2 {
            scene.step();
            let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
            assert_eq!(packet.characters.len(), count + 1, "the heads and the turntable");
            let added =
                packet.instances.changed.iter().filter(|instance| heads.contains(&instance.id)).count();
            assert_eq!(added, if frame == 0 { count } else { 0 }, "the heads are extracted once");
            let rigs = FaceLayout::Lights.rows().iter().flat_map(|row| row.iter());
            for (&id, rig) in heads.iter().zip(rigs) {
                let character = packet.characters.iter().find(|c| c.id == id).expect("listed every frame");
                assert!(character.is_valid());
                let (forward, up) = character.face.head.orthonormalized().expect("a basis");
                let toward = -character.lighting.key.direction.normalize();
                assert!(toward.abs_diff_eq(rig.toward_key(forward, up), 1e-5), "{rig:?}");
                assert_eq!(character.face.expression, rig.expression);
                assert!(character.lighting.gi.head.is_some(), "the GI spherizes around the head");
            }
            // The turntable's head turns with it.
            let head = packet.characters.iter().find(|c| c.id == turntable_id).expect("listed").face.head;
            let spun = scene.ecs.world().get::<RenderTransform>(turntable).expect("placed").0;
            assert!(head.forward.abs_diff_eq(spun.transform_vector3(Vec3::Z), 1e-6));
            scene.end_frame();
        }
    }

    #[cfg(feature = "samples")]
    #[test]
    fn the_gi_face_layouts_light_the_heads_by_their_gi_alone() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        scene.spawn_face_rig(MeshHandle::from_raw(1), FaceLayout::GiClamped);
        let heads: Vec<_> = scene.faces.iter().map(|head| InstanceId(head.to_bits())).collect();
        let turntable = InstanceId(scene.character.to_bits());
        scene.step();
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        let preset = sapphire_world::light_rig::default_rigs().rig(LightRigId::DEFAULT).gi;
        for id in &heads {
            let lighting = packet.characters.iter().find(|c| c.id == *id).expect("listed").lighting;
            assert_eq!(lighting.key.intensity, 0.0, "the key light is off");
            assert_eq!(lighting.gi.intensity, preset.intensity * faces::GI_EXPOSURE);
            let clamp = (lighting.gi.max_saturation, lighting.gi.max_value);
            assert_eq!(clamp, (faces::CLAMPED_GI.saturation, faces::CLAMPED_GI.value));
            assert_eq!(
                (lighting.gi.camera_bias, lighting.gi.skin_tint),
                (preset.camera_bias, preset.skin_tint.into())
            );
        }
        let character = packet.characters.iter().find(|c| c.id == turntable).expect("listed");
        assert!(character.lighting.key.intensity > 0.0, "the turntable keeps its key light");
        scene.end_frame();
    }

    #[test]
    fn screen_effects_reach_the_packet_and_end() {
        let mut scene = scene();
        scene.step();
        let effects = |scene: &mut Scene| scene.frame_packet(1.0, Some((64, 36)), &mut ()).post.effects;
        assert_eq!(effects(&mut scene), sapphire_render::PostEffects::NONE, "an empty stack draws nothing");
        scene.end_frame();

        let error = scene.push_effect("impact", None).expect_err("no such preset");
        assert!(error.contains("impact_frame"), "names the presets: {error}");

        // Held, the impact frame stays on its frame however long the scene runs, plain post or not.
        scene.push_effect("impact_frame", Some(0.03)).expect("a sample preset");
        scene.set_plain_post(true);
        let held = effects(&mut scene);
        assert!(
            held.duotone.amount > 0.0 && held.speed_lines.opacity > 0.0 && held.radial_blur.strength > 0.0
        );
        scene.end_frame();
        for _ in 0..TICK_HZ {
            scene.step();
        }
        assert_eq!(effects(&mut scene), held);
        scene.end_frame();

        // Played, the radial blur rises, then ends within half a second, leaving the held one.
        scene.with_screen_effects(|stack, _| stack.clear());
        scene.push_effect("radial_blur", None).expect("a sample preset");
        scene.step();
        assert!(effects(&mut scene).radial_blur.strength > 0.0);
        scene.end_frame();
        for _ in 0..TICK_HZ / 2 {
            scene.step();
        }
        assert_eq!(effects(&mut scene), sapphire_render::PostEffects::NONE);
        scene.end_frame();
    }

    /// A frame's extract borrows what it reads where it is. `World::resource_scope` takes a resource off
    /// its entity and puts it back, two archetype moves each time for nothing, on a path rule R6 can't see.
    #[test]
    fn a_frames_extract_leaves_its_resources_where_they_are() {
        let mut scene = scene();
        for _ in 0..2 {
            let _ = scene.frame_packet(1.0, Some((640, 360)), &mut ());
            assert_eq!(scene.ecs.world().removed::<RenderExtract>().count(), 0);
            scene.end_frame();
        }
    }

    /// A toggle of slow motion borrows its handle where it is, as extract does: it comes just before the
    /// frame's steps, which must not allocate, and archetypes a scope makes are there for their queries.
    #[test]
    fn toggling_slow_motion_leaves_its_resource_where_it_is() {
        let mut scene = scene();
        let scale = |scene: &Scene| scene.ecs.world().resource::<WorldClock>().0.effective_scale();
        let normal = scale(&scene);
        let archetypes = scene.ecs.world().archetypes().len();
        scene.apply(SceneActions { toggle_slow_motion: true, ..SceneActions::default() });
        assert!(scale(&scene) < normal, "it slows");
        scene.apply(SceneActions { toggle_slow_motion: true, ..SceneActions::default() });
        assert_eq!(scale(&scene), normal, "and comes back");
        assert_eq!(scene.ecs.world().removed::<SlowMotion>().count(), 0);
        assert_eq!(scene.ecs.world().archetypes().len(), archetypes, "no new shape for a step to meet");
    }

    #[test]
    fn the_scene_asks_for_the_effect_variants_it_may_push() {
        // The overlay fires any preset in `dev` builds; otherwise only `--post-effect` pushes.
        let mut scene = scene();
        // Among them the layers a tint at the edge draws through (M6 W27).
        let layers = PostVariants { layers: true, ..PostVariants::NONE };
        let every =
            if cfg!(feature = "dev") { PostVariants::SCREEN_EFFECTS | layers } else { PostVariants::NONE };
        assert_eq!(scene.effect_variants(), every);
        scene.push_effect("radial_blur", None).expect("a sample preset");
        let lens = PostVariants { lens_effects: true, ..PostVariants::NONE };
        assert_eq!(scene.effect_variants(), every | lens);
        scene.push_effect("inversion", Some(0.0)).expect("a sample preset");
        assert_eq!(scene.effect_variants(), every | PostVariants::SCREEN_EFFECTS);
    }

    #[test]
    fn the_main_view_needs_a_drawable_target() {
        assert_eq!(drawable_aspect(Some((1920, 1080))), Some(1920.0 / 1080.0));
        for size in [None, Some((0, 1080)), Some((1920, 0))] {
            assert_eq!(drawable_aspect(size), None, "{size:?}");
        }
    }

    #[test]
    fn packets_carry_the_view_and_only_instances_that_moved() {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        let character = InstanceId(scene.character.to_bits());
        let changed = |packet: &FramePacket| -> Vec<InstanceId> {
            packet.instances.changed.iter().map(|instance| instance.id).collect()
        };

        scene.step();
        let packet = scene.frame_packet(1.0, Some((1920, 1080)), &mut ());
        assert_eq!(packet.views.len(), 1);
        // At the default hour, time of day draws the sandbox's look from before it existed, with
        // post's compositing layers on top.
        assert_eq!(packet.sun, SUN);
        assert_eq!(packet.sky, sapphire_render::SkyGradient::default());
        assert_eq!(packet.post.plain(), sapphire_render::PostParams::default());
        assert_ne!(packet.post, packet.post.plain(), "the default day's compositing layers");
        assert!(packet.lights.is_empty(), "no demo lights unless asked for");
        assert_eq!(changed(packet), [character], "added");
        let first = packet.instances.changed[0].transform;
        scene.end_frame();

        // The turntable spins, so it changes every frame, drawn or not.
        scene.step();
        let packet = scene.frame_packet(1.0, None, &mut ());
        assert!(packet.views.is_empty(), "no target, no view");
        assert_eq!(changed(packet), [character]);
        assert_ne!(packet.instances.changed[0].transform, first);
        scene.end_frame();

        // Frozen by hitstop, it holds still and drops out of the packets.
        let world = scene.ecs.world_mut();
        world.get_mut::<EntityClock>(scene.character).expect("clock").0.apply_hitstop(2);
        scene.step();
        assert!(scene.frame_packet(1.0, Some((1920, 1080)), &mut ()).instances.is_empty());
        scene.end_frame();

        // A renderer that starts over gets it again.
        scene.resend_instances();
        assert_eq!(changed(scene.frame_packet(1.0, Some((1920, 1080)), &mut ())), [character]);
        scene.end_frame();
        assert!(scene.frame_packet(1.0, Some((1920, 1080)), &mut ()).instances.is_empty());
    }

    /// The frame's weather (M5 L4, M6 Y2) with no weather plan is the zone's fixed wetness and puddles over the
    /// shares, under its day's keyed weather by the keys' share, under a tool's; a day that keys none leaves what
    /// is beneath, and nothing over the shares hides their snow and sand. A plan's shares lie over the zone's.
    #[test]
    fn the_weather_is_the_shares_under_the_zones_under_its_days_under_a_tools() {
        let weather = |scene: &mut Scene| {
            let weather = scene.frame_packet(1.0, None, &mut ()).weather;
            scene.end_frame();
            weather
        };
        let mut scene = scene();
        assert_eq!(weather(&mut scene), Weather::DRY, "dry by default");
        assert!(!scene.declared_pipelines(&()).wet_surfaces, "a dry scene declares no wet surfaces");
        // A snowy plan with time standing still: arrived under six hours of snow.
        let document = sapphire_world::weather::default_weather();
        let snow = document.state("snow").expect("shipped");
        scene.set_weather_plan(Arc::clone(&document), Some(WeatherPlan::always(snow)));
        assert!(scene.declared_pipelines(&()).wet_surfaces, "snow's damp declares them");
        let shares = weather(&mut scene);
        assert_eq!(shares, scene.weather_system().shares());
        assert!(shares.snow > 0.79 && shares.wetness > 0.19 && shares.puddles == 0.0, "{shares:?}");
        let zone = Weather { wetness: 0.7, puddles: 0.3, ..Weather::DRY };
        scene.zone_air.weather = Some(zone);
        assert_eq!(weather(&mut scene), shares, "a plan's shares over the zone's fixed weather");
        scene.set_weather_plan(Arc::clone(&document), None);
        assert_eq!(weather(&mut scene), zone, "a day that keys none leaves the zone's");
        assert!(scene.declared_pipelines(&()).wet_surfaces, "a wet zone's are declared");
        scene.zone_air.weather = None;
        let blizzard = document.state("blizzard").expect("shipped");
        scene.set_weather_plan(Arc::clone(&document), Some(WeatherPlan::always(blizzard)));
        assert!(!scene.declared_pipelines(&()).wet_surfaces, "a blizzard leaves ice, never water");
        scene.set_weather_plan(Arc::clone(&document), Some(WeatherPlan::always(snow)));
        scene.zone_air.weather = Some(Weather::DRY);
        assert!(
            scene.declared_pipelines(&()).wet_surfaces,
            "a plan's shares over a dry zone's fixed weather"
        );
        scene.set_weather_plan(Arc::clone(&document), None);
        assert!(!scene.declared_pipelines(&()).wet_surfaces, "and with no plan, the dry zone's");
        assert!(!scene.time_of_day().timeline().may_be_wet());

        let mut keys = scene.time_of_day().timeline().keys().to_vec();
        for key in &mut keys {
            key.weather = Some(tod::WeatherKey { wetness: 1.0, puddles: 0.5 });
        }
        let day = tod::TodTimeline::new(keys).expect("a day keyed wet");
        scene.time_of_day_mut().set_timeline(day).expect("it takes");
        assert!(scene.declared_pipelines(&()).wet_surfaces, "a day keyed wet declares them");
        scene.zone_air.weather = Some(zone);
        let keyed = Weather { wetness: 1.0, puddles: 0.5, ..Weather::DRY };
        assert_eq!(weather(&mut scene), keyed, "the day's over the zone's");

        let flag = Weather { wetness: 0.2, puddles: 0.0, ..Weather::DRY };
        scene.set_weather(Some(flag));
        assert_eq!(weather(&mut scene), flag, "a tool's over both");
        scene.set_weather(Some(Weather::DRY));
        assert_eq!(weather(&mut scene), Weather::DRY, "dry is a tool's weather too");
        assert!(!scene.declared_pipelines(&()).wet_surfaces, "a tool's dry weather declares none");
        scene.set_weather(None);
        assert_eq!(weather(&mut scene), keyed);
    }

    /// The cover's frost (M6 V5): mist keys a little; a tool's shares (as the weather pane's scrub lays them) keep
    /// it, and only a tool's frost (`--weather dry`'s 0) clears it.
    #[test]
    fn only_a_tool_s_frost_clears_the_keyed_frost_and_its_shares_keep_it() {
        let frost = |scene: &mut Scene| {
            let frost = scene.frame_packet(1.0, None, &mut ()).frost;
            scene.end_frame();
            frost
        };
        let mut scene = scene();
        assert_eq!(frost(&mut scene), 0.0, "no weather, no frost");
        let document = sapphire_world::weather::default_weather();
        let mist = document.state("mist").expect("shipped");
        scene.set_weather_plan(Arc::clone(&document), Some(WeatherPlan::always(mist)));
        let keyed = frost(&mut scene);
        assert!(keyed > 0.0, "mist keys frost");
        scene.set_weather(Some(Weather::DRY));
        assert_eq!(frost(&mut scene), keyed, "a tool's shares, the pane's scrub too, keep it");
        scene.set_frost(Some(0.0));
        assert_eq!(frost(&mut scene), 0.0, "--weather dry clears it");
        scene.set_frost(None);
        assert_eq!(frost(&mut scene), keyed);
    }

    /// With a weather plan live (M6 Y2, m6-plan §3), the plan's shares lie over the day's keyed weather and the
    /// zone's fixed weather, a volume's keyed weather over the shares, and a tool's over all.
    #[test]
    fn with_a_plan_the_shares_lie_over_the_day_and_the_zone_under_volumes() {
        use sapphire_world::tod::{TodKey, TodVolume, VolumeShape};
        let weather = |scene: &mut Scene| {
            let weather = scene.frame_packet(1.0, None, &mut ()).weather;
            scene.end_frame();
            weather
        };
        let mut scene = scene();
        let wet = Some(tod::WeatherKey { wetness: 1.0, puddles: 0.5 });
        let mut keys = scene.time_of_day().timeline().keys().to_vec();
        for key in &mut keys {
            key.weather = wet;
        }
        scene
            .time_of_day_mut()
            .set_timeline(tod::TodTimeline::new(keys).expect("keyed wet"))
            .expect("it takes");
        scene.zone_air.weather = Some(Weather { wetness: 0.7, puddles: 0.3, ..Weather::DRY });
        let keyed = Weather { wetness: 1.0, puddles: 0.5, ..Weather::DRY };
        assert_eq!(weather(&mut scene), keyed, "with no plan, the day's over the zone's");

        let document = sapphire_world::weather::default_weather();
        let clear = document.state("clear").expect("shipped");
        scene.set_weather_plan(Arc::clone(&document), Some(WeatherPlan::always(clear)));
        assert_eq!(
            weather(&mut scene),
            Weather::DRY,
            "a clear plan's dry shares over the day's and the zone's"
        );
        let snow = document.state("snow").expect("shipped");
        scene.set_weather_plan(Arc::clone(&document), Some(WeatherPlan::always(snow)));
        let shares = weather(&mut scene);
        assert_eq!(shares, scene.weather_system().shares());
        assert!(shares.snow > 0.79 && shares.wetness > 0.19 && shares.wetness < 1.0, "{shares:?}");

        let everywhere = VolumeShape::Sphere { center: Vec3::ZERO, radius: 1.0e4 };
        let shower = tod::TodTimeline::new(vec![TodKey { time: 0.0, weather: wet, ..TodKey::default() }]);
        scene.time_of_day_mut().add_volume(TodVolume::new(everywhere, Arc::new(shower.expect("valid"))));
        let showered = Weather { wetness: 1.0, puddles: 0.5, ..shares };
        assert_eq!(weather(&mut scene), showered, "a volume's keyed weather over the shares");
        let flag = Weather { wetness: 0.2, ..Weather::DRY };
        scene.set_weather(Some(flag));
        assert_eq!(weather(&mut scene), flag, "a tool's over all");
    }

    /// A zone whose one atmosphere volume (M6 V1), a sphere of `radius` with a `blend` about `centre`, keys
    /// exposure 3 and nothing else, cooked from its document and read as the stage reads a zone's look.
    fn lifting_zone(centre: Vec3, radius: f32, blend: f32) -> zone::ZoneLook {
        let [x, y, z] = centre.to_array();
        let document = sapphire_zone::ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), volumes: [(name: "lift", position: ({x:?}, {y:?}, {z:?}), shape: Sphere(radius: {radius:?}), look: "lift_day.ron", blend: {blend:?})]))"#
        ))
        .expect("a zone");
        let lift = r#"(type: "sapphire::world::TodTimeline", version: 1, data: (keys: [(time: 0.0, exposure: 3.0)]))"#;
        let geometry =
            sapphire_zone::ZoneGeometry { volume_looks: vec![lift.to_owned()], ..Default::default() };
        let bytes = document.cook(geometry).expect("cooks").to_cooked().expect("writes");
        let cooked = sapphire_zone::Zone::read(&bytes).expect("reads");
        zone::ZoneLook::read(&cooked.presentation).expect("its look reads")
    }

    #[test]
    fn a_forced_bolt_in_clear_weather_is_declared_until_it_ends_and_retires_on_restart() {
        let mut scene = scene();
        let now = scene.frame_packet(1.0, None, &mut ()).time_seconds;
        scene.end_frame();
        assert!(!scene.may_thunder());
        scene.strike(Strike { at: now + 0.01, bearing: 0.0, distance: 400.0 });
        assert!(scene.may_thunder());
        assert!(scene.declared_pipelines(&()).effect_meshes);
        scene.set_world_effects(false);
        assert!(!scene.declared_pipelines(&()).effect_meshes);
        assert!(scene.may_thunder());
        scene.set_world_effects(true);
        scene.step();
        scene.step();
        scene.frame_packet(1.0, None, &mut ());
        scene.end_frame();
        let bolt = scene.bolts[0];
        assert!(scene.world_effects.is_playing(bolt));
        assert!(scene.declared_pipelines(&()).effect_meshes);
        let leaf = scene.world_effects.find("falling_leaf").unwrap();
        let leaf = scene
            .world_effects
            .spawn(leaf, sapphire_vfx::Placement::turned(Vec3::ZERO, Quat::IDENTITY))
            .unwrap();
        scene.start_run_over();
        assert!(!scene.world_effects.is_playing(bolt));
        assert!(scene.world_effects.is_playing(leaf));
        assert!(!scene.may_thunder());
        assert!(!scene.declared_pipelines(&()).effect_meshes);
    }

    /// A storm an override brings over a calm region the camera stands in strikes as it would anywhere (M6 W8b's
    /// review): its strikes are held inside a region only while that region's own state is the one striking.
    #[test]
    fn a_storm_over_a_calm_region_strikes_outside_it() {
        use sapphire_world::tod::VolumeShape;
        use sapphire_world::tod::weather::WeatherSchedule;
        use sapphire_world::weather::{WeatherOverride, WeatherRegion};
        let states = r#"(
            type: "sapphire::world::WeatherDocument",
            version: 1,
            data: (states: [
                (name: "calm", look: (keys: [(time: 0.0, exposure: 1.0)])),
                (name: "storm", look: (keys: [(time: 0.0, exposure: 1.0)]), lightning: (per_minute: 30.0)),
            ]),
        )"#;
        let document = Arc::new(WeatherDocument::from_ron(states).expect("valid"));
        let mut scene = scene();
        let eye = scene.ecs.world().resource::<OrbitCamera>().eye();
        let calm =
            WeatherRegion { shape: VolumeShape::Sphere { center: eye, radius: 50.0 }, priority: 0, state: 0 };
        scene.set_weather_plan(document, Some(WeatherPlan::new(WeatherSchedule::always(0), vec![calm])));
        scene
            .weather_system_mut()
            .set_override(Some(WeatherOverride { state: 1, seconds: None }))
            .expect("a state");
        for _ in 0..1_200 {
            scene.step();
            scene.frame_packet(1.0, None, &mut ());
            scene.end_frame();
        }
        assert_eq!(scene.weather_system().stats().region, Some(0), "the camera in the calm region");
        let stats = scene.lightning_stats();
        assert!(stats.strikes > 0, "{stats:?}");
        assert_eq!(stats.outside, 0, "none held to the calm region");
    }

    /// The look's order (M6 W8a, M6 V1, M6 W8b): the zone's day, then the weather's state, then a lightning
    /// strike's flash, then atmosphere volumes, then a cutscene, then the tool. A state that keys exposure and the
    /// sky shows over the day; a zone's volume's exposure over the state's, its sky left, by its sphere's falloff at
    /// the camera; a flash's sky over the state's, under the volume's exposure; a cutscene's keys over
    /// both, its own weather state over the world's; the tool's state over the cutscene's, and the tool's look (fog
    /// off) over everything.
    #[test]
    fn the_look_is_the_days_under_the_weathers_under_volumes_under_a_cutscene_under_a_tools() {
        use sapphire_world::tod::{TodCutscene, TodKey};
        let look = |scene: &mut Scene| {
            let packet = scene.frame_packet(1.0, None, &mut ());
            let look = (packet.post.exposure, packet.sky.zenith, packet.fog);
            scene.end_frame();
            look
        };
        let mut scene = scene();
        let eye = scene.ecs.world().resource::<OrbitCamera>().eye();
        let (day_exposure, day_sky, day_fog) = look(&mut scene);
        let states = r#"(
            type: "sapphire::world::WeatherDocument",
            version: 1,
            data: (states: [
                (name: "grey", look: (keys: [(time: 0.0, exposure: 1.0, sky: (zenith: (0.5, 0.5, 0.5), horizon: (0.5, 0.5, 0.5), ground: (0.5, 0.5, 0.5)))])),
                (name: "dark", look: (keys: [(time: 0.0, sky: (zenith: (0.1, 0.1, 0.1), horizon: (0.1, 0.1, 0.1), ground: (0.1, 0.1, 0.1)))])),
            ]),
        )"#;
        let document = Arc::new(WeatherDocument::from_ron(states).expect("valid"));
        scene.set_weather_plan(document, Some(WeatherPlan::always(0)));
        let grey = Vec3::splat(0.5);
        assert_eq!(look(&mut scene), (1.0, grey, day_fog), "the state over the day, at once");
        assert_ne!((day_exposure, day_sky), (1.0, grey));

        // The camera halfway out through the zone's volume's blend: the smooth ease's midpoint, so half its look.
        scene.take_zone_look(lifting_zone(eye + Vec3::new(10.0, 0.0, 0.0), 6.0, 8.0)).expect("it takes");
        let (exposure, sky, fog) = look(&mut scene);
        assert!((exposure - 2.0).abs() < 1e-5, "half a volume's lift over the state's: {exposure}");
        assert_eq!((sky, fog), (grey, day_fog), "a volume leaves what it doesn't key");
        assert_eq!(scene.time_of_day().stats().active_volumes, 1);
        scene.take_zone_look(lifting_zone(eye + Vec3::new(10.0, 0.0, 0.0), 6.0, 4.0)).expect("it takes");
        assert_eq!(look(&mut scene).0, 1.0, "outside its blend, the state's alone");
        assert_eq!(scene.time_of_day().volumes().len(), 1, "a zone's look takes the last zone's volumes out");
        scene.take_zone_look(lifting_zone(eye, 6.0, 4.0)).expect("it takes");
        assert_eq!(look(&mut scene), (3.0, grey, day_fog), "a volume over the state");

        // A strike's flash (M6 W8b) over the state, under the volume: the sky lifts toward the flash's blue-white,
        // the volume's exposure stands, and both go back to the state's once the flash has passed.
        let now = scene.frame_packet(1.0, None, &mut ()).time_seconds;
        scene.end_frame();
        scene.strike(Strike { at: now + 0.01, bearing: 0.0, distance: 300.0 });
        scene.step();
        scene.step();
        let (exposure, sky, fog) = look(&mut scene);
        assert_eq!(scene.lightning_stats().strikes, 1, "the forced strike fell");
        assert!(scene.lightning().flash() > 0.0);
        assert!(sky.z > grey.z && sky.y > grey.y, "the flash's sky over the state's: {sky}");
        assert_eq!((exposure, fog), (3.0, day_fog), "the volume's exposure over the flash, the fog left");
        for _ in 0..40 {
            scene.step();
        }
        assert_eq!(look(&mut scene), (3.0, grey, day_fog), "the flash passed");
        assert_eq!(scene.lightning().flash(), 0.0);
        // Closing the zone takes its volumes with it.
        let mut content = crate::content::new_renderer_tests::content();
        assert!(scene.close_zone(&mut content).is_none(), "no zone was open, only its look");
        assert_eq!(scene.time_of_day().volumes().len(), 0);
        assert_eq!(look(&mut scene), (1.0, grey, day_fog), "a closed zone weighs no volume");
        scene.take_zone_look(lifting_zone(eye, 6.0, 4.0)).expect("it takes");

        let shot = TodCutscene::new(
            60.0,
            0.0,
            0.0,
            None,
            vec![TodKey { exposure: Some(-2.0), ..TodKey::default() }],
            None,
        )
        .expect("valid")
        .with_weather("dark")
        .expect("a name");
        scene.time_of_day_mut().play_cutscene(Arc::new(shot));
        assert_eq!(
            look(&mut scene),
            (-2.0, Vec3::splat(0.1), day_fog),
            "a cutscene's keys and state over both"
        );

        scene.set_weather_state(Some(WeatherBlend::settled(0))).expect("a state");
        assert_eq!(look(&mut scene), (-2.0, grey, day_fog), "the tool's state over the cutscene's");
        assert!(scene.set_weather_state(Some(WeatherBlend::settled(2))).is_err(), "no third state");
        scene.set_fog(false);
        assert_eq!(look(&mut scene).2, Fog::default(), "the tool's look over everything");
        assert!(scene.weather_system().stats().tool);
    }

    /// A print of the zone's grass at `at`, as a foot's contact on it lays one (M6 V7): the fight's path into the
    /// pool, [`Footfall::on`] its contact's ground, place, yaw and normal, then [`Scene::offer_footfall`].
    fn grass_footfall(at: Vec3) -> Footfall {
        let print = sapphire_zone::Print {
            shape: 0,
            shade: [0.8, 0.82, 0.76],
            lifetime: 90.0,
            refill: sapphire_zone::Refill::Snow,
        };
        let ground = sapphire_zone::GroundKind {
            terrain: false,
            name: sapphire_core::Name::new("grass"),
            print: Some(print),
        };
        Footfall::on(Some(&ground), at, 0.5, Vec3::Y).expect("grass takes a print")
    }

    /// The fight's path into the pool (M6 V7): a foot's contact on ground that takes a print, offered, is a stamp
    /// in the next packet, where the foot landed, turned its way and shaded by the print; one on ground with no
    /// print is none; and while nothing may print (`Scene::may_print`: no zone whose ground takes one, or
    /// `--footprints off`), none is drawn (a fix after its third review).
    #[test]
    fn a_foot_contact_offered_is_a_stamp_in_the_next_packet() {
        let mut scene = scene();
        // On a zone whose ground takes a print.
        scene.zone_air.prints = true;
        let at = Vec3::new(0.5, 0.0, -1.0);
        scene.offer_footfall(grass_footfall(at));
        let packet = scene.frame_packet(1.0, Some((1, 1)), &mut ());
        let [stamp] = packet.stamps.as_slice() else { panic!("one stamp: {:?}", packet.stamps) };
        assert_eq!(stamp.position, at);
        assert_eq!(stamp.shape, 0);
        assert_eq!(stamp.shade, Vec3::new(0.8, 0.82, 0.76));
        assert!((stamp.rotation * Vec3::Y).abs_diff_eq(Vec3::Y, 1e-5), "lying on the ground");
        assert_eq!(scene.footprint_stats().laid, 1);
        scene.zone_air.prints = false;
        assert!(
            scene.frame_packet(1.0, Some((1, 1)), &mut ()).stamps.is_empty(),
            "none drawn while none may print"
        );

        let bare = sapphire_zone::GroundKind {
            terrain: false,
            name: sapphire_core::Name::new("stone"),
            print: None,
        };
        assert!(Footfall::on(Some(&bare), at, 0.0, Vec3::Y).is_none(), "stone takes none");
        assert!(Footfall::on(None, at, 0.0, Vec3::Y).is_none(), "nor ground no row names");
    }

    /// A zone's look taken (a trip, an arrival, a stand) clears the last zone's prints (M6 V7, a fix after its review):
    /// they lay on its ground.
    #[test]
    fn a_zones_look_taken_clears_the_last_zones_prints() {
        let mut scene = scene();
        scene.zone_air.prints = true;
        scene.offer_footfall(grass_footfall(Vec3::new(0.5, 0.0, -1.0)));
        assert_eq!(scene.frame_packet(1.0, Some((1, 1)), &mut ()).stamps.len(), 1);
        assert_eq!(scene.frame_packet(1.0, Some((1, 1)), &mut ()).stamps.len(), 1, "it stays");
        scene.take_zone_look(zone::ZoneLook::of(None, None)).unwrap();
        // The next zone's ground takes prints too: what's gone is the pool's, not the drawing.
        scene.zone_air.prints = true;
        assert!(scene.frame_packet(1.0, Some((1, 1)), &mut ()).stamps.is_empty(), "gone with the zone");
    }
}
