//! `--vfx <show>`: plays `sapphire_vfx`'s shipped effects at fixed ticks around the character (M2
//! E2), for golden images, benches and looking at them. Everything it plays is on a schedule of
//! simulation ticks and seeded, so a capture is the same frame in every run. A swing here is a circle's
//! arc in front of the character, passed to [`VfxWorld::sample_trail`] at sub-tick rate. A fight's trails
//! leave its real blades: `trails.rs`.
//!
//! The attacker's and the victim's effects run on the character's own clock, so its hitstop (the
//! `hit` show's, or a key press's) freezes them through it, and world effects keep running.
//!
//! The `mesh-*` shows play the shipped effect meshes (M5 L5): one effect each, started again each second, for
//! their goldens; `mesh-one` and `mesh-eight` keep one or four of the skill's two-mesh arcs always playing round the
//! character, the bench's load.
//!
//! The `decal-*` shows play the shipped ground decals (M5 L7): `decal-slope` a telegraph filling toward its
//! strike every second and a scorch every three, on the slope `--ik-ground slope` builds, for its golden;
//! `decal-one` keeps one telegraph always filling in front of the character and `decal-full` as many
//! telegraphs and scorches as the tier's cap round it, the bench's load.
//!
//! The `distort-*` shows play the shipped bends (M5 L6), the scorch's shockwave and haze: `distort-shockwave` a
//! heavy's landing behind the character every second, its shockwave running out over the paving past the
//! character's feet; `distort-haze` one landing at the start, the haze over its burn; `distort-one` one landing
//! always playing and `distort-full` as many as the tier's bends' cap, the bench's load. A show's bends draw
//! unless `--distortion off` says not (`Scene::set_vfx_distortion`); the decal shows' scorches bend too.
//!
//! The `forces` show plays the shipped forces and ground (M6 N2) in a breeze: embers drifting off the paving
//! behind the character through a moving noise, sparks thrown up beside it twice a second that bounce and skid
//! on the floor, and a charge's motes spiralling into a point at the height of its hands.
//!
//! The `sheets` show is the duel with N4a's placeholder sheets laid on it (M6 N4b, the `sheets` module), and
//! `banded-dust` the `dust` show with its puffs in banded light (M6 N5, the `terms` module).
//!
//! The `ribbon-beam` show plays the shipped strips (M6 N6): `energy_ribbon`'s swirl rising beside the character,
//! joined into a ribbon, and `arc_beam` striking from the paving behind it to a point over its shoulder.
//!
//! The `mesh-particles` show plays the shipped mesh particles (M6 N7): `ice_shards` bursting beside the character,
//! its shards tumbling in banded light, closed solids each face of which takes its band, and `petal_burst` rising on
//! the other side, its petals in banded light too ([`lay_banded_petals`]: the shipped petals are unlit).
//!
//! The `strip-banded` show plays strips in banded light beside emissive ones (M6 N6b, the `terms` module): on the
//! camera's left a sword's streak swinging round a circle and `arc_beam` striking, emissive; on its right their banded
//! twins, the same.
//!
//! The `light` show plays the shipped lit effect (M6 N13): `fireball_glow` flaring beside the character every
//! [`FIREBALL_TICKS`], its light on the character, the paving and the walls round it. The `sprite-bend` show plays
//! the shipped particles' bend: `heat_haze` rising beside the character, shimmering the walls behind it, unless
//! `--distortion off` says not.
//!
//! The `library-combat`, `library-magic` and `library-world` shows lay out each set of the shipped preset library
//! (M6 N11, `sapphire_vfx::presets`) round the character, the `vfx-library-*` goldens (the `library` module): combat's
//! and magic's laid again every two seconds, each at a tick that has it at its best age on the goldens' tick, the
//! world's placed once in a breeze. Every older show plays the library without the presets, as it did before them.
//!
//! [`EffectAt`] is no show: one effect of any library, still at a time in front of the character (M6 T14,
//! `preview`), what the editor's effects pane and `--effect` show on the look-dev stage.

mod library;
mod preview;
mod sheets;
mod terms;

use std::time::Duration;

use sapphire_math::{Quat, Vec3};
use sapphire_render::VfxFrame;
use sapphire_render::quality::TierId;
use sapphire_time::Stopwatch;
use sapphire_vfx::presets::PresetSet;
use sapphire_vfx::{
    EffectHandle, EffectId, EffectLibrary, OwnerId, OwnerSteps, Placement, VfxBudget, VfxWorld, WindSample,
    on_ground,
};

use crate::ik::IkGround;
use library::LibraryShow;
pub(crate) use library::without_presets;

pub(crate) use preview::EffectPlayer;
pub use preview::{EffectAt, EffectPlace, MAX_TICKS, TICK_SECONDS};
pub use sheets::{LoadedAtlas, PLACEHOLDER_SHEETS, atlas_top, lay_placeholder_sheets};
pub use terms::{lay_banded_dust, lay_banded_petals, lay_banded_strips, lay_placeholder_terms};

/// Whose clock the attacker's effects run on, and the victim's.
const ATTACKER: OwnerId = OwnerId(1);
const VICTIM: OwnerId = OwnerId(2);

/// Seeded, so every run's particles land alike.
const SEED: u64 = 0x5EED;

/// What `--vfx` plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VfxShow {
    /// A diagonal sword arc every second, over the character.
    Arc,
    /// The same arc, whose blade strikes something halfway: a spark and a hitstop on the
    /// character's clock, which holds both still, and dust on the world's, which doesn't stop.
    Hit,
    /// A puff of dust on the ground every half second.
    Dust,
    /// A duel's worst moment held still (the bench's load): two sword trails always swinging, about
    /// 200 sparks and 50 dust particles alive at once.
    Duel,
    /// A shockwave and a pillar of light on the ground every second, their streaks scrolling (M5 L5).
    MeshScroll,
    /// A shell of light burning away by an erosion every second (M5 L5).
    MeshErosion,
    /// A burst's flipbook on a card every second (M5 L5).
    MeshFlipbook,
    /// One of the skill's arcs, always playing in front of the character (the meshes' bench): two meshes since M6 N15,
    /// its crescent and its edge.
    MeshOne,
    /// Four of them, always playing all round it: eight meshes, Mobile-Low's whole budget.
    MeshEight,
    /// A telegraph's sector filling toward its strike every second, and a scorch every three, on the slope
    /// `--ik-ground slope` builds (M5 L7).
    DecalSlope,
    /// One telegraph, always filling in front of the character (the decals' bench).
    DecalOne,
    /// As many telegraphs and scorches as the tier's cap, always playing round it.
    DecalFull,
    /// A heavy's landing behind the character every second: the scorch, and its shockwave bending the paving as
    /// it runs out past the character's feet (M5 L6).
    DistortShockwave,
    /// One landing at the start: the haze shimmering over its burn.
    DistortHaze,
    /// One landing, always playing in front of the character (the bends' bench).
    DistortOne,
    /// As many as the tier's bends' cap, always playing round it.
    DistortFull,
    /// Embers drifting in a breeze, sparks bouncing on the floor and a charge gathering (M6 N2).
    Forces,
    /// Sparks bursting into embers as they die and debris splashing dust where it lands (M6 N3).
    Events,
    /// The duel with painted sheets (M6 N4b): the placeholder map ([`PLACEHOLDER_SHEETS`]) laid over its
    /// library, so its sparks' flashes and streaks and its dust show N4a's placeholders, once the stage loads their
    /// atlas ([`Scene::set_vfx_sheets`](crate::scene::Scene::set_vfx_sheets)).
    Sheets,
    /// The dust's puffs in banded light (M6 N5, [`lay_banded_dust`]): the `dust` show, each puff taking the key light
    /// in painted bands, with a rim when the light is behind it.
    BandedDust,
    /// Motes drifting in the air about the camera on the stateless path (M6 N8b): the shipped `drift_motes`, its
    /// box following the eye.
    Stateless,
    /// A swirl joined into a ribbon and a lightning arc between two points (M6 N6): the shipped
    /// `energy_ribbon` beside the character and `arc_beam` from the paving behind it to a point over its
    /// shoulder.
    RibbonBeam,
    /// Particles drawn as shapes (M6 N7): the shipped `ice_shards` bursting beside the character, its shards
    /// tumbling in banded light, and `petal_burst` rising on its other side, its petals banded too.
    MeshParticles,
    /// A fireball flaring beside the character every second and a quarter (M6 N13): the shipped `fireball_glow`,
    /// its light thrown on the character's side and the paving round it.
    Light,
    /// Heat rising beside the character from the start (M6 N13): the shipped `heat_haze`, whose particles bend the
    /// picture behind them.
    SpriteBend,
    /// The preset library's combat set laid round the character (M6 N11): a blow's sparks, a slash's crescent, a
    /// dash's ribbon, a critical blow, a shield's shards, a parry, and the dust of a step and a landing.
    LibraryCombat,
    /// Its magic set: a charge and its release, a lance and a chain (beams), a fireball, heat shimmer, an aura and
    /// a rune circle.
    LibraryMagic,
    /// Its world set, on the world's row: a campfire, a torch, a chimney's smoke, a bank of mist, a splash, petals,
    /// breath at the character's mouth and a dust devil, in a breeze.
    LibraryWorld,
    /// Strips in banded light beside emissive ones (M6 N6b): a sword's streak swinging round a circle and the shipped
    /// `arc_beam` on the camera's left, and their banded twins on its right.
    StripBanded,
}

impl VfxShow {
    pub const ALL: [Self; 29] = [
        Self::Arc,
        Self::Hit,
        Self::Dust,
        Self::Duel,
        Self::MeshScroll,
        Self::MeshErosion,
        Self::MeshFlipbook,
        Self::MeshOne,
        Self::MeshEight,
        Self::DecalSlope,
        Self::DecalOne,
        Self::DecalFull,
        Self::DistortShockwave,
        Self::DistortHaze,
        Self::DistortOne,
        Self::DistortFull,
        Self::Forces,
        Self::Events,
        Self::Sheets,
        Self::BandedDust,
        Self::Stateless,
        Self::RibbonBeam,
        Self::MeshParticles,
        Self::Light,
        Self::SpriteBend,
        Self::LibraryCombat,
        Self::LibraryMagic,
        Self::LibraryWorld,
        Self::StripBanded,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Arc => "arc",
            Self::Hit => "hit",
            Self::Dust => "dust",
            Self::Duel => "duel",
            Self::MeshScroll => "mesh-scroll",
            Self::MeshErosion => "mesh-erosion",
            Self::MeshFlipbook => "mesh-flipbook",
            Self::MeshOne => "mesh-one",
            Self::MeshEight => "mesh-eight",
            Self::DecalSlope => "decal-slope",
            Self::DecalOne => "decal-one",
            Self::DecalFull => "decal-full",
            Self::DistortShockwave => "distort-shockwave",
            Self::DistortHaze => "distort-haze",
            Self::DistortOne => "distort-one",
            Self::DistortFull => "distort-full",
            Self::Forces => "forces",
            Self::Events => "events",
            Self::Sheets => "sheets",
            Self::BandedDust => "banded-dust",
            Self::Stateless => "stateless",
            Self::RibbonBeam => "ribbon-beam",
            Self::MeshParticles => "mesh-particles",
            Self::Light => "light",
            Self::SpriteBend => "sprite-bend",
            Self::LibraryCombat => "library-combat",
            Self::LibraryMagic => "library-magic",
            Self::LibraryWorld => "library-world",
            Self::StripBanded => "strip-banded",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|show| show.name() == name)
    }

    /// The preset library's set it lays out, if it's a `library-*` show (M6 N11).
    pub fn preset_set(self) -> Option<PresetSet> {
        match self {
            Self::LibraryCombat => Some(PresetSet::Combat),
            Self::LibraryMagic => Some(PresetSet::Magic),
            Self::LibraryWorld => Some(PresetSet::World),
            _ => None,
        }
    }

    /// Its row of `tier`: the world's for `library-world` (M6 N10's world rows, `sapphire_world::world_budget`), as
    /// a zone plays its placed effects, the plain table's for every other.
    pub fn budget(self, tier: TierId) -> VfxBudget {
        match self.preset_set() {
            Some(PresetSet::World) => sapphire_world::effects::world_budget(tier),
            _ => budget(tier),
        }
    }
}

/// The plain table's row for a quality tier.
pub fn budget(tier: TierId) -> VfxBudget {
    match tier {
        TierId::DesktopHigh => VfxBudget::DESKTOP_HIGH,
        TierId::DesktopLow => VfxBudget::DESKTOP_LOW,
        TierId::MobileHigh => VfxBudget::MOBILE_HIGH,
        TierId::MobileLow => VfxBudget::MOBILE_LOW,
    }
}

/// Where dust rises: paving the look-dev shots can see, as a close shot can't the character's feet.
const DUST_SPOT: Vec3 = Vec3::new(0.7, 0.02, -2.3);
/// Where the flipbook's card stands, beside the character at the height of its blade's hits.
const CARD_SPOT: Vec3 = Vec3::new(-0.1, 1.05, 0.4);

/// How long a show's telegraph fills before its strike, seconds: the shipped one's wind-up length.
const TELEGRAPH_STRIKE: f32 = 0.75;
/// The most decals `decal-full` keeps playing: Desktop-High's cap.
const MAX_SHOWN_DECALS: usize = 24;
/// Where the `distort-*` shows' landings are placed: behind the character on the paving, so its shockwave runs
/// out toward the camera past the character's feet and the haze rises beside it. The scorch lands its own
/// reach ahead of this, turned by [`LANDING_TURN`] away from the camera, which stands on +Z looking along -Z:
/// a bend round the camera would cover the whole screen.
const LANDING_SPOT: Vec3 = Vec3::new(0.6, 0.0, -0.9);
/// How the `distort-*` shows' landings are turned: facing -Z, away from the camera.
const LANDING_TURN: f32 = std::f32::consts::PI;
/// How often the bends' bench lands each landing again, in ticks: as long as the shipped scorch bends, its haze
/// ending 1.75 s in.
const LANDING_PERIOD: u32 = 105;

/// Where the `forces` show's embers rise, its sparks fly from and its charge gathers (M6 N2), and the breeze
/// they play in: across the view from the camera's left, a little toward it.
const EMBER_SPOT: Vec3 = Vec3::new(0.7, 0.02, -3.0);
const SPARK_SPOT: Vec3 = Vec3::new(-1.1, 0.9, -2.0);
const CHARGE_SPOT: Vec3 = Vec3::new(0.3, 1.1, 0.45);
const FORCES_WIND: WindSample = WindSample { velocity: Vec3::new(0.9, 0.0, 0.25) };

/// Where the `events` show's sparks are thrown up from to burst, and its debris off the floor (M6 N3): either
/// side of the character, behind it.
const BURST_SPOT: Vec3 = Vec3::new(-0.9, 0.9, -2.2);
const DEBRIS_SPOT: Vec3 = Vec3::new(1.0, 0.0, -3.4);

/// Where the `ribbon-beam` show's swirl rises, beside the character on the camera's right, and where its arc runs
/// from and to (M6 N6): from the paving behind the character on the left to a point over its right shoulder.
const RIBBON_SPOT: Vec3 = Vec3::new(0.75, 0.6, -0.6);
const ARC_FROM: Vec3 = Vec3::new(-1.3, 0.05, -2.4);
const ARC_TO: Vec3 = Vec3::new(0.2, 1.9, -0.9);

/// The ticks between the `ribbon-beam` show's arcs: each strikes four times over about two thirds of a second.
const ARC_TICKS: u32 = 36;

/// Where the `mesh-particles` show's ice bursts, beside the character on the camera's left, and its petals rise,
/// on its right (M6 N7); every [`MESH_PARTICLE_TICKS`], the petals at its tick 30 and the ice at 70, so the goldens'
/// tick 90 shows the petals a second up and the shards a third of a second out, 48 particles, Mobile-Low's cap.
const ICE_SPOT: Vec3 = Vec3::new(-0.85, 1.0, -1.3);
const PETAL_SPOT: Vec3 = Vec3::new(0.8, 0.2, -0.9);
const MESH_PARTICLE_TICKS: u32 = 120;

/// Where the `strip-banded` show's streaks swing (M6 N6b): round circles of [`STREAK_REACH`] facing the camera, the
/// emissive one's on its left of the character and the banded one's mirrored on its right, a turn every
/// [`STREAK_TICKS`]; and where its arcs run, from the paving behind each up to a point beside the character's head.
const STREAK_SPOT: Vec3 = Vec3::new(-1.05, 0.75, -0.8);
const STREAK_REACH: f32 = 0.5;
const STREAK_TICKS: u32 = 45;
const STRIP_ARC_FROM: Vec3 = Vec3::new(-1.9, 0.05, -2.6);
const STRIP_ARC_TO: Vec3 = Vec3::new(-0.6, 2.1, -1.6);

/// `point` on the camera's other side: the `strip-banded` show's banded twins stand mirrored across the character.
fn mirrored(point: Vec3) -> Vec3 {
    Vec3::new(-point.x, point.y, point.z)
}

/// Where the `light` show's fireball flares (M6 N13): a metre and a half from the character on the camera's right,
/// at its waist, as far behind it as beside it, so its light falls on the character's side and the paving without
/// blowing either out, and the whole flame stands in the frame.
const FIREBALL_SPOT: Vec3 = Vec3::new(1.05, 0.9, -1.05);

/// The ticks between the `light` show's fireballs: each burns about a second and a quarter, so one always does.
pub const FIREBALL_TICKS: u32 = 75;

/// Where the `sprite-bend` show's haze rises (M6 N13): beside the character on the camera's left, from the paving,
/// with the walls behind it.
const HAZE_SPOT: Vec3 = Vec3::new(-0.9, 0.1, -0.6);

/// The ticks a swing takes: a sixth of a second, as a light attack's strike.
const SWING_TICKS: f32 = 10.0;
/// A swing starts each time the attacker's clock reaches a multiple of this.
const SWING_PERIOD: u32 = 60;
/// Where in its swing a blade lands a hit.
const HIT_AT: u32 = 6;
/// A hit's hitstop.
pub(crate) const HIT_STOP_TICKS: u16 = 6;
/// The trail's socket samples per tick: 240 a second, or half that on Mobile-Low.
const SAMPLES_PER_TICK: u32 = 4;

/// A blade's circle: where it pivots and how far its base and tip are from there, and which way it
/// sweeps, from one angle to the other. The circle's plane leans toward the camera.
#[derive(Clone, Copy, Debug)]
struct Blade {
    pivot: Vec3,
    base_reach: f32,
    tip_reach: f32,
    /// Degrees, in the plane: 0 toward +X, 90 up.
    from: f32,
    to: f32,
    /// The plane's lean toward +Z, degrees.
    lean: f32,
}

impl Blade {
    /// The character's: from high on one side, down across its body, from over the other shoulder.
    const ATTACKER: Self = Self {
        pivot: Vec3::new(0.45, 1.55, 0.35),
        base_reach: 0.45,
        tip_reach: 1.1,
        from: 165.0,
        to: 305.0,
        lean: 20.0,
    };
    /// Its opponent's, beside it, the other way across.
    const VICTIM: Self = Self {
        pivot: Vec3::new(-0.9, 1.0, -0.3),
        base_reach: 0.25,
        tip_reach: 0.9,
        from: 20.0,
        to: 200.0,
        lean: 15.0,
    };

    /// The base's and tip's sockets, `share` of the way through the swing.
    fn sockets(&self, share: f32) -> (Vec3, Vec3) {
        let angle = (self.from + (self.to - self.from) * share).to_radians();
        let lean = self.lean.to_radians();
        let out = Vec3::new(angle.cos(), angle.sin() * lean.cos(), angle.sin() * lean.sin());
        (self.pivot + out * self.base_reach, self.pivot + out * self.tip_reach)
    }
}

/// Eased through the swing: a blade starts and ends slower than it passes through its middle.
fn eased(share: f32) -> f32 {
    let t = share.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What a show has running, and its schedule.
#[derive(Clone, Debug)]
pub(crate) struct VfxPlayer {
    show: VfxShow,
    world: VfxWorld,
    spark: EffectId,
    sword: EffectId,
    dust: EffectId,
    /// The effect a `mesh-*` show plays, if it's one.
    mesh: Option<EffectId>,
    /// The arcs `mesh-one` and `mesh-eight` keep playing.
    arcs: [Option<EffectHandle>; 4],
    /// The telegraph's and the scorch's decals, for a `decal-*` show.
    decals: Option<(EffectId, EffectId)>,
    /// The scorch, whose shockwave and haze bend, for a `distort-*` show (M5 L6).
    landing: Option<EffectId>,
    /// The embers, the sparks and the charge, for the `forces` show (M6 N2).
    forces: Option<[EffectId; 3]>,
    /// The bursting sparks and the splashing debris, for the `events` show (M6 N3).
    events: Option<[EffectId; 2]>,
    /// The drifting motes, for the `stateless` show (M6 N8b).
    motes: Option<EffectId>,
    /// The ribbon and the arc, for the `ribbon-beam` show (M6 N6).
    strips: Option<[EffectId; 2]>,
    /// The ice and the petals, for the `mesh-particles` show (M6 N7).
    mesh_particles: Option<[EffectId; 2]>,
    /// The streak and the arc, then their banded twins, for the `strip-banded` show (M6 N6b), and its two streaks
    /// playing.
    banded_strips: Option<[EffectId; 4]>,
    streaks: [Option<EffectHandle>; 2],
    /// The lit fireball, for the `light` show (M6 N13).
    fireball: Option<EffectId>,
    /// The heat haze, for the `sprite-bend` show (M6 N13).
    haze: Option<EffectId>,
    /// The set a `library-*` show lays out (M6 N11).
    library: Option<LibraryShow>,
    /// Whether its bends draw (`--distortion`): when not, a frame has none.
    distortion: bool,
    /// Whether it lays the placeholder sheets over its library (the `sheets` show, which otherwise plays the duel).
    sheets: bool,
    /// The decals `decal-one` and `decal-full` keep playing, one or the tier cap.
    shown: [Option<EffectHandle>; MAX_SHOWN_DECALS],
    /// The blades' trails, while they're swinging.
    blades: [Option<EffectHandle>; 2],
    /// Ticks on the world's clock, and on the character's, which stops through a hitstop.
    world_ticks: u32,
    character_ticks: u32,
    /// Spawns so far, which scatters where the duel's land.
    scatter: u32,
    /// The time spent in steps since the last frame was written.
    stepping: Duration,
}

impl VfxPlayer {
    /// A player of `show` within `budget`.
    pub(crate) fn new(show: VfxShow, budget: VfxBudget) -> Self {
        let sheets = show == VfxShow::Sheets;
        let banded = show == VfxShow::BandedDust;
        let show = match show {
            VfxShow::Sheets => VfxShow::Duel,
            VfxShow::BandedDust => VfxShow::Dust,
            show => show,
        };
        let shipped = EffectLibrary::default_effects();
        let mut library = if show.preset_set().is_some() { shipped } else { without_presets(&shipped) };
        if sheets {
            lay_placeholder_sheets(&mut library);
        }
        if banded {
            lay_banded_dust(&mut library);
        }
        if show == VfxShow::MeshParticles {
            lay_banded_petals(&mut library);
        }
        let banded_strips = if show == VfxShow::StripBanded { terms::strip_show(&mut library) } else { None };
        let effect = |name: &str| library.find(name).expect("a shipped effect");
        let (spark, sword, dust) = (effect("hit_spark"), effect("sword_trail"), effect("dust_puff"));
        let mesh = match show {
            VfxShow::MeshScroll => Some("shock_ring"),
            VfxShow::MeshErosion => Some("ember_dome"),
            VfxShow::MeshFlipbook => Some("burst_card"),
            VfxShow::MeshOne | VfxShow::MeshEight => Some("skill_arc"),
            VfxShow::Arc
            | VfxShow::Hit
            | VfxShow::Dust
            | VfxShow::Duel
            | VfxShow::DecalSlope
            | VfxShow::DecalOne
            | VfxShow::DecalFull
            | VfxShow::DistortShockwave
            | VfxShow::DistortHaze
            | VfxShow::DistortOne
            | VfxShow::DistortFull
            | VfxShow::Forces
            | VfxShow::Events
            | VfxShow::Stateless
            | VfxShow::RibbonBeam
            | VfxShow::MeshParticles
            | VfxShow::Light
            | VfxShow::SpriteBend
            | VfxShow::LibraryCombat
            | VfxShow::LibraryMagic
            | VfxShow::LibraryWorld
            | VfxShow::StripBanded
            // Played as the duel, with its sheets laid, and as the dust, banded.
            | VfxShow::Sheets
            | VfxShow::BandedDust => None,
        }
        .map(effect);
        let landing = matches!(
            show,
            VfxShow::DistortShockwave | VfxShow::DistortHaze | VfxShow::DistortOne | VfxShow::DistortFull
        )
        .then(|| effect("scorch_mark"));
        let decals = matches!(show, VfxShow::DecalSlope | VfxShow::DecalOne | VfxShow::DecalFull)
            .then(|| (effect("telegraph_ground"), effect("scorch_mark")));
        let forces = (show == VfxShow::Forces)
            .then(|| [effect("ember_drift"), effect("spark_bounce"), effect("charge_gather")]);
        let events = (show == VfxShow::Events).then(|| [effect("spark_burst"), effect("debris_splash")]);
        let motes = (show == VfxShow::Stateless).then(|| effect("drift_motes"));
        let strips = (show == VfxShow::RibbonBeam).then(|| [effect("energy_ribbon"), effect("arc_beam")]);
        let mesh_particles =
            (show == VfxShow::MeshParticles).then(|| [effect("ice_shards"), effect("petal_burst")]);
        let fireball = (show == VfxShow::Light).then(|| effect("fireball_glow"));
        let haze = (show == VfxShow::SpriteBend).then(|| effect("heat_haze"));
        let library_show = show.preset_set().map(|set| LibraryShow::new(set, &library));
        Self {
            show,
            world: VfxWorld::new(library, budget, SEED),
            spark,
            sword,
            dust,
            mesh,
            arcs: [None; 4],
            decals,
            landing,
            forces,
            events,
            motes,
            strips,
            mesh_particles,
            banded_strips,
            streaks: [None; 2],
            fireball,
            haze,
            library: library_show,
            distortion: true,
            sheets,
            shown: [None; MAX_SHOWN_DECALS],
            blades: [None, None],
            world_ticks: 0,
            character_ticks: 0,
            scatter: 0,
            stepping: Duration::ZERO,
        }
    }

    pub(crate) fn set_tier(&mut self, tier: TierId) {
        let budget = self.show.budget(tier);
        if budget != self.world.budget() {
            self.world.set_budget(budget);
            // A budget's change ends all effects but those of ground decals alone, which the show starts again too.
            self.world.clear();
            // The next spawn needs fresh handles.
            self.blades.fill(None);
            self.arcs.fill(None);
            self.streaks.fill(None);
            self.shown.fill(None);
            // The show starts over with it: some effects start on its first tick alone.
            self.world_ticks = 0;
        }
    }

    fn shown_count(&self) -> usize {
        let budget = self.world.budget();
        match self.show {
            VfxShow::DecalOne | VfxShow::DistortOne => 1,
            VfxShow::DecalFull => (budget.max_decals as usize).min(MAX_SHOWN_DECALS),
            // Each landing bends twice at its start, its haze alone after.
            VfxShow::DistortFull => (budget.max_distortions as usize).min(MAX_SHOWN_DECALS),
            _ => 0,
        }
    }

    /// Whether its show plays effect meshes, or mesh particles (M6 N7): what the scene declares (M5 L5).
    pub(crate) fn has_meshes(&self) -> bool {
        self.mesh.is_some()
            || self.mesh_particles.is_some()
            || self.library.as_ref().is_some_and(|show| show.meshes)
    }

    /// Whether its mesh particles may take banded light: what the scene declares (M6 N7).
    pub(crate) fn has_banded_meshes(&self) -> bool {
        match &self.library {
            Some(show) => show.banded_meshes,
            None => self
                .mesh
                .into_iter()
                .chain(self.mesh_particles.into_iter().flatten())
                .filter_map(|id| self.world.library().effect(id))
                .flat_map(|effect| &effect.emitters)
                .any(|emitter| emitter.render.is_mesh() && emitter.light == sapphire_vfx::Light::Banded),
        }
    }

    /// Whether its show plays ground decals: what the scene declares (M5 L7).
    pub(crate) fn has_decals(&self) -> bool {
        self.decals.is_some()
            || self.landing.is_some()
            || self.library.as_ref().is_some_and(|show| show.decals)
    }

    /// Whether its show's effects bend the picture and they draw: what the scene declares (M5 L6). The decal
    /// shows' scorches bend.
    pub(crate) fn has_distortion(&self) -> bool {
        self.distortion
            && (self.landing.is_some()
                || self.decals.is_some()
                || self.haze.is_some()
                || self.library.as_ref().is_some_and(|show| show.distortion))
    }

    /// Its library, whose sheets the stage loads as its atlas (M6 N4b).
    pub(crate) fn library(&self) -> &EffectLibrary {
        self.world.library()
    }

    /// Whether its quads may show painted sheets: what the scene declares (M6 N4b).
    pub(crate) fn has_sheets(&self) -> bool {
        self.sheets && self.world.library().has_sheets()
    }

    /// Whether its quads may take banded light: what the scene declares (M6 N5).
    pub(crate) fn has_banded(&self) -> bool {
        match &self.library {
            Some(show) => show.banded,
            None => self.world.library().has_banded(),
        }
    }

    /// Whether its strips may take banded light: what the scene declares (M6 N6b).
    pub(crate) fn has_banded_strips(&self) -> bool {
        match &self.library {
            Some(show) => show.banded_strips,
            None => self.world.library().has_banded_strips(),
        }
    }

    /// Whether its show plays stateless particles: what the scene declares (M6 N8b).
    pub(crate) fn has_stateless(&self) -> bool {
        self.motes.is_some() || self.library.as_ref().is_some_and(|show| show.stateless)
    }

    /// Where the eye is from the next frame written: what its wrapping stateless emitters' boxes are centred on (M6
    /// N8b, `VfxWorld::set_wrap_center`) and its effects' levels by distance measure from (M6 N10,
    /// `VfxWorld::set_eye`).
    pub(crate) fn set_eye(&mut self, eye: Vec3) {
        self.world.set_wrap_center(eye);
        self.world.set_eye(Some(eye));
    }

    /// Shows `sheets`, its library's atlas as loaded (M6 N4b, `VfxWorld::set_sheets`).
    pub(crate) fn set_sheets(&mut self, sheets: &[(sapphire_assets::AssetId, sapphire_render::VfxSheet)]) {
        self.world.set_sheets(sheets);
    }

    /// Whether its bends draw: off, they play unseen (they take no random numbers) and a frame has none.
    pub(crate) fn set_distortion(&mut self, on: bool) {
        self.distortion = on;
    }

    /// One fixed step, with how long each clock moved by: the character's stops in hitstop. Returns
    /// a hitstop to start on the character's clock, if a hit landed. Allocates nothing.
    ///
    /// The order is what a game's would be: what starts this tick spawns before the clocks move, so
    /// it shows on this tick's frame, and sockets are sampled after, back from the clock's new time.
    pub(crate) fn step(&mut self, world_step: f32, character_step: f32) -> Option<u16> {
        let stopwatch = Stopwatch::start();
        let hitstop = self.start_what_starts(world_step, character_step);
        let owners = [(ATTACKER, character_step), (VICTIM, character_step)];
        self.world.advance(&OwnerSteps { world: world_step, owners: &owners });
        // After the step, which ended what had played out: so the frame always holds them all.
        if matches!(self.show, VfxShow::MeshOne | VfxShow::MeshEight) && world_step > 0.0 {
            self.keep_arcs_playing();
        }
        if matches!(self.show, VfxShow::DecalOne | VfxShow::DecalFull) && world_step > 0.0 {
            self.keep_decals_playing();
        }
        if matches!(self.show, VfxShow::DistortOne | VfxShow::DistortFull) && world_step > 0.0 {
            self.keep_landings_playing();
        }
        if character_step > 0.0 {
            // Starts and hits use the old clock. Sockets span the step just completed.
            self.character_ticks += 1;
            self.sample_blades(character_step);
        }
        if world_step > 0.0 {
            self.world_ticks += 1;
        }
        self.stepping += stopwatch.elapsed();
        hitstop
    }

    /// This tick's spawns, by each clock's schedule.
    fn start_what_starts(&mut self, world_step: f32, character_step: f32) -> Option<u16> {
        let swing_tick = self.character_ticks % SWING_PERIOD;
        let moving = character_step > 0.0;
        match self.show {
            VfxShow::Arc | VfxShow::Hit if moving && swing_tick == 0 => {
                self.blades[0] = self.world.spawn(self.sword, ATTACKER, Placement::default());
                None
            }
            VfxShow::Hit if moving && swing_tick == HIT_AT => {
                let (_, tip) = Blade::ATTACKER.sockets(eased(HIT_AT as f32 / SWING_TICKS));
                self.world.spawn(self.spark, VICTIM, facing_camera(tip));
                // The blow's kick on the ground, on the world's clock: it goes on through the hitstop.
                self.world.spawn(self.dust, OwnerId::WORLD, Placement::at(DUST_SPOT));
                Some(HIT_STOP_TICKS)
            }
            VfxShow::Dust if world_step > 0.0 && self.world_ticks.is_multiple_of(30) => {
                self.world.spawn(self.dust, OwnerId::WORLD, Placement::at(DUST_SPOT));
                None
            }
            VfxShow::Duel if world_step > 0.0 => {
                self.start_duels_moment();
                None
            }
            VfxShow::MeshScroll | VfxShow::MeshErosion | VfxShow::MeshFlipbook
                if world_step > 0.0 && self.world_ticks.is_multiple_of(SWING_PERIOD) =>
            {
                let at = if self.show == VfxShow::MeshFlipbook { CARD_SPOT } else { DUST_SPOT };
                if let Some(mesh) = self.mesh {
                    self.world.spawn(mesh, OwnerId::WORLD, Placement::at(at));
                }
                None
            }
            VfxShow::DecalSlope if world_step > 0.0 && self.world_ticks.is_multiple_of(SWING_PERIOD) => {
                self.lay_on_the_slope();
                None
            }
            VfxShow::DistortShockwave
                if world_step > 0.0 && self.world_ticks.is_multiple_of(SWING_PERIOD) =>
            {
                self.land(LANDING_SPOT, LANDING_TURN);
                None
            }
            VfxShow::DistortHaze if world_step > 0.0 && self.world_ticks == 0 => {
                self.land(LANDING_SPOT, LANDING_TURN);
                None
            }
            VfxShow::Forces if world_step > 0.0 && self.world_ticks == 0 => {
                self.start_the_forces();
                None
            }
            VfxShow::Events if world_step > 0.0 && self.world_ticks == 0 => {
                self.start_the_events();
                None
            }
            VfxShow::RibbonBeam if world_step > 0.0 && self.world_ticks.is_multiple_of(ARC_TICKS) => {
                self.start_the_strips();
                None
            }
            VfxShow::MeshParticles if world_step > 0.0 => {
                self.start_the_mesh_particles();
                None
            }
            VfxShow::Light if world_step > 0.0 && self.world_ticks.is_multiple_of(FIREBALL_TICKS) => {
                if let Some(fireball) = self.fireball {
                    self.world.spawn(fireball, OwnerId::WORLD, Placement::at(FIREBALL_SPOT));
                }
                None
            }
            VfxShow::StripBanded if world_step > 0.0 => {
                self.swing_the_strips();
                None
            }
            VfxShow::SpriteBend if world_step > 0.0 && self.world_ticks == 0 => {
                if let Some(haze) = self.haze {
                    self.world.spawn(haze, OwnerId::WORLD, Placement::at(HAZE_SPOT));
                }
                None
            }
            VfxShow::LibraryCombat | VfxShow::LibraryMagic | VfxShow::LibraryWorld if world_step > 0.0 => {
                self.lay_the_library();
                None
            }
            VfxShow::Stateless if world_step > 0.0 && self.world_ticks == 0 => {
                if let Some(motes) = self.motes {
                    self.world.spawn(motes, OwnerId::WORLD, Placement::default());
                }
                None
            }
            _ => None,
        }
    }

    /// Steady spawns that keep about 200 sparks and 50 dust particles alive, and two trails.
    fn start_duels_moment(&mut self) {
        // Two hits of 26 particles every 4 ticks, which live about 15 ticks on average.
        if self.world_ticks.is_multiple_of(4) {
            for _ in 0..2 {
                let at = self.scattered(Vec3::new(-0.1, 1.05, 0.4), Vec3::new(0.7, 0.45, 0.3));
                self.world.spawn(self.spark, OwnerId::WORLD, facing_camera(at));
            }
        }
        // 10 dust particles every 9 ticks, which live about 43 ticks on average.
        if self.world_ticks.is_multiple_of(9) {
            let at = self.scattered(DUST_SPOT, Vec3::new(1.4, 0.0, 0.5));
            self.world.spawn(self.dust, OwnerId::WORLD, Placement::at(at));
        }
        for (index, owner) in [ATTACKER, VICTIM].into_iter().enumerate() {
            if self.blades[index].is_none() {
                self.blades[index] = self.world.spawn(self.sword, owner, Placement::default());
            }
        }
    }

    /// Starts again each of the bench's arcs that has ended, so one or four always play: turned a quarter of a
    /// turn apart round the character. After the step that ended them, so no frame is short of one.
    fn keep_arcs_playing(&mut self) {
        let Some(arc) = self.mesh else { return };
        let count = if self.show == VfxShow::MeshEight { self.arcs.len() } else { 1 };
        for (index, slot) in self.arcs.iter_mut().take(count).enumerate() {
            if slot.is_none_or(|handle| !self.world.is_playing(handle)) {
                let rotation =
                    sapphire_math::det::quat_from_rotation_y(index as f32 * std::f32::consts::FRAC_PI_2);
                *slot = self.world.spawn(arc, OwnerId::WORLD, Placement::turned(Vec3::ZERO, rotation));
            }
        }
    }

    /// A telegraph on the slope, from behind the character's feet out across it to the camera's right, the
    /// character standing in it; and every third second a scorch inside its reach, nearer the camera.
    fn lay_on_the_slope(&mut self) {
        let Some((telegraph, scorch)) = self.decals else { return };
        let (at, normal) = IkGround::slope_surface(-0.2, -0.3);
        let placement = on_ground(at, 60_f32.to_radians(), normal);
        if let Some(handle) = self.world.spawn(telegraph, OwnerId::WORLD, placement) {
            self.world.set_strike(handle, TELEGRAPH_STRIKE);
        }
        if self.world_ticks.is_multiple_of(3 * SWING_PERIOD) {
            // The scorch lands its own reach ahead of where it's placed, toward the camera.
            let (at, normal) = IkGround::slope_surface(1.4, -0.45);
            self.world.spawn(scorch, OwnerId::WORLD, on_ground(at, 0.0, normal));
        }
    }

    /// Starts again each of the bench's decals that has ended, so one or the tier's cap always play: a
    /// telegraph in front of the character, then telegraphs and scorches by turns on rings round it.
    fn keep_decals_playing(&mut self) {
        let Some((telegraph, scorch)) = self.decals else { return };
        let count = self.shown_count();
        for (index, slot) in self.shown.iter_mut().take(count).enumerate() {
            if slot.is_some_and(|handle| self.world.is_playing(handle)) {
                continue;
            }
            let turn = index as f32 * std::f32::consts::TAU / 8.0;
            let reach = if index == 0 { 0.0 } else { 1.5 + (index / 8) as f32 * 2.5 };
            let at = Vec3::new(turn.sin() * reach, 0.0, turn.cos() * reach);
            let effect = if index.is_multiple_of(2) { telegraph } else { scorch };
            *slot = self.world.spawn(effect, OwnerId::WORLD, on_ground(at, turn, Vec3::Y));
            if let Some(handle) = *slot
                && effect == telegraph
            {
                self.world.set_strike(handle, TELEGRAPH_STRIKE);
            }
        }
    }

    /// The forces' three effects, each playing until the show ends, in a breeze across the camera's view from its
    /// left: the embers rise from the paving behind the character, the sparks fly up beside it from the height
    /// of a blade and fall to the floor, and the charge gathers in front of it.
    fn start_the_forces(&mut self) {
        let Some([embers, sparks, charge]) = self.forces else { return };
        self.world.set_wind(FORCES_WIND);
        self.world.spawn(embers, OwnerId::WORLD, Placement::at(EMBER_SPOT));
        if let Some(handle) = self.world.spawn(sparks, OwnerId::WORLD, Placement::at(SPARK_SPOT)) {
            // The character's feet are on the floor at the world's origin.
            self.world.set_ground(handle, 0.0);
        }
        self.world.spawn(charge, OwnerId::WORLD, Placement::at(CHARGE_SPOT));
    }

    /// The events' two effects, each playing until the show ends: sparks thrown up behind the character to its
    /// left that burst into embers as they die, and debris off the floor to its right that flashes as it leaves
    /// and puffs dust where it lands.
    fn start_the_events(&mut self) {
        let Some([sparks, debris]) = self.events else { return };
        self.world.spawn(sparks, OwnerId::WORLD, Placement::at(BURST_SPOT));
        // Thrown from the floor at the world's origin's height, and landing on it.
        self.world.spawn(debris, OwnerId::WORLD, Placement::at(DEBRIS_SPOT));
    }

    /// The strips' two effects (M6 N6): on the first tick the ribbon's swirl rising beside the character, playing until
    /// the show ends, and every [`ARC_TICKS`] the arc from the paving behind it to the point it's given over the
    /// character's other shoulder.
    fn start_the_strips(&mut self) {
        let Some([ribbon, arc]) = self.strips else { return };
        if self.world_ticks == 0 {
            self.world.spawn(ribbon, OwnerId::WORLD, Placement::at(RIBBON_SPOT));
        }
        self.world.spawn(arc, OwnerId::WORLD, Placement::at(ARC_FROM).with_target(ARC_TO));
    }

    /// The mesh particles' two effects (M6 N7), each once every [`MESH_PARTICLE_TICKS`]: the petals rising on the
    /// character's right at its tick 30, and the ice bursting on its left at 70.
    fn start_the_mesh_particles(&mut self) {
        let Some([ice, petals]) = self.mesh_particles else { return };
        match self.world_ticks % MESH_PARTICLE_TICKS {
            30 => self.world.spawn(petals, OwnerId::WORLD, Placement::at(PETAL_SPOT)),
            70 => self.world.spawn(ice, OwnerId::WORLD, Placement::at(ICE_SPOT)),
            _ => None,
        };
    }

    /// This tick's presets of a `library-*` show (M6 N11, the `library` module), the world's in a breeze.
    fn lay_the_library(&mut self) {
        let Some(show) = &self.library else { return };
        if show.set == PresetSet::World && self.world_ticks == 0 {
            self.world.set_wind(library::BREEZE);
        }
        for (effect, placement, tint) in show.laid_at(self.world_ticks) {
            if let Some(handle) = self.world.spawn(effect, OwnerId::WORLD, placement) {
                self.world.set_tint(handle, tint);
            }
        }
    }

    /// The `strip-banded` show's tick (M6 N6b): each streak's place this far round its circle, the banded one's
    /// mirrored, so it turns the other way, both started at the first tick; and every [`ARC_TICKS`] each arc again.
    fn swing_the_strips(&mut self) {
        let Some([streak, arc, banded_streak, banded_arc]) = self.banded_strips else { return };
        let turn = self.world_ticks as f32 / STREAK_TICKS as f32 * std::f32::consts::TAU;
        let at = STREAK_SPOT
            + STREAK_REACH * Vec3::new(sapphire_math::det::cos(turn), sapphire_math::det::sin(turn), 0.0);
        for (slot, (effect, at)) in self.streaks.iter_mut().zip([(streak, at), (banded_streak, mirrored(at))])
        {
            match *slot {
                Some(handle) => self.world.set_placement(handle, Placement::at(at)),
                None => *slot = self.world.spawn(effect, OwnerId::WORLD, Placement::at(at)),
            }
        }
        if self.world_ticks.is_multiple_of(ARC_TICKS) {
            let (from, to) = (STRIP_ARC_FROM, STRIP_ARC_TO);
            self.world.spawn(arc, OwnerId::WORLD, Placement::at(from).with_target(to));
            self.world.spawn(
                banded_arc,
                OwnerId::WORLD,
                Placement::at(mirrored(from)).with_target(mirrored(to)),
            );
        }
    }

    /// A heavy's landing at `at` on flat ground, turned `turn` radians: its scorch, shockwave and haze.
    fn land(&mut self, at: Vec3, turn: f32) -> Option<EffectHandle> {
        let landing = self.landing?;
        self.world.spawn(landing, OwnerId::WORLD, on_ground(at, turn, Vec3::Y))
    }

    /// Lands each of the bench's landings again as its bends end, a landing every [`LANDING_PERIOD`] in turn, so
    /// each always bends: its shockwave until its haze rises, then its haze. One in front of the character, then
    /// on rings round it; a scorch still burning when its landing comes round again plays on beside the new one.
    fn keep_landings_playing(&mut self) {
        for index in 0..self.shown_count() {
            let started = self.shown[index].is_some();
            let due = (self.world_ticks + index as u32 * 7).is_multiple_of(LANDING_PERIOD);
            if started && !due {
                continue;
            }
            let turn = index as f32 * std::f32::consts::TAU / 8.0;
            let reach = if index == 0 { 0.0 } else { 1.5 + (index / 8) as f32 * 2.5 };
            let at = Vec3::new(turn.sin() * reach, 0.0, turn.cos() * reach);
            self.shown[index] = self.land(at, turn);
        }
    }

    /// This tick's samples of the blades' sockets, oldest first, at sub-tick rate.
    fn sample_blades(&mut self, step: f32) {
        // Half the samples where the budget smooths the least, as a phone would take them.
        let samples_per_tick =
            if self.world.budget().trail_subdivisions <= 2 { SAMPLES_PER_TICK / 2 } else { SAMPLES_PER_TICK };

        match self.show {
            VfxShow::Arc | VfxShow::Hit => {
                let Some(handle) = self.blades[0] else { return };
                let tick = self.character_ticks % SWING_PERIOD;
                for sample in 1..=samples_per_tick {
                    let share = sample as f32 / samples_per_tick as f32;
                    let swing = (tick as f32 - 1.0 + share) / SWING_TICKS;
                    let (base, tip) = Blade::ATTACKER.sockets(eased(swing));
                    self.world.sample_trail(handle, base, tip, step * (1.0 - share));
                }
                if tick as f32 >= SWING_TICKS {
                    self.world.stop(handle);
                    self.blades[0] = None;
                }
            }
            VfxShow::Duel => {
                for (index, blade) in [Blade::ATTACKER, Blade::VICTIM].into_iter().enumerate() {
                    let Some(handle) = self.blades[index] else { continue };
                    // Back and forth, so neither trail ever rests or retires, and out of step.
                    let period = 2.0 * SWING_TICKS;
                    let clock = self.character_ticks as f32 + index as f32 * 3.5;
                    for sample in 1..=samples_per_tick {
                        let share = sample as f32 / samples_per_tick as f32;
                        let phase = (clock - 1.0 + share).rem_euclid(period) / SWING_TICKS;
                        let swing = if phase <= 1.0 { phase } else { 2.0 - phase };
                        let (base, tip) = blade.sockets(eased(swing));
                        self.world.sample_trail(handle, base, tip, step * (1.0 - share));
                    }
                }
            }
            VfxShow::Dust
            | VfxShow::MeshScroll
            | VfxShow::MeshErosion
            | VfxShow::MeshFlipbook
            | VfxShow::MeshOne
            | VfxShow::MeshEight
            | VfxShow::DecalSlope
            | VfxShow::DecalOne
            | VfxShow::DecalFull
            | VfxShow::DistortShockwave
            | VfxShow::DistortHaze
            | VfxShow::DistortOne
            | VfxShow::DistortFull
            | VfxShow::Forces
            | VfxShow::Events
            | VfxShow::Sheets
            | VfxShow::BandedDust
            | VfxShow::Stateless
            | VfxShow::RibbonBeam
            | VfxShow::MeshParticles
            | VfxShow::Light
            | VfxShow::SpriteBend
            | VfxShow::LibraryCombat
            | VfxShow::LibraryMagic
            | VfxShow::LibraryWorld
            | VfxShow::StripBanded => {}
        }
    }

    /// A point within `reach` of `center`, by a spawn's turn: a low-discrepancy scatter, not a random
    /// stream, so the duel stays the same however the effects' seed changes.
    fn scattered(&mut self, center: Vec3, reach: Vec3) -> Vec3 {
        self.scatter += 1;
        let fraction = |multiplier: f32| (self.scatter as f32 * multiplier).fract() * 2.0 - 1.0;
        center + reach * Vec3::new(fraction(0.754_877_7), fraction(0.569_840_3), fraction(0.438_596_6))
    }

    /// Writes the frame's sprites and ribbon points to `frame`, `alpha` of the way from the step before
    /// the latest to the latest, with the time this frame's steps and the write itself took: what spec
    /// §3.2 budgets. Allocates nothing once `frame` is warm.
    pub(crate) fn write(&mut self, frame: &mut VfxFrame, alpha: f32) {
        let stopwatch = Stopwatch::start();
        self.world.write_frame(frame, alpha);
        if !self.distortion {
            frame.distortions.clear();
            frame.sprite_bends.clear();
        }
        frame.stats.simulation = self.stepping + stopwatch.elapsed();
        self.stepping = Duration::ZERO;
    }
}

/// An effect at `at`, its +Y turned toward the character's side of the camera: sparks fly out of the
/// frame's plane rather than along it.
fn facing_camera(at: Vec3) -> Placement {
    let rotation = Quat::from_rotation_arc(Vec3::Y, Vec3::new(0.2, 0.55, 0.8).normalize());
    Placement::turned(at, rotation)
}

#[cfg(test)]
mod tests {
    use sapphire_render::{VfxBend, VfxShape};

    use super::*;

    #[test]
    fn paused_world_does_not_repeat_scheduled_births() {
        for show in [VfxShow::Dust, VfxShow::Duel] {
            let mut player = VfxPlayer::new(show, VfxBudget::DESKTOP_HIGH);
            let mut frame = VfxFrame::default();
            for _ in 0..4 {
                player.step(0.0, 0.0);
            }
            player.write(&mut frame, 1.0);
            assert!(frame.is_empty(), "paused activation at tick zero: {show:?}");
            let ticks = if show == VfxShow::Dust { 30 } else { 36 };
            for _ in 0..ticks {
                player.step(1.0 / 60.0, 1.0 / 60.0);
            }
            player.write(&mut frame, 1.0);
            assert!(frame.stats.particles > 0, "positive activity control: {show:?}");
            let before = frame.stats;
            for _ in 0..20 {
                player.step(0.0, 0.0);
            }
            player.write(&mut frame, 1.0);
            assert_eq!(frame.stats.particles, before.particles, "{show:?}");
            assert_eq!(frame.stats.dropped_particles, before.dropped_particles, "{show:?}");
        }
    }

    /// A simulation tick, seconds.
    const TICK: f32 = 1.0 / 60.0;

    impl VfxPlayer {
        /// One tick of both clocks.
        fn tick(&mut self) -> Option<u16> {
            self.step(TICK, TICK)
        }
    }

    fn frame_after(show: VfxShow, budget: VfxBudget, ticks: u32) -> (VfxPlayer, VfxFrame) {
        let mut player = VfxPlayer::new(show, budget);
        let mut frame = VfxFrame::default();
        for _ in 0..ticks {
            player.tick();
            player.write(&mut frame, 1.0);
        }
        (player, frame)
    }

    #[test]
    fn names_round_trip() {
        for show in VfxShow::ALL {
            assert_eq!(VfxShow::from_name(show.name()), Some(show));
        }
        assert_eq!(VfxShow::from_name("nothing"), None);
    }

    #[test]
    fn mesh_shows_warm_only_the_lighting_they_draw() {
        for (show, banded) in [(VfxShow::MeshOne, false), (VfxShow::MeshParticles, true)] {
            let player = VfxPlayer::new(show, VfxBudget::DESKTOP_HIGH);
            assert!(player.has_meshes());
            assert_eq!(player.has_banded_meshes(), banded, "{show:?}");
        }
    }

    #[test]
    fn the_arc_and_the_preview_finish_each_tick_at_the_same_tip() {
        let budget = VfxBudget::DESKTOP_HIGH;
        let library = std::sync::Arc::new(EffectLibrary::default_effects());
        for ticks in [1, HIT_AT, SWING_TICKS as u32] {
            let (_, frame) = frame_after(VfxShow::Arc, budget, ticks);
            let shown = EffectAt {
                library: library.clone(),
                effect: "sword_trail".into(),
                place: EffectPlace::Hit,
                ticks,
            };
            let preview = EffectPlayer::new(shown, budget).unwrap();
            let tip = |frame: &VfxFrame| frame.ribbon_points.last().unwrap().tip;
            assert_eq!(tip(&frame), tip(preview.frame()), "tick {ticks}");
        }
    }

    #[test]
    fn an_arc_draws_mid_swing_and_ends() {
        let budget = VfxBudget::DESKTOP_HIGH;
        let (_, frame) = frame_after(VfxShow::Arc, budget, 6);
        assert_eq!(frame.stats.ribbons, 1);
        assert!(frame.ribbon_points.len() > 40, "{}", frame.ribbon_points.len());
        let (_, frame) = frame_after(VfxShow::Arc, budget, 40);
        assert!(frame.is_empty(), "the trail fades before the next swing");
        let (_, frame) = frame_after(VfxShow::Arc, budget, 66);
        assert_eq!(frame.stats.ribbons, 1, "and swings again");
    }

    #[test]
    fn a_hit_starts_a_hitstop_with_its_spark() {
        let mut player = VfxPlayer::new(VfxShow::Hit, VfxBudget::DESKTOP_HIGH);
        let mut frame = VfxFrame::default();
        let mut stopped = None;
        for tick in 0..20 {
            if let Some(ticks) = player.tick() {
                stopped = Some((tick, ticks));
                break;
            }
        }
        assert_eq!(stopped, Some((HIT_AT, HIT_STOP_TICKS)));
        player.write(&mut frame, 1.0);
        assert!(frame.sprites.len() > 26, "the spark, and the dust: {}", frame.sprites.len());
        // On the character's clock the blade and the spark hold; the world's dust moves on.
        let trail = frame.ribbon_points.clone();
        let dust = |frame: &VfxFrame| frame.sprites.iter().filter(|s| s.position.y < 0.5).count();
        let sparks: Vec<_> = frame.sprites.iter().filter(|s| s.position.y >= 0.5).copied().collect();
        assert!(dust(&frame) > 0);
        for _ in 0..HIT_STOP_TICKS {
            assert_eq!(player.step(TICK, 0.0), None);
        }
        player.write(&mut frame, 1.0);
        assert_eq!(frame.ribbon_points, trail, "the blade's trail");
        let held: Vec<_> = frame.sprites.iter().filter(|s| s.position.y >= 0.5).copied().collect();
        assert_eq!(held, sparks, "the spark");
    }

    /// The bench's load is what it says, on every tier, with nothing dropped.
    #[test]
    fn the_duel_holds_its_load_on_every_tier() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let mut player = VfxPlayer::new(VfxShow::Duel, budget);
            let mut frame = VfxFrame::default();
            let (mut particles, mut frames) = (0_u32, 0_u32);
            for tick in 0..300 {
                player.tick();
                player.write(&mut frame, 1.0);
                if tick >= 120 {
                    particles += frame.stats.particles;
                    frames += 1;
                }
            }
            let mean = particles / frames;
            assert!((220..=320).contains(&mean), "{budget:?}: {mean} particles on average");
            assert_eq!(frame.stats.ribbons, 2, "{budget:?}");
            assert_eq!(frame.stats.dropped_particles, 0, "{budget:?}");
            assert_eq!(frame.stats.dropped_ribbon_points, 0, "{budget:?}");
            assert_eq!(frame.stats.dropped_effects, 0, "{budget:?}");
        }
    }

    /// Each mesh show draws its meshes: the goldens' at their schedule, and the bench's two or eight always.
    #[test]
    fn the_mesh_shows_draw_their_meshes() {
        for (show, meshes) in [
            (VfxShow::MeshScroll, 2),
            (VfxShow::MeshErosion, 1),
            (VfxShow::MeshFlipbook, 1),
            (VfxShow::MeshOne, 2),
        ] {
            let (_, frame) = frame_after(show, VfxBudget::DESKTOP_HIGH, 16);
            assert_eq!(frame.meshes.len(), meshes, "{show:?}");
            assert!(frame.sprites.is_empty() && frame.ribbon_points.is_empty(), "{show:?}");
        }
        let mut player = VfxPlayer::new(VfxShow::MeshEight, VfxBudget::DESKTOP_HIGH);
        let mut frame = VfxFrame::default();
        for _ in 0..200 {
            player.tick();
            player.write(&mut frame, 1.0);
            assert_eq!(frame.meshes.len(), 8);
        }
        // Mobile-Low's budget is eight: all of them still draw.
        let (_, frame) = frame_after(VfxShow::MeshEight, VfxBudget::MOBILE_LOW, 30);
        assert_eq!((frame.meshes.len(), frame.stats.dropped_meshes), (8, 0));
    }

    /// Each bends' show bends: the shockwave's landing its shockwave, then its haze too; the haze's its haze
    /// alone once the shockwave is gone; the bench's one landing one or two always, and the tier's cap always on
    /// every tier with bends, Mobile-Low's none. `--distortion off` draws none and declares none.
    #[test]
    fn the_distort_shows_bend() {
        let budget = VfxBudget::DESKTOP_HIGH;
        let bends = |frame: &VfxFrame| frame.distortions.iter().map(|bend| bend.bend).collect::<Vec<_>>();
        let (player, frame) = frame_after(VfxShow::DistortShockwave, budget, 4);
        assert_eq!(bends(&frame), [VfxBend::Outward]);
        assert!(player.has_distortion() && player.has_decals());
        let (_, frame) = frame_after(VfxShow::DistortShockwave, budget, 16);
        assert_eq!(bends(&frame), [VfxBend::Outward, VfxBend::Shimmer]);
        let (_, frame) = frame_after(VfxShow::DistortHaze, budget, 60);
        assert_eq!(bends(&frame), [VfxBend::Shimmer]);
        assert!(frame.meshes.is_empty() && frame.sprites.is_empty(), "the scorch bends and darkens alone");
        assert_eq!(frame.decals.len(), 1, "its scorch");

        let (mut player, mut frame) = frame_after(VfxShow::DistortHaze, budget, 60);
        player.set_distortion(false);
        player.write(&mut frame, 1.0);
        assert!(frame.distortions.is_empty() && !player.has_distortion());
        assert_eq!(frame.decals.len(), 1, "its scorch still darkens");

        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let cap = budget.max_distortions as usize;
            for (show, least, most) in
                [(VfxShow::DistortOne, 1.min(cap), 2.min(cap)), (VfxShow::DistortFull, cap, cap)]
            {
                let mut player = VfxPlayer::new(show, budget);
                let mut frame = VfxFrame::default();
                for tick in 0..400 {
                    player.tick();
                    player.write(&mut frame, 1.0);
                    let count = frame.distortions.len();
                    assert!((least..=most).contains(&count), "{show:?} {budget:?} at {tick}: {count}");
                }
            }
        }
    }

    /// Each decal show draws its decals, and nothing else: the slope's telegraph filling and its scorch, and the
    /// bench's one or the tier's cap always, with none dropped.
    #[test]
    fn the_decal_shows_draw_their_decals() {
        let (_, frame) = frame_after(VfxShow::DecalSlope, VfxBudget::DESKTOP_HIGH, 31);
        assert_eq!(frame.decals.len(), 2);
        assert!(frame.sprites.is_empty() && frame.meshes.is_empty() && frame.ribbon_points.is_empty());
        let telegraph = frame.decals.iter().find(|decal| decal.fill < 1.0).expect("the telegraph fills");
        assert!((0.3..0.8).contains(&telegraph.fill), "{}", telegraph.fill);
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            for (show, count) in [(VfxShow::DecalOne, 1), (VfxShow::DecalFull, budget.max_decals as usize)] {
                let mut player = VfxPlayer::new(show, budget);
                let mut frame = VfxFrame::default();
                for _ in 0..400 {
                    player.tick();
                    player.write(&mut frame, 1.0);
                    assert_eq!(frame.decals.len(), count, "{show:?} {budget:?}");
                }
                assert_eq!(frame.stats.dropped_decals, 0, "{show:?} {budget:?}");
            }
        }
    }

    /// The forces' show keeps its three effects playing with nothing dropped on every tier: embers aloft, sparks
    /// on the floor and never under it, motes gathering into the charge's point.
    #[test]
    fn the_forces_show_plays_its_forces() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let (player, frame) = frame_after(VfxShow::Forces, budget, 100);
            assert_eq!(frame.stats.effects, 3, "{budget:?}");
            assert_eq!(frame.stats.dropped_particles, 0, "{budget:?}");
            assert!(!player.has_meshes() && !player.has_decals() && !player.has_distortion());
            let near = |spot: Vec3, reach: f32| {
                frame.sprites.iter().filter(|sprite| sprite.position.distance(spot) < reach).count()
            };
            assert!(near(EMBER_SPOT, 2.5) > 40, "{budget:?}: embers");
            assert!(near(CHARGE_SPOT, 0.6) > 40, "{budget:?}: the charge");
            let on_the_floor = frame
                .sprites
                .iter()
                .filter(|sprite| sprite.position.y < 0.05 && sprite.position.x < 0.0)
                .count();
            assert!(on_the_floor > 4, "{budget:?}: sparks on the floor, {on_the_floor}");
            assert!(frame.sprites.iter().all(|sprite| sprite.position.y >= 0.0), "{budget:?}");
        }
    }

    /// The events' show fires its events with nothing dropped on every tier (M6 N3), at the tick the `vfx-events`
    /// golden captures, just after a volley of chips: embers burst high behind the character to its left, dust lies
    /// on the floor to its right, the chips' births still flash where they left it, and nothing is under the floor.
    #[test]
    fn the_events_show_fires_its_events() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let (player, frame) = frame_after(VfxShow::Events, budget, 88);
            assert_eq!(frame.stats.effects, 2, "{budget:?}");
            let stats = frame.stats;
            assert_eq!((stats.dropped_particles, stats.dropped_events), (0, 0), "{budget:?}");
            assert!(stats.events > 60, "{budget:?}: {stats:?}");
            assert!(!player.has_meshes() && !player.has_decals() && !player.has_distortion());
            let burst =
                frame.sprites.iter().filter(|sprite| sprite.position.distance(BURST_SPOT) < 2.0).count();
            assert!(burst > 20, "{budget:?}: embers, {burst}");
            let on_the_floor = frame
                .sprites
                .iter()
                .filter(|sprite| sprite.position.y < 0.15 && sprite.position.distance(DEBRIS_SPOT) < 1.5)
                .count();
            assert!(on_the_floor > 4, "{budget:?}: dust on the floor, {on_the_floor}");
            let flashes = frame
                .sprites
                .iter()
                .filter(|sprite| {
                    sprite.shape == VfxShape::Star && sprite.position.distance(DEBRIS_SPOT) < 0.6
                })
                .count();
            assert!(flashes >= 3, "{budget:?}: births' flashes, {flashes}");
            assert!(frame.sprites.iter().all(|sprite| sprite.position.y >= 0.0), "{budget:?}");
        }
    }

    /// The strips' show draws its ribbon and its arc whole on every tier (M6 N6), at the tick the `vfx-ribbon-beam`
    /// goldens capture: the ribbon round its spot, the arc from the paving to its target, nothing dropped, and only
    /// the ribbon's sparks as quads.
    #[test]
    fn the_ribbon_beam_show_draws_its_strips() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let (player, frame) = frame_after(VfxShow::RibbonBeam, budget, 90);
            let stats = frame.stats;
            assert_eq!(stats.effects, 2, "{budget:?}");
            assert_eq!((stats.dropped_particles, stats.dropped_ribbon_points), (0, 0), "{budget:?}");
            assert!(stats.strips >= 2 && stats.strip_points > 40, "{budget:?}: {stats:?}");
            assert!(!player.has_meshes() && !player.has_decals() && !player.has_distortion());
            let strips: Vec<_> = frame.ribbon_points.split_inclusive(|point| point.ends).collect();
            let ribbon = strips[0];
            assert!(ribbon.len() > 30 && ribbon.iter().all(|point| point.base.distance(RIBBON_SPOT) < 1.5));
            for arc in &strips[1..] {
                assert_eq!((arc[0].base.distance(ARC_FROM) < 1e-3, arc[arc.len() - 1].base), (true, ARC_TO));
            }
            assert!(frame.sprites.iter().all(|sprite| sprite.position.distance(RIBBON_SPOT) < 1.5));
        }
    }

    /// The mesh particles' show draws its shards and petals whole on every tier (M6 N7), at the tick the
    /// `vfx-mesh-particles` goldens capture: 48 of them, Mobile-Low's cap, the shards round the ice's spot and the
    /// petals round theirs, all banded, nothing dropped; and it declares the meshes and their banded variant.
    #[test]
    fn the_mesh_particles_show_draws_its_shards_and_petals() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let (player, frame) = frame_after(VfxShow::MeshParticles, budget, 90);
            let stats = frame.stats;
            assert_eq!(stats.effects, 2, "{budget:?}");
            assert_eq!((stats.mesh_particles, stats.dropped_mesh_particles), (48, 0), "{budget:?}");
            assert!(player.has_meshes() && player.has_banded_meshes() && !player.has_banded());
            use sapphire_look::{VfxMeshParticle, VfxMeshShape};
            let (shards, petals): (Vec<&VfxMeshParticle>, Vec<_>) =
                frame.mesh_particles.iter().partition(|particle| particle.shape == VfxMeshShape::Shard);
            assert_eq!((shards.len(), petals.len()), (24, 24), "{budget:?}");
            assert!(shards.iter().all(|shard| shard.banded && shard.position.distance(ICE_SPOT) < 2.5));
            assert!(petals.iter().all(|petal| petal.banded && petal.shape == VfxMeshShape::Petal));
            assert!(petals.iter().all(|petal| petal.position.distance(PETAL_SPOT) < 3.0));
        }
    }

    /// The banded strips' show draws its streaks and arcs whole on every tier (M6 N6b), at the tick the
    /// `vfx-strip-banded` goldens capture: on the camera's left emissive, on its right their banded twins, the same
    /// shapes mirrored; it declares the banded variant's ribbon path and nothing else of the bands.
    #[test]
    fn the_strip_banded_show_draws_its_strips_beside_their_banded_twins() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let (player, frame) = frame_after(VfxShow::StripBanded, budget, 90);
            assert!(player.has_banded_strips() && !player.has_banded(), "{budget:?}");
            let stats = frame.stats;
            assert_eq!((stats.dropped_particles, stats.dropped_ribbon_points), (0, 0), "{budget:?}");
            let strips: Vec<_> = frame.ribbon_points.split_inclusive(|point| point.ends).collect();
            assert!(strips.len() >= 4, "{budget:?}: two streaks and an arc each, {}", strips.len());
            for strip in &strips {
                let banded = strip[0].banded;
                assert!(strip.iter().all(|point| point.banded == banded), "{budget:?}");
                // The emissive ones on the camera's left, the banded on its right.
                assert!(strip.iter().all(|point| (point.base.x > 0.0) == banded), "{budget:?}: {strip:?}");
            }
            let count = |banded: bool| strips.iter().filter(|strip| strip[0].banded == banded).count();
            assert_eq!(count(true), count(false), "{budget:?}");
            assert!(frame.sprites.is_empty(), "{budget:?}");
        }
    }

    /// The light show's fireball casts its light by the flame on the tiers whose cap holds one, at the tick the
    /// `vfx-light` goldens capture, and none on Mobile-Low, whose cap is 0, though its flame draws (M6 N13).
    #[test]
    fn the_light_show_casts_its_fireballs_light_on_the_tiers_that_have_one() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let (player, frame) = frame_after(VfxShow::Light, budget, 90);
            assert!(!player.has_meshes() && !player.has_decals() && !player.has_distortion());
            assert!(!frame.sprites.is_empty(), "{budget:?}");
            let stats = frame.stats;
            if budget.max_lights == 0 {
                assert!(frame.lights.is_empty(), "{budget:?}");
                assert_eq!((stats.lights, stats.refused_lights), (0, 1), "{budget:?}");
                continue;
            }
            let [light] = frame.lights[..] else { panic!("{budget:?}: {:?}", frame.lights) };
            assert!(light.position.distance(FIREBALL_SPOT) < 0.6, "{budget:?}: {:?}", light.position);
            assert!(light.intensity > 1.0 && light.range == 6.0, "{budget:?}: {light:?}");
            assert_eq!((stats.lights, stats.refused_lights), (1, 0), "{budget:?}");
        }
    }

    /// The sprite bend's show rises its haze as particles' bends, shimmering, beside the character, on every tier
    /// with bends and none on Mobile-Low; it draws no sprite, and `--distortion off` draws no bend and declares none
    /// (M6 N13).
    #[test]
    fn the_sprite_bend_show_bends_with_its_haze_on_the_tiers_that_have_bends() {
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let (mut player, mut frame) = frame_after(VfxShow::SpriteBend, budget, 90);
            assert!(player.has_distortion(), "declared on every tier: the renderer's tier decides");
            assert!(frame.sprites.is_empty() && frame.distortions.is_empty(), "{budget:?}");
            if budget.max_sprite_bends == 0 {
                assert!(frame.sprite_bends.is_empty(), "{budget:?}");
                continue;
            }
            assert!(frame.sprite_bends.len() > 6, "{budget:?}: {}", frame.sprite_bends.len());
            assert_eq!(frame.stats.sprite_bends as usize, frame.sprite_bends.len());
            for bend in &frame.sprite_bends {
                assert_eq!(bend.bend, VfxBend::Shimmer);
                assert!(
                    (bend.position - HAZE_SPOT).with_y(0.0).length() < 1.5,
                    "{budget:?}: {:?}",
                    bend.position
                );
                assert!(bend.strength > 0.0 && bend.strength <= 0.012 && bend.half_width > 0.1, "{bend:?}");
            }
            player.set_distortion(false);
            player.tick();
            player.write(&mut frame, 1.0);
            assert!(frame.sprite_bends.is_empty() && !player.has_distortion(), "{budget:?}");
        }
    }

    #[test]
    fn replacement_sheets_rebind_live_and_future_sprites() {
        use sapphire_render::{VfxAtlasId, VfxSheet, VfxSheetTiming};
        let (mut player, mut frame) = frame_after(VfxShow::Sheets, VfxBudget::DESKTOP_HIGH, 120);
        let ids = player.library().sheets();
        let painted = |frame: &VfxFrame, atlas| {
            let mut count = 0;
            for sprite in &frame.sprites {
                if let Some(sheet) = sprite.sheet {
                    assert_eq!(sheet.atlas, atlas);
                    count += 1;
                }
            }
            count
        };
        let counts = [VfxAtlasId(1), VfxAtlasId(2)].map(|atlas| {
            let sheet = VfxSheet { atlas, first_layer: 0, frames: 1, timing: VfxSheetTiming::Life };
            player.set_sheets(&ids.iter().map(|&id| (id, sheet)).collect::<Vec<_>>());
            player.write(&mut frame, 1.0);
            painted(&frame, atlas)
        });
        assert!(counts[0] > 0);
        assert_eq!(counts[0], counts[1]);
        player.set_tier(TierId::MobileLow);
        let mut future = 0;
        for _ in 0..120 {
            player.tick();
            player.write(&mut frame, 1.0);
            future += painted(&frame, VfxAtlasId(2));
        }
        assert!(future > 0);
    }

    #[test]
    fn a_live_show_takes_the_same_budget_as_a_new_one() {
        for show in [VfxShow::LibraryWorld, VfxShow::Duel, VfxShow::DecalFull] {
            let mut player = VfxPlayer::new(show, show.budget(TierId::DesktopHigh));
            for tier in TierId::ALL {
                player.set_tier(tier);
                assert_eq!(player.world.budget(), show.budget(tier));
                player.tick();
                let live = player.world.stats();
                player.set_tier(tier);
                assert_eq!(player.world.stats().particles, live.particles);
            }
        }
    }

    /// A tier change ends every effect, those a show starts only once among them: they start again on the new tier.
    #[test]
    fn a_show_plays_on_after_a_live_tier_change() {
        for show in VfxShow::ALL {
            let mut player = VfxPlayer::new(show, show.budget(TierId::DesktopHigh));
            // Whole swings, so the character's clock comes round to where a new show's starts.
            for _ in 0..3 * SWING_PERIOD {
                player.tick();
            }
            player.set_tier(TierId::MobileLow);
            assert_eq!(
                player.world.stats().effects,
                0,
                "{show:?}: none plays beside the one that starts again"
            );
            for _ in 0..150 {
                player.tick();
            }
            let (new, _) = frame_after(show, show.budget(TierId::MobileLow), 150);
            assert_eq!(player.world.stats().effects, new.world.stats().effects, "{show:?}");
        }
    }

    /// Each `library-*` show draws its set whole on every tier, at the tick the `vfx-library-*` goldens capture (M6
    /// N11): its presets on its world's row (combat's for combat and magic, the world's for the world), nothing
    /// refused or dropped, every one of its eight presets still playing or just played; and it declares what its set
    /// draws, from the set alone. Every older show plays the library without the presets.
    #[test]
    fn the_library_shows_draw_their_sets_whole() {
        use sapphire_render::quality::TierId;
        for show in [VfxShow::LibraryCombat, VfxShow::LibraryMagic, VfxShow::LibraryWorld] {
            for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
                let budget = show.budget(tier);
                let (player, frame) = frame_after(show, budget, 150);
                let stats = player.world.stats();
                let drops = [
                    stats.dropped_particles,
                    stats.dropped_ribbon_points,
                    stats.dropped_effects,
                    stats.dropped_meshes,
                    stats.dropped_mesh_particles,
                    stats.dropped_decals,
                    if budget.max_distortions == 0 { 0 } else { stats.dropped_distortions },
                    stats.dropped_events,
                    stats.dropped_stateless,
                ];
                assert_eq!(drops, [0; 9], "{show:?} on {tier:?}");
                assert!(frame.stats.effects >= 6, "{show:?} on {tier:?}: {} effects", frame.stats.effects);
                assert!(!frame.sprites.is_empty(), "{show:?} on {tier:?}");
            }
            let player = VfxPlayer::new(show, show.budget(TierId::DesktopHigh));
            let magic = show == VfxShow::LibraryMagic;
            assert!(player.has_banded() && player.has_meshes(), "{show:?}");
            // Magic's shapes are effect meshes, none a particle's.
            assert_eq!(player.has_banded_meshes(), !magic, "{show:?}");
            // No preset strip is banded (N15 chooses which, M6 N6b).
            assert!(!player.has_banded_strips(), "{show:?}");
            assert_eq!((player.has_decals(), player.has_distortion()), (magic, magic), "{show:?}");
            assert_eq!(player.has_stateless(), show != VfxShow::LibraryCombat, "{show:?}");
        }
        assert_eq!(VfxShow::LibraryWorld.budget(TierId::MobileLow), VfxBudget::WORLD_MOBILE_LOW);
        let older = VfxPlayer::new(VfxShow::Duel, VfxBudget::DESKTOP_HIGH);
        assert!(older.library().find("impact_spark").is_none() && !older.has_banded());
    }

    #[test]
    fn a_show_allocates_nothing_once_warmed() {
        for show in VfxShow::ALL {
            // The world's presets loop, their smoke living up to 9 s: warmed past their first lives' high water.
            let warm = if show == VfxShow::LibraryWorld { 1200 } else { 240 };
            let (mut player, mut frame) = frame_after(show, VfxBudget::DESKTOP_LOW, warm);
            let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                for _ in 0..240 {
                    player.tick();
                    player.write(&mut frame, 1.0);
                }
            });
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "{show:?}");
            }
        }
    }
}
